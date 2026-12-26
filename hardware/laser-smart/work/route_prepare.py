"""Draws the copper that must not be left to the router: areas, planes, vias of the large currents, ground vias.

    python3 route_prepare.py <placed.kicad_pcb> <prepared.kicad_pcb>      (with the Python of KiCad)

The areas come from copper_plan.py.  The vias to the planes are computed here: each ground pad, and each supply pad over
the plane of its supply, gets its own one, as near as the rules allow.  A track shared by several returns would add the
noise of one circuit to the others.
"""
import math
import sys

import pcbnew

import copper_plan
import placement as plan
from board_rules import CLEARANCE, EDGE, VIA, VIA_HOLE
from place_board import ORIGIN, point

LAYERS = {"F": pcbnew.F_Cu, "In1": pcbnew.In1_Cu, "In2": pcbnew.In2_Cu, "B": pcbnew.B_Cu}
RADIUS = VIA / 2
# Width of the guard tracks.  No other track has it: route_finish.py finds them by this number.
GUARD = 0.41
# Between a via and a pad of the same net: without it the solder of the pad flows into the hole during the assembly.
FROM_OWN_PAD = 0.1
# Between two holes, centre to centre: 0.3 mm of hole and 0.35 mm of material.
HOLE_PITCH = 0.65


def area(board, net, layers, priority, points):
    """Adds one area of copper.  `points` None: the whole board, at the distance of the edge required by the rules."""
    zone = pcbnew.ZONE(board)
    # One object for several layers: KiCad fills each of them, and there is one outline to change instead of two.
    numbers = pcbnew.LSET()
    for name in layers.split():
        numbers.AddLayer(LAYERS[name])
    zone.SetLayerSet(numbers)
    zone.SetNet(board.FindNet(net))
    shape = zone.Outline()
    shape.NewOutline()
    for x, y in points or copper_plan.box(0, 0, plan.WIDTH, plan.HEIGHT):
        shape.Append(point(x, y))
    # Two areas that overlap: KiCad gives the copper to the highest number.
    zone.SetAssignedPriority(priority)
    # 0.2 mm and not 0.15: an area has long edges, and one defect on one of them is enough.
    zone.SetLocalClearance(pcbnew.FromMM(0.2))
    zone.SetMinThickness(pcbnew.FromMM(0.2))
    zone.SetThermalReliefGap(pcbnew.FromMM(0.25))
    # Wide spokes: the ground pins of the 12 V connectors return 8.6 A, and still have to be soldered by hand.
    zone.SetThermalReliefSpokeWidth(pcbnew.FromMM(0.5 if points is None else 1.0))
    # A large current goes through the whole edge of the pad.  The planes keep the spokes, for the soldering iron.
    large = points is not None and priority >= 15
    zone.SetPadConnection(pcbnew.ZONE_CONNECTION_FULL if large else pcbnew.ZONE_CONNECTION_THERMAL)
    # A piece of copper joined to nothing is an antenna.
    zone.SetIslandRemovalMode(pcbnew.ISLAND_REMOVAL_MODE_ALWAYS)
    zone.SetLocked(True)
    board.Add(zone)


def keep_out(board, points):
    """Adds an area of the top where neither a track nor a plane can go."""
    zone = pcbnew.ZONE(board)
    zone.SetIsRuleArea(True)
    zone.SetLayer(pcbnew.F_Cu)
    zone.SetDoNotAllowTracks(True)
    zone.SetDoNotAllowZoneFills(True)
    # The two solder pins of the heat sink are there, and the vias of the other side are under the varnish.
    zone.SetDoNotAllowVias(False)
    zone.SetDoNotAllowPads(False)
    zone.SetDoNotAllowFootprints(False)
    zone.Outline().NewOutline()
    for x, y in points:
        zone.Outline().Append(point(x, y))
    zone.SetLocked(True)
    board.Add(zone)


class Copper:
    """What a new via or a new track must avoid: pads, areas drawn on the top, vias, edge.  Sizes in mm on the board.

    All the parts are turned by quarters, so a rectangle describes each pad: no need of the geometry engine of KiCad.
    """

    def __init__(self, board, pitch=HOLE_PITCH, own_pad=FROM_OWN_PAD):
        # The two distances can be larger for the vias added after the router: they block nothing any more.
        self.pitch, self.own_pad = pitch, own_pad
        # pads: (x0, y0, x1, y1, net, part, object of KiCad).  vias: (x, y, what its hole has more than a normal one).
        self.board, self.pads, self.vias, self.areas = board, [], [], []
        for footprint in board.GetFootprints():
            for pad in footprint.Pads():
                bounds = pad.GetBoundingBox()
                x0, y0 = pcbnew.ToMM(bounds.GetLeft()) - ORIGIN[0], pcbnew.ToMM(bounds.GetTop()) - ORIGIN[1]
                x1, y1 = pcbnew.ToMM(bounds.GetRight()) - ORIGIN[0], pcbnew.ToMM(bounds.GetBottom()) - ORIGIN[1]
                self.pads.append((x0, y0, x1, y1, pad.GetNetname(), footprint.GetReference(), pad))
                if pad.HasHole():
                    self.vias.append(((x0 + x1) / 2, (y0 + y1) / 2, max(0.0, pcbnew.ToMM(pad.GetDrillSize().x) - VIA_HOLE) / 2))
        # Empty before the router; full when route_finish.py adds the last ground vias.
        self.tracks = [(pcbnew.ToMM(t.GetStart().x) - ORIGIN[0], pcbnew.ToMM(t.GetStart().y) - ORIGIN[1],
                        pcbnew.ToMM(t.GetEnd().x) - ORIGIN[0], pcbnew.ToMM(t.GetEnd().y) - ORIGIN[1],
                        pcbnew.ToMM(t.GetWidth()) / 2, t.GetNetname()) for t in board.GetTracks() if t.GetClass() != "PCB_VIA"]
        self.vias += [(pcbnew.ToMM(t.GetPosition().x) - ORIGIN[0], pcbnew.ToMM(t.GetPosition().y) - ORIGIN[1], 0.15)
                      for t in board.GetTracks() if t.GetClass() == "PCB_VIA"]
        for net, layers, priority, points in copper_plan.AREAS:
            if points and priority >= 15 and {"F", "B"} & set(layers.split()):
                self.areas.append((net, points))

    def free(self, x, y, net):
        """True when a via of this net can stand at (x, y)."""
        # The tests go from the cheapest to the slowest: this function is called about 100 000 times.
        margin = EDGE + RADIUS
        if not (margin < x < plan.WIDTH - margin and margin < y < plan.HEIGHT - margin):
            return False
        if x > plan.NOTCH_X - margin and y < plan.NOTCH_Y + margin:
            return False
        if self.forbidden(x, y):
            return False
        for x0, y0, x1, y1, other, _, _ in self.pads:
            gap = math.hypot(max(x0 - x, 0, x - x1), max(y0 - y, 0, y - y1)) - RADIUS
            if gap < (self.own_pad if other == net else CLEARANCE + 0.05):
                return False
        if any(math.hypot(x - a, y - b) < self.pitch + more for a, b, more in self.vias):
            return False
        # A via goes through all the layers: it must avoid the tracks of each one.
        if any(other != net and near([(a, b), (c, d)], x, y, half + RADIUS + CLEARANCE + 0.02)
               for a, b, c, d, half, other in self.tracks if min(a, c) - 2 < x < max(a, c) + 2 and min(b, d) - 2 < y < max(b, d) + 2):
            return False
        # Never in the area of another net: it would make a hole in the path of a large current.
        return not any(other != net and near(points, x, y, RADIUS + 0.2) for other, points in self.areas)

    def forbidden(self, x, y):
        """True in an area where the top must stay without copper."""
        return any(near(points, x, y, RADIUS) for points in copper_plan.KEEP_OUT)

    def track_free(self, start, end, width, net):
        """True when a straight track of the top can go from `start` to `end`; seen as a row of points."""
        # A point every 0.1 mm: less than the clearance, so nothing can pass between two of them.
        steps = max(2, int(math.dist(start, end) / 0.1))
        for i in range(steps + 1):
            x = start[0] + (end[0] - start[0]) * i / steps
            y = start[1] + (end[1] - start[1]) * i / steps
            for x0, y0, x1, y1, other, _, pad in self.pads:
                if other != net and (pad.IsOnLayer(pcbnew.F_Cu)) and \
                        math.hypot(max(x0 - x, 0, x - x1), max(y0 - y, 0, y - y1)) < width / 2 + CLEARANCE + 0.02:
                    return False
        return True

    def add_via(self, x, y, net):
        """Adds a via through the whole board."""
        via = pcbnew.PCB_VIA(self.board)
        via.SetPosition(point(round(x, 3), round(y, 3)))
        via.SetWidth(pcbnew.FromMM(VIA))
        via.SetDrill(pcbnew.FromMM(VIA_HOLE))
        via.SetNet(self.board.FindNet(net))
        # Same reason as for the tracks.
        via.SetLocked(True)
        self.board.Add(via)
        self.vias.append((x, y, 0.0))

    def add_track(self, start, end, width, net, layer="F"):
        """Adds a straight track, on the top if nothing else is said."""
        track = pcbnew.PCB_TRACK(self.board)
        track.SetStart(point(*start))
        track.SetEnd(point(round(end[0], 3), round(end[1], 3)))
        track.SetWidth(pcbnew.FromMM(width))
        track.SetLayer(LAYERS[layer])
        track.SetNet(self.board.FindNet(net))
        # Locked: with --keep-input-copper, this is what stops the router from moving it.
        track.SetLocked(True)
        self.board.Add(track)


def near(points, x, y, distance):
    """True when (x, y) is inside a polygon or at less than `distance` from its edge."""
    # Classical count of the sides crossed by a line towards the right, with the distance to each side in the same loop.
    inside, previous = False, points[-1]
    for current in points:
        (x0, y0), (x1, y1) = previous, current
        if (y0 > y) != (y1 > y) and x < (x1 - x0) * (y - y0) / (y1 - y0) + x0:
            inside = not inside
        length = (x1 - x0) ** 2 + (y1 - y0) ** 2
        t = max(0.0, min(1.0, ((x - x0) * (x1 - x0) + (y - y0) * (y1 - y0)) / length)) if length else 0.0
        if math.hypot(x - x0 - t * (x1 - x0), y - y0 - t * (y1 - y0)) < distance:
            return True
        previous = current
    return inside


def planned_vias(copper):
    """Adds the groups of vias of the plan, and returns a sentence for each group that lost more than a third of its vias."""
    faults = []
    for net, x0, y0, x1, y1, columns, rows in copper_plan.VIAS:
        # The grid of the plan is a wish: a via that would touch something is left out, and the group must stay large enough.
        done = 0
        for i in range(columns):
            for j in range(rows):
                x = x0 + (x1 - x0) * i / max(1, columns - 1)
                y = y0 + (y1 - y0) * j / max(1, rows - 1)
                if copper.free(x, y, net):
                    copper.add_via(x, y, net)
                    done += 1
        # Two thirds of a group still carry more than the current: see the comment of VIAS in the plan.
        if done * 3 < columns * rows * 2:
            faults.append(f"{net} at ({x0}, {y0}): {done} vias of {columns * rows}")
    return faults


def single_tracks(copper):
    """Draws the tracks and the vias that the plan gives one by one."""
    # Without any test of the free space: these places were calculated by hand, and the rules check of KiCad judges them.
    for net, x, y in copper_plan.SINGLE_VIAS:
        copper.add_via(x, y, net)
    for net, layer, width, points in copper_plan.TRACKS:
        for start, end in zip(points, points[1:]):
            copper.add_track(start, end, width, net, layer)
            copper.tracks.append((*start, *end, width / 2, net))
    for x0, y0, x1, y1, net, reference, pad in copper.pads:
        spot = copper_plan.ESCAPES.get(pad.GetNumber()) if reference == "U301" else None
        if not spot or net.startswith("unconnected"):
            continue
        x, y = (x0 + x1) / 2, (y0 + y1) / 2
        # Straight out of the pin, then at 45 degrees to the via: the neighbour pins keep their distance.
        if x1 - x0 > y1 - y0:
            # Pin of the left or right side: horizontal first.
            bend = (spot[0] + math.copysign(abs(spot[1] - y), x - spot[0]), y)
        else:
            # Pin of the top or bottom side: vertical first.
            bend = (x, spot[1] + math.copysign(abs(spot[0] - x), y - spot[1]))
        # Also recorded as an obstacle, so the ground vias placed afterwards keep away from it.
        copper.add_via(*spot, net)
        for start, end in (((x, y), bend), (bend, spot)):
            if math.dist(start, end) > 0.001:
                copper.add_track(start, end, 0.2, net)
                copper.tracks.append((*start, *end, 0.1, net))


def over_plane(net, x, y):
    """True when the point is over the plane of this net, at 0.6 mm at least from its edge (0.3 mm around the via)."""
    if net == "GND":
        return True
    for other, layers, priority, points in copper_plan.AREAS:
        if other == net and layers == "In2" and near(points, x, y, 0.0):
            # Outside of the higher areas of the same layer, which cut this plane.
            cut = any("In2" in b.split() and c > priority and near(d, x, y, 0.6) for a, b, c, d in copper_plan.AREAS if a != net)
            # On the edge of a plane, the ring of the via would be half in the copper.
            edges = [near([a, b], x, y, 0.6) for a, b in zip(points, points[1:] + points[:1])]
            return not cut and not any(edges)
    return False


def plane_vias(copper):
    """Gives a via to each pad of the top that has a plane under it.

    Returns the ground pads that have no room for it: the router joins them.
    """
    alone = []
    # The ground first: it is the return of everything, so it takes the best places.
    for x0, y0, x1, y1, net, reference, pad in sorted(copper.pads, key=lambda p: p[4] != "GND"):
        if pad.HasHole() or not pad.IsOnLayer(pcbnew.F_Cu) or not over_plane(net, (x0 + x1) / 2, (y0 + y1) / 2):
            continue
        # A pad inside an area of its own net already has the vias of this area.
        if net != "GND" and any(other == net and near(points, (x0 + x1) / 2, (y0 + y1) / 2, 0.0) for other, points in copper.areas):
            continue
        x, y, w, h = (x0 + x1) / 2, (y0 + y1) / 2, x1 - x0, y1 - y0
        if reference == "U301" and min(w, h) < 1.0:
            continue    # drawn one by one: see TRACKS in copper_plan.py
        if min(w, h) > 2.0 and reference in ("U301", "U23"):
            # Thermal pad: vias inside, the only exception to "no via in a pad".  Four are enough for these two circuits,
            # and the paste that they swallow does not matter on such a large pad.
            # A square of four, 1.2 mm apart: they stay inside the smallest of the two thermal pads.
            for a in (-0.6, 0.6):
                for b in (-0.6, 0.6):
                    copper.add_via(x + a, y + b, net)
            continue
        # The nearest free place wins; the search stops at the first distance that gives one.
        best = None
        # The widest and the shortest first; a thin track is the last chance of the pins that are close to each other.
        for width, distance in ((w, d) for w in (min(0.5, max(0.2, min(w, h))), 0.2)
                                for d in (0.0, 0.15, 0.3, 0.5, 0.8, 1.2, 1.7, 2.3)):
            # Every 22.5 degrees, from the centre of the pad.
            for turn in range(16):
                angle = math.pi * turn / 8
                dx, dy = math.cos(angle), math.sin(angle)
                # From the centre to the edge of the rectangle in this direction, then the via and its margin.
                # The numbers 9e9 stand for "never": a horizontal line does not meet the horizontal sides.
                reach = min(w / 2 / abs(dx) if abs(dx) > 1e-6 else 9e9, h / 2 / abs(dy) if abs(dy) > 1e-6 else 9e9)
                length = reach + RADIUS + FROM_OWN_PAD + 0.02 + distance
                if best and length >= best[0]:
                    continue
                spot = (x + dx * length, y + dy * length)
                if copper.free(*spot, net) and over_plane(net, *spot) and copper.track_free((x, y), spot, width, net):
                    best = (length, spot)
            if best:
                break
        if best:
            copper.add_via(*best[1], net)
            copper.add_track((x, y), best[1], width, net)
        # A supply pin without via is joined by a track of the router: longer, but the capacitor beside it does the work.
        elif net == "GND":
            alone.append(f"{reference}.{pad.GetNumber()}")
    return alone


def guards(board, copper):
    """Fills the large current areas with parallel tracks of the same net, which route_finish.py removes.

    For the router an area is not an obstacle: it drew signals across the 5 A paths, and the copper filled around them left
    a neck of 0.5 mm.  A track is an obstacle.  Two of these leave 0.4 mm between them, and a signal needs 0.5 mm.
    """
    count = 0
    for net, layers, priority, points in copper_plan.AREAS:
        if not points or priority < 10:
            continue
        # The rectangle around the area, to look only at the objects that can touch it.
        low, high = (min(p[1] for p in points), max(p[1] for p in points))
        left, right = (min(p[0] for p in points), max(p[0] for p in points))
        for layer in layers.split():
            number = LAYERS[layer]
            # Where two areas overlap, the one with the higher priority gets the copper: no guard of this one there.
            above = [d for a, b, c, d in copper_plan.AREAS if d and a != net and layer in b.split() and c >= priority]
            # A pad with a hole is an obstacle on the four layers, a flat one only on its own.
            pads = [p[:4] for p in copper.pads if p[4] != net and (p[6].IsOnLayer(number) or p[6].HasHole())
                    and p[0] < right + 1 and p[2] > left - 1 and p[1] < high + 1 and p[3] > low - 1]
            vias = [(pcbnew.ToMM(t.GetPosition().x) - ORIGIN[0], pcbnew.ToMM(t.GetPosition().y) - ORIGIN[1])
                    for t in board.GetTracks() if t.GetClass() == "PCB_VIA" and t.GetNetname() != net]
            tracks = [t for t in copper.tracks if t[5] != net]
            edges = list(zip(points, points[1:] + points[:1]))

            # Same distances as the rules, with 0.06 mm more: the guards are drawn on a grid of 0.1 mm.
            def clear(x, y):
                reach = GUARD / 2 + CLEARANCE + 0.06
                # In the area, not on its edge, and away from everything that has another voltage.
                return (near(points, x, y, 0) and not any(near([a, b], x, y, GUARD / 2) for a, b in edges)
                        and not any(near(d, x, y, reach) for d in above)
                        and not any(math.hypot(max(a - x, 0, x - c), max(b - y, 0, y - d)) < reach for a, b, c, d in pads)
                        and not any(math.hypot(x - a, y - b) < reach + RADIUS for a, b in vias)
                        and not any(near([(a, b), (c, d)], x, y, reach + half) for a, b, c, d, half, _ in tracks))

            # Horizontal lines, one every two widths.
            for j in range(int((high - low - GUARD) / (2 * GUARD)) + 2):
                y, start = min(low + GUARD / 2 + 0.01 + j * 2 * GUARD, high - GUARD / 2 - 0.01), None
                # Along the line, the free points in a row make one track.
                for i in range(int((right - left) / 0.1) + 2):
                    x = left + i * 0.1
                    if x < right and clear(x, y):
                        start, last = (x if start is None else start), x
                    elif start is not None:
                        # Shorter pieces stop nothing, and would only make the file longer.
                        if last - start > 0.3:
                            copper.add_track((start, y), (last, y), GUARD, net, layer)
                            count += 1
                        start = None
    return count


def main():
    """Draws everything on a copy of the placed board."""
    source, target = sys.argv[1:3]
    pcbnew.KIID.SeedGenerator(2)
    board = pcbnew.LoadBoard(source)
    for net, layers, priority, points in copper_plan.AREAS:
        # The ground of the outer layers comes at the end, between the tracks: see route_finish.py.
        if points or layers == "In1":
            area(board, net, layers, priority, points)
    # The router does not read our plan: the closed areas must be in the file as well.
    for points in copper_plan.KEEP_OUT:
        keep_out(board, points)
    copper = Copper(board)
    # From the most constrained to the freest: by hand, then the groups, then one via for each pad, then the guards.
    single_tracks(copper)
    # The sentences are printed at the end: a group that is too small does not stop the trial, the drop check will.
    faults = planned_vias(copper)
    alone = plane_vias(copper)
    print("guard tracks:", guards(board, copper))
    pcbnew.ZONE_FILLER(board).Fill(board.Zones())
    pcbnew.SaveBoard(target, board)
    print("\n".join(faults) or "all the groups of vias are complete")
    print("ground pads without their own via:", " ".join(alone) or "none")


if __name__ == "__main__":
    main()
