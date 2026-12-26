"""Symbol library of the laser driver: stock KiCad symbols copied into the project library, plus project symbols.

Why every symbol lives in the project library (kicad/laser_smart.kicad_sym), stock ones included:
* the schematic embeds a copy of each symbol anyway; if the embedded copy and the library copy differ, ERC reports
  "lib_symbol_mismatch".  Copying the stock symbol of the installed KiCad (10.0.9) once and referencing it as
  ``laser_smart:<name>`` makes both copies identical by construction;
* a later KiCad release that edits a stock symbol cannot silently change this schematic.

Stock symbols that are *derived* (``(extends "parent")``) are flattened: the parent's drawing and pins are copied under
the child's name with the child's properties.  Project symbols (no stock equivalent, or a stock symbol whose pin names are
missing) are built here from primitives, on the 1.27 mm grid, pins numbered from the datasheets listed in
doc/choices.md (section "Pin verification").

Geometry helpers (`geometry`) return, per unit, the pin connection points and the body bounding box in symbol space
(mm, y axis UP, KiCad symbol-editor convention).  `schematic.py` converts them to sheet space (y DOWN).
"""
import copy
import os

from sexp import Str, dump, find, find_all, parse

STOCK_DIR = "/Applications/KiCad/KiCad.app/Contents/SharedSupport/symbols"
LIB = "laser_smart"          # library nickname used in every lib_id of the schematic

# Stock symbols used on the board: project name -> (stock library, stock symbol).
STOCK = {
    "R": ("Device", "R"),
    "C": ("Device", "C"),
    # The stock library has no LTC2050HV nor OPA237NA.  Both use the common SOT-23-5 pinout of this symbol: 1 OUT,
    # 2 V-, 3 +IN, 4 -IN, 5 V+, which is also what the original layout connects.
    "OPAMP_SOT23_5": ("Amplifier_Operational", "OPA376xxDBV"),
    # TO-220 power MOSFET: 1 gate, 2 drain (and tab), 3 source.
    "NMOS_GDS": ("Transistor_FET", "Q_NMOS_GDS"),
    # Same pins for a P channel; the stock drawing has its source at the bottom, like the N channel.
    "PMOS_GDS": ("Transistor_FET", "Q_PMOS_GDS"),
    "BS170": ("Transistor_FET", "BS170"),
    "Jumper_3": ("Jumper", "Jumper_3_Open"),
    "L": ("Device", "L"),
    "C_Polarized": ("Device", "C_Polarized"),
    "Fuse": ("Device", "Fuse"),
    "D_Schottky": ("Device", "D_Schottky"),
    # 1 gate, 2 source, 3 drain.
    "NMOS_GSD": ("Transistor_FET", "Q_NMOS_GSD"),
    "L7805": ("Regulator_Linear", "L7805"),
    # 1 common, 3 closed when the coil is fed, 4 closed at rest, 2 and 5 coil.
    "G5LE": ("Relay", "G5LE-1"),
    "SW_Push": ("Switch", "SW_Push"),
    "FerriteBead": ("Device", "FerriteBead"),
    "AP2112K": ("Regulator_Linear", "AP2112K-3.3"),
    "Conn_3": ("Connector_Generic", "Conn_01x03"),
    "Jumper_2": ("Jumper", "Jumper_2_Open"),
    "Conn_4": ("Connector_Generic", "Conn_01x04"),
    "Conn_10": ("Connector_Generic", "Conn_01x10"),
    "TVS": ("Device", "D_Zener"),
    "TVS_2WAY": ("Device", "D_TVS"),
    "Conn_1": ("Connector_Generic", "Conn_01x01"),
    "GND": ("power", "GND"),
    "+12V": ("power", "+12V"),
    "VCC": ("power", "VCC"),
    "+5V": ("power", "+5V"),
    "PWR_FLAG": ("power", "PWR_FLAG"),
}

# Power rails drawn with a project power symbol made from the stock "+5V" drawing (arrow up).  The KiCad rule is
# that a power symbol's net name is its Value; the pin name is set to the same text so that older readers agree.
# The rail names of the original drawing are kept, so that both drawings can be read side by side.
CUSTOM_RAILS = ("ALIM_AOP_LASER", "+12V_PUIS_TEC1", "VREF1", "+15V_LASER", "+3V3", "+3V3A", "+5V_PI")

_cache = {}


def _stock_lib(lib):
    """Parsed stock library `lib` (cached: Device.kicad_sym alone is several MB).

    Returns {symbol name: node}.  Raises FileNotFoundError if KiCad is not installed at STOCK_DIR.
    """
    if lib not in _cache:
        with open(os.path.join(STOCK_DIR, lib + ".kicad_sym"), encoding="utf-8") as f:
            _cache[lib] = {s[1]: s for s in find_all(parse(f.read()), "symbol")}
    return _cache[lib]


def _rename_units(node, old, new):
    """Rename the unit sub-symbols '<old>_u_s' of a symbol node to '<new>_u_s' (in place)."""
    for sub in find_all(node, "symbol"):
        if sub[1].startswith(old + "_"):
            sub[1] = Str(new + sub[1][len(old):])


def _set_prop(node, name, value, hide=True):
    """Set (or create) property `name` of a library symbol node; new properties are hidden at the origin."""
    for p in find_all(node, "property"):
        if p[1] == name:
            p[2] = Str(value)
            return
    eff = ["effects", ["font", ["size", "1.27", "1.27"]]] + ([["hide", "yes"]] if hide else [])
    idx = max(i for i, x in enumerate(node) if isinstance(x, list) and x[0] == "property") + 1
    node.insert(idx, ["property", Str(name), Str(value), ["at", "0", "0", "0"], eff])


def stock_symbol(name):
    """Flattened copy of the stock symbol behind project symbol `name` (see STOCK), renamed to `name`."""
    lib, sname = STOCK[name]
    syms = _stock_lib(lib)
    node = copy.deepcopy(syms[sname])
    ext = find(node, "extends")
    if ext is not None:
        # Derived symbol: start from the parent (recursively flattened) and keep the child's own properties.
        parent = copy.deepcopy(syms[ext[1]])
        while find(parent, "extends") is not None:
            parent = copy.deepcopy(syms[find(parent, "extends")[1]])
        _rename_units(parent, parent[1], sname)
        props = find_all(node, "property")
        body = [x for x in parent if not (isinstance(x, list) and x[0] == "property")]
        # Insert the child's properties where the parent's were (after the flags, before the units).
        first_unit = next(i for i, x in enumerate(body) if isinstance(x, list) and x[0] == "symbol")
        node = body[:first_unit] + props + body[first_unit:]
        node[1] = Str(sname)
    _rename_units(node, sname, name)
    node[1] = Str(name)
    if name == "OPAMP_SOT23_5":
        _set_prop(node, "Value", "OPAMP_SOT23_5")
        _set_prop(node, "Description", "Single op-amp, SOT-23-5: 1 OUT, 2 V-, 3 +IN, 4 -IN, 5 V+")
        # The value of each part names the real component; a datasheet of the stock one would mislead.
        _set_prop(node, "Datasheet", "")
    return node


# ----------------------------------------------------------------------------------------------- project symbols
def _font():
    return ["effects", ["font", ["size", "1.27", "1.27"]]]


def _prop(name, value, x=0.0, y=0.0, hide=False):
    eff = _font() + ([["hide", "yes"]] if hide else [])
    return ["property", Str(name), Str(value), ["at", f"{x:g}", f"{y:g}", "0"], eff]


def _pin(num, name, x, y, ang, length=2.54, etype="passive", hidden=False):
    """Pin whose connection point is (x, y); `ang` points from that point into the body (KiCad convention)."""
    n = ["pin", etype, "line", ["at", f"{x:g}", f"{y:g}", str(ang)], ["length", f"{length:g}"]]
    if hidden:
        n.append(["hide", "yes"])
    n += [["name", Str(name), _font()], ["number", Str(str(num)), _font()]]
    return n


def _rect(x0, y0, x1, y1, fill="background", dash=False):
    return ["rectangle", ["start", f"{x0:g}", f"{y0:g}"], ["end", f"{x1:g}", f"{y1:g}"],
            ["stroke", ["width", "0.254"], ["type", "dash" if dash else "default"]], ["fill", ["type", fill]]]


def _poly(pts, fill="none"):
    return ["polyline", ["pts"] + [["xy", f"{x:g}", f"{y:g}"] for x, y in pts],
            ["stroke", ["width", "0.254"], ["type", "default"]], ["fill", ["type", fill]]]


def _text(s, x, y):
    return ["text", Str(s), ["at", f"{x:g}", f"{y:g}", "0"], _font()]


def _symbol(name, ref, desc, units, footprint="", datasheet="", pin_names=True, in_bom=True, power=False,
            value=None):
    """Assemble a library symbol node.  `units` = list of (graphics, pins) per unit, plus optional common graphics
    given as unit 0 when the list starts with ('common', graphics)."""
    node = ["symbol", Str(name)]
    if power:
        node.append(["power", "global"])
    if not pin_names:
        node += [["pin_numbers", ["hide", "yes"]], ["pin_names", ["offset", "0"], ["hide", "yes"]]]
    else:
        node.append(["pin_names", ["offset", "0.508"]])
    node += [["exclude_from_sim", "no"], ["in_bom", "yes" if in_bom else "no"], ["on_board", "no" if power else "yes"]]
    node += [_prop("Reference", ref, 0, 2.54, hide=power), _prop("Value", value or name, 0, -2.54),
             _prop("Footprint", footprint, hide=True), _prop("Datasheet", datasheet, hide=True),
             _prop("Description", desc, hide=True)]
    start = 1
    if units and units[0][0] == "common":
        node.append(["symbol", Str(f"{name}_0_1")] + units[0][1])
        units = units[1:]
    for i, (gfx, pins) in enumerate(units, start=start):
        node.append(["symbol", Str(f"{name}_{i}_1")] + gfx + pins)
    node.append(["embedded_fonts", "no"])
    return node


def _block(name, desc, half_width, top, bottom, pins, ref="U", graphics=()):
    """Rectangular symbol drawn like on the original sheets, so that both can be compared at a glance.

    Dimensions and pin positions are in grid cells, y down as on the sheet.  `pins` is a list of
    (number, name, x, y, electrical type); a pin at (0, 0) is hidden: it exists in the package only.  The side of a
    pin is found from its position.
    """
    drawn = []
    for number, label, x, y, etype in pins:
        # KiCad angles point from the connection point into the body.
        angle = 0 if x < -half_width else 180 if x > half_width else 270 if y < top else 90
        drawn.append(_pin(number, label, x * 1.27, -y * 1.27, angle, etype=etype,
                          hidden=(x, y) == (0, 0)))
    body = _rect(-half_width * 1.27, -top * 1.27, half_width * 1.27, -bottom * 1.27)
    return _symbol(name, ref, desc, [([body, *graphics], drawn)])


def _laser_supply_symbols():
    """Symbols of the laser supply sheet; the numbers are those of the original net list and of the datasheets."""
    supply, passive, logic, out = "power_in", "passive", "input", "output"
    # A closed switch joins the pins that face each other: 1-8, 2-7, 3-6, 4-5.  The wide pitch leaves room for one
    # resistor and its value above each switch, which the narrow stock symbol does not.
    levers, contacts = [], []
    for i, (upper, lower) in enumerate(((1, 8), (2, 7), (3, 6), (4, 5))):
        x = -12 + 8 * i
        levers.append(_poly([(x * 1.27, -1.27), ((x + 1.2) * 1.27, 1.6)]))
        contacts += [(upper, "", x, -4, passive), (lower, "", x, 4, passive)]
    # Photo-MOS relay: LED on the left, switch on the right.  Numbers 1 to 4 follow the pads of the original board.
    led = [_poly([(-7.62, 1.27), (-5.08, 1.27), (-6.35, -1.27), (-7.62, 1.27)]), _poly([(-7.62, -1.27), (-5.08, -1.27)]),
           _poly([(-3.81, 0.6), (-1.27, 0.6), (-2.0, 1.1)])]
    return [
        # The metal tab is the output, not the ground: the heat sink carries this voltage.
        _block("LM1084_ADJ", "Adjustable regulator 5 A, TO-220: 1 ADJ, 2 OUT, 3 IN", 6, -4, 5,
               [(3, "VI", -8, 0, supply), (2, "VO", 8, 0, "power_out"), (1, "ADJ", 0, 7, passive)]),
        # The four outputs are one node in the package: passive, or the ERC would report outputs tied together.
        _block("LT3080_MS8E", "Low noise regulator 1.1 A, MSOP-8E; pad 9 is the output", 8, -9, 8,
               [(8, "IN", -10, -6, supply), (7, "IN", -10, -2, supply), (5, "VCTRL", -10, 2, supply),
                (6, "NC", -10, 6, "no_connect"), (1, "OUT", 10, -6, "power_out"), (2, "OUT", 10, -2, passive),
                (3, "OUT", 10, 2, passive), (9, "OUT", 10, 6, passive), (4, "SET", 0, 10, passive)]),
        # The maker writes "internally connected, do not use" on pins 1, 7 and 8: no track may go there.
        _block("MAX6350", "5 V reference, 1 ppm/K, SO-8; pins 1, 7 and 8 are not connected inside", 8, -7, 5,
               [(2, "VIN", -10, -4, supply), (3, "NR", -10, 2, passive), (6, "VOUT", 10, -4, out),
                (5, "TRIM", 10, 2, passive), (4, "GND", 0, 7, supply), (1, "NC", 0, 0, "no_connect"),
                (7, "NC", 0, 0, "no_connect"), (8, "NC", 0, 0, "no_connect")]),
        # The SO-8 package of this part has another order of pins, and is obsolete: MSOP-8 only.
        _block("LTC2641_MS8", "16-bit DAC, MSOP-8: 7 VDD, 8 GND", 8, -7, 7,
               [(4, "DIN", -10, -4, logic), (3, "CLK", -10, 0, logic), (2, "~{CS}", -10, 4, logic),
                (6, "VOUT", 10, -4, out), (1, "REF", 10, 0, passive), (5, "~{CLR}", 10, 4, logic),
                (7, "VDD", 0, -9, supply), (8, "GND", 0, 9, supply)]),
        _block("SSR_DC", "DC solid state relay: 1 LED-, 2 LED+, 3 load+, 4 load-", 8, -6, 6,
               [(2, "", -10, -4, passive), (1, "", -10, 4, passive), (3, "", 10, -4, passive),
                (4, "", 10, 4, passive)], ref="RL",
               graphics=led + [_poly([(10.16, 5.08), (3.81, 5.08), (3.81, 1.9)]),
                               _poly([(10.16, -5.08), (3.81, -5.08), (3.81, -1.9), (1.9, 1.27)]),
                               _poly([(-10.16, 5.08), (-6.35, 5.08), (-6.35, 1.27)]),
                               _poly([(-10.16, -5.08), (-6.35, -5.08), (-6.35, -1.27)])]),
        _block("SW_DIP_4", "4 switches: 1-8, 2-7, 3-6, 4-5", 15, -2, 2, contacts, ref="SW", graphics=levers),
    ]


def _tec_symbols():
    """Symbols of the TEC sheet, with the pin numbers of the datasheets and of the original net list."""
    supply, passive, logic, out = "power_in", "passive", "input", "output"
    # Input pins are "input" and supply pins "power_in": the ERC of KiCad then reports a command or a supply that nothing
    # drives, which the parity check cannot see on a part that the original board does not have.
    # The controller keeps the pin order of the package, as on the original sheet: 1 to 14 down the left side, 28 to 15
    # down the right side.  It makes the check pin by pin easy.
    left = (("PLLPF", passive), ("RSLEW", passive), ("~{SDSYNC}", logic), ("CNTRL", logic), ("EAOUT", out),
            ("FB", passive), ("AGND", supply), ("SS", passive), ("ILIM", passive), ("VSET", logic),
            ("~{FAULT}", "open_collector"), ("VTHRM", logic), ("H/~{C}", "open_collector"), ("VTEC", out))
    right = (("RT", passive), ("CT", passive), ("VREF", "power_out"), ("PDRVB", out), ("NDRVB", out), ("VDD", supply),
             ("PGND", supply), ("NDRVA", out), ("PDRVA", out), ("CS+", passive), ("CS-", passive), ("ITEC", out),
             ("TEC+", passive), ("TEC-", passive))
    pins = [(i + 1, name, -14, 4 * i - 26, kind) for i, (name, kind) in enumerate(left)]
    pins += [(28 - i, name, 14, 4 * i - 26, kind) for i, (name, kind) in enumerate(right)]
    triangle = _poly([(-5.08, 5.08), (-5.08, -5.08), (5.08, 0), (-5.08, 5.08)], fill="background")
    opamp = [_pin(3, "+", -7.62, 2.54, 0, etype=logic), _pin(2, "-", -7.62, -2.54, 0, etype=logic),
             _pin(6, "~", 7.62, 0, 180, etype=out), _pin(7, "~", -2.54, 7.62, 270, length=3.81, etype=supply),
             _pin(4, "~", -2.54, -7.62, 90, length=3.81, etype=supply)]
    # Pins 1, 5 and 8 (offset trimming) are unused: hidden, but present so that the parity check finds them.
    opamp += [_pin(n, "NC", 0, 0, 0, etype="no_connect", hidden=True) for n in (1, 5, 8)]
    return [
        _block("LTC1923_GN", "TEC controller, full bridge, SSOP-28 narrow", 12, -28, 28, pins),
        _symbol("OPAMP_SO8", "U", "Single op-amp, SO-8: 2 -IN, 3 +IN, 4 V-, 6 OUT, 7 V+", [([triangle], opamp)]),
        # The -SYNC version has a clock input on pin 1 in place of the enable: do not order it.
        _block("LTC2053_MS8", "Instrumentation amplifier, MSOP-8; low EN enables it", 8, -7, 7,
               [(3, "+IN", -10, -4, logic), (2, "-IN", -10, 4, logic), (7, "OUT", 10, 0, out),
                (8, "V+", -4, -9, supply), (1, "EN", 4, -9, logic), (4, "V-", -4, 9, supply),
                (5, "REF", 0, 9, logic), (6, "RG", 4, 9, passive)]),
        # The -2 version inverts its second output, and the -3 is a single driver: only the -1 fits.
        _block("LTC1693_1", "Dual MOSFET driver, SO-8, 13.2 V maximum", 8, -8, 8,
               [(1, "INA", -10, -6, logic), (2, "GNDA", -10, -2, supply), (3, "INB", -10, 2, logic),
                (4, "GNDB", -10, 6, supply), (8, "VCCA", 10, -6, supply), (7, "OUTA", 10, -2, out),
                (6, "VCCB", 10, 2, supply), (5, "OUTB", 10, 6, out)]),
    ]


def _protection_symbols():
    """Controller of the input protection.  Pin numbers of the TSOT-23-8 package: the DFN has another order."""
    return [_block("LTC4365_TS8", "Protection against a wrong or reversed supply, TSOT-23-8", 8, -17, 9,
                   [(1, "VIN", -10, -14, "passive"), (5, "SHDN", -10, -8, "input"), (2, "UV", -10, -4, "input"),
                    (3, "OV", -10, 6, "input"), (8, "GATE", 10, -2, "output"), (7, "VOUT", 10, 4, "passive"),
                    (6, "FAULT", 10, -8, "open_collector"), (4, "GND", 0, 11, "power_in")])]


def _boost_symbols():
    """Converter of the laser supply.

    Pin numbers of the HTSSOP-14 package.  The datasheet also has a QFN-16 table with other numbers: do not mix them.
    """
    grounds = ((6, "SYNC", "input"), (11, "NC", "passive"), (7, "AGND", "power_in"), (12, "PGND", "power_in"),
               (13, "PGND", "power_in"), (14, "PGND", "power_in"), (15, "PAD", "passive"))
    pins = [(3, "VIN", -12, -10, "power_in"), (4, "EN", -12, -4, "input"), (5, "SS", -12, 1, "passive"),
            (10, "FREQ", -12, 6, "passive"), (1, "SW", 12, -10, "passive"), (2, "SW", 12, -8, "passive"),
            (9, "FB", 12, 2, "input"), (8, "COMP", 12, 8, "passive")]
    pins += [(number, name, 3 * i - 9, 16, kind) for i, (number, name, kind) in enumerate(grounds)]
    return [_block("TPS55340_PWP", "Boost converter, 5 A switch, HTSSOP-14 with thermal pad", 10, -14, 14, pins)]


def _led_symbol():
    """LED: 1 cathode, 2 anode.  The arrows of the stock symbol reach past its pin, where the wire must go."""
    drawing = [_poly([(-1.27, 1.27), (-1.27, -1.27)]), _poly([(1.27, 1.27), (1.27, -1.27), (-1.27, 0), (1.27, 1.27)])]
    for x in (1.0, -0.5):
        tip = (x - 1.4, -3.2)
        drawing += [_poly([(x, -1.8), tip]), _poly([(tip[0] + 0.8, tip[1]), tip, (tip[0], tip[1] + 0.8)])]
    return _symbol("LED", "D", "Light emitting diode", [
        (drawing, [_pin(1, "K", -3.81, 0, 0), _pin(2, "A", 3.81, 0, 180)])], pin_names=False)


def _key_symbols():
    """Laser key and its protection.

    The contacts of the key are drawn by function; their numbers are those of the 2 x 5 connector, 1 to 5 on one row and
    6 to 10 on the other, facing them.  Contact 3, the most critical one, only touches grounds: 2, 4 and 8.
    """
    passive, supply = "passive", "power_in"
    contacts = ((1, "LASER LIMIT REF", -38), (3, "LASER LIMIT", -32), (10, "TEC LIMIT REF", -12), (5, "TEC LIMIT", -6),
                (6, "LINK OUT", 12), (7, "LINK IN", 18), (9, "MEMORY", 36))
    key = [(n, name, 12, y, passive) for n, name, y in contacts]
    key += [(2, "GND", -4, 42, passive), (4, "GND", 0, 42, passive), (8, "GND", 4, 42, passive)]
    return [
        _block("LASER_KEY", "Connector of the laser key, 2 x 5 contacts", 10, -42 + 1, 40, key, ref="J"),
        # Both comparators in one block: their open-collector outputs are joined, which is the purpose of the drawing.
        _block("LM393_SO8", "Dual comparator, open collector, SO-8", 10, -12, 12,
               [(3, "A+", -12, -8, "input"), (2, "A-", -12, -4, "input"), (5, "B+", -12, 4, "input"),
                (6, "B-", -12, 8, "input"), (1, "OUT A", 12, -6, "open_collector"),
                (7, "OUT B", 12, 6, "open_collector"), (8, "VCC", 0, -14, supply), (4, "GND", 0, 14, supply)]),
        # Set and clear work on a low level, at once and without the clock.
        _block("74LVC1G74_DCU", "D flip-flop with set and clear, VSSOP-8", 8, -10, 10,
               [(7, "~{PRE}", -10, -8, "input"), (2, "D", -10, -4, "input"), (1, "CLK", -10, 0, "input"),
                (6, "~{CLR}", -10, 6, "input"), (5, "Q", 10, -4, "output"), (3, "~{Q}", 10, 4, "output"),
                (8, "VCC", 0, -12, supply), (4, "GND", 0, 12, supply)]),
    ]


def _processor_symbols():
    """RP2040 and the parts around it.  Supply pins are all visible, so that a missing wire can be seen."""
    passive, supply, logic, both = "passive", "power_in", "input", "bidirectional"
    # Signals on the right in the order of their names, not of the package: a person looks for "GPIO18", not for pin 29.
    # The numbers were copied from the stock symbol of KiCad, whose compact form leaves no room for the labels.
    gpio = (2, 3, 4, 5, 6, 7, 8, 9, 11, 12, 13, 14, 15, 16, 17, 18, 27, 28, 29, 30, 31, 32, 34, 35, 36, 37, 38, 39, 40, 41)
    cpu = [(pin, f"GPIO{i}", 22, -45 + 3 * i, both) for i, pin in enumerate(gpio)]
    cpu += [(pin, "IOVDD", -18 + 3 * i, -52, supply) for i, pin in enumerate((1, 10, 22, 33, 42, 49))]
    cpu += [(48, "USB_VDD", 0, -52, supply), (43, "ADC_AVDD", 3, -52, supply), (44, "VREG_VIN", 6, -52, supply),
            (45, "VREG_VOUT", 10, -52, "power_out"), (23, "DVDD", 13, -52, supply), (50, "DVDD", 16, -52, supply),
            (57, "GND", 0, 50, supply), (26, "RUN", -22, -45, logic), (24, "SWCLK", -22, -40, logic),
            (25, "SWDIO", -22, -31, both), (19, "TESTEN", -22, -27, logic), (56, "~{QSPI_SS}", -22, -16, both),
            (52, "QSPI_SCLK", -22, -13, "output"), (53, "QSPI_SD0", -22, -10, both), (55, "QSPI_SD1", -22, -7, both),
            (54, "QSPI_SD2", -22, -4, both), (51, "QSPI_SD3", -22, -1, both), (20, "XIN", -22, 10, logic),
            (21, "XOUT", -22, 18, "output"), (47, "USB_DP", -22, 33, both), (46, "USB_DM", -22, 37, both)]
    # A USB-C plug fits both ways up: each signal has two contacts, A and B, joined on the sheet.
    contacts = [("A4", "VBUS", -16), ("A9", "VBUS", -14), ("B4", "VBUS", -12), ("B9", "VBUS", -10), ("A5", "CC1", -6),
                ("B5", "CC2", -2), ("A6", "D+", 2), ("B6", "D+", 4), ("A7", "D-", 6), ("B7", "D-", 8), ("A8", "SBU1", 12),
                ("B8", "SBU2", 14)]
    usb = [(pin, name, 10, y, passive) for pin, name, y in contacts]
    usb += [(pin, name, -7 + 2 * i, 18, passive)
            for i, (pin, name) in enumerate((("A1", "GND"), ("A12", "GND"), ("B1", "GND"), ("B12", "GND"), ("SH", "SHIELD")))]
    # Crystal between its two electrodes; pins 2 and 4 are the metal case.
    # The case is on ground: it is a shield, and the 12 MHz must not reach the amplifiers.
    # Swapping 1 and 3 changes nothing, but a crystal turned by a quarter would put its case on the clock.
    # The dot of the package shows pin 1; the footprint of KiCad has the same order.
    # Another crystal of the same size may have another order: check its datasheet before a replacement.
    plates = [_poly([(-2.0, 1.27), (2.0, 1.27)]), _poly([(-2.0, -1.27), (2.0, -1.27)]),
              _poly([(0, 1.27), (0, 2.54)]), _poly([(0, -1.27), (0, -2.54)])]
    # Pin 57 is the pad under the package, the only ground of the chip: without solder there, it does not work.
    return [
        _block("RP2040_QFN56", "Dual core microcontroller, QFN-56", 20, -50, 48, cpu),
        # Wires straight to the processor: IO0 to IO3 are in the order of its pins.
        _block("W25Q16_SO8", "16 Mbit serial flash memory, SO-8 208 mil", 8, -10, 11,
               [(1, "~{CS}", 10, -7, logic), (6, "CLK", 10, -4, logic), (5, "IO0", 10, -1, both), (2, "IO1", 10, 2, both),
                (3, "IO2", 10, 5, both), (7, "IO3", 10, 8, both), (8, "VCC", 0, -12, supply), (4, "GND", 0, 13, supply)]),
        # IO1 and IO2 go through the package: 1 and 6 are the same point, 3 and 4 as well.
        _block("USBLC6_SOT23_6", "USB protection against electrostatic discharges, SOT-23-6", 6, -6, 6,
               [(1, "IO1", -8, -2, passive), (3, "IO2", -8, 2, passive), (6, "IO1", 8, -2, passive),
                (4, "IO2", 8, 2, passive), (5, "VBUS", 0, -8, passive), (2, "GND", 0, 8, passive)]),
        _block("CRYSTAL_3225", "Crystal, 3.2 x 2.5 mm: 1 and 3 crystal, 2 and 4 case", 3, -2, 2,
               [(1, "", 0, -4, passive), (3, "", 0, 4, passive), (2, "", -5, -1, passive), (4, "", -5, 1, passive)],
               ref="Y", graphics=plates),
        _block("USB_C_16P", "USB-C receptacle, USB 2.0, 16 contacts", 8, -18, 16, usb, ref="J"),
    ]


def _converter_symbols():
    """ADC, audio DAC and level shifter, with the inputs far apart to leave room for the filters."""
    passive, supply, logic, out = "passive", "power_in", "input", "output"
    # The first four channels are used: they are 13 cells apart, the height of a resistor to ground.  The outputs are
    # numbered backwards, 18 to 11, because the package has each output in front of its input.
    buffers = []
    for i, y in enumerate((-32, -19, -6, 7, 17, 20, 23, 26)):
        buffers += [(2 + i, f"A{i + 1}", -12, y, logic), (18 - i, f"Y{i + 1}", 12, y, out)]
    return [
        # Its RDY output only pulls down: the pull-up of the processor input is needed.
        _block("ADS1115_MSOP10", "16-bit ADC, 4 inputs, I2C, MSOP-10", 8, -24, 23,
               [(4, "AIN0", -10, -20, passive), (5, "AIN1", -10, -7, passive), (6, "AIN2", -10, 6, passive),
                (7, "AIN3", -10, 19, passive), (2, "RDY", 10, -22, "open_collector"), (10, "SCL", 10, -4, logic),
                (9, "SDA", 10, 0, "bidirectional"), (1, "ADDR", 10, 12, logic), (8, "VDD", 0, -26, supply),
                (3, "GND", 0, 25, supply)]),
        # CAPP, CAPM and VNEG belong to an internal charge pump.  VNEG is about -3.3 V: never join it to ground.
        _block("PCM5102_TSSOP20", "Stereo audio DAC, I2S, TSSOP-20", 12, -18, 17,
               [(13, "BCK", -14, -14, logic), (14, "DIN", -14, -10, logic), (15, "LRCK", -14, -6, logic),
                (17, "XSMT", -14, -2, logic), (12, "SCK", -14, 4, logic), (16, "FMT", -14, 7, logic),
                (11, "FLT", -14, 10, logic), (10, "DEMP", -14, 13, logic), (6, "OUTL", 14, -14, out),
                (7, "OUTR", 14, -8, out), (2, "CAPP", 14, -2, passive), (4, "CAPM", 14, 4, passive),
                (5, "VNEG", 14, 9, passive), (18, "LDOO", 14, 14, passive), (1, "CPVDD", -5, -20, supply),
                (8, "AVDD", 0, -20, supply), (20, "DVDD", 5, -20, supply), (3, "CPGND", -5, 19, supply),
                (9, "AGND", 0, 19, supply), (19, "DGND", 5, 19, supply)]),
        # The T of AHCT matters: a plain 74AHC541 at 5 V would not accept 3.3 V as a high level.
        _block("74AHCT541_TSSOP20", "8 buffers, 3.3 V inputs, 5 V outputs, TSSOP-20", 10, -36, 36,
               buffers + [(1, "~{OE1}", -12, 30, logic), (19, "~{OE2}", -12, 33, logic), (20, "VCC", 0, -38, supply),
                          (10, "GND", 0, 38, supply)]),
    ]


def _microphone_symbols():
    """Audio converter of the microphones.

    Pin numbers from the table "Pin Functions: PCM1862, PCM1863, PCM1864, and PCM1865" of its datasheet (SLAS831D).  The
    names of the inputs are those of the differential mode, the only one used here.
    """
    passive, supply, logic, both = "passive", "power_in", "input", "bidirectional"
    return [
        _block("PCM1865_TSSOP30", "Audio ADC, 4 channels, 110 dB, I2S and I2C, TSSOP-30", 12, -43, 46,
               [(3, "VIN1P", -14, -38, passive), (1, "VIN1M", -14, -24, passive), (30, "VIN3P", -14, -14, passive),
                (28, "VIN3M", -14, -11, passive), (29, "VIN4P", -14, -8, passive), (27, "VIN4M", -14, -5, passive),
                (4, "VIN2P", -14, 12, passive), (2, "VIN2M", -14, 26, passive), (5, "MICBIAS", -14, 34, passive),
                (6, "VREF", -14, 40, passive), (17, "BCK", 14, -38, both), (16, "LRCK", 14, -34, both),
                (18, "DOUT", 14, -28, "output"), (23, "SDA", 14, -20, both), (24, "SCL", 14, -16, logic),
                (25, "AD", 14, -10, logic), (26, "MD0", 14, -7, logic), (15, "SCKI", 14, -4, logic), (10, "XI", 14, -1, logic),
                (9, "XO", 14, 3, "output"), (22, "GPIO0", 14, 7, both), (21, "GPIO1", 14, 10, both),
                (20, "GPIO2", 14, 13, both), (19, "GPIO3", 14, 16, both), (11, "LDO", 14, 28, passive),
                (8, "AVDD", -5, -45, supply), (13, "DVDD", 0, -45, supply), (14, "IOVDD", 5, -45, supply),
                (7, "AGND", -5, 48, supply), (12, "DGND", 5, 48, supply)]),
    ]


def _pi_symbols():
    """Raspberry Pi connector and its converter.

    The connector has its 40 pins in the order of the real one, so that a line of the drawing can be found with a finger
    on the board.  The pin numbers of the converter are those of its datasheet, table 5-1.
    """
    passive, supply, logic = "passive", "power_in", "input"
    # Names printed for the 40 pins, 1 to 40.  A number alone is the GPIO of the Raspberry Pi, which is not the pin number:
    # this confusion is the most common wiring error on this connector.
    names = ("3V3 5V 2 5V 3 GND 4 14/TXD GND 15/RXD 17 18 27 GND 22 23 3V3 24 10 GND 9 25 11 8 GND 7 ID_SD ID_SC 5 GND 6 12 "
             "13 GND 19 16 26 20 GND 21").split()
    header = [(i + 1, f"GPIO{name}" if name[0].isdigit() and "V" not in name else name, 18 if i % 2 else -18,
               -38 + 4 * (i // 2), passive) for i, name in enumerate(names)]
    return [
        # The pad under the package is the ground and the way out of the heat: it must be soldered.
        _block("TPS54531_DDA", "Buck converter 5 A, 570 kHz, SO-8 with thermal pad", 10, -12, 14,
               [(2, "VIN", -12, -8, supply), (3, "EN", -12, -2, logic), (4, "SS", -12, 8, passive),
                (1, "BOOT", 12, -8, passive), (8, "PH", 12, -2, passive), (5, "VSENSE", 12, 4, logic),
                (6, "COMP", 12, 10, passive), (7, "GND", -4, 16, supply), (9, "PAD", 4, 16, supply)]),
        # Same order as the connector seen from above, pin 1 at the top left.
        _block("RASPBERRY_PI", "Raspberry Pi 40-pin connector: odd pins on the left, even pins on the right", 16, -40, 40,
               header, ref="J"),
    ]


def _cell_symbols():
    """Gas cell: driver of the two transistors, and connector of the loads."""
    passive, supply, logic, out = "passive", "power_in", "input", "output"
    return [
        # The enable pins have a pull-up inside, the inputs a pull-down: a cut track leaves the load off.
        _block("UCC27524A_SO8", "Dual low-side gate driver with enables, SO-8", 10, -16, 16,
               [(1, "ENA", -12, -12, logic), (2, "INA", -12, -8, logic), (4, "INB", -12, 8, logic), (8, "ENB", -12, 12, logic),
                (7, "OUTA", 12, -12, out), (5, "OUTB", 12, 12, out), (6, "VDD", 0, -18, supply), (3, "GND", 0, 18, supply)]),
        # Contacts of one load face each other on the connector: 1 and 4, 2 and 5, 3 and 6.
        _block("CELL_LOADS", "Connector of the gas cell, 2 x 3 contacts", 10, -29, 29,
               [(1, "THERMOSTAT", -12, -26, passive), (4, "THERMOSTAT", -12, -22, passive), (2, "PELTIER+", -12, -14, passive),
                (5, "PELTIER-", -12, -8, passive), (3, "HEATER+", -12, 20, passive), (6, "HEATER-", -12, 26, passive)],
               ref="J"),
    ]


def project_symbols():
    """Symbols with no usable stock equivalent, as {name: node}.

    Pin numbers are package pins from the datasheets cited in each comment; electrical types follow the KiCad ERC
    conventions (power_in for supply pins, input for logic inputs, passive otherwise) so the ERC stays meaningful.
    """
    out = {}
    # Rails without a stock power symbol: copy of the stock "+5V" drawing renamed (net name = Value = pin name).
    for rail in CUSTOM_RAILS:
        node = stock_symbol("+5V")
        _rename_units(node, "+5V", rail)
        node[1] = Str(rail)
        _set_prop(node, "Value", rail)
        _set_prop(node, "Description", f"Power symbol creates a global label with name \"{rail}\"")
        for sub in find_all(node, "symbol"):
            for p in find_all(sub, "pin"):
                find(p, "name")[1] = Str(rail)
        out[rail] = node
    out.update({node[1]: node for node in _laser_supply_symbols() + _tec_symbols() + _protection_symbols() + _boost_symbols()
                + _key_symbols() + [_led_symbol()]
                + _processor_symbols() + _converter_symbols() + _pi_symbols()
                + _cell_symbols() + _microphone_symbols()})
    return out


def all_symbols():
    """Every symbol of the project library as {name: node} (stock copies + project symbols), sorted by name."""
    out = {name: stock_symbol(name) for name in STOCK}
    out.update(project_symbols())
    return dict(sorted(out.items()))


def library_text():
    """Full text of kicad/laser_smart.kicad_sym.

    The version number is the KiCad 10 library format; the symbols are sorted by name so the file is stable from
    one build to the next (clean git diff).
    """
    root = ["kicad_symbol_lib", ["version", "20251024"], ["generator", Str("laser_smart_build")],
            ["generator_version", Str("1.0")]] + list(all_symbols().values())
    return dump(root) + "\n"


# ----------------------------------------------------------------------------------------------- geometry
def geometry(node):
    """Per-unit geometry of a library symbol node.

    Returns {unit: {"pins": {number: (x, y, angle, name, etype, hidden)}, "bbox": (x0, y0, x1, y1)}} in symbol
    space (mm, y up).  Unit 0 graphics (common to all units) are merged into every unit's bounding box.  The bbox
    covers the drawing only (not the pin lines), because wires legitimately run up to the pin ends.
    """
    units, common, common_pins = {}, [], {}
    name = node[1]
    for sub in find_all(node, "symbol"):
        tail = sub[1][len(name) + 1:].split("_")
        unit, style = int(tail[0]), int(tail[1])
        if style not in (0, 1):
            continue          # De Morgan alternate body: not used on this board
        pts, pins = [], {}
        for g in sub[2:]:
            if not isinstance(g, list):
                continue
            if g[0] == "pin":
                at = find(g, "at")
                pins[str(find(g, "number")[1])] = (float(at[1]), float(at[2]), int(float(at[3])), str(find(g, "name")[1]),
                                                   g[1], find(g, "hide") is not None)
            elif g[0] in ("rectangle",):
                pts += [(float(find(g, "start")[1]), float(find(g, "start")[2])), (float(find(g, "end")[1]), float(find(g, "end")[2]))]
            elif g[0] in ("polyline", "bezier"):
                pts += [(float(p[1]), float(p[2])) for p in find(g, "pts")[1:]]
            elif g[0] == "circle":
                c, r = find(g, "center"), float(find(g, "radius")[1])
                pts += [(float(c[1]) - r, float(c[2]) - r), (float(c[1]) + r, float(c[2]) + r)]
            elif g[0] == "arc":
                pts += [(float(find(g, k)[1]), float(find(g, k)[2])) for k in ("start", "mid", "end")]
        if unit == 0:
            common += pts
            common_pins.update(pins)
            continue
        u = units.setdefault(unit, {"pins": {}, "pts": []})
        u["pins"].update(pins)
        u["pts"] += pts
    out = {}
    for unit, u in units.items():
        pts = u["pts"] + common
        if not pts:   # pin-only units (e.g. power symbol drawing in unit 0 only)
            pts = [(p[0], p[1]) for p in u["pins"].values()]
        xs, ys = [p[0] for p in pts], [p[1] for p in pts]
        out[unit] = {"pins": u["pins"], "bbox": (min(xs), min(ys), max(xs), max(ys))}
    if not out and common:
        xs, ys = [p[0] for p in common], [p[1] for p in common]
        out[1] = {"pins": {}, "bbox": (min(xs), min(ys), max(xs), max(ys))}
    for u in out.values():          # pins drawn in unit 0 belong to every unit (e.g. PWR_FLAG)
        u["pins"].update(common_pins)
    return out


if __name__ == "__main__":
    # Smoke test: print every symbol with its units and pins (useful when a stock symbol changes).
    for n, s in all_symbols().items():
        g = geometry(s)
        print(n, {u: sorted(v["pins"]) for u, v in g.items()})
