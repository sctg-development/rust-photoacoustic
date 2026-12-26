"""Builds the board of Laser+Smart from the net list and from the plan of placement.py.

Run it with the Python of KiCad (it needs the module pcbnew):

    python3 place_board.py <board.kicad_pcb> [--pile]

`--pile` leaves the small parts beside the board and writes, next to the file, the groups and the intent that the placement
program reads.  Without it their places come from placement_auto.json, and the board is complete.
No track is drawn here: see route_prepare.py.
"""
import json
import os
import sys

import pcbnew

import copper_plan
import placement as plan
from sexp import find, find_all, parse

HERE = os.path.dirname(os.path.abspath(__file__))
KICAD = os.path.join(HERE, "..", "kicad")
LIBRARIES = "/Applications/KiCad/KiCad.app/Contents/SharedSupport/footprints"
AUTO = os.path.join(HERE, "placement_auto.json")
HEAT_SINK = ("laser_smart", "Heatsink_SK104_TO220")
# The board is not in the corner of the sheet: the frame and the title block of the drawing need their place.
ORIGIN = (60.0, 40.0)


def point(x, y):
    """Position in the file of a point of the board, in the units of KiCad (nanometres)."""
    return pcbnew.VECTOR2I(pcbnew.FromMM(x + ORIGIN[0]), pcbnew.FromMM(y + ORIGIN[1]))


def read_netlist(path):
    """Reads the net list of the schematic.

    Returns the parts (reference -> dictionary) and the nets ((reference, pin) -> (net, name of the pin)).
    """
    with open(path, encoding="utf-8") as file:
        root = parse(file.read())
    # The format of the net list is documented by KiCad as a tree of lists: `find` takes the first child of a name.
    parts, pins = {}, {}
    for part in find_all(find(root, "components"), "comp"):
        sheet = find(part, "sheetpath")
        parts[find(part, "ref")[1]] = {
            "value": find(part, "value")[1], "footprint": find(part, "footprint")[1],
            "sheet": find(sheet, "names")[1].strip("/"),
            # KiCad compares this path with the schematic to say that the board and the drawing are the same.
            "path": find(sheet, "tstamps")[1] + find(part, "tstamps")[1],
            "fields": {find(f, "name")[1]: f[-1] for f in find_all(find(part, "fields") or [], "field")
                       if isinstance(f[-1], str)}}
    # Read by pin and not by net: the board asks "what is on pin 3 of U57?", never the opposite.
    for net in find_all(find(root, "nets"), "net"):
        for node in find_all(net, "node"):
            function = find(node, "pinfunction")
            pins[find(node, "ref")[1], find(node, "pin")[1]] = (find(net, "name")[1], function[1] if function else "")
    return parts, pins


def load(library, name):
    """Loads a footprint of KiCad or of this project; an unknown one is an error, never an empty place on the board."""
    folder = KICAD if os.path.isdir(os.path.join(KICAD, library + ".pretty")) else LIBRARIES
    footprint = pcbnew.FootprintLoad(os.path.join(folder, library + ".pretty"), name)
    if footprint is None:
        raise RuntimeError(f"unknown footprint {library}:{name}")
    # FootprintLoad forgets the name of the library, and KiCad would then say that every part differs from its library.
    footprint.SetFPID(pcbnew.LIB_ID(library, name))
    return footprint


def move(footprint, x, y, turn):
    """Turns a part, then puts the centre of its courtyard at (x, y)."""
    footprint.SetOrientationDegrees(turn)
    footprint.BuildCourtyardCaches()
    # The turn can leave one nanometre of rounding: the grid of 1 um hides it and keeps the file stable.
    middle = footprint.GetCourtyard(footprint.GetLayer()).BBox().Centre()
    footprint.Move(point(x, y) - middle)
    place = footprint.GetPosition()
    footprint.SetPosition(pcbnew.VECTOR2I(round(place.x, -3), round(place.y, -3)))


def outline(board):
    """Draws the edge: a rectangle with round corners and the notch for the sockets of the Raspberry Pi."""
    w, h, r = plan.WIDTH, plan.HEIGHT, plan.CORNER
    # Clockwise from the top left corner.  The third one is the inside corner of the notch: it is round too, because the
    # milling tool of the factory has a radius.
    corners = [(0, 0), (plan.NOTCH_X, 0), (plan.NOTCH_X, plan.NOTCH_Y), (w, plan.NOTCH_Y), (w, h), (0, h)]

    def draw(shape, *points):
        item = pcbnew.PCB_SHAPE(board, shape)
        item.SetLayer(pcbnew.Edge_Cuts)
        # The factory cuts on the middle of this line: its width has no effect on the size.
        item.SetWidth(pcbnew.FromMM(0.1))
        if shape == pcbnew.SHAPE_T_ARC:
            item.SetArcGeometry(*points)
        else:
            item.SetStart(points[0])
            item.SetEnd(points[1])
        board.Add(item)

    ends = []
    for i, (x, y) in enumerate(corners):
        before, after = corners[i - 1], corners[(i + 1) % len(corners)]
        # Unit vectors towards the two neighbours: the round corner starts and ends at `r` along each of them.
        a = [(p > c) - (p < c) for p, c in zip(before, (x, y))]
        b = [(p > c) - (p < c) for p, c in zip(after, (x, y))]
        first, last = (x + a[0] * r, y + a[1] * r), (x + b[0] * r, y + b[1] * r)
        # Middle of the arc, on the diagonal: r x (1 - 0.7071) from each side.
        k = r * (1 - 0.5 ** 0.5)
        draw(pcbnew.SHAPE_T_ARC, point(*first), point(x + (a[0] + b[0]) * k, y + (a[1] + b[1]) * k), point(*last))
        ends.append((first, last))
    # The straight sides last, from the end of each arc to the start of the next one: the edge must be closed to the nanometre.
    for i, (_, last) in enumerate(ends):
        draw(pcbnew.SHAPE_T_SEGMENT, point(*last), point(*ends[(i + 1) % len(ends)][0]))


def mechanical(board, name, reference, value, net=None):
    """Adds an object that is on the board and not in the schematic (hole, heat sink), and returns it."""
    footprint = load(*name)
    footprint.SetReference(reference)
    footprint.SetValue(value)
    # Otherwise KiCad reports a part without symbol, and the assembly machine looks for it in its files.
    footprint.SetAttributes(footprint.GetAttributes() | pcbnew.FP_BOARD_ONLY | pcbnew.FP_EXCLUDE_FROM_POS_FILES
                            | pcbnew.FP_EXCLUDE_FROM_BOM)
    if net:
        for pad in footprint.Pads():
            pad.SetNet(board.FindNet(net))
    board.Add(footprint)
    return footprint


def raspberry_pi_connector(footprint):
    """Puts the socket under the board, so that the Raspberry Pi finds its own pin 1 there.

    The turn is not computed but tried: only one of the four puts pins 1, 2 and 3 where the Raspberry Pi has them.  This
    is also the check: a footprint with another numbering raises an error instead of a board that destroys a computer.
    """
    # Seen from the top of the board.  Pin 2 is on the side of the edge, as on the drawing of the Raspberry Pi.
    x, y = plan.PI_PIN1
    wanted = {"1": (x, y), "2": (x, y - 2.54), "3": (x + 2.54, y)}
    # The flip comes first: it mirrors the pads, so a turn chosen before it would be the wrong one.
    footprint.Flip(footprint.GetPosition(), pcbnew.FLIP_DIRECTION_LEFT_RIGHT)
    for turn in (0, 90, 180, 270):
        footprint.SetOrientationDegrees(turn)
        footprint.Move(point(*wanted["1"]) - footprint.FindPadByNumber("1").GetPosition())
        # 10000 nanometres: 0.01 mm, far less than the play of a socket and far more than the rounding of KiCad.
        if all((footprint.FindPadByNumber(pin).GetPosition() - point(*place)).EuclideanNorm() < 10000
               for pin, place in wanted.items()):
            return
    raise RuntimeError("the 40-pin socket cannot match the Raspberry Pi")


def heat_sinks(board, pins):
    """Adds the heat sinks and puts each transistor with its metal tab against its own."""
    # The position of the plan is the one of the profile, because it is the large object; the transistor follows it.
    for reference, (transistor, x, y, turn) in plan.HEAT_SINKS.items():
        part = board.FindFootprintByReference(transistor)
        # The tab of a TO-220 is its middle pin.  R23 has two pins and an insulated tab: its heat sink has no voltage.
        net = pins[transistor, "2"][0] if part.GetPadCount() == 3 else None
        sink = mechanical(board, HEAT_SINK, reference, f"heat sink of {transistor}, 35 x 13 mm", net)
        sink.SetPosition(point(x, y))
        # From the drawing of the profile: its middle wall is 1.5 mm thick (0.75 mm from the axis).  Drawing of the
        # TO-220: the tab is 3.2 mm behind the pins, which are centred on 2.54 mm.  0.05 mm for the thermal grease.
        part.SetOrientationDegrees(0)
        part.SetPosition(point(x - 2.54, y + 0.75 + 3.2 + 0.05))
        # Both turn around the same point: the tab stays against the metal whatever the turn.
        for item in (sink, part):
            item.Rotate(point(x, y), pcbnew.EDA_ANGLE(turn, pcbnew.DEGREES_T))
            item.SetLocked(True)


def reserve_text(footprint):
    """Grows the courtyard of a small part by the height of its reference, only for the placement program.

    The program packs the parts without room for a text.  0.6 mm on both long sides: two neighbours leave 1.2 mm between
    them, the height of a line of 1 mm.
    """
    footprint.BuildCourtyardCaches()
    box = footprint.GetCourtyard(pcbnew.F_CrtYd).BBox()
    # The reference is written along the long side: only the two long sides need the room.
    level = box.GetWidth() >= box.GetHeight()
    box.Inflate(0 if level else pcbnew.FromMM(0.6), pcbnew.FromMM(0.6) if level else 0)
    for item in list(footprint.GraphicalItems()):
        if item.GetLayer() == pcbnew.F_CrtYd:
            footprint.Delete(item)
    shape = pcbnew.PCB_SHAPE(footprint, pcbnew.SHAPE_T_RECT)
    shape.SetLayer(pcbnew.F_CrtYd)
    shape.SetWidth(pcbnew.FromMM(0.05))
    shape.SetStart(box.GetOrigin())
    shape.SetEnd(box.GetEnd())
    footprint.Add(shape)


def zone_of(reference, sheet):
    """Area of a small part: the one of its list if it has one, else the one of its sheet."""
    # A few parts are drawn where they are easy to understand, and stand elsewhere: the protection of the USB, for example.
    for references, zone in plan.OTHER_ZONES.items():
        if reference in references:
            return zone
    return plan.ZONES[sheet]


def build(target, pile):
    """Builds and saves the board; returns the parts with their data and the references put by the plan."""
    pcbnew.KIID.SeedGenerator(1)                    # the same identifiers at each run: a readable difference in git
    parts, pins = read_netlist(os.path.join(KICAD, "laser_smart.net"))
    board = pcbnew.NewBoard(target)
    # Before the parts: a pad with a hole only gets the copper layers that exist when it is added.
    board.SetCopperLayerCount(4)
    # Sorted, because the order of a set changes at each run, and the numbers of the nets are written in the file.
    for name in sorted({net for net, _ in pins.values()}):
        board.Add(pcbnew.NETINFO_ITEM(board, name))
    outline(board)

    for reference, part in parts.items():
        footprint = load(*part["footprint"].split(":"))
        footprint.SetReference(reference)
        footprint.SetValue(part["value"])
        footprint.SetPath(pcbnew.KIID_PATH(part["path"]))
        for name, text in part["fields"].items():
            if name not in ("Footprint", "Reference", "Value"):
                footprint.SetField(name, text)
                footprint.GetField(name).SetVisible(False)
        for pad in footprint.Pads():
            # A pin without net stays free, and KiCad then forbids to put anything on it: this is wanted.
            net, function = pins.get((reference, pad.GetNumber()), (None, ""))
            if net:
                pad.SetNet(board.FindNet(net))
                pad.SetPinFunction(function)
        board.Add(footprint)

    # The parts whose place comes from an object outside of the board, first.
    raspberry_pi_connector(board.FindFootprintByReference("J401"))
    heat_sinks(board, pins)
    for number, place in enumerate(plan.BOARD_HOLES + plan.PI_HOLES, 1):
        big = number <= len(plan.BOARD_HOLES)
        name = "MountingHole_3.2mm_M3" if big else "MountingHole_2.7mm_M2.5"
        hole = mechanical(board, ("MountingHole", name), f"H{number}", "M3" if big else "M2.5, Raspberry Pi")
        hole.SetPosition(point(*place))
        hole.SetLocked(True)

    # Then the parts with a reason.  They are locked, so neither the placement program nor the router can move them.
    placed = {"J401"} | {sink[0] for sink in plan.HEAT_SINKS.values()}
    for reference, place in plan.POSES.items():
        move(board.FindFootprintByReference(reference), *place)
        placed.add(reference)
    for reference in placed:
        board.FindFootprintByReference(reference).SetLocked(True)
    small = [reference for reference in parts if reference not in placed]
    if pile:
        # In rows beside the board: the placement program only takes parts that are outside of the edge.
        for i, reference in enumerate(small):
            reserve_text(board.FindFootprintByReference(reference))
            move(board.FindFootprintByReference(reference), 200 + 14 * (i % 12), 8 * (i // 12), 0)
    else:
        # A part that is new in the schematic has no place in this file: the error is then a missing key, on purpose.
        with open(AUTO, encoding="utf-8") as file:
            places = json.load(file)
        for reference in small:
            x, y, turn = places[reference]
            footprint = board.FindFootprintByReference(reference)
            footprint.SetOrientationDegrees(turn)
            footprint.SetPosition(point(x, y))
    board.GetDesignSettings().SetAuxOrigin(point(0, plan.HEIGHT))
    pcbnew.SaveBoard(target, board)
    # The Python module of KiCad cannot change the sheet, and the board does not fit on an A4 one.
    with open(target, encoding="utf-8") as file:
        text = file.read()
    with open(target, "w", encoding="utf-8") as file:
        file.write(text.replace('(paper "A4")', '(paper "A3")', 1))
    return parts, small


def strips(points):
    """Cuts a polygon in horizontal rectangles, as (x0, y0, x1, y1): the placement program only knows rectangles.

    A sloping side becomes a step at its middle.  This is enough to keep a part away.
    """
    # Between two heights of corners, the sides are straight lines: one rectangle for each pair of sides is enough.
    heights = sorted({y for _, y in points})
    for top, bottom in zip(heights, heights[1:]):
        middle, crossed = (top + bottom) / 2, []
        for (x0, y0), (x1, y1) in zip(points, points[1:] + points[:1]):
            if (y0 > middle) != (y1 > middle):
                crossed.append(x0 + (x1 - x0) * (middle - y0) / (y1 - y0))
        crossed.sort()
        for left, right in zip(crossed[::2], crossed[1::2]):
            yield left, top, right, bottom


def write_plan(target, parts, small):
    """Writes the groups and the blocks for the placement program, in the coordinates of the file.

    One group for each area: the parts of a sheet were drawn together because they work together.
    """
    groups, blocks = {}, []
    for reference in small:
        zone = zone_of(reference, parts[reference]["sheet"])
        groups.setdefault(zone, []).append(reference)
    # The large parts of a sheet are fixed, and belong to the group as well: the small ones are attracted by them.
    for reference, part in parts.items():
        if reference not in small:
            groups.setdefault(zone_of(reference, part["sheet"]), []).append(reference)
    for (name, x0, y0, x1, y1), references in groups.items():
        blocks.append({"name": name, "refs": [r for r in references if r in small], "tolerance_mm": 0.0,
                       "zone": [x0 + ORIGIN[0], y0 + ORIGIN[1], x1 + ORIGIN[0], y1 + ORIGIN[1]]})
    # A small part on the copper of a large current would cut it: these areas are closed to all but the fixed parts.
    closed, fixed = [], [reference for reference in parts if reference not in small]
    for number, (net, layers, priority, points) in enumerate(copper_plan.AREAS):
        if points and priority >= 15 and "F" in layers.split():
            for part, (x0, y0, x1, y1) in enumerate(strips(points)):
                closed.append({"name": f"copper_{number}_{part}", "sides": ["F"], "allow": fixed, "why": f"current of {net}",
                               "rect": [x0 + ORIGIN[0], y0 + ORIGIN[1], x1 + ORIGIN[0], y1 + ORIGIN[1]]})
    # The names of the wires stand beside the connectors.  A small part there would push them where nobody looks.
    for number, (x0, y0, x1, y1) in enumerate(plan.TEXT_ROOM):
        closed.append({"name": f"text_{number}", "sides": ["F"], "allow": fixed, "why": "names of the wires of a connector",
                       "rect": [x0 + ORIGIN[0], y0 + ORIGIN[1], x1 + ORIGIN[0], y1 + ORIGIN[1]]})
    data = {"schema": 1, "groups": [{"name": zone[0], "role": "function", "refs": references,
                                     "why": "drawn together in the schematic"} for zone, references in groups.items()]}
    base = os.path.dirname(os.path.abspath(target))
    # Three files, because the program takes them by three different options.
    for name, content in (("groups.json", data), ("blocks.json", blocks), ("closed.json", closed)):
        with open(os.path.join(base, name), "w", encoding="utf-8") as file:
            json.dump(content, file, indent=1)


if __name__ == "__main__":
    PILE = "--pile" in sys.argv
    ALL, SMALL = build(sys.argv[1], PILE)
    if PILE:
        write_plan(sys.argv[1], ALL, SMALL)
    print(f"{len(ALL)} parts, {len(SMALL)} small ones")
