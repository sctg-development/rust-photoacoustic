#!/usr/bin/env python3
"""Generate symbols/DTL100.kicad_sym: the symbols that KiCad's libraries do not provide.

Usage: python3 tools/symgen.py        (reads symbols/dtl100_symbols.py, writes symbols/DTL100.kicad_sym)

Every symbol is a rectangle with the pins on its four sides, in the order given by the
description. Symbols are intentionally plain (no pictograms): they exist to make the ported
schematic checkable, not to look like the manufacturer's drawing. Pin numbers and names come
from the manufacturers' datasheets, or from the original schematic when no datasheet was at hand
(each description says which).
"""
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, "..", "symbols"))
from dtl100_symbols import SYMBOLS  # noqa: E402

PITCH = 2.54
FONT = "(effects (font (size 1.27 1.27)))"


def prop(name, value, x, y, hide=True):
    return (f'(property "{name}" "{value}" (at {x:g} {y:g} 0) (show_name no) (do_not_autoplace no) '
            f'{"(hide yes) " if hide else ""}{FONT})')


def pin(ptype, x, y, angle, length, name, number, hide_name=False):
    return (f'(pin {ptype} line (at {x:g} {y:g} {angle}) (length {length:g}) '
            f'(name "{name}" {FONT}) (number "{number}" {FONT}))')


def build(name, spec):
    sides = {"L": [], "R": [], "T": [], "B": []}
    for num, pname, ptype, side in spec["pins"]:
        sides[side].append((num, pname, ptype))
    rows = max(len(sides["L"]), len(sides["R"]), 1)
    cols = max(len(sides["T"]), len(sides["B"]), 0)
    longest = max([len(n) for _, n, _ in sides["L"] + sides["R"]] + [4])
    half_w = max(5.08, round((longest * 1.4 + 2) / 2.54) * 1.27 * 2) if not cols else max(
        5.08, round((longest * 1.4 + 2) / 2.54) * 1.27 * 2, cols * PITCH / 2 + 1.27)
    half_w = round(half_w / 2.54) * 2.54 or 5.08
    half_h = rows * PITCH / 2 + (PITCH if sides["T"] or sides["B"] else 0)
    half_h = round(half_h / 1.27) * 1.27
    length = 2.54
    out = []
    out.append(f'(symbol "{name}" (pin_names (offset 1.016)) (exclude_from_sim no) (in_bom yes) '
               f'(on_board yes) (in_pos_files yes) (duplicate_pin_numbers_are_jumpers no)')
    out.append(prop("Reference", spec["ref"], -half_w, half_h + 1.27, hide=False))
    out.append(prop("Value", name, half_w, half_h + 1.27, hide=False))
    out.append(prop("Footprint", spec.get("footprint", ""), 0, 0))
    out.append(prop("Datasheet", spec.get("datasheet", ""), 0, 0))
    out.append(prop("Description", spec["desc"], 0, 0))
    out.append(f'(symbol "{name}_0_1" (rectangle (start {-half_w:g} {half_h:g}) (end {half_w:g} {-half_h:g}) '
               f'(stroke (width 0.254) (type default)) (fill (type background))))')
    body = []
    top = half_h - (PITCH if (sides["T"] or sides["B"]) else 0) - (0 if rows % 2 == 0 else 0)
    y0 = (rows - 1) * PITCH / 2
    for i, (num, pname, ptype) in enumerate(sides["L"]):
        body.append(pin(ptype, -half_w - length, y0 - i * PITCH, 0, length, pname, num))
    for i, (num, pname, ptype) in enumerate(sides["R"]):
        body.append(pin(ptype, half_w + length, y0 - i * PITCH, 180, length, pname, num))
    for i, (num, pname, ptype) in enumerate(sides["T"]):
        x = -(len(sides["T"]) - 1) * PITCH / 2 + i * PITCH
        body.append(pin(ptype, x, half_h + length, 270, length, pname, num))
    for i, (num, pname, ptype) in enumerate(sides["B"]):
        x = -(len(sides["B"]) - 1) * PITCH / 2 + i * PITCH
        body.append(pin(ptype, x, -half_h - length, 90, length, pname, num))
    out.append(f'(symbol "{name}_1_1" ' + " ".join(body) + ")")
    out.append("(embedded_fonts no))")
    return " ".join(out)


def main():
    text = ('(kicad_symbol_lib (version 20251024) (generator "dtl100_symgen") (generator_version "1")\n  '
            + "\n  ".join(build(n, s) for n, s in SYMBOLS.items()) + ")\n")
    path = os.path.join(HERE, "..", "symbols", "DTL100.kicad_sym")
    open(path, "w", encoding="utf-8").write(text)
    print(f"{len(SYMBOLS)} symbols -> {os.path.relpath(path)}")


main()
