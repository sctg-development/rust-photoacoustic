#!/usr/bin/env python3
"""Compare the netlist exported by KiCad with the connectivity declared in design.py.

Usage: python3 check_netlist.py <exported.net> <intended_nets.txt>

KiCad prefixes nets defined by local labels with the sheet path ("/Power supply/VIN_F");
the prefix is stripped before comparison. Single-pin "unconnected-(...)" nets are the
no-connect pins and are ignored.
"""

import os
import sys

sys.path.insert(0, os.path.dirname(__file__))
from sexp import find, first, parse  # noqa: E402


def exported(path):
    root = parse(open(path, encoding="utf-8").read())
    nets = {}
    for net in find(first(root, "nets"), "net"):
        name = first(net, "name")[1]
        if name.startswith("unconnected-"):
            continue
        name = name.rsplit("/", 1)[-1] if name.startswith("/") else name
        nodes = sorted(f"{first(n, 'ref')[1]}.{first(n, 'pin')[1]}" for n in find(net, "node"))
        nets.setdefault(name, set()).update(nodes)
    return nets


def intended(path):
    nets = {}
    for line in open(path, encoding="utf-8"):
        name, pins = line.rstrip("\n").split(": ", 1)
        # PWR_FLAG symbols (#FLG) are virtual and never appear in an exported netlist.
        nets[name] = {p for p in pins.split() if not p.startswith("#")}
    return nets


def main():
    got, want = exported(sys.argv[1]), intended(sys.argv[2])
    errors = 0
    for name in sorted(set(got) | set(want)):
        g, w = got.get(name, set()), want.get(name, set())
        if g != w:
            errors += 1
            print(f"MISMATCH {name}: missing {sorted(w - g)} extra {sorted(g - w)}")
    print(f"{len(want)} nets compared, {errors} mismatch(es)")
    sys.exit(1 if errors else 0)


if __name__ == "__main__":
    main()
