"""Board generation helpers (placement only, no routing) on KiCad's own Python API.

Run with the Python bundled with KiCad (it provides `pcbnew`):
    KICAD_APP=/Applications/KiCad/KiCad.app/Contents
    $KICAD_APP/Frameworks/Python.framework/Versions/Current/bin/python3 layouts/<board>.py <netlist>

The input is the netlist KiCad exports from the generated schematic, so every footprint
carries the schematic link (KIID path), value, MPN and pad nets: the ratsnest is complete and
"Update PCB from Schematic" keeps working afterwards.

A board layout script imports this module, calls `load(netlist, pcb_path)`, places its
fixed parts (connectors, mounting holes) and lets `pack_groups` place the rest by functional
group (field `Group` of the schematic symbols), then `save()`.
"""

import math
import os
import sys

import pcbnew

sys.path.insert(0, os.path.dirname(__file__))
from sexp import find, first, parse  # noqa: E402

FPDIR = os.environ.get("KICAD_FOOTPRINT_DIR",
                       "/Applications/KiCad/KiCad.app/Contents/SharedSupport/footprints")

board = pcbnew.BOARD()
fps = {}        # reference -> footprint
groups = {}     # group name -> [references]
PCB_PATH = None


def mm(v):
    return pcbnew.FromMM(v)


def vec(x, y):
    return pcbnew.VECTOR2I(mm(x), mm(y))


# ---------------------------------------------------------------------------- netlist
def read_netlist(path):
    root = parse(open(path, encoding="utf-8").read())
    comps = {}
    for c in find(first(root, "components"), "comp"):
        ref = first(c, "ref")[1]
        fields = {}
        fl = first(c, "fields")
        if fl is not None:
            for f in find(fl, "field"):
                fields[first(f, "name")[1]] = f[2] if len(f) > 2 else ""
        sp = first(c, "sheetpath")
        comps[ref] = dict(value=first(c, "value")[1], footprint=first(c, "footprint")[1], fields=fields,
                          path=first(sp, "tstamps")[1] + first(c, "tstamps")[1],
                          sheetname=first(sp, "names")[1])
    pads, nets = {}, []
    for n in find(first(root, "nets"), "net"):
        name = first(n, "name")[1]
        nets.append(name)
        for node in find(n, "node"):
            pads[(first(node, "ref")[1], first(node, "pin")[1])] = name
    return comps, pads, nets


def load(netlist, pcb_path):
    """Create the footprints (unplaced) with their nets; fill `fps` and `groups`."""
    global PCB_PATH
    PCB_PATH = pcb_path
    comps, pad_nets, nets = read_netlist(netlist)
    netinfo = {}
    for name in nets:
        ni = pcbnew.NETINFO_ITEM(board, name)
        board.Add(ni)
        netinfo[name] = ni
    for ref, c in sorted(comps.items()):
        if not c["footprint"]:
            continue
        lib, name = c["footprint"].split(":")
        fp = pcbnew.FootprintLoad(os.path.join(FPDIR, lib + ".pretty"), name)
        if fp is None:
            raise RuntimeError(f"footprint {c['footprint']} not found")
        fp.SetFPID(pcbnew.LIB_ID(lib, name))
        fp.SetReference(ref)
        fp.SetValue(c["value"])
        fp.SetPath(pcbnew.KIID_PATH(c["path"]))
        try:
            fp.SetSheetname(c["sheetname"])
        except AttributeError:
            pass
        # Copy the user fields of the symbol (Description, Group, MPN, LCSC...) so that the DRC
        # schematic-parity check finds the same fields on both sides. They stay hidden on F.Fab.
        for fname, fval in c["fields"].items():
            if fname in ("Reference", "Value", "Footprint") or not fval:
                continue
            try:
                fp.SetField(fname, fval)
                fld = fp.GetFieldByName(fname)
                if fld is not None:
                    fld.SetVisible(False)
                    fld.SetLayer(pcbnew.F_Fab)
            except (AttributeError, TypeError):
                pass
        mpn = c["fields"].get("MPN")
        if mpn:
            # MPN is kept as a hidden footprint field (BOM / assembly), never on the silkscreen
            try:
                fp.SetField("MPN", mpn)
            except (AttributeError, TypeError):
                pass
        for fld in fp.GetFields():
            if fld.GetName() not in ("Reference", "Value"):
                fld.SetVisible(False)
                fld.SetLayer(pcbnew.F_Fab)
        for pad in fp.Pads():
            net = pad_nets.get((ref, pad.GetNumber()))
            if net:
                pad.SetNet(netinfo[net])
        fp.Reference().SetTextSize(vec(0.8, 0.8))
        fp.Reference().SetTextThickness(mm(0.12))
        board.Add(fp)
        fps[ref] = fp
        groups.setdefault(c["fields"].get("Group", "other"), []).append(ref)
    return comps, nets


# ---------------------------------------------------------------------------- geometry
def courtyard_bbox(fp):
    fp.BuildCourtyardCaches()
    for layer in (pcbnew.F_CrtYd, pcbnew.B_CrtYd):
        poly = fp.GetCourtyard(layer)
        if poly.OutlineCount():
            return poly.BBox()
    return fp.GetBoundingBox(False)


def flip(fp):
    try:
        fp.Flip(fp.GetPosition(), pcbnew.FLIP_DIRECTION_LEFT_RIGHT)
    except (AttributeError, TypeError):
        fp.Flip(fp.GetPosition(), False)


def size_of(ref, rot=0):
    """(width, height) of the courtyard in mm for the given rotation."""
    fp = fps[ref]
    fp.SetOrientationDegrees(rot)
    bb = courtyard_bbox(fp)
    return pcbnew.ToMM(bb.GetWidth()), pcbnew.ToMM(bb.GetHeight())


def place(ref, x, y, rot=0, anchor="c", back=False):
    """Rotate/flip a footprint, then move it so that its courtyard anchor is at (x, y) mm.

    anchor: "c" centre, "tl" top-left corner. Returns the courtyard box (l, t, r, b) in mm.
    """
    fp = fps[ref]
    fp.SetOrientationDegrees(rot)
    if back and not fp.IsFlipped():
        flip(fp)
    bb = courtyard_bbox(fp)
    if anchor == "tl":
        ax, ay = bb.GetLeft(), bb.GetTop()
    else:
        ax, ay = bb.GetCenter().x, bb.GetCenter().y
    fp.Move(pcbnew.VECTOR2I(mm(x) - ax, mm(y) - ay))
    bb = courtyard_bbox(fp)
    return [pcbnew.ToMM(v) for v in (bb.GetLeft(), bb.GetTop(), bb.GetRight(), bb.GetBottom())]


def box(ref):
    bb = courtyard_bbox(fps[ref])
    return [pcbnew.ToMM(v) for v in (bb.GetLeft(), bb.GetTop(), bb.GetRight(), bb.GetBottom())]


def text(s, x, y, size=1.0, rot=0, layer=None):
    layer = pcbnew.F_SilkS if layer is None else layer
    t = pcbnew.PCB_TEXT(board)
    t.SetText(s)
    t.SetPosition(vec(x, y))
    t.SetLayer(layer)
    t.SetTextSize(vec(size, size))
    t.SetTextThickness(mm(size * 0.15))
    t.SetTextAngleDegrees(rot)
    if layer == pcbnew.B_SilkS:
        t.SetMirrored(True)
    board.Add(t)


# ---------------------------------------------------------------------------- outline
def edge_line(x1, y1, x2, y2):
    s = pcbnew.PCB_SHAPE(board, pcbnew.SHAPE_T_SEGMENT)
    s.SetStart(vec(x1, y1))
    s.SetEnd(vec(x2, y2))
    s.SetLayer(pcbnew.Edge_Cuts)
    s.SetWidth(mm(0.1))
    board.Add(s)


def edge_arc(cx, cy, r, quadrant):
    """Quarter circle for a rounded corner, quadrant 0..3 = TL, TR, BR, BL."""
    a0 = {0: 180, 1: 270, 2: 0, 3: 90}[quadrant]
    pts = [(cx + r * math.cos(math.radians(a)), cy + r * math.sin(math.radians(a))) for a in (a0, a0 + 45, a0 + 90)]
    s = pcbnew.PCB_SHAPE(board, pcbnew.SHAPE_T_ARC)
    s.SetArcGeometry(vec(*pts[0]), vec(*pts[1]), vec(*pts[2]))
    s.SetLayer(pcbnew.Edge_Cuts)
    s.SetWidth(mm(0.1))
    board.Add(s)


def outline(w, h, r=2.0):
    edge_line(r, 0, w - r, 0)
    edge_line(w, r, w, h - r)
    edge_line(w - r, h, r, h)
    edge_line(0, h - r, 0, r)
    edge_arc(r, r, r, 0)
    edge_arc(w - r, r, r, 1)
    edge_arc(w - r, h - r, r, 2)
    edge_arc(r, h - r, r, 3)


def hole(x, y, name, fpname="MountingHole_2.7mm_M2.5"):
    """Mounting hole footprint without schematic link."""
    fp = pcbnew.FootprintLoad(os.path.join(FPDIR, "MountingHole.pretty"), fpname)
    fp.SetReference(name)
    fp.Reference().SetVisible(False)
    # Board-only: the hole has no symbol on purpose, this keeps the DRC parity check quiet.
    fp.SetBoardOnly(True)
    board.Add(fp)
    fp.SetPosition(vec(x, y))
    return fp


# ---------------------------------------------------------------------------- automatic grouping
def _flow_block(refs, width, gap):
    """Relative layout of `refs` in rows inside `width` mm. Returns ({ref: (cx, cy)}, w, h)."""
    pos, x, y, row_h, max_x = {}, 0.0, 0.0, 0.0, 0.0
    for ref in refs:
        w, h = size_of(ref)
        if x + w > width and x > 0:
            x, y, row_h = 0.0, y + row_h + gap, 0.0
        pos[ref] = (x + w / 2, y + h / 2)
        x += w + gap
        row_h = max(row_h, h)
        max_x = max(max_x, x - gap)
    return pos, max_x, y + row_h


def order_group(refs):
    """Large parts first (ICs, connectors), then passives sorted by reference, so that the
    decoupling capacitors end up next to the IC they follow in the declaration order."""
    def key(r):
        w, h = size_of(r)
        return (-(w * h > 12.0), r.rstrip("0123456789"), int("".join(c for c in r if c.isdigit()) or 0))
    return sorted(refs, key=key)


def pack_groups(names, region, gap=0.5, block_gap=1.2, widths=(10, 12, 14, 16, 18, 22, 26, 32)):
    """Place as many of the functional groups `names` as fit in `region` = (x0, y0, x1, y1) mm.

    Each group is a block of footprints in rows; blocks are packed shelf by shelf (tallest
    first). Several block widths are tried and the layout that places the most groups is kept.
    Returns the names of the groups that did not fit (to be packed in another region).
    """
    x0, y0, x1, y1 = region
    best = None
    for bw in widths:
        blocks = []
        for n in names:
            refs = order_group(groups[n])
            pos, w, h = _flow_block(refs, min(bw, x1 - x0), gap)
            blocks.append((n, pos, w, h))
        blocks.sort(key=lambda b: -b[3])
        placed, x, y, shelf_h = [], x0, y0, 0.0
        for n, pos, w, h in blocks:
            if x + w > x1 + 1e-6 and x > x0:
                x, y, shelf_h = x0, y + shelf_h + block_gap, 0.0
            if y + h > y1 + 1e-6 or x + w > x1 + 1e-6:
                continue
            placed.append((n, pos, x, y))
            x += w + block_gap
            shelf_h = max(shelf_h, h)
        if best is None or len(placed) > len(best):
            best = placed
        if len(best) == len(names):
            break
    for n, pos, ox, oy in best:
        for ref, (cx, cy) in pos.items():
            place(ref, ox + cx, oy + cy)
    done = {n for n, *_ in best}
    return [n for n in names if n not in done]


def save():
    board.GetDesignSettings().SetAuxOrigin(vec(0, 0))
    # aSkipSettings: do not let pcbnew rewrite the project file (net classes and design rules are
    # written by gen_schematic.py; a blank BOARD would overwrite them with defaults).
    pcbnew.SaveBoard(PCB_PATH, board, True)
    print(f"{len(fps)} footprints -> {os.path.relpath(PCB_PATH)}")
