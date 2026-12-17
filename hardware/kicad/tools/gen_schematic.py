#!/usr/bin/env python3
"""Generate a hierarchical KiCad schematic from a Python board description.

Usage:  python3 gen_schematic.py <design.py> <output-dir> [KICAD_SYMBOL_DIR]

`design.py` declares the board once (parts, pins, nets, sheets, project metadata, see
`designs/`); this script turns it into a KiCad project. Symbols come from the official KiCad
libraries and from the project's own `symbols/*.kicad_sym` (parts that KiCad does not ship).

Approach
--------
* Symbols are copied from the official KiCad libraries into each sheet's `lib_symbols`
  (derived symbols using `extends` are flattened, as Eeschema does when saving).
* Connectivity is expressed without wires: at the connection point of every pin we place
  either a power symbol (power nets), a global label (nets used on several sheets), a local
  label (nets local to one sheet) or a no-connect flag. This keeps the generator simple and
  makes every connection explicit and checkable by ERC.
* Parts are laid out per functional group, left to right, with room for the labels.
* UUIDs are derived deterministically from names so that regenerating the schematic keeps
  the links with the PCB (footprint paths).
"""

import datetime
import math
import os
import sys
import uuid

import importlib.util  # noqa: E402

sys.path.insert(0, os.path.dirname(__file__))
from sexp import Q, dump, find, first, parse  # noqa: E402


def load_design(path):
    # Board descriptions import their shared helpers (kd, dtl_common) from their own folder.
    sys.path.insert(0, os.path.dirname(os.path.abspath(path)))
    spec = importlib.util.spec_from_file_location("board_design", path)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


if len(sys.argv) < 3:
    sys.exit(__doc__)
design = load_design(sys.argv[1])
OUT = sys.argv[2]
OFFICIAL_SYMDIR = sys.argv[3] if len(sys.argv) > 3 else "/Applications/KiCad/KiCad.app/Contents/SharedSupport/symbols"
# Project-specific symbols live next to the designs (kicad/symbols).
LOCAL_SYMDIR = os.path.join(os.path.dirname(os.path.abspath(sys.argv[1])), "..", "symbols")
PROJECT = design.PROJECT
NS = uuid.UUID("6f1b6c1e-5b0e-4a51-9a39-5c7a2f0a1d00")
GRID = 2.54


def uid(*parts):
    return str(uuid.uuid5(NS, "/".join(str(p) for p in parts)))


def snap(v):
    return round(v / GRID) * GRID


def fmt(v):
    s = f"{v:.4f}".rstrip("0").rstrip(".")
    return "0" if s in ("-0", "") else s


# ---------------------------------------------------------------------------- libraries
_libs = {}


def lib_file(name):
    if name not in _libs:
        for d in (LOCAL_SYMDIR, OFFICIAL_SYMDIR):
            p = os.path.join(d, name + ".kicad_sym")
            if os.path.exists(p):
                _libs[name] = parse(open(p, encoding="utf-8").read())
                break
        else:
            raise FileNotFoundError(f"symbol library {name} not found in {LOCAL_SYMDIR} or {OFFICIAL_SYMDIR}")
    return _libs[name]


def raw_symbol(lib, name):
    for s in find(lib_file(lib), "symbol"):
        if s[1] == name:
            return s
    raise KeyError(f"{lib}:{name} not found")


def flat_symbol(lib_id):
    """Library symbol with `extends` resolved, renamed to `lib_id` (as stored in a schematic)."""
    lib, name = lib_id.split(":")
    s = raw_symbol(lib, name)
    ext = first(s, "extends")
    if ext is None:
        out = [x for x in s]
    else:
        parent = flat_symbol(f"{lib}:{ext[1]}")
        child_props = {p[1]: p for p in find(s, "property")}
        out = []
        for x in parent:
            if isinstance(x, list) and x and x[0] == "property" and x[1] in child_props:
                out.append(child_props.pop(x[1]))
            elif isinstance(x, list) and x and x[0] == "symbol":
                # unit sub-symbols are named <Parent>_<unit>_<style>
                sub = list(x)
                suffix = sub[1].split("_")[-2:]
                sub[1] = Q(f"{name}_{suffix[0]}_{suffix[1]}")
                out.append(sub)
            else:
                out.append(x)
        # properties only defined by the child (keywords, description...)
        insert_at = max(i for i, x in enumerate(out) if isinstance(x, list) and x and x[0] == "property") + 1
        for p in child_props.values():
            out.insert(insert_at, p)
            insert_at += 1
        # copy flags such as pin_names / in_bom from the child when present
    out[1] = Q(lib_id)
    return [x for x in out if not (isinstance(x, list) and x and x[0] == "extends")]


def _unit_style(name):
    """('Name_<unit>_<style>') -> (unit, style) as ints."""
    parts = name.split("_")
    return int(parts[-2]), int(parts[-1])


def pins_of(sym, unit=None):
    """[(number, name, type, x, y, angle, hidden)] in library coordinates (y up).

    `unit=None` returns the pins of every unit; otherwise only those of `unit` plus the pins
    shared by all units (unit 0). Only the normal body style (1) is considered.
    """
    res = []

    def walk(node, cur):
        for c in node:
            if isinstance(c, list) and c:
                if c[0] == "pin":
                    if unit is not None and cur not in (0, unit):
                        continue
                    at = first(c, "at")
                    hidden = any(isinstance(h, list) and h[0] == "hide" for h in c) or "hide" in c
                    res.append((first(c, "number")[1], first(c, "name")[1], c[1],
                                float(at[1]), float(at[2]), float(at[3]) if len(at) > 3 else 0.0, hidden))
                elif c[0] == "symbol":
                    u, st = _unit_style(c[1])
                    if st in (0, 1):
                        walk(c, u)

    walk(sym, 0)
    return res


def pin_units(sym):
    """{pin number: unit} (0 for pins shared by every unit)."""
    res = {}

    def walk(node, cur):
        for c in node:
            if isinstance(c, list) and c:
                if c[0] == "pin":
                    res[first(c, "number")[1]] = cur
                elif c[0] == "symbol":
                    u, st = _unit_style(c[1])
                    if st in (0, 1):
                        walk(c, u)

    walk(sym, 0)
    return res


def graphic_bbox(sym, unit=None):
    """Bounding box (xmin, ymin, xmax, ymax) of drawings and pins, library coordinates."""
    xs, ys = [0.0], [0.0]

    def walk(node, cur):
        for c in node:
            if not (isinstance(c, list) and c):
                continue
            if unit is not None and cur not in (0, unit):
                continue
            if c[0] in ("start", "end", "xy", "center", "mid") and len(c) >= 3:
                try:
                    xs.append(float(c[1]))
                    ys.append(float(c[2]))
                except ValueError:
                    pass
            elif c[0] == "pin":
                at = first(c, "at")
                ln = float(first(c, "length")[1])
                a = math.radians(float(at[3]) if len(at) > 3 else 0)
                x, y = float(at[1]), float(at[2])
                xs.extend([x, x + ln * math.cos(a)])
                ys.extend([y, y + ln * math.sin(a)])
            elif c[0] == "symbol":
                u, st = _unit_style(c[1])
                if st in (0, 1):
                    walk(c, u)
            elif c[0] in ("rectangle", "polyline", "circle", "arc", "pts"):
                walk(c, cur)

    walk(sym, 0)
    return min(xs), min(ys), max(xs), max(ys)


def prop(sym, name):
    for p in find(sym, "property"):
        if p[1] == name:
            return p
    return None


# ---------------------------------------------------------------------------- model
class Part:
    """One placeable unit of a component (single-unit symbols have exactly one)."""

    def __init__(self, d, ref, unit=1, first_unit=True):
        self.__dict__.update(d)
        self.ref = ref
        self.unit = unit
        self.first_unit = first_unit
        self.sym = flat_symbol(d["lib_id"])
        self.all_pins = pins_of(self.sym)
        self.pins = pins_of(self.sym, unit)
        self.is_power = d["lib_id"].startswith("power:")
        self.uuid = uid("sym", ref, unit)
        self.x = self.y = 0.0

    def pin_for_key(self, key):
        byno = [p for p in self.all_pins if p[0] == key]
        if byno:
            return byno
        byname = [p for p in self.all_pins if p[1] == key]
        if len(byname) == 1:
            return byname
        raise KeyError(f"{self.ref}: pin '{key}' not found or ambiguous")

    def connections(self):
        """{pin number: net or None} for every pin of the symbol (all units); checks that every
        pin is assigned exactly once."""
        res = {}
        for key, net in self.pins_map.items():
            for p in self.pin_for_key(key):
                if p[0] in res:
                    raise ValueError(f"{self.ref}: pin {p[0]} assigned twice")
                res[p[0]] = net
        missing = [p[0] for p in self.all_pins if p[0] not in res]
        if missing:
            raise ValueError(f"{self.ref} ({self.lib_id}): pins {missing} not assigned")
        return res


def build_parts():
    counters = {}
    parts = []
    # Explicit references (ported schematics keep the original ones) must never collide with
    # the automatic numbering, nor with each other.
    explicit = [d["ref"] for d in design.PARTS if d["ref"]]
    dup = {r for r in explicit if explicit.count(r) > 1}
    if dup:
        raise ValueError(f"duplicate explicit references: {sorted(dup)}")
    reserved = set(explicit)
    for d in design.PARTS:
        d = dict(d)
        d["pins_map"] = d.pop("pins")
        sym = flat_symbol(d["lib_id"])
        prefix = str(prop(sym, "Reference")[2])
        if d["ref"]:
            ref = d["ref"]
        else:
            while True:
                counters[prefix] = counters.get(prefix, 0) + 1
                ref = f"{prefix}{counters[prefix]}" if not prefix.startswith("#") else f"{prefix}0{counters[prefix]}"
                if ref not in reserved:
                    break
        units = sorted({u for u in pin_units(sym).values() if u != 0}) or [1]
        for i, u in enumerate(units):
            parts.append(Part(d, ref, u, first_unit=(i == 0)))
    return parts


# ---------------------------------------------------------------------------- emission helpers
def font(size=1.27, bold=False):
    f = ["font", ["size", fmt(size), fmt(size)]]
    if bold:
        f.append(["thickness", fmt(size / 5)])
        f.append(["bold", "yes"])
    return f


def effects(size=1.27, justify=None, hide=False, bold=False):
    e = ["effects", font(size, bold)]
    if justify:
        e.append(["justify"] + justify.split())
    if hide:
        e.append(["hide", "yes"])
    return e


def label_justify(angle):
    return "right bottom" if angle in (180, 270) else "left bottom"


def outward(pin_angle):
    """Screen direction (0=right, 90=up, 180=left, 270=down) pointing away from the body."""
    return int((pin_angle + 180) % 360)


class Sheet:
    def __init__(self, key, file, title, page):
        self.key, self.file, self.title, self.page = key, file, title, page
        self.uuid = uid("sheet", key)
        self.items = []
        self.lib_ids = {}
        self.paper = "A3"


def place_parts(sheet, parts, net_scope):
    """Flow layout of the sheet's parts, group by group."""
    widths = {"A3": 420, "A2": 594, "A1": 841}
    heights = {"A3": 297, "A2": 420, "A1": 594}
    for paper in ("A3", "A2", "A1"):
        x0, y0, xmax, ymax = 25.4, 30.48, widths[paper] - 20, heights[paper] - 40
        x, y, row_h = x0, y0, 0.0
        group = None
        placement, texts = {}, []
        ok = True
        for p in parts:
            if p.group != group:
                group = p.group
                x = x0
                y = y + row_h + (10.16 if placement else 0)
                row_h = 0.0
                texts.append((group, x0, y))
                y += 7.62
            ext = extents(p, net_scope)
            w = ext[2] - ext[0]
            h = ext[3] - ext[1]
            if x + w > xmax and x > x0:
                x = x0
                y += row_h + 5.08
                row_h = 0.0
            ox = snap(x - ext[0])
            oy = snap(y - ext[1])
            placement[(p.ref, p.unit)] = (ox, oy)
            x = ox + ext[2] + 7.62
            row_h = max(row_h, h)
            if y + h > ymax:
                ok = False
                break
        if ok:
            sheet.paper = paper
            for p in parts:
                p.x, p.y = placement[(p.ref, p.unit)]
            return texts
    raise RuntimeError(f"sheet {sheet.key} does not fit on A1")


def marker_length(net, scope):
    if net is None:
        return 2.0
    if net in design.POWER_NETS:
        return 6.0
    n = len(net) * 1.05 + 2.5
    return n + (3.5 if scope.get(net, 1) > 1 else 0)


def extents(p, scope):
    """Screen-space extents of a part with its labels, relative to its origin."""
    xmin, ymin, xmax, ymax = graphic_bbox(p.sym, p.unit)
    # library y-up -> screen y-down
    ex = [xmin, -ymax, xmax, -ymin]
    conns = p.connections()
    for num, _name, _t, px, py, ang, _h in p.pins:
        sx, sy = px, -py
        d = outward(ang)
        ln = marker_length(conns[num], scope)
        if d == 0:
            ex[2] = max(ex[2], sx + ln)
        elif d == 180:
            ex[0] = min(ex[0], sx - ln)
        elif d == 90:
            ex[1] = min(ex[1], sy - ln)
        else:
            ex[3] = max(ex[3], sy + ln)
    # reference / value fields
    ex[1] -= 2.54
    ex[3] += 2.54
    return ex


POWER_SYMBOL = {"GND": "power:GND", "+3V3": "power:+3V3", "+5V": "power:+5V", "+12V": "power:+12V", "VCC": "power:VCC"}


def emit_symbol_instance(sheet, root_uuid, lib_id, ref, value, x, y, rot, footprint, uuid_, sym, extra=(),
                         in_bom=True, pin_numbers=(), unit=1):
    sheet.lib_ids[lib_id] = sym
    node = ["symbol", ["lib_id", Q(lib_id)], ["at", fmt(x), fmt(y), str(rot)], ["unit", str(unit)],
            ["exclude_from_sim", "no"], ["in_bom", "yes" if in_bom else "no"], ["on_board", "yes"],
            ["dnp", "no"], ["uuid", Q(uuid_)]]
    for name, val, hidden in [("Reference", ref, ref.startswith("#")), ("Value", value, False),
                              ("Footprint", footprint, True), ("Datasheet", "~", True)] + list(extra):
        lp = prop(sym, name)
        if lp is not None and first(lp, "at") is not None:
            at = first(lp, "at")
            px, py = float(at[1]), float(at[2])
            pang = int(float(at[3])) if len(at) > 3 else 0
        else:
            px, py, pang = 0.0, 0.0, 0
        if rot:
            a = math.radians(rot)
            px, py = px * math.cos(a) - py * math.sin(a), px * math.sin(a) + py * math.cos(a)
        lp_eff = first(lp, "effects") if lp is not None else None
        just = None
        if lp_eff is not None and first(lp_eff, "justify") is not None:
            just = " ".join(first(lp_eff, "justify")[1:])
        # keep the library text angle (e.g. vertical value of R/C), rotated with the symbol
        node.append(["property", Q(name), Q(val), ["at", fmt(x + px), fmt(y - py), str((pang + rot) % 180)],
                     effects(justify=just, hide=hidden or (lp is not None and _hidden(lp)))])
    for n in pin_numbers:
        node.append(["pin", Q(n), ["uuid", Q(uid("pin", uuid_, n))]])
    node.append(["instances", ["project", Q(PROJECT), ["path", Q(f"/{root_uuid}/{sheet.uuid}"),
                                                       ["reference", Q(ref)], ["unit", str(unit)]]]])
    sheet.items.append(node)


def _hidden(p):
    eff = first(p, "effects")
    return eff is not None and any(isinstance(h, list) and h[0] == "hide" and h[1] == "yes" for h in eff)


def build_sheet(sheet, parts, scope, root_uuid, pwr_counter):
    texts = place_parts(sheet, parts, scope)
    for (title, x, y) in texts:
        sheet.items.append(["text", Q(title), ["exclude_from_sim", "no"], ["at", fmt(x), fmt(y), "0"],
                            effects(2.0, "left bottom", bold=True), ["uuid", Q(uid("text", sheet.key, title))]])
    for p in parts:
        extra = []
        if p.mpn:
            extra.append(("MPN", p.mpn, True))
        if p.desc:
            extra.append(("Description", p.desc, True))
        if not p.is_power:
            extra.append(("Group", p.group, True))  # functional group, used by the board placement
        emit_symbol_instance(sheet, root_uuid, p.lib_id, p.ref, p.value, p.x, p.y, 0, p.footprint, p.uuid, p.sym,
                             extra, in_bom=not p.is_power, pin_numbers=[pn[0] for pn in p.pins], unit=p.unit)
        conns = p.connections()
        done = {}
        for num, _name, _t, px, py, ang, _h in p.pins:
            cx, cy = round(p.x + px, 4), round(p.y - py, 4)
            net = conns[num]
            key = (cx, cy)
            if key in done:
                if done[key] != net:
                    raise ValueError(f"{p.ref}: stacked pins at {key} on different nets")
                continue
            done[key] = net
            d = outward(ang)
            if net is None:
                sheet.items.append(["no_connect", ["at", fmt(cx), fmt(cy)], ["uuid", Q(uid("nc", p.ref, num))]])
            elif net in design.POWER_NETS:
                pwr_counter[0] += 1
                lib_id = POWER_SYMBOL[net]
                psym = flat_symbol(lib_id)
                base = 270 if net == "GND" else 90  # default drawing direction
                rot = (d - base) % 360
                emit_symbol_instance(sheet, root_uuid, lib_id, f"#PWR{pwr_counter[0]:03d}", net, cx, cy, rot, "",
                                     uid("pwr", p.ref, num), psym, in_bom=False, pin_numbers=["1"])
            elif scope[net] > 1:
                sheet.items.append(["global_label", Q(net), ["shape", "bidirectional"], ["at", fmt(cx), fmt(cy), str(d)],
                                    ["fields_autoplaced", "yes"], effects(justify="right" if d in (180, 270) else "left"),
                                    ["uuid", Q(uid("gl", p.ref, num))],
                                    ["property", Q("Intersheetrefs"), Q("${INTERSHEET_REFS}"),
                                     ["at", fmt(cx), fmt(cy), "0"], effects(hide=True)]])
            else:
                sheet.items.append(["label", Q(net), ["at", fmt(cx), fmt(cy), str(d)], ["fields_autoplaced", "yes"],
                                    effects(justify=label_justify(d)), ["uuid", Q(uid("lb", p.ref, num))]])


def title_block(title, page_comment=""):
    return ["title_block", ["title", Q(title)], ["date", Q(datetime.date.today().isoformat())], ["rev", Q("0.1")],
            ["company", Q(design.COMPANY)], ["comment", "1", Q(design.COMMENT)],
            ["comment", "2", Q(page_comment)]]


def write_sch(path, file_uuid, paper, tb, lib_symbols, items, root=False):
    node = ["kicad_sch", ["version", "20250114"], ["generator", Q("eeschema")], ["generator_version", Q("9.0")],
            ["uuid", Q(file_uuid)], ["paper", Q(paper)], tb, ["lib_symbols"] + lib_symbols] + items
    if root:
        node.append(["sheet_instances", ["path", Q("/"), ["page", Q("1")]]])
    node.append(["embedded_fonts", "no"])
    with open(path, "w", encoding="utf-8") as f:
        f.write(dump(node) + "\n")


def main():
    os.makedirs(OUT, exist_ok=True)
    parts = build_parts()
    # net scope = number of sheets using the net
    sheets_of = {}
    pins_of_net = {}
    for p in parts:
        if not p.first_unit:
            continue
        for num, net in p.connections().items():
            if net is None:
                continue
            sheets_of.setdefault(net, set()).add(p.sheet)
            pins_of_net.setdefault(net, []).append((p.ref, num))
    for net, pins in pins_of_net.items():
        # PENDING_NETS: nets whose other end is on a page of a partial port that is not transcribed yet
        if len(pins) < 2 and net not in getattr(design, "PENDING_NETS", ()):
            raise ValueError(f"net {net} has a single pin {pins}")
    scope = {n: len(s) for n, s in sheets_of.items()}

    root_uuid = uid("root")
    sheets = [Sheet(k, f, t, i + 2) for i, (k, f, t) in enumerate(design.SHEETS)]
    pwr_counter = [0]
    for sh in sheets:
        sh_parts = [p for p in parts if p.sheet == sh.key]
        build_sheet(sh, sh_parts, scope, root_uuid, pwr_counter)
        libs = [sym for _, sym in sorted(sh.lib_ids.items())]
        write_sch(os.path.join(OUT, sh.file), sh.uuid, sh.paper, title_block(sh.title, f"Sheet: {sh.title}"),
                  libs, sh.items)

    # root sheet: one sheet symbol per functional sheet + design notes
    items = []
    for i, sh in enumerate(sheets):
        x, y = 30.48 + (i % 3) * 120, 50.8 + (i // 3) * 60
        w, h = 88.9, 30.48
        items.append(["sheet", ["at", fmt(x), fmt(y)], ["size", fmt(w), fmt(h)], ["exclude_from_sim", "no"],
                      ["in_bom", "yes"], ["on_board", "yes"], ["dnp", "no"], ["fields_autoplaced", "yes"],
                      ["stroke", ["width", "0.1524"], ["type", "solid"]],
                      ["fill", ["color", "0", "0", "0", "0.0000"]], ["uuid", Q(sh.uuid)],
                      ["property", Q("Sheetname"), Q(sh.title), ["at", fmt(x), fmt(y - 0.7116), "0"],
                       effects(justify="left bottom")],
                      ["property", Q("Sheetfile"), Q(sh.file), ["at", fmt(x), fmt(y + h + 0.5846), "0"],
                       effects(justify="left top")],
                      ["instances", ["project", Q(PROJECT), ["path", Q(f"/{root_uuid}"), ["page", Q(str(sh.page))]]]]])
    notes = design.NOTES
    items.append(["text", Q(notes), ["exclude_from_sim", "no"], ["at", "30.48", "200.66", "0"],
                  effects(1.778, "left bottom"), ["uuid", Q(uid("notes"))]])
    write_sch(os.path.join(OUT, PROJECT + ".kicad_sch"), root_uuid, "A3",
              title_block(design.TITLE, "Top level"), [], items, root=True)

    write_project(root_uuid, sheets)

    # machine-readable copy of the intended connectivity (checked by check_netlist.py)
    with open(os.path.join(OUT, "intended_nets.txt"), "w") as f:
        for net in sorted(pins_of_net):
            f.write(net + ": " + " ".join(f"{r}.{n}" for r, n in sorted(pins_of_net[net])) + "\n")
    print(f"{len([p for p in parts if not p.is_power])} components, {len(pins_of_net)} nets, "
          f"sheets: {', '.join(s.file + ' (' + s.paper + ')' for s in sheets)}")


def write_project(root_uuid, sheets):
    """KiCad project file: sheet list and net classes used when routing the board."""
    import json

    def nc(name, clearance, track, via=0.6, drill=0.3, prio=0):
        return {"name": name, "clearance": clearance, "track_width": track, "via_diameter": via,
                "via_drill": drill, "microvia_diameter": 0.3, "microvia_drill": 0.1,
                "diff_pair_width": 0.2, "diff_pair_gap": 0.25, "diff_pair_via_gap": 0.25,
                "wire_width": 6, "bus_width": 12, "line_style": 0, "priority": prio,
                "pcb_color": "rgba(0, 0, 0, 0.000)", "schematic_color": "rgba(0, 0, 0, 0.000)"}

    patterns = list(design.NETCLASS_PATTERNS)
    project = {
        "meta": {"filename": PROJECT + ".kicad_pro", "version": 3},
        "board": {"design_settings": {"rules": design.RULES}},
        "net_settings": {
            "meta": {"version": 4},
            "classes": [nc(*c) for c in design.NET_CLASSES],
            "netclass_patterns": [{"netclass": c, "pattern": p} for c, p in patterns],
        },
        "sheets": [[root_uuid, "Root"]] + [[s.uuid, s.title] for s in sheets],
    }
    with open(os.path.join(OUT, PROJECT + ".kicad_pro"), "w") as f:
        json.dump(project, f, indent=2)


if __name__ == "__main__":
    main()
