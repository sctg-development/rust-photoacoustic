"""Finishes the board after the router: ground of the outer layers, stitching vias, texts, stable identifiers.

    python3 route_finish.py <routed.kicad_pcb> <final.kicad_pcb>      (with the Python of KiCad)
"""
import math
import re
import sys
import uuid

import pcbnew

import copper_plan
import placement as plan
import silkscreen
from board_rules import CLEARANCE
from place_board import ORIGIN
from route_prepare import FROM_OWN_PAD, GUARD, RADIUS, Copper, area

# Distance between two stitching vias.  The ground of an outer layer must be joined to the plane much more often than the
# wavelength of the fastest edges (1 ns: 15 cm in the board, hence a twentieth of it).
PITCH = 7.5
# Copper to copper between a via and another item of its net: JLCPCB reports an error under 0.102 mm.  A via under LIMIT, the
# value of maker_check.py, moves until it has SPACE.
LIMIT, SPACE = 0.105, 0.11


def stitch(copper):
    """Adds ground vias on a grid, where there is room; returns their number."""
    # Row by row from the top left corner, so the order of the vias in the file never changes.
    count = 0
    for i in range(1, int(plan.WIDTH / PITCH)):
        for j in range(1, int(plan.HEIGHT / PITCH)):
            # Around each point of the grid, the first free place: a dense area still gets its vias.
            for dx, dy in ((0, 0), (1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (-1, -1), (2, 0), (0, 2), (-2, 0), (0, -2)):
                x, y = i * PITCH + dx * 0.9, j * PITCH + dy * 0.9
                if copper.free(x, y, "GND") and not cuts_a_plane(x, y):
                    copper.add_via(x, y, "GND")
                    count += 1
                    break
    return count


def nearest(track, point):
    """Point of the axis of a track that is the nearest to `point`: a track can touch a via by its middle."""
    start, end = track.GetStart(), track.GetEnd()
    dx, dy = end.x - start.x, end.y - start.y
    # A track of zero length exists after the router: its two ends are the answer.
    part = ((point.x - start.x) * dx + (point.y - start.y) * dy) / ((dx * dx + dy * dy) or 1)
    part = min(max(part, 0), 1)
    return pcbnew.VECTOR2I(round(start.x + part * dx), round(start.y + part * dy))


def unused_vias(board):
    """Removes the vias that join nothing: those prepared around U301 when the router left on the top, and its own detours."""
    count = 0
    for via in list(board.GetTracks()):
        if via.GetClass() != "PCB_VIA":
            continue
        centre = via.GetPosition()
        x, y = pcbnew.ToMM(centre.x) - ORIGIN[0], pcbnew.ToMM(centre.y) - ORIGIN[1]
        prepared = any(math.dist((x, y), spot) < 0.01 for spot in copper_plan.SPARE_VIAS)
        # The other locked vias were drawn for a current, and a via of a supply may join an area instead of a track.
        if not prepared and (via.IsLocked() or via.GetNetname().replace("{slash}", "/") in {a[0] for a in copper_plan.AREAS}):
            continue
        # The router often stops at the edge of a via and not at its centre: a track that touches the ring is joined.
        radius = via.GetWidth(pcbnew.F_Cu) // 2
        joined = [track for track in board.GetTracks() if track.GetClass() != "PCB_VIA"
                  and track.GetNetCode() == via.GetNetCode() and track.HitTest(centre, radius)]
        # Tracks of two layers need this via, and a via without any track is not ours to judge.
        if len({track.GetLayer() for track in joined}) != 1:
            continue
        # The ring also joined the tracks of this layer to each other: a short track at the same place replaces it.
        for track in joined:
            end = nearest(track, centre)
            if end != centre:
                link = pcbnew.PCB_TRACK(board)
                link.SetStart(centre)
                link.SetEnd(end)
                link.SetWidth(track.GetWidth())
                link.SetLayer(track.GetLayer())
                link.SetNet(via.GetNet())
                board.Add(link)
        board.Delete(via)
        count += 1
    return count


def vias_beside_holes(board):
    """Removes the vias of the router that touch, or nearly, a pad with a hole of the same net.

    The pad already joins every layer, so the via is useless, and the strip of solder mask between them is too thin to hold:
    the solder of the pad flows into the via.  A short track to the centre of the pad replaces it on each layer that it joined.
    """
    count = 0
    # Only pads with copper around a hole: a flat pad does not reach the other layers.
    pads = [pad for footprint in board.GetFootprints() for pad in footprint.Pads() if pad.GetAttribute() == pcbnew.PAD_ATTRIB_PTH]
    for via in list(board.GetTracks()):
        # A locked via was drawn by rule, with its distances.
        if via.GetClass() != "PCB_VIA" or via.IsLocked():
            continue
        centre, reach = via.GetPosition(), via.GetWidth(pcbnew.F_Cu) // 2 + pcbnew.FromMM(FROM_OWN_PAD)
        pad = next((p for p in pads if p.GetNetCode() == via.GetNetCode()
                    and p.GetEffectiveShape(pcbnew.F_Cu).Collide(centre, reach)), None)
        if pad is None:
            continue
        # The widest track of each layer gives the width: the link must not be the narrow place of the path.
        widths = {}
        for track in board.GetTracks():
            if track.GetClass() != "PCB_VIA" and track.GetNetCode() == via.GetNetCode() and track.HitTest(centre, via.GetWidth(pcbnew.F_Cu) // 2):
                widths[track.GetLayer()] = max(track.GetWidth(), widths.get(track.GetLayer(), 0))
        for layer, width in sorted(widths.items()):
            link = pcbnew.PCB_TRACK(board)
            link.SetStart(centre)
            link.SetEnd(pad.GetPosition())
            link.SetWidth(width)
            link.SetLayer(layer)
            link.SetNet(via.GetNet())
            board.Add(link)
        board.Delete(via)
        count += 1
    return count


def shorten_ink(board):
    """Shortens the lines of the silkscreen beside the pads of the push buttons; returns their number.

    The KiCad footprint leaves 0.12 mm and JLCPCB needs 0.127 mm.  Done here and not with a footprint of our own: one more
    part in the library changes the order of the parts in the file, then the place of two vias, and the router does not
    find its way around the processor any more.
    """
    count = 0
    for reference in ("SW301", "SW302"):
        footprint = board.FindFootprintByReference(reference)
        pads = [pad.GetEffectiveShape(pcbnew.F_Cu) for pad in footprint.Pads()]
        for item in footprint.GraphicalItems():
            if item.GetClass() != "PCB_SHAPE" or item.GetLayer() != pcbnew.F_SilkS:
                continue
            ends = [item.GetStart(), item.GetEnd()]
            # The end that is too near goes back by 0.03 mm along its line; the other one does not move.
            for this, other, put in ((ends[0], ends[1], item.SetStart), (ends[1], ends[0], item.SetEnd)):
                if any(pad.Collide(this, item.GetWidth() // 2 + pcbnew.FromMM(0.13)) for pad in pads):
                    length = math.dist(this, other)
                    step = pcbnew.FromMM(0.03) / length
                    put(pcbnew.VECTOR2I(round(this.x + (other.x - this.x) * step), round(this.y + (other.y - this.y) * step)))
                    count += 1
    return count


def spread_vias(board):
    """Moves the vias that are too near another via, or a pad of their own net; returns (moved, left in place).

    JLCPCB wants 0.102 mm of space even inside one net.  The copper prepared for the router leaves 0.05 to 0.10 mm at some
    fifty places.  Asking more before the router changes the ways out of the processor, and three connections stay open.
    Here each via takes the nearest place, 0.15 mm away at most, that respects its own net and all the others.
    """
    tracks = [t for t in board.GetTracks() if t.GetClass() != "PCB_VIA"]
    vias = [t for t in board.GetTracks() if t.GetClass() == "PCB_VIA"]
    pads = [pad for footprint in board.GetFootprints() for pad in footprint.Pads()]
    reach = pcbnew.FromMM(2)

    def around(via, items):
        """Items whose rectangle comes at less than 2 mm from the via: the only ones worth an exact measure."""
        box = via.GetBoundingBox()
        box.Inflate(reach)
        return [item for item in items if item is not via and box.Intersects(item.GetBoundingBox())]

    def shapes(items, layers=(pcbnew.F_Cu, pcbnew.In2_Cu, pcbnew.B_Cu)):
        """Exact outlines, on each layer where the item has copper; In1 is a plane without tracks."""
        return [item.GetEffectiveShape(layer) for item in items for layer in layers if item.IsOnLayer(layer)]

    moved = left = 0
    for via in vias:
        ring, home = via.GetWidth(pcbnew.F_Cu) // 2, via.GetPosition()
        others, near_pads = around(via, vias), around(via, pads)
        own = [pad for pad in near_pads if pad.GetNetCode() == via.GetNetCode()]
        # Inside its own pad: a thermal pad, where vias stand on purpose.
        if any(shape.Collide(home, 0) for shape in shapes(own)):
            continue
        # Copper of the same net counts for the factory; copper of another net keeps the clearance of the rules.
        same = shapes(own) + shapes(others, (pcbnew.F_Cu,))
        foreign = shapes([x for x in [*near_pads, *others, *around(via, tracks)] if x.GetNetCode() != via.GetNetCode()])

        def good(spot):
            return not any(shape.Collide(spot, ring + pcbnew.FromMM(SPACE)) for shape in same) \
                and not any(shape.Collide(spot, ring + pcbnew.FromMM(CLEARANCE)) for shape in foreign)

        if not any(shape.Collide(home, ring + pcbnew.FromMM(LIMIT)) for shape in same):
            continue
        # From the nearest circle to the farthest one, every 15 degrees: the first good place is the smallest move.
        spots = (pcbnew.VECTOR2I(home.x + round(pcbnew.FromMM(step / 100) * math.cos(math.radians(turn))),
                                 home.y + round(pcbnew.FromMM(step / 100) * math.sin(math.radians(turn))))
                 for step in range(1, 16) for turn in range(0, 360, 15))
        spot = next((spot for spot in spots if good(spot)), None)
        if spot is None:
            left += 1
            continue
        for track in tracks:
            if track.GetNetCode() == via.GetNetCode():
                # Only the ends that stand on the via: a track that passes beside it stays joined by its width.
                if track.GetStart() == home:
                    track.SetStart(spot)
                if track.GetEnd() == home:
                    track.SetEnd(spot)
        via.SetPosition(spot)
        moved += 1
    return moved, left


def cuts_a_plane(x, y):
    """True on the narrow copper areas of the inner supply layer: a hole there would take a part of their width."""
    # Imported here because this is its only use in this file.
    from route_prepare import near
    return any(points and priority >= 10 and "In2" in layers.split() and near(points, x, y, 0.5)
               for _, layers, priority, points in copper_plan.AREAS)


def stable_identifiers(path):
    """Replaces the random identifiers of the router by numbers in the order of the file, after a sort of the copper.

    Two runs then give the same file, which is the proof that the board comes from these scripts and from nothing else.
    """
    # In the text and not with KiCad: its Python module cannot change an identifier.
    with open(path, encoding="utf-8") as file:
        text = file.read()
    # KiCad writes the tracks and the areas in the order of their identifiers, which the router draws at random: the same
    # copper gave two different files.  They are put in the order of their content first.
    blocks = re.split(r"\n\t(?=\()", text)
    for kinds in (("(segment", "(via", "(arc"), ("(zone",)):
        places = [i for i, block in enumerate(blocks) if block.split(None, 1)[0] in kinds]
        ordered = sorted((blocks[i] for i in places), key=lambda block: re.sub(r'\(uuid "[^"]*"\)', "", block))
        for i, block in zip(places, ordered):
            blocks[i] = block
    text = "\n\t".join(blocks)
    counter = iter(range(10 ** 9))
    text = re.sub(r'\(uuid "[^"]*"\)', lambda _: f'(uuid "{uuid.uuid5(uuid.NAMESPACE_OID, str(next(counter)))}")', text)
    with open(path, "w", encoding="utf-8") as file:
        file.write(text)


def main():
    """Runs the steps in order, and stops with an error when a text has no correct place."""
    source, target = sys.argv[1:3]
    board = pcbnew.LoadBoard(source)
    for track in list(board.GetTracks()):
        # The guards have done their work: the areas are under them.
        if track.GetClass() != "PCB_VIA" and track.GetWidth() == pcbnew.FromMM(GUARD):
            board.Delete(track)
    # The ground of the whole board comes last, or it would have hidden the free places from the router.  In1 has it
    # already: its plane is drawn before, because the vias of the router must find it.
    for net, layers, priority, points in copper_plan.AREAS:
        if points is None and layers != "In1":
            area(board, net, layers, priority, points)
    print("vias that join nothing:", unused_vias(board))
    print("vias beside a pad with a hole:", vias_beside_holes(board))
    print("lines of ink shortened:", shorten_ink(board))
    print("vias moved apart, vias without a better place:", spread_vias(board))
    print("stitching vias:", stitch(Copper(board, pitch=2 * RADIUS + 0.16, own_pad=0.13)))
    # After the vias, because the texts avoid them when they can.
    missing = silkscreen.references(board)
    # Last: the copper of the areas goes around everything that was added.
    pcbnew.ZONE_FILLER(board).Fill(board.Zones())
    pcbnew.SaveBoard(target, board)
    stable_identifiers(target)
    if missing:
        print("texts without a correct place:", " ".join(sorted(missing)))
    # A text without place is a fault like another one: nobody could identify the part.
    return not missing


if __name__ == "__main__":
    sys.exit(0 if main() else 1)
