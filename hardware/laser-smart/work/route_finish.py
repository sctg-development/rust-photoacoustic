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
from place_board import ORIGIN
from route_prepare import GUARD, Copper, area

# Distance between two stitching vias.  The ground of an outer layer must be joined to the plane much more often than the
# wavelength of the fastest edges (1 ns: 15 cm in the board, hence a twentieth of it).
PITCH = 7.5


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
    print("stitching vias:", stitch(Copper(board)))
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
