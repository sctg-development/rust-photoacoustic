"""Finds which pads are really connected by the copper of a set of gerber files.

This is the strongest reference of the parity check: the gerbers are what was etched, whatever the
CAD tool believed. A net list and a drawing can be wrong together, the copper of a board that has
worked for years cannot.

Only the gerber subset used by the original files is accepted: inches, absolute 2.4 coordinates,
circles and rectangles, positive drawing. Anything else is an error, because ignoring an unknown
command would silently cut or join tracks.
"""

import math
import re
from collections import defaultdict

INCH = 25.4
# Side of the squares of the search grid, in mm. It only changes the speed: about the size of the
# larger tracks, so that a shape is in few squares and a square holds few shapes.
GRID = 1.0


class Islands:
    """Union-find: groups of shapes that touch each other."""

    def __init__(self):
        self.parent = []

    def add(self):
        """Adds one shape, alone in its group, and returns its number."""
        self.parent.append(len(self.parent))
        return len(self.parent) - 1

    def find(self, item):
        """Returns the representative of the group of `item`."""
        while self.parent[item] != item:
            # Shortens the path on the way, which keeps the next searches fast.
            self.parent[item] = self.parent[self.parent[item]]
            item = self.parent[item]
        return item

    def join(self, a, b):
        """Merges the groups of `a` and `b`."""
        self.parent[self.find(a)] = self.find(b)


def _point_segment(px, py, ax, ay, bx, by):
    """Distance from a point to a segment."""
    dx, dy = bx - ax, by - ay
    length = dx * dx + dy * dy
    t = 0.0 if length == 0 else max(0.0, min(1.0, ((px - ax) * dx + (py - ay) * dy) / length))
    return math.hypot(px - ax - t * dx, py - ay - t * dy)


def _cross(a, b):
    """Tells whether two segments cross each other."""
    ax, ay, bx, by = a
    cx, cy, dx, dy = b

    def side(px, py, qx, qy, rx, ry):
        return (qx - px) * (ry - py) - (qy - py) * (rx - px)

    return (side(ax, ay, bx, by, cx, cy) * side(ax, ay, bx, by, dx, dy) < 0
            and side(cx, cy, dx, dy, ax, ay) * side(cx, cy, dx, dy, bx, by) < 0)


def _segments_distance(a, b):
    """Distance between two segments."""
    if _cross(a, b):
        return 0.0
    return min(_point_segment(a[0], a[1], *b), _point_segment(a[2], a[3], *b),
               _point_segment(b[0], b[1], *a), _point_segment(b[2], b[3], *a))


class Shape:
    """One drawn shape: a round-ended stroke, or a rectangle parallel to the axes.

    A round flash is a stroke of zero length. A rectangle is kept as its four sides plus its
    inside, so that all distances are exact.
    """

    __slots__ = ("line", "radius", "box", "flash")

    def __init__(self, line, radius, box=None, flash=False):
        self.line, self.radius, self.box, self.flash = line, radius, box, flash

    def bounds(self):
        """Smallest rectangle around the shape."""
        if self.box:
            return self.box
        x0, y0, x1, y1 = self.line
        r = self.radius
        return min(x0, x1) - r, min(y0, y1) - r, max(x0, x1) + r, max(y0, y1) + r

    def _sides(self):
        x0, y0, x1, y1 = self.box
        return ((x0, y0, x1, y0), (x1, y0, x1, y1), (x1, y1, x0, y1), (x0, y1, x0, y0))

    def covers(self, x, y):
        """Tells whether a point is on the copper of the shape."""
        if self.box:
            return self.box[0] <= x <= self.box[2] and self.box[1] <= y <= self.box[3]
        return _point_segment(x, y, *self.line) <= self.radius

    def touches(self, other):
        """Tells whether two shapes share copper."""
        if self.box and other.box:
            a, b = self.box, other.box
            return a[0] <= b[2] and b[0] <= a[2] and a[1] <= b[3] and b[1] <= a[3]
        if self.box:
            return (self.covers(other.line[0], other.line[1])
                    or any(_segments_distance(s, other.line) <= other.radius for s in self._sides()))
        if other.box:
            return other.touches(self)
        return _segments_distance(self.line, other.line) <= self.radius + other.radius


def read_gerber(text):
    """Returns the shapes of one copper layer, in mm."""
    if "%FSLAX24Y24*%" not in text or "%MOIN*%" not in text:
        raise ValueError("only absolute 2.4 inch gerbers are supported")
    apertures, shapes = {}, []
    x = y = 0.0
    tool = None
    for command in re.findall(r"%[^%]*%|[^*%\s][^*%]*\*", text):
        if command.startswith("%"):
            add = re.fullmatch(r"%ADD(\d+)([CR]),([\d.]+)(?:X([\d.]+))?\*%", command)
            if add:
                apertures[int(add[1])] = (add[2], float(add[3]) * INCH, float(add[4] or 0) * INCH)
            elif not re.match(r"%(FS|MO)", command):
                raise ValueError(f"unsupported gerber command {command}")
            continue
        if command.startswith(("G04", "M00", "M02")):
            continue
        select = re.fullmatch(r"(?:G54)?D(\d\d+)\*", command)
        if select and int(select[1]) >= 10:
            tool = apertures[int(select[1])]
            continue
        move = re.fullmatch(r"(?:X([+-]?\d+))?(?:Y([+-]?\d+))?D0?([123])\*", command)
        if not move:
            raise ValueError(f"unsupported gerber command {command}")
        # A coordinate that is not given keeps its previous value.
        nx = int(move[1]) * INCH / 1e4 if move[1] else x
        ny = int(move[2]) * INCH / 1e4 if move[2] else y
        kind, width, height = tool or ("C", 0.0, 0.0)
        if move[3] == "1":
            if kind != "C":
                raise ValueError("a track drawn with a rectangle is not supported")
            shapes.append(Shape((x, y, nx, ny), width / 2))
        elif move[3] == "3" and kind == "C":
            shapes.append(Shape((nx, ny, nx, ny), width / 2, flash=True))
        elif move[3] == "3":
            shapes.append(Shape((nx, ny, nx, ny), 0.0, (nx - width / 2, ny - height / 2,
                                                       nx + width / 2, ny + height / 2), True))
        x, y = nx, ny
    return shapes


def read_drill(text):
    """Returns the positions of the holes, in mm."""
    if "INCH" not in text:
        raise ValueError("only inch drill files are supported")
    return [(int(m[1]) * INCH / 1e4, int(m[2]) * INCH / 1e4)
            for m in re.finditer(r"^X([+-]\d{6})Y([+-]\d{6})", text, re.M)]


class Board:
    """The copper of all layers, joined by the plated holes."""

    def __init__(self, layers, holes):
        """`layers` is `{name: shapes}`; `holes` is a list of positions in mm.

        All holes are considered plated. A mounting hole has no copper around it in these files, so
        it joins nothing.
        """
        self.islands = Islands()
        self.shapes = {name: [] for name in layers}
        self.grid = {name: defaultdict(list) for name in layers}
        for name, shapes in layers.items():
            for shape in shapes:
                self._add(name, shape)
        for x, y in holes:
            around = [n for name in layers for n, _ in self._at(name, x, y)]
            for other in around[1:]:
                self.islands.join(around[0], other)

    def _cells(self, bounds):
        x0, y0, x1, y1 = (math.floor(v / GRID) for v in bounds)
        return [(i, j) for i in range(x0, x1 + 1) for j in range(y0, y1 + 1)]

    def _add(self, layer, shape):
        """Adds a shape and joins it to the ones it touches."""
        number = self.islands.add()
        seen = set()
        for cell in self._cells(shape.bounds()):
            for other, known in self.grid[layer][cell]:
                if other in seen:
                    continue
                seen.add(other)
                # Asking the group first avoids most of the distance computations: the planes are
                # made of thousands of strokes that are already together.
                if self.islands.find(other) != self.islands.find(number) and shape.touches(known):
                    self.islands.join(other, number)
            self.grid[layer][cell].append((number, shape))

    def _at(self, layer, x, y):
        """Shapes of a layer that cover a point."""
        cell = (math.floor(x / GRID), math.floor(y / GRID))
        return [(n, s) for n, s in self.grid[layer][cell] if s.covers(x, y)]

    def pad_island(self, layer, x, y):
        """Returns the copper group of a pad, or None when there is no copper at its place."""
        found = self._at(layer, x, y)
        # The pad itself is a flash; a track that passes at the same place is only a second choice.
        found.sort(key=lambda item: not item[1].flash)
        return self.islands.find(found[0][0]) if found else None


def check_copper(parts, board, layer_names):
    """Compares the net list of the CAD tool with the copper.

    `layer_names` gives the gerber layer of each kind of pad, `{"bottom": ..., "through": ...}`.
    Returns the list of differences, as sentences: pads of one net on separate copper, and
    different nets on the same copper.
    """
    problems, by_net, by_island = [], defaultdict(lambda: defaultdict(list)), defaultdict(set)
    for part in parts.values():
        for pad in part.pads:
            name = f"{part.ref}.{pad.number}"
            island = board.pad_island(layer_names[pad.layer], pad.x, pad.y)
            if island is None:
                problems.append(f"{name}: no copper under the pad")
            elif pad.net:
                by_net[pad.net][island].append(name)
                by_island[island].add(pad.net)
    for net, islands in sorted(by_net.items()):
        if len(islands) > 1:
            groups = " | ".join(" ".join(pads[:6]) for pads in islands.values())
            problems.append(f"net {net}: {len(islands)} separate pieces of copper: {groups}")
    for nets in by_island.values():
        if len(nets) > 1:
            problems.append(f"nets joined by the copper: {', '.join(sorted(nets))}")
    return problems
