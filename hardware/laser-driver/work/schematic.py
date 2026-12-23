"""Schematic engine: hand placement + automatic orthogonal wiring + KiCad 10 .kicad_sch writer.

How a sheet is described (see the sheet_*.py modules):
* ``sh.place(ref, x, y, rot, unit)`` puts a symbol unit with its anchor at (x, y) mm (2.54 mm grid);
* ``sh.wire_net(name, ["R1.1", "U3.2", ...])`` declares the pins of a signal net on this sheet; they are joined
  by real wires found by `grid_router.GridRouter` (orthogonal, no crossing of bodies, no accidental contact);
  ``sh.port(name, x, y, out)`` adds a global label as one more "pin" of the net for nets that leave the sheet;
* ``sh.rail("U3.8", "VIN")`` draws a short stub from the pin and a power symbol (rails are never routed);
* ``sh.nc("U5.7")`` puts a no-connect flag;
* ``sh.route(name, [(x, y), ...])`` forces the exact path of a wire (used for op-amp feedback loops so they are
  drawn around the amplifier the way a designer draws them).

Rules enforced here (the builder fails instead of writing a doubtful sheet):
* every visible pin of a placed unit is used exactly once: in a net, on a rail, or flagged no-connect;
* a net named on a sheet must have >= 2 connection points on that sheet (pins or ports);
* every routed net is connected (the router reports pins it could not join);
* nothing is written in a cell another net owns (the router's rules, see grid_router.py).

Coordinates: sheet mm, origin top-left, y DOWN.  Symbol space is y UP (see symlib.geometry); `xform` converts.
"""
import math
import uuid

from grid_router import DX, DY, GridRouter
from sexp import quote

G = 1.27                     # connection grid (mm)
FONT = "(effects (font (size 1.27 1.27)))"
CHAR_W = 1.05                # average width of a 1.27 mm KiCad stroke-font character (mm), for text boxes
PROJECT = "laser_driver"
LIB = "laser_driver"

_uid = [0]


def uid():
    """Deterministic UUID (counter based) so two builds give byte-identical files."""
    _uid[0] += 1
    return str(uuid.UUID(int=0x20000000000000000000 + _uid[0]))


def reset_uid():
    """Restart the UUID counter (called once per build, before the first sheet)."""
    _uid[0] = 0


def cell(v):
    """mm -> grid cell index."""
    return int(round(v / G))


def xform(px, py, rot, ux, uy):
    """Symbol-space point (y up) -> sheet mm (y down) for a unit at (ux, uy) rotated `rot` degrees (CCW)."""
    th = math.radians(rot)
    return ux + px * math.cos(th) - py * math.sin(th), uy - (px * math.sin(th) + py * math.cos(th))


def out_dir(ang, rot):
    """Direction (0 right, 1 down, 2 left, 3 up) in which a pin leaves its body on the sheet.
    The router uses it to force the first wire segment to leave the pin straight away from the body.
    `ang` is the library pin angle, which points from the connection point INTO the body."""
    a = math.radians(ang + rot)
    ox, oy = round(-math.cos(a)), round(math.sin(a))
    return {(1, 0): 0, (0, 1): 1, (-1, 0): 2, (0, -1): 3}[(ox, oy)]


# Rotation that makes a power symbol's body point in a given direction.  GND-like symbols have their body below the
# pin at rotation 0, supply arrows above (derived from xform: body vector (0,-1) resp. (0,+1) in symbol space).
GROUND_ROT = {1: 0, 0: 90, 3: 180, 2: 270}
SUPPLY_ROT = {3: 0, 2: 90, 1: 180, 0: 270}
GROUND_LIKE = {"GND", "Earth"}


class Part:
    """One component (all units): reference, library symbol, value, footprint and fields."""

    def __init__(self, ref, sym, value, footprint="", fields=None, sim=None, dnp=False, in_bom=True):
        """fields: ordered dict of extra properties (MPN, LCSC, tolerance...); sim: Sim.* properties or None
        (None = excluded from simulation, with the reason given in fields['Sim.Note'])."""
        self.ref, self.sym, self.value, self.footprint = ref, sym, value, footprint
        self.fields = dict(fields or {})
        self.sim = sim
        self.dnp, self.in_bom = dnp, in_bom


class Placed:
    """A placed unit of a part on a sheet."""

    def __init__(self, part, unit, x, y, rot, geo, texts, mirror=False):
        """mirror=True flips the unit left-right (KiCad "mirror y"); used with rot = 0, or 180 to turn the unit upside down."""
        self.part, self.unit, self.x, self.y, self.rot, self.geo, self.texts = part, unit, x, y, rot, geo, texts
        self.mirror = mirror
        # At a quarter turn the result depends on the order of the two operations, and KiCad has its own.
        assert not (mirror and rot % 180), "mirror is only supported at rotations 0 and 180"

    def _sx(self, px):
        """Symbol-space x after the optional left-right mirror."""
        return -px if self.mirror else px

    def pins(self):
        """{number: (x, y, out_dir, hidden, etype)} of this unit on the sheet (grid-snapped)."""
        out = {}
        for num, (px, py, ang, _name, etype, hidden) in self.geo["pins"].items():
            x, y = xform(self._sx(px), py, self.rot, self.x, self.y)
            if self.mirror:
                ang = (180 - ang) % 360       # a pin pointing right now points left
            out[num] = (round(x / G) * G, round(y / G) * G, out_dir(ang, self.rot), hidden, etype)
        return out

    def box(self):
        """Body bounding box on the sheet (mm): x0, y0, x1, y1."""
        x0, y0, x1, y1 = self.geo["bbox"]
        pts = [xform(self._sx(px), py, self.rot, self.x, self.y) for px in (x0, x1) for py in (y0, y1)]
        return min(p[0] for p in pts), min(p[1] for p in pts), max(p[0] for p in pts), max(p[1] for p in pts)


class Sheet:
    """One schematic sheet: placement, nets, rails, routing and the .kicad_sch text."""

    def __init__(self, parts, geos, libtext, name, filename, page, sheet_uuid, root_uuid, size=(420.0, 297.0)):
        self.parts, self.geos, self.libtext = parts, geos, libtext
        self.name, self.filename, self.page = name, filename, page
        # sheet_uuid is the uuid of the sheet SYMBOL in the root sheet (used in instance paths); the file itself
        # gets its own uuid.
        self.uuid, self.root = sheet_uuid, root_uuid
        self.file_uuid = uid()
        self.W, self.H = size
        self.units = {}            # (ref, unit) -> Placed
        self.nets = {}             # net name -> list of pin keys "REF.num" or ("PORT", x, y, out)
        self.manual = []           # (net, [(x, y)...]) forced paths
        self.rails = []            # (pin key, rail, path points, symbol position, rotation)
        self.ncs = []
        self.texts = []            # free notes (s, x, y, size)
        self.ports = []            # (net, x, y, out, shape)
        self.used_pins = set()
        self.wires, self.junctions = [], []
        self.power_syms = []
        self.errors = []
        self.flags = []            # PWR_FLAG positions (net, x, y)
        self.frames = []           # framed blocks (x0, y0, x1, y1)

    # ------------------------------------------------------------------ placement
    def place(self, ref, x, y, rot=0, unit=1, text="auto", mirror=False):
        """Place unit `unit` of part `ref` with its anchor at (x, y) mm.  `text` chooses where Reference/Value go:
        'auto', 'R' (right), 'L', 'T' (top), 'B' (bottom), 'RB' (reference right-top, value right-bottom), or a
        tuple ((rx, ry, justify), (vx, vy, justify)) of offsets from the anchor."""
        part = self.parts[ref]
        geo = self.geos[part.sym][unit]
        p = Placed(part, unit, x, y, rot, geo, text, mirror)
        self.units[(ref, unit)] = p
        return p

    def pin(self, key):
        """Sheet position of pin "REF.num" (or "REF.num@unit" is not needed: the unit is found from the number)."""
        ref, num = key.split(".", 1)
        for (r, _u), p in self.units.items():
            if r == ref and num in p.geo["pins"]:
                return p.pins()[num]
        raise KeyError(f"{self.name}: pin {key} is not on a placed unit")

    # ------------------------------------------------------------------ connectivity declarations
    def wire_net(self, net, keys):
        """Declare pins (and ports) of signal net `net` on this sheet; they are routed together."""
        self.nets.setdefault(net, []).extend(keys)

    def port(self, net, x, y, out, shape="bidirectional"):
        """Global label of `net` whose connection point is (x, y); the wire leaves it in direction `out`."""
        self.ports.append((net, x, y, out, shape))
        self.nets.setdefault(net, []).append(("PORT", x, y, out))

    def rail(self, key, rail, length=2.54, turn=None, flag=False):
        """Power symbol of `rail` on pin `key`: straight stub of `length` mm in the pin's outward direction, then an
        optional second leg `turn` = (direction, length) before the symbol.  flag=True also draws a PWR_FLAG there."""
        self.rails.append((key, rail, length, turn, flag))

    def nc(self, key):
        """No-connect flag on pin `key` (the pin is deliberately unused; listed in the doc)."""
        self.ncs.append(key)

    def route(self, net, pts):
        """Force a wire of `net` through the mm points `pts` (orthogonal polyline, ends on pins of that net)."""
        self.manual.append((net, pts))

    def note(self, s, x, y, size=1.27):
        """Free text (explanations on the sheet).  Notes are obstacles for the router."""
        self.texts.append((s, x, y, size))

    def frame(self, x0, y0, x1, y1):
        """Rectangle around a functional block.  It is only a drawing: wires may cross it."""
        self.frames.append((x0, y0, x1, y1))

    # ------------------------------------------------------------------ text placement
    def _text_layout(self, p):
        """Positions (mm) of Reference and Value of a placed unit: [(x, y, justify, angle), (x, y, justify, angle)].

        Modes: 'R'/'L' beside the body, 'T'/'B' above/below, 'TB' split, 'TR' at the top-right corner, a tuple of
        explicit offsets, or 'auto' (two-pin parts: beside the body on the side where no wire leaves).
        """
        x0, y0, x1, y1 = p.box()
        cx, cy = (x0 + x1) / 2, (y0 + y1) / 2
        mode = p.texts
        if isinstance(mode, tuple):
            (rx, ry, rj), (vx, vy, vj) = mode
            return [(p.x + rx, p.y + ry, rj, 0), (p.x + vx, p.y + vy, vj, 0)]
        if mode == "auto":
            # Two-pin parts: text beside the body, on the side where no pin wire leaves (pins vertical -> right).
            pins = list(p.pins().values())
            if len(pins) == 2:
                mode = "R" if pins[0][0] == pins[1][0] else "T"
            else:
                mode = "R" if (y1 - y0) > (x1 - x0) else "T"
        if mode == "R":
            return [(x1 + 1.0, cy - 1.0, "left", 0), (x1 + 1.0, cy + 1.6, "left", 0)]
        if mode == "L":
            return [(x0 - 1.0, cy - 1.0, "right", 0), (x0 - 1.0, cy + 1.6, "right", 0)]
        if mode == "T":
            return [(cx, y0 - 3.6, "center", 0), (cx, y0 - 1.2, "center", 0)]
        if mode == "B":
            return [(cx, y1 + 2.2, "center", 0), (cx, y1 + 4.6, "center", 0)]
        if mode == "TB":
            return [(cx, y0 - 1.4, "center", 0), (cx, y1 + 2.4, "center", 0)]
        if mode == "TR":   # ICs: reference above the top-right corner, value below the bottom-right corner
            return [(x1, y0 - 1.4, "right", 0), (x1, y1 + 2.4, "right", 0)]
        raise ValueError(mode)

    @staticmethod
    def _text_rect(x, y, s, just, size=1.27):
        """Bounding rectangle (mm) of a one-line text drawn at (x, y) with justification `just`.

        The width is estimated from the number of characters (KiCad stroke font, CHAR_W per character at 1.27 mm);
        the estimate is slightly generous so that wires keep a visible gap from the text.
        """
        w = len(s) * CHAR_W * size / 1.27
        h = size
        if just == "left":
            return x - 0.3, y - h * 0.8, x + w, y + h * 0.4
        if just == "right":
            return x - w, y - h * 0.8, x + 0.3, y + h * 0.4
        return x - w / 2, y - h * 0.8, x + w / 2, y + h * 0.4

    # ------------------------------------------------------------------ build
    def build(self):
        """Route everything and check the sheet rules.  Fills self.wires / junctions / power_syms / errors.

        Order of the steps (each one sees the obstacles of the previous ones):
        1. pins are registered first so that no body or text rectangle can swallow a pin cell;
        2. bodies and texts become hard obstacles;
        3. rail stubs and power symbols are committed (they never move);
        4. global labels are registered as pins of their net, their text rectangle is blocked;
        5. forced paths, then the automatic routing, shortest nets first (they have the fewest choices);
        6. the router's unit edges are merged into wires and junctions.
        Returns the list of errors (empty = the sheet is complete and legal).
        """
        r = GridRouter(cell(self.W), cell(self.H))
        self.router = r
        net_id = {}

        def nid(name):
            if name not in net_id:
                net_id[name] = len(net_id) + 1
            return net_id[name]

        # 1. Every visible pin is registered first (owner = its net, or a dead pin), so bodies never swallow them.
        owner = {}
        for net, keys in self.nets.items():
            for k in keys:
                if isinstance(k, str):
                    owner[k] = net
        rail_of = {k: rail for k, rail, *_ in self.rails}
        for k in self.ncs:
            owner[k] = None
        for (ref, unit), p in sorted(self.units.items()):
            for num, (x, y, o, hidden, etype) in sorted(p.pins().items()):
                key = f"{ref}.{num}"
                if hidden:
                    continue          # hidden pins are stacked on visible ones (same net) or no_connect types
                if key in owner:
                    if owner[key] is None:
                        r.add_dead_pin(cell(x), cell(y), o)
                    else:
                        r.add_pin(nid(owner[key]), cell(x), cell(y), o)
                elif key in rail_of:
                    r.add_pin(nid(rail_of[key]), cell(x), cell(y), o)
                elif etype == "no_connect":
                    r.add_dead_pin(cell(x), cell(y), o)
                else:
                    self.errors.append(f"pin {key} ({p.geo['pins'][num][3]}) is neither in a net, on a rail nor flagged NC")
        # 2. Bodies and texts are obstacles.
        for (ref, unit), p in sorted(self.units.items()):
            x0, y0, x1, y1 = p.box()
            r.block_rect(cell(x0), cell(y0), cell(x1), cell(y1))
            if p.part.ref.startswith("#"):
                continue
            for (tx, ty, tj, _a), s in zip(self._text_layout(p), self._ref_value_strings(p)):
                if s:
                    a, b, c, e = self._text_rect(tx, ty, s, tj)
                    r.block_rect(cell(a), cell(b), cell(c), cell(e))
        for s, x, y, size in self.texts:
            for i, line in enumerate(s.split("\n")):
                a, b, c, e = self._text_rect(x, y + i * size * 1.6, line, "left", size)
                r.block_rect(cell(a), cell(b), cell(c), cell(e))
        # 3. Rails: stub wires + power symbols (committed so signal wires avoid them).
        for key, rail, length, turn, flag in self.rails:
            x, y, o, _h, _t = self.pin(key)
            pts = [(x, y), (x + DX[o] * length, y + DY[o] * length)]
            last = o
            # `turn` is one (direction, length) leg or a list of legs drawn after the straight stub.
            for leg in ([turn] if isinstance(turn, tuple) else (turn or [])):
                last, l2 = leg
                pts.append((pts[-1][0] + DX[last] * l2, pts[-1][1] + DY[last] * l2))
            self._commit_path(r, nid(rail), pts)
            self.wires.append((rail, pts))
            ex, ey = pts[-1]
            rot = (GROUND_ROT if rail in GROUND_LIKE else SUPPLY_ROT)[last]
            self.power_syms.append((rail, ex, ey, rot))
            # Block the drawing of the power symbol and its value text (about 3 x 5 mm beyond the stub end).
            bx = [ex, ex + DX[last] * 4.5]
            by = [ey, ey + DY[last] * 4.5]
            r.block_rect(cell(min(bx) - (1.9 if DX[last] == 0 else 0)), cell(min(by) - (1.9 if DY[last] == 0 else 0)),
                         cell(max(bx) + (1.9 if DX[last] == 0 else 0)), cell(max(by) + (1.9 if DY[last] == 0 else 0)))
            if flag:
                # The flag points sideways (perpendicular to the stub) so it never covers the stub or the symbol.
                self.flags.append((rail, ex, ey, (last + 1) % 4))
        # 4. Ports (global labels) are pins of their net; the label text is an obstacle.
        for net, x, y, o, _shape in self.ports:
            r.add_pin(nid(net), cell(x), cell(y), o)
            # A PWR_FLAG port is a small symbol (about 2.5 mm), a global label is as long as its text.
            w = 3.0 if _shape == "pwrflag" else len(net.split("#")[0]) * CHAR_W + 3.0
            lx = [x, x - DX[o] * w]
            ly = [y, y - DY[o] * w]
            ext = 1.0
            r.block_rect(cell(min(lx) - (ext if DX[o] == 0 else 0)) - (0 if DX[o] else 0),
                         cell(min(ly) - (ext if DY[o] == 0 else 0)),
                         cell(max(lx) + (ext if DX[o] == 0 else 0)), cell(max(ly) + (ext if DY[o] == 0 else 0)))
            # The label's own cell must stay the net's pin (block_rect leaves owned cells untouched).
        # 5. Forced paths first (feedback loops), then automatic routing of what is left.
        for net, pts in self.manual:
            self._commit_path(r, nid(net), pts)
        for net, keys in sorted(self.nets.items(), key=lambda kv: (len(kv[1]), kv[0])):
            cells = []
            for k in keys:
                if isinstance(k, tuple):
                    cells.append((cell(k[1]), cell(k[2])))
                else:
                    x, y, *_ = self.pin(k)
                    cells.append((cell(x), cell(y)))
            if len(cells) < 2:
                self.errors.append(f"net {net} has a single connection point on sheet {self.name}")
                continue
            # Cells already wired by a forced path count as one connected tree.
            pre = r.committed_cells(nid(net))
            if pre:
                todo = [c for c in cells if c not in pre]
                failed = []
                tree = set(pre)
                todo.sort(key=lambda p: min(abs(p[0] - t[0]) + abs(p[1] - t[1]) for t in tree))
                for c in todo:
                    path = r.route(nid(net), c, tree)
                    if path is None:
                        failed.append(c)
                        continue
                    r.commit(nid(net), path)
                    tree |= set(path)
            else:
                failed = r.route_net(nid(net), cells)
            for c in failed:
                self.errors.append(f"net {net}: could not route the pin at ({c[0] * G:.2f}, {c[1] * G:.2f}) mm")
        # 6. Collect wires and junctions from the router.
        names = {v: k for k, v in net_id.items()}
        self.wires = []
        for i in sorted(names):
            for (x1, y1, x2, y2) in r.segments(i):
                self.wires.append((names[i], [(x1 * G, y1 * G), (x2 * G, y2 * G)]))
            for (cx, cy) in r.junctions(i):
                self.junctions.append((cx * G, cy * G))
        return self.errors

    def _commit_path(self, r, net, pts):
        """Commit an explicit orthogonal polyline (mm points) to the router as unit edges of `net`.

        Used for rail stubs and for forced paths.  The polyline is expanded cell by cell; a cell owned by another
        net (or by an obstacle) is reported as an error instead of being drawn, because KiCad would merge the
        two nets there.  Diagonal segments are a programming error (ValueError).
        """
        cells = []
        for (xa, ya), (xb, yb) in zip(pts, pts[1:]):
            ca, cb = (cell(xa), cell(ya)), (cell(xb), cell(yb))
            if ca[0] != cb[0] and ca[1] != cb[1]:
                raise ValueError(f"{self.name}: forced path segment not orthogonal {pts}")
            n = max(abs(cb[0] - ca[0]), abs(cb[1] - ca[1]))
            sx = (cb[0] > ca[0]) - (cb[0] < ca[0])
            sy = (cb[1] > ca[1]) - (cb[1] < ca[1])
            for i in range(n + 1):
                c = (ca[0] + sx * i, ca[1] + sy * i)
                if not cells or cells[-1] != c:
                    cells.append(c)
        # Refuse to draw over another net (the router would never do it; a forced path must not either).
        for c in cells:
            own = r.node[c[1], c[0]]
            if own not in (0, net) and c not in r.pin_out:
                self.errors.append(f"forced path of net id {net} crosses a node/obstacle at {c[0] * G:.2f},{c[1] * G:.2f}")
        r.commit(net, cells)

    def _ref_value_strings(self, p):
        """(reference text, value text) displayed for a unit; multi-unit parts show the unit letter."""
        part = p.part
        n_units = len(self.geos[part.sym])
        ref = part.ref
        if n_units > 1 and part.sym.startswith("OPA"):
            ref = part.ref + "ABC"[p.unit - 1]
        elif n_units > 1:
            ref = f"{part.ref}{'ABCD'[p.unit - 1]}"
        # The value is shown once per package: not on the op-amp power unit, not on the 2nd..4th ESD diode.
        val = part.value
        if (part.sym.startswith("OPA") and p.unit == 3) or (part.sym == "PESD3V3L4UG" and p.unit > 1):
            val = ""
        return ref, val

    # ------------------------------------------------------------------ writer
    def text(self, title_block):
        """Full .kicad_sch text of the sheet.

        title_block: the (title_block ...) text shared by every sheet.  The lib_symbols section embeds a copy of
        each library symbol used (KiCad requires it, and it must equal the library copy or the ERC reports a
        library mismatch).  Every UUID comes from uid() so the output is deterministic.
        """
        out = [f'(kicad_sch (version 20260306) (generator "laser_driver_build") (generator_version "1.0") '
               f'(uuid "{self.file_uuid}") (paper "A3")']
        out.append(title_block)
        used = sorted({p.part.sym for p in self.units.values()} | {s[0] for s in self.power_syms}
                      | ({"PWR_FLAG"} if self.flags or any(p[4] == "pwrflag" for p in self.ports) else set()))
        out.append("\t(lib_symbols")
        for s in used:
            out.append("\t\t" + self.libtext[s].replace(f'(symbol "{s}"', f'(symbol "{LIB}:{s}"', 1).replace("\n", "\n\t\t"))
        out.append("\t)")
        for (x, y) in sorted(set(self.junctions)):
            out.append(f'\t(junction (at {x:.2f} {y:.2f}) (diameter 0) (color 0 0 0 0) (uuid "{uid()}"))')
        for key in self.ncs:
            x, y, *_ = self.pin(key)
            out.append(f'\t(no_connect (at {x:.2f} {y:.2f}) (uuid "{uid()}"))')
        for net, pts in self.wires:
            xy = " ".join(f"(xy {x:.2f} {y:.2f})" for x, y in pts)
            out.append(f'\t(wire (pts {xy}) (stroke (width 0) (type default)) (uuid "{uid()}"))')
        for net, x, y, o, shape in self.ports:
            if shape == "pwrflag":
                continue
            ang = {0: 180, 2: 0, 1: 90, 3: 270}[o]
            just = "right" if ang in (180, 270) else "left"
            out.append(f'\t(global_label {quote(net.split("#")[0])} (shape {shape}) (at {x:.2f} {y:.2f} {ang}) (fields_autoplaced yes) '
                       f'(effects (font (size 1.27 1.27)) (justify {just})) (uuid "{uid()}") '
                       f'(property "Intersheetrefs" "${{INTERSHEET_REFS}}" (at {x:.2f} {y:.2f} 0) '
                       f'(effects (font (size 1.27 1.27)) (hide yes))))')
        for s, x, y, size in self.texts:
            out.append(f'\t(text {quote(s)} (exclude_from_sim yes) (at {x:.2f} {y:.2f} 0) '
                       f'(effects (font (size {size} {size})) (justify left top)) (uuid "{uid()}"))')
        for x0, y0, x1, y1 in self.frames:
            out.append(f'\t(rectangle (start {x0:.2f} {y0:.2f}) (end {x1:.2f} {y1:.2f}) '
                       f'(stroke (width 0.3) (type solid)) (fill (type none)) (uuid "{uid()}"))')
        path = f"/{self.root}/{self.uuid}"
        for i, (rail, x, y, rot) in enumerate(self.power_syms):
            ref = f"#PWR{self.page:02d}{i + 1:03d}"
            vx, vy = xform(0, -3.81 if rail in GROUND_LIKE else 3.81, rot, x, y)
            out.append(f'\t(symbol (lib_id "{LIB}:{rail}") (at {x:.2f} {y:.2f} {rot}) (unit 1) (exclude_from_sim no) '
                       f'(in_bom yes) (on_board yes) (dnp no) (uuid "{uid()}")\n'
                       f'\t\t(property "Reference" "{ref}" (at {x:.2f} {y:.2f} 0) (hide yes) {FONT})\n'
                       f'\t\t(property "Value" {quote(rail)} (at {vx:.2f} {vy:.2f} 0) {FONT})\n'
                       f'\t\t(property "Footprint" "" (at {x:.2f} {y:.2f} 0) (hide yes) {FONT})\n'
                       f'\t\t(property "Datasheet" "" (at {x:.2f} {y:.2f} 0) (hide yes) {FONT})\n'
                       f'\t\t(instances (project "{PROJECT}" (path "{path}" (reference "{ref}") (unit 1)))))')
        # PWR_FLAG ports are drawn like the flags of the rails (direction stored as the wire's arrival direction).
        flags = list(self.flags) + [(net, x, y, (o + 2) % 4) for net, x, y, o, sh in self.ports if sh == "pwrflag"]
        for i, (rail, x, y, o) in enumerate(flags):
            ref = f"#FLG{self.page:02d}{i + 1:02d}"
            rot = SUPPLY_ROT[o]       # o = direction in which the flag body points
            out.append(f'\t(symbol (lib_id "{LIB}:PWR_FLAG") (at {x:.2f} {y:.2f} {rot}) (unit 1) (exclude_from_sim no) '
                       f'(in_bom no) (on_board no) (dnp no) (uuid "{uid()}")\n'
                       f'\t\t(property "Reference" "{ref}" (at {x:.2f} {y:.2f} 0) (hide yes) {FONT})\n'
                       f'\t\t(property "Value" "PWR_FLAG" (at {x:.2f} {y:.2f} 0) (hide yes) {FONT})\n'
                       f'\t\t(property "Footprint" "" (at {x:.2f} {y:.2f} 0) (hide yes) {FONT})\n'
                       f'\t\t(property "Datasheet" "" (at {x:.2f} {y:.2f} 0) (hide yes) {FONT})\n'
                       f'\t\t(instances (project "{PROJECT}" (path "{path}" (reference "{ref}") (unit 1)))))')
        for (ref, unit), p in sorted(self.units.items()):
            part = p.part
            (rx, ry, rj, _), (vx, vy, vj, _) = self._text_layout(p)
            rs, vs = self._ref_value_strings(p)
            props = [("Reference", part.ref, rx, ry, rj, False), ("Value", part.value, vx, vy, vj, not vs),
                     ("Footprint", part.footprint, p.x, p.y, None, True), ("Datasheet", part.fields.get("Datasheet", ""),
                                                                            p.x, p.y, None, True)]
            for k, v in part.fields.items():
                if k != "Datasheet":
                    props.append((k, v, p.x, p.y, None, True))
            for k, v in (part.sim or {}).items():
                props.append((k, v, p.x, p.y, None, True))
            pl = ""
            # KiCad displays a field at (stored angle + symbol rotation): store -rot so that texts stay horizontal.
            # (rotation 180 is displayed upright by KiCad with a stored 0).
            fa = {0: 0, 90: 270, 180: 0, 270: 90}[p.rot]
            for k, v, tx, ty, tj, hide in props:
                # KiCad mirrors the alignment of the text with the part: store the opposite, to display the one asked.
                # A half turn does the same, so nothing is left to correct for an upside-down part.
                if p.mirror and not p.rot:
                    tj = {"left": "right", "right": "left"}.get(tj, tj)
                j = f" (justify {tj})" if tj in ("left", "right") else ""
                h = " (hide yes)" if hide else ""
                pl += f'\n\t\t(property {quote(k)} {quote(str(v))} (at {tx:.2f} {ty:.2f} {fa}){h} (effects (font (size 1.27 1.27)){j}))'
            excl = "no" if part.sim else "yes"
            out.append(f'\t(symbol (lib_id "{LIB}:{part.sym}") (at {p.x:.2f} {p.y:.2f} {p.rot}){" (mirror y)" if p.mirror else ""} (unit {unit}) '
                       f'(exclude_from_sim {excl}) (in_bom {"yes" if part.in_bom and not part.dnp else "no"}) (on_board yes) '
                       f'(dnp {"yes" if part.dnp else "no"}) (uuid "{uid()}"){pl}'
                       f'\n\t\t(instances (project "{PROJECT}" (path "{path}" (reference "{part.ref}") (unit {unit})))))')
        out.append("\t(embedded_fonts no)\n)\n")
        return "\n".join(out)
