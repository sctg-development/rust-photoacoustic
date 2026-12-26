"""Writes the texts of the top of the Laser+Smart board: references, names of the wires, settings, title.

A reference that hides under a part, or that seems to belong to its neighbour, costs an hour at each repair.  Each one is
therefore put outside of every part, on no pad and no via, and nearer to its own part than to any other one.  When all the
places of a part are taken, the text that blocks it moves: this is repeated until each text has a place.
"""
import math
import random

import pcbnew

import placement as plan
from place_board import ORIGIN, point

# Heights of the letters in millimetres: the first is the wish, the second is the smallest that is still printed well.
SIZES = (1.0, 0.8)
GAP = 0.15

# Texts for the person who connects or adjusts the board: (text, x, y, height, turn).  Coordinates of placement.py.
NOTES = [
    ("LASER+SMART", 12.0, 119.0, 1.8, 0), ("SCTG Development", 12.0, 121.6, 1.0, 0), ("rev A   2026-12", 12.0, 123.3, 1.0, 0),
    # Q2 and R23 face each other under their heat sinks: only one line between them stays visible, hence the arrows.
    ("^ Q2", 122.0, 143.7, 0.9, 0), ("R23 v", 130.0, 143.7, 0.9, 0),
    # Same reason: the switch stands closer than U36 itself, and U211 has only this side.
    ("U36 v", 101.0, 113.9, 0.9, 0), ("U211", 88.15, 87.5, 0.8, 90),
    # The settings, where the person who changes them looks.  The voltages are the ones of doc/test-procedure.md.
    ("LASER DIODE:", 12.0, 126.6, 1.0, 0), ("JP2 JP4 JP25 on 2-3", 12.0, 128.2, 1.0, 0),
    ("QCL:", 12.0, 129.9, 1.0, 0), ("JP2 JP4 JP25 on 1-2", 12.0, 131.5, 1.0, 0),
    ("SW1 ON   VOLTS", 12.0, 134.6, 1.0, 0), ("none       3.0", 12.0, 136.2, 1.0, 0), ("1          3.7", 12.0, 137.8, 1.0, 0),
    ("2          4.4", 12.0, 139.4, 1.0, 0), ("3          5.8", 12.0, 141.0, 1.0, 0), ("4          8.7", 12.0, 142.6, 1.0, 0),
    ("1+3+4     12.2", 12.0, 144.2, 1.0, 0),
]
# Names of the pins of the connectors: part -> [(pin, name)].  The names of the schematic, checked against the net list.
PIN_NAMES = {
    "J6": [("1", "TEC-"), ("4", "LAS+"), ("5", "NTC"), ("6", "GND"), ("7", "LAS-"), ("9", "RTD"), ("10", "TEC+")],
    "J7": [("1", "0V"), ("4", "12V")], "J8": [("1", "0V"), ("4", "12V")],
    "J431": [("1", "TH"), ("2", "P+"), ("3", "H+"), ("4", "TH"), ("5", "P-"), ("6", "H-")],
    "J432": [("1", "CELL"), ("2", "0V"), ("3", "SINK"), ("4", "0V")],
    "J451": [("1", "+"), ("2", "-"), ("3", "0V")], "J452": [("1", "+"), ("2", "-"), ("3", "0V")],
    "J301": [("1", "CLK"), ("2", "0V"), ("3", "DIO")],
    # The three jumpers follow the same rule: 1-2 for a quantum cascade laser, 2-3 for a laser diode.
    "JP25": [("1", "15V"), ("3", "5V")], "JP2": [("1", "QCL"), ("3", "DIODE")],
    "JP4": [("1", "QCL"), ("3", "DIODE")],
}
# What each connector is for, in the words of the person who opens the box.
TITLES = {"J6": "LASER", "J7": "12V IN 10A", "J8": "12V OUT", "J431": "GAS CELL", "J432": "CELL TEMP", "J211": "LASER KEY",
          "J302": "USB", "J451": "MIC A", "J452": "MIC B", "J301": "DEBUG", "SW301": "BOOT", "SW302": "RESET", "SW1": "LASER VOLTS",
          "JP25": "LASER FROM", "JP5": "RTD 5V"}


def rectangle(box, margin=0.0):
    """Bounds of a box of KiCad in millimetres of the board, grown by `margin`."""
    return (pcbnew.ToMM(box.GetLeft()) - ORIGIN[0] - margin, pcbnew.ToMM(box.GetTop()) - ORIGIN[1] - margin,
            pcbnew.ToMM(box.GetRight()) - ORIGIN[0] + margin, pcbnew.ToMM(box.GetBottom()) - ORIGIN[1] + margin)


def overlap(a, b):
    """True when two rectangles share a surface."""
    return a[0] < b[2] and b[0] < a[2] and a[1] < b[3] and b[1] < a[3]


def distance(a, b):
    """Distance between two rectangles, 0 when they touch."""
    return math.hypot(max(a[0] - b[2], b[0] - a[2], 0), max(a[1] - b[3], b[1] - a[3], 0))


class Page:
    """The surface that receives the texts, with what they must avoid, sorted in cells of 5 mm to search quickly."""

    def __init__(self):
        # (column, row) -> set of (rectangle, name).  A large part is in many cells, a text in one or two.
        self.cells = {}

    def _keys(self, box):
        for i in range(int(box[0] // 5), int(box[2] // 5) + 1):
            for j in range(int(box[1] // 5), int(box[3] // 5) + 1):
                yield i, j

    def add(self, box, name):
        """Reserves a rectangle under a name."""
        for key in self._keys(box):
            self.cells.setdefault(key, set()).add((box, name))

    def remove(self, box, name):
        """Gives a rectangle back."""
        for key in self._keys(box):
            self.cells[key].discard((box, name))

    def hits(self, box):
        """Names of what is under a rectangle."""
        return {name for key in self._keys(box) for other, name in self.cells.get(key, ()) if overlap(box, other)}

    def around(self, box, reach):
        """What is near a rectangle, as (rectangle, name)."""
        wide = (box[0] - reach, box[1] - reach, box[2] + reach, box[3] + reach)
        return {item for key in self._keys(wide) for item in self.cells.get(key, ())}


def inside(box):
    """True when a rectangle is on the board, at 0.6 mm from the edge and out of the notch."""
    m = 0.6
    if box[0] < m or box[1] < m or box[2] > plan.WIDTH - m or box[3] > plan.HEIGHT - m:
        return False
    # The notch is a corner taken away: a text is out when it passes both limits at the same time.
    return not (box[2] > plan.NOTCH_X - m and box[1] < plan.NOTCH_Y + m)


def places(body, width, height):
    """Places of a text around a part, the most natural first: (cost, centre x, centre y, turn, rectangle)."""
    # Every 0.4 mm around the part: finer gives thousands of places that look the same to the eye.
    x0, y0, x1, y1 = body
    found = []
    # Two directions only: a text upside down or at 45 degrees is never needed.
    for turn, w, h in ((0, width, height), (90, height, width)):
        # A text written along the long side of the part reads better than one across it.
        across = 0.6 if (turn == 90) != (y1 - y0 > x1 - x0) else 0.0
        # Against the part, a little farther, and one line farther: beyond, nobody would find the owner of the text.
        for away in (0.0, 0.6, 1.5):
            for side in ("top", "bottom", "left", "right"):
                level = side in ("top", "bottom")
                # The text may pass the corner of the part, but at least 0.4 mm of it stays in front.
                room = ((x1 - x0) + w if level else (y1 - y0) + h) / 2 - 0.4
                for k in range(-int(room / 0.4), int(room / 0.4) + 1):
                    slide = k * 0.4
                    x = (x0 + x1) / 2 + slide if level else (x0 - GAP - away - w / 2 if side == "left" else x1 + GAP + away + w / 2)
                    y = (y0 + y1) / 2 + slide if not level else (y0 - GAP - away - h / 2 if side == "top" else y1 + GAP + away + h / 2)
                    # Under the upright text, the turned one is second choice; far from the middle is worse than both.
                    cost = abs(slide) * 0.5 + away + across + (0.3 if turn else 0.0)
                    found.append((cost, x, y, turn, (x - w / 2, y - h / 2, x + w / 2, y + h / 2)))
    return sorted(found)


def write(board, text, x, y, height, turn):
    """Adds a free text on the top silkscreen."""
    item = pcbnew.PCB_TEXT(board)
    item.SetText(text)
    item.SetLayer(pcbnew.F_SilkS)
    item.SetTextSize(pcbnew.VECTOR2I(pcbnew.FromMM(height), pcbnew.FromMM(height)))
    # The factory prints lines of 0.12 mm at least; 15 % of the height is the usual look of a letter.
    item.SetTextThickness(pcbnew.FromMM(max(0.12, height * 0.15)))
    item.SetTextAngleDegrees(turn)
    item.SetPosition(point(x, y))
    board.Add(item)
    return item


def references(board):
    """Places the references of all the parts, and the names of the pins; returns the texts without a correct place."""
    page, bodies, silk = Page(), {}, []
    for footprint in board.GetFootprints():
        reference = footprint.GetReference()
        footprint.BuildCourtyardCaches()
        for pad in footprint.Pads():
            if pad.IsOnLayer(pcbnew.F_Mask) or pad.HasHole():
                page.add(rectangle(pad.GetBoundingBox(), 0.12), "pad")
        if footprint.IsFlipped():
            # A part of the other side: only its holes disturb this one, and they are already in the page.
            bodies[reference] = rectangle(footprint.GetCourtyard(footprint.GetLayer()).BBox())
            continue
        shape = footprint.GetCourtyard(pcbnew.F_CrtYd)
        bodies[reference] = rectangle(shape.BBox())
        page.add(bodies[reference], "part " + reference)
        # Pin 1 marks and polarities are drawings too: a text over them would hide what the assembler looks for.
        for item in footprint.GraphicalItems():
            if item.GetLayer() == pcbnew.F_SilkS:
                page.add(rectangle(item.GetBoundingBox(), 0.05), "drawing")
    for track in board.GetTracks():
        if track.GetClass() == "PCB_VIA":
            x, y = pcbnew.ToMM(track.GetPosition().x) - ORIGIN[0], pcbnew.ToMM(track.GetPosition().y) - ORIGIN[1]
            # Only the hole and a part of its ring: the ring is under the varnish, and a text on its edge is readable.
            page.add((x - 0.2, y - 0.2, x + 0.2, y + 0.2), f"via {x} {y}")
    # The notes have a fixed place, so they are put first and the references go around them.
    for text, x, y, height, turn in NOTES:
        page.add(rectangle(write(board, text, x, y, height, turn).GetBoundingBox(), 0.2), "note")

    # Each text to place: name -> (body that it names, object of KiCad, already the property of a part or not).
    wanted = {}
    # The names of the wires, then the titles, then the references: the order has no effect on the result, see settle().
    for reference, names in PIN_NAMES.items():
        footprint = board.FindFootprintByReference(reference)
        for number, name in names:
            wanted[f"{reference}.{number}"] = (pin_strip(footprint, number, bodies[reference]), write(board, name, 0, 0, 1.0, 0))
    for reference, title in TITLES.items():
        wanted[f"{reference}.title"] = (bodies[reference], write(board, title, 0, 0, 1.0, 0))
    for footprint in board.GetFootprints():
        reference = footprint.GetReference()
        if reference[0] == "H" or reference in ("Q2", "R23", "U36", "U211"):
            # A hole needs no name, and a heat sink hides its own: the name of its transistor is enough.
            footprint.Reference().SetVisible(False)
            continue
        footprint.Reference().SetLayer(pcbnew.B_SilkS if footprint.IsFlipped() else pcbnew.F_SilkS)
        if footprint.IsFlipped():
            continue
        wanted[reference] = (bodies[reference], footprint.Reference())
    return settle(page, bodies, wanted)


def pin_strip(footprint, number, body):
    """Small part of the side of a connector in front of one pin: its name goes there."""
    x0, y0, x1, y1 = rectangle(footprint.FindPadByNumber(number).GetBoundingBox())
    if body[2] - body[0] > body[3] - body[1]:
        return x0, body[1], x1, body[3]
    return body[0], y0, body[2], y1


def candidates(page, bodies, name, body, item):
    """Free places of one text, in the two sizes, with what other texts would have to move."""
    result = []
    # "J6.4" and "J6.title" belong to J6: the part beside them may be J6 itself.
    own = name.split(".")[0]
    for rank, size in enumerate(SIZES):
        item.SetTextSize(pcbnew.VECTOR2I(pcbnew.FromMM(size), pcbnew.FromMM(size)))
        item.SetTextThickness(pcbnew.FromMM(max(0.12, size * 0.15)))
        item.SetTextAngleDegrees(0)
        # KiCad knows the width of each letter of its font.  Its height includes the tail of the g, that capitals do not have.
        box = item.GetBoundingBox()
        width, height = pcbnew.ToMM(box.GetWidth()), pcbnew.ToMM(box.GetHeight()) * 0.8
        for cost, x, y, turn, shape in places(body, width, height):
            under = page.hits(shape)
            if not inside(shape) or any(not hit.startswith(("text ", "via ")) for hit in under):
                continue
            # A via is under the varnish: a letter over it stays readable, but a free place is better.
            cost += 0.7 * sum(hit.startswith("via ") for hit in under)
            # The reader looks at the nearest part: it must be the right one, with a margin that the eye sees.
            mine = distance(shape, body)
            others = [distance(shape, other) for other, hit in page.around(shape, 1.5)
                      if hit.startswith("part ") and hit != "part " + own and not hit.startswith("part HS")]
            if "." not in name and others and min(others) < mine - 0.01:
                continue
            # As near from its own part as from another one: allowed, and used only when nothing better exists.
            crowd = 0.4 if others and min(others) < mine + 0.1 else 0.0
            result.append((cost + crowd + rank * 1.5, x, y, turn, shape, size))
    return sorted(result)


def settle(page, bodies, wanted):
    """Gives a place to each text.  The one with the fewest places chooses first; a blocked one pushes the others."""
    choices = {name: candidates(page, bodies, name, body, item) for name, (body, item) in wanted.items()}
    # A fixed seed: the same board gives the same texts at each run.
    dice, placed = random.Random(1), {}
    queue = sorted(wanted, key=lambda name: len(choices[name]))
    # No free place at all: a part must move, the program cannot solve it.
    missing = [name for name in queue if not choices[name]]
    queue = [name for name in queue if choices[name]]
    pushes = {}
    # A limit, because two texts with one place for both would push each other for ever.  A good board needs about 2000 turns.
    for _ in range(20000):
        if not queue:
            break
        name = queue.pop(0)
        best = None
        for cost, x, y, turn, shape, size in choices[name]:
            # The names under the wished place, without the prefix "text ".
            blockers = {hit[5:] for hit in page.hits(shape) if hit.startswith("text ")} - {name}
            # Each push makes the same one more expensive the next time, else two texts would chase each other for ever.
            price = cost + sum(3 + pushes.get(other, 0) for other in blockers) + dice.random() * 0.01
            if best is None or price < best[0]:
                best = (price, blockers, (x, y, turn, shape, size))
        # The texts that lose their place go back to the end of the queue.
        for other in best[1]:
            page.remove(placed.pop(other)[3], "text " + other)
            pushes[other] = pushes.get(other, 0) + 1
            queue.append(other)
        placed[name] = best[2]
        page.add(best[2][3], "text " + name)
    # Only now the objects of KiCad are changed: before, they served to measure the texts.
    for name, (x, y, turn, _, size) in placed.items():
        item = wanted[name][1]
        item.SetTextSize(pcbnew.VECTOR2I(pcbnew.FromMM(size), pcbnew.FromMM(size)))
        item.SetTextThickness(pcbnew.FromMM(max(0.12, size * 0.15)))
        item.SetTextAngleDegrees(turn)
        item.SetKeepUpright(True) if hasattr(item, "SetKeepUpright") else None
        item.SetHorizJustify(pcbnew.GR_TEXT_H_ALIGN_CENTER)
        item.SetVertJustify(pcbnew.GR_TEXT_V_ALIGN_CENTER)
        item.SetPosition(point(round(x, 2), round(y, 2)))
    # Printed at each run: when this number grows, the parts have become too close to each other.
    small = sum(1 for place in placed.values() if place[4] < SIZES[0])
    print(f"silkscreen: {len(placed)} texts, {small} of them {SIZES[1]} mm high")
    return missing + queue
