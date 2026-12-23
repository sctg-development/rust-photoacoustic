#!/usr/bin/env python3
"""Checks that the new driver board reproduces the original one, which is proven on real lasers.

    python3 check_parity.py ORIGINAL_DIR NEW_BOARD.net --rules rules.toml

1. the net list of the original CAD project is compared with the copper of the original gerbers:
   the reference is the board that was made, not only its drawing;
2. the connections of the new board are compared with this reference;
3. the values are compared with the original drawing and bill of materials.

Every wanted difference must be written in the rules file with its reason. Exit code: 0 when there
is no other difference, 1 otherwise, 2 when the files cannot be read.

ORIGINAL_DIR is private and must stay outside the repository. The report contains data of the
original board: do not commit it either.
"""

import argparse
import sys
import tomllib
from pathlib import Path

import compare
import copper
import original

# Names given to the layers by the original CAD tool, and layer of each kind of pad. A plated pad
# is on all layers; the bottom one is used, where most parts are.
LAYERS = ("Top Copper", "Inner  1", "Inner  2", "Bottom Copper")
PAD_LAYER = {"bottom": "Bottom Copper", "through": "Bottom Copper", "top": "Top Copper"}


def single(folder, pattern):
    """Returns the only file that matches, so that two versions are never mixed by accident."""
    found = [p for p in folder.rglob(pattern) if not p.name.startswith("~$")]
    if len(found) != 1:
        raise FileNotFoundError(f"{pattern}: {len(found)} files in {folder}, one expected")
    return found[0]


def show(title, lines):
    """Prints one part of the report and returns the number of lines."""
    print(f"\n{title}: {'none' if not lines else len(lines)}")
    for line in lines:
        print(f"  - {line}")
    return len(lines)


def main():
    """Command line entry point."""
    parser = argparse.ArgumentParser(description="Compares a new driver board with the original.")
    parser.add_argument("original", type=Path, help="folder of the original files (private)")
    parser.add_argument("netlist", type=Path, help="KiCad net list of the new board")
    parser.add_argument("--rules", type=Path, help="wanted differences (TOML)")
    parser.add_argument("--bom", default="BOM_*A03-01.xlsx", help="name of the original BOM file")
    args = parser.parse_args()
    try:
        parts = original.read_project(single(args.original, "*.pdsprj"))
        bom = original.read_bom(single(args.original, args.bom))
        layers = {name: copper.read_gerber(single(args.original, f"*{name}.TXT")
                                           .read_text(encoding="latin1")) for name in LAYERS}
        holes = copper.read_drill(single(args.original, "*Drill.TXT").read_text(encoding="latin1"))
        rules = compare.Rules.load(tomllib.loads(args.rules.read_text()) if args.rules else {})
        values, pins = compare.read_kicad(args.netlist.read_text())
    except (OSError, ValueError, KeyError, original.FormatError) as error:
        print(f"cannot read the files: {error}", file=sys.stderr)
        return 2

    pads = sum(len(part.pads) for part in parts.values())
    print(f"original board: {len(parts)} parts, {pads} pads")
    checked = len(rules.only & set(parts)) if rules.only else len(parts) - len(rules.dropped)
    print(f"new board: {len(values)} parts, {checked} original parts to check")
    if rules.only:
        print("PARTIAL CHECK: only the parts listed in [only] are compared")
    differences, notes = compare.compare_values(parts, bom, values, rules)
    bad = show("original net list against its copper",
               copper.check_copper(parts, copper.Board(layers, holes), PAD_LAYER))
    bad += show("connections that differ", compare.compare_nets(parts, pins, rules))
    bad += show("values that differ", differences)
    show("original drawing and bill of materials that disagree (to check by hand)", notes)
    wanted = [f"{k}: {v}" for k, v in {**rules.dropped, **rules.moved}.items()]
    wanted += [f"{k}: split ({v['reason']})" for k, v in rules.split.items()]
    wanted += [f"{k}: {v['new']} ({v['reason']})" for k, v in rules.values.items()]
    show("wanted differences", wanted)
    print(f"\n{'DIFFERENT' if bad else 'IDENTICAL, except the wanted differences'}")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
