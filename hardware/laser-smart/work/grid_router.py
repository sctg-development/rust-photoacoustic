"""Orthogonal wire router for schematic generation (grid A*, several nets, no shorts).

Why this module exists
----------------------
KiCad merges two wires as soon as they touch (end on end, end on the interior of the other wire,
or collinear overlap).  A schematic generator that draws wires naively therefore silently shorts
nets.  This router lays out the wires of every net on a 1.27 mm grid under hard rules that make a
short impossible by construction:

* a cell is owned by at most one net as a "node" (pin, bend, junction, wire end);
* a straight wire of net A may cross a straight wire of net B only perpendicularly, in a cell that
  is a node of neither net (KiCad does not connect crossing wires without a junction);
* two different nets never share a bend or an end point;
* symbol bodies and label/text rectangles are hard obstacles.

The router knows nothing about KiCad: it works on integer cell coordinates (x to the right,
y downwards, like the schematic sheet) and returns sets of unit edges per net.  `segments()` merges
the edges into maximal straight wires and `junctions()` lists the cells where 3 or more wires of
one net meet (a junction dot is required there).

Directions are numbered 0 = right (+x), 1 = down (+y), 2 = left, 3 = up.
"""
import heapq
from collections import defaultdict

import numpy as np

DX = (1, 0, -1, 0)
DY = (0, 1, 0, -1)
AXIS = (0, 1, 0, 1)  # axis used by each direction: 0 = horizontal, 1 = vertical

BEND_COST = 4.0       # discourages staircase wires
CROSS_COST = 3.0      # discourages crossings (they are legal but hard to read)
NEIGHBOUR_COST = 1.0  # discourages running right next to another net's wire


class GridRouter:
    """Occupancy grid plus per-net routing state.

    Attributes:
        W, H: grid size in cells.
        node: int32 [H, W]; 0 = free, >0 = id of the net that owns this node cell,
            -1 = hard obstacle (symbol body, label, text).
        axis: int32 [2, H, W]; id of the net that runs a straight wire through the cell
            along axis 0 (horizontal) or 1 (vertical).
        edges: net id -> set of ((x, y), (x2, y2)) unit edges (sorted tuple, so each edge is unique).
        pin_out: (x, y) -> outward direction of the pin that sits there; a wire may only enter or
            leave a pin cell along that direction (so wires never slide along a symbol body).
    """

    def __init__(self, width_cells, height_cells):
        """Create an empty sheet of width_cells x height_cells cells (nothing owned, nothing blocked).

        `cells` (net id -> every cell the net touches, pins included) is bookkeeping for callers;
        the routing rules themselves only read `node`, `axis` and `pin_out`.
        """
        self.W, self.H = width_cells, height_cells
        # Two separate layers on purpose: `node` says who owns a point where wires may legally meet,
        # `axis` says who runs a straight wire THROUGH a cell.  Keeping them apart is what lets two nets
        # cross perpendicularly (allowed: no node involved) while bends/ends can never coincide.
        self.node = np.zeros((height_cells, width_cells), np.int32)
        self.axis = np.zeros((2, height_cells, width_cells), np.int32)
        self.edges = defaultdict(set)
        self.cells = defaultdict(set)
        self.pin_out = {}

    # ------------------------------------------------------------------ obstacles
    def block_rect(self, x0, y0, x1, y1):
        """Hard-block the closed cell rectangle; cells already owned by a net are left untouched."""
        x0, y0 = max(x0, 0), max(y0, 0)
        x1, y1 = min(x1, self.W - 1), min(y1, self.H - 1)
        sub = self.node[y0:y1 + 1, x0:x1 + 1]
        # Only free cells (0) become obstacles: a cell a net already owns keeps its owner, otherwise
        # the net would lose its own pin when a body rectangle overlaps the pin tip.
        sub[sub == 0] = -1

    def rect_is_free(self, x0, y0, x1, y1):
        """True when no node, wire or obstacle touches the rectangle (used to place labels and texts)."""
        if x0 < 0 or y0 < 0 or x1 >= self.W or y1 >= self.H:
            return False
        return not (self.node[y0:y1 + 1, x0:x1 + 1].any() or self.axis[:, y0:y1 + 1, x0:x1 + 1].any())

    def rect_usage(self, x0, y0, x1, y1):
        """Number of occupied cells in the rectangle (lets the caller pick the least bad position)."""
        if x0 < 0 or y0 < 0 or x1 >= self.W or y1 >= self.H:
            return 10 ** 6
        occ = (self.node[y0:y1 + 1, x0:x1 + 1] != 0) | (self.axis[:, y0:y1 + 1, x0:x1 + 1] != 0).any(axis=0)
        return int(occ.sum())

    def add_pin(self, net, x, y, outward):
        """Register a pin: it owns its cell and may only be reached along `outward`."""
        self.node[y, x] = net
        self.cells[net].add((x, y))
        self.pin_out[(x, y)] = outward

    def add_dead_pin(self, x, y, outward):
        """A pin that must stay unconnected (no-connect flag): nobody may enter its cell."""
        # -1 (not a net id) so that no route can ever enter the cell; the caller adds a no-connect flag.
        self.node[y, x] = -1
        self.pin_out[(x, y)] = outward

    # ------------------------------------------------------------------ passability tests
    def _can_pass(self, net, x, y, ax):
        """May a straight wire of `net` run through (x, y) along axis `ax`?"""
        # `n in (0, net)`: free, or already ours.  Anything else is a foreign node or an obstacle.
        n = self.node[y, x]
        # Only the SAME axis is tested here: a foreign wire on the other axis is a legal perpendicular
        # crossing (the extra cost is charged in _astar).
        return n in (0, net) and self.axis[ax, y, x] in (0, net)

    def _can_bend(self, net, x, y):
        """May a wire of `net` turn in (x, y)?  A bend is a node, so the cell must be free of every
        other net on BOTH axes (a foreign wire passing through would be shorted by the bend)."""
        n = self.node[y, x]
        return n in (0, net) and self.axis[0, y, x] in (0, net) and self.axis[1, y, x] in (0, net)

    def _can_join(self, net, x, y):
        """May a branch of `net` end on this tree cell?  Only cells nobody else touches qualify."""
        return self._can_bend(net, x, y)

    def _near_foreign(self, net, x, y):
        """Count the 4-neighbours that carry another net's wire (parallel-run penalty)."""
        c = 0
        for d in range(4):
            xx, yy = x + DX[d], y + DY[d]
            if 0 <= xx < self.W and 0 <= yy < self.H:
                for v in (self.axis[0, yy, xx], self.axis[1, yy, xx], self.node[yy, xx]):
                    if v > 0 and v != net:
                        c += 1
                        break
        return c

    # ------------------------------------------------------------------ routing
    def route(self, net, start, tree, margin=25):
        """Connect pin `start` = (x, y) to any cell of `tree` (set of cells of this net).

        A* over states (x, y, arriving direction); costs: 1 per step, BEND_COST per bend,
        CROSS_COST per crossing, NEIGHBOUR_COST per step next to a foreign wire.  The search is
        first limited to a window around start and tree, then widened to the whole sheet.
        Returns the list of cells from start to the join cell, or None if no route exists.
        Nothing is committed: call `commit()` with the result.
        """
        # Windowed search first: most nets are short, and a small window keeps A* fast on a large
        # sheet.  Widening (margin, 3 x margin, whole sheet) only happens when the small window fails.
        sx, sy = start
        out = self.pin_out[start]
        txs = [c[0] for c in tree]
        tys = [c[1] for c in tree]
        tx0, tx1, ty0, ty1 = min(txs), max(txs), min(tys), max(tys)
        for m in (margin, margin * 3, max(self.W, self.H)):
            wx0, wx1 = max(0, min(sx, tx0) - m), min(self.W - 1, max(sx, tx1) + m)
            wy0, wy1 = max(0, min(sy, ty0) - m), min(self.H - 1, max(sy, ty1) + m)
            path = self._astar(net, sx, sy, out, tree, (tx0, tx1, ty0, ty1), (wx0, wx1, wy0, wy1))
            if path:
                return path
        return None

    def _astar(self, net, sx, sy, out, tree, tb, win):
        """One A* search inside the window `win` = (x0, x1, y0, y1) (inclusive cell bounds).

        `tb` is the bounding box of `tree`; the heuristic is the Manhattan distance to that box,
        which never overestimates (it is admissible), so the first join found is optimal for the
        cost model.  Returns the path as a list of cells, or None when the window has no route.
        """
        tx0, tx1, ty0, ty1 = tb
        wx0, wx1, wy0, wy1 = win

        # Distance to the tree's bounding box (0 inside it).
        def h(x, y):
            return max(0, tx0 - x, x - tx1) + max(0, ty0 - y, y - ty1)

        # The first step is forced along the pin's outward direction.
        # The first step is forced along the pin's outward direction: this is what keeps a wire from
        # sliding along (or through) the symbol body, which KiCad would draw as an ambiguous contact.
        x1, y1 = sx + DX[out], sy + DY[out]
        if not (wx0 <= x1 <= wx1 and wy0 <= y1 <= wy1):
            return None
        # Heap entries: (f, g, x, y, direction, 0).  The trailing 0 is a dummy tie-breaker so tuples
        # never compare anything but numbers.  The state includes the direction because the bend cost
        # depends on it.
        heap = [(h(sx, sy), 0.0, sx, sy, out, 0)]
        best = {}      # states already expanded
        gbest = {(sx, sy, out): 0.0}  # best cost found so far per state (updated at push time)
        parent = {}
        first = True
        while heap:
            f, g, x, y, d, _ = heapq.heappop(heap)
            key = (x, y, d)
            if key in best and best[key] <= g:
                continue
            best[key] = g
            # Reaching the tree ends the search, except on the very first pop (the start cell itself can
            # be in the tree when the caller passes it).
            if (x, y) in tree and not first:
                # Joining is allowed on a clean cell, or on a pin of ours (several wires may end on one pin).
                if self._can_join(net, x, y) or (x, y) in self.pin_out:
                    return self._unwind(parent, key)
            first = False
            # candidate moves: straight on, or turn left/right (a bend, needs a bendable cell)
            # No turn on the start cell: the pin's outward direction is mandatory.
            moves = (d,) if (x, y) == (sx, sy) else (d, (d + 1) % 4, (d + 3) % 4)
            for nd in moves:
                if nd != d and not self._can_bend(net, x, y):
                    continue
                # Passing through a foreign pin cell is only possible straight back along its outward axis;
                # any other move would run beside the symbol body.
                if (x, y) in self.pin_out and (x, y) != (sx, sy) and nd != (self.pin_out[(x, y)] + 2) % 4 and (x, y) not in tree:
                    continue
                nx, ny = x + DX[nd], y + DY[nd]
                if not (wx0 <= nx <= wx1 and wy0 <= ny <= wy1):
                    continue
                # Entering a pin cell: pins are never transit cells.  The only legal target is one of OUR pin
                # cells already in the tree, approached head-on (opposite of the outward direction).
                if (nx, ny) in self.pin_out and (nx, ny) != (sx, sy):
                    # entering somebody's pin: only along its outward axis, and only our own pin cells
                    if self.node[ny, nx] != net or nd != (self.pin_out[(nx, ny)] + 2) % 4:
                        continue
                    if (nx, ny) not in tree:
                        continue
                elif not self._can_pass(net, nx, ny, AXIS[nd]):
                    continue
                # Cost model: 1 per step, plus penalties for bends, crossings and parallel runs; these are
                # what make the output look like a hand-drawn schematic rather than the shortest path.
                cost = 1.0 + (BEND_COST if nd != d else 0.0)
                # A foreign wire on the OTHER axis of the target cell means a perpendicular crossing.
                if self.axis[1 - AXIS[nd], ny, nx] not in (0, net):
                    cost += CROSS_COST
                cost += NEIGHBOUR_COST * self._near_foreign(net, nx, ny)
                ng = g + cost
                nk = (nx, ny, nd)
                # gbest is updated when a state is pushed, not when it is popped: otherwise a worse
                # candidate found later could overwrite `parent` and corrupt the path chain.
                if nk in gbest and gbest[nk] <= ng:
                    continue
                gbest[nk] = ng
                parent[nk] = key
                heapq.heappush(heap, (ng + h(nx, ny), ng, nx, ny, nd, 0))
        return None

    @staticmethod
    def _unwind(parent, key):
        """Rebuild the cell list start -> `key` by following the `parent` links of the search."""
        # Each state is (x, y, direction); the same cell may appear several times in a row when the
        # search turned in place, hence the de-duplication below.
        cells = [(key[0], key[1])]
        while key in parent:
            key = parent[key]
            cells.append((key[0], key[1]))
        cells.reverse()
        # collapse duplicates created by the "turn in place" state changes
        out = [cells[0]]
        for c in cells[1:]:
            if c != out[-1]:
                out.append(c)
        return out

    def commit(self, net, path):
        """Mark a route as used: straight cells get the axis, bends/ends become nodes of the net."""
        # 1) Edges and per-axis ownership: every cell of a straight run, ends included, is marked as
        # travelled along that axis, so later nets cannot run collinearly over it (collinear overlap
        # would be a silent merge in KiCad).
        for i, (a, b) in enumerate(zip(path, path[1:])):
            ax = 0 if a[1] == b[1] else 1
            self.axis[ax, a[1], a[0]] = net
            self.axis[ax, b[1], b[0]] = net
            self.edges[net].add(tuple(sorted((a, b))))
        # 2) Nodes: only ends and bends become nodes.  Straight interior cells stay node-free, so a
        # foreign wire can still cross there perpendicularly.
        for i, c in enumerate(path):
            self.cells[net].add(c)
            is_end = i in (0, len(path) - 1)
            # A bend is a cell where the incoming and outgoing steps differ in direction.
            bend = 0 < i < len(path) - 1 and (path[i - 1][0] - c[0], path[i - 1][1] - c[1]) != (c[0] - path[i + 1][0], c[1] - path[i + 1][1])
            if is_end or bend:
                self.node[c[1], c[0]] = net

    def commit_stub(self, net, cells):
        """Commit a short straight wire (pin stub of a rail label); alias of `commit`, kept for readability."""
        self.commit(net, cells)

    def route_net(self, net, pins):
        """Route all `pins` [(x, y)] of one net as a tree; returns the list of pins left unconnected."""
        if len(pins) < 2:
            return []
        # Grow a Steiner-like tree (not a chain): each new pin joins the NEAREST cell of the tree, which
        # also creates the T-junctions that `junctions()` reports later.
        tree = {pins[0]}
        todo = list(pins[1:])
        failed = []
        while todo:
            # nearest unconnected pin to the current tree first: keeps the tree compact
            # Re-sorted every round because the tree grows and distances change.
            todo.sort(key=lambda p: min(abs(p[0] - t[0]) + abs(p[1] - t[1]) for t in tree))
            p = todo.pop(0)
            path = self.route(net, p, tree)
            if path is None:
                # Not fatal here: the pin is reported to the caller (layout_report.json) and the loop goes on,
                # so one bad pin does not leave the rest of the net unrouted.
                failed.append(p)
                continue
            self.commit(net, path)
            tree |= set(path)  # only cells that are really wired count as tree (not still-unrouted pins)
        return failed

    # ------------------------------------------------------------------ results
    def segments(self, net):
        """Maximal straight wires [(x1, y1, x2, y2)] (cells) of a net, merged from its unit edges."""
        # Group unit edges by row (horizontal) or column (vertical); `a` is always the smaller end
        # because edges were stored as sorted tuples.
        horiz, vert = defaultdict(list), defaultdict(list)
        for (a, b) in self.edges[net]:
            if a[1] == b[1]:
                horiz[a[1]].append(a[0])  # edge (x, y)-(x+1, y)
            else:
                vert[a[0]].append(a[1])
        out = []
        for y, xs in horiz.items():
            # Merge runs of consecutive unit edges into one wire; the trailing None flushes the last run.
            # One long wire instead of many unit wires keeps the .kicad_sch small and KiCad-friendly.
            xs.sort()
            s = p = xs[0]
            for x in xs[1:] + [None]:
                if x is None or x != p + 1:
                    out.append((s, y, p + 1, y))
                    s = x
                p = x
        for x, ys in vert.items():
            ys.sort()
            s = p = ys[0]
            for y in ys[1:] + [None]:
                if y is None or y != p + 1:
                    out.append((x, s, x, p + 1))
                    s = y
                p = y
        return out

    def junctions(self, net):
        """Cells where a junction dot is needed: 3 or more wires meet, or a pin touches the middle of a wire."""
        # Degree >= 3 = a real T or cross: KiCad needs an explicit junction dot there, otherwise the
        # wires only look connected on screen but are not.
        deg = defaultdict(int)
        for a, b in self.edges[net]:
            deg[a] += 1
            deg[b] += 1
        # KiCad ignores a pin in the middle of a wire: it only sees the two ends of the wire.  Nothing shows on the
        # drawing except the missing dot, so the dot is added for every pin that a wire goes through.
        return [c for c, k in deg.items() if k >= 3 or (k == 2 and c in self.pin_out)]

    def committed_cells(self, net):
        """Cells that carry a wire of the net (pins that are still unrouted are not included)."""
        out = set()
        for a, b in self.edges[net]:
            out.add(a)
            out.add(b)
        return out
