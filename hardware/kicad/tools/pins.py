#!/usr/bin/env python3
"""List the pins of library symbols: python3 pins.py Lib:Symbol [Lib:Symbol ...]"""
import os, sys
sys.path.insert(0, os.path.dirname(__file__))
from sexp import find, first, parse

SYMDIR = os.environ.get("KICAD_SYMBOL_DIR", "/Applications/KiCad/KiCad.app/Contents/SharedSupport/symbols")
LOCAL = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "symbols")


def lib(name):
    for d in (LOCAL, SYMDIR):
        p = os.path.join(d, name + ".kicad_sym")
        if os.path.exists(p):
            return parse(open(p, encoding="utf-8").read())
    raise FileNotFoundError(name)


def symbol(libname, name):
    t = lib(libname)
    for s in find(t, "symbol"):
        if s[1] == name:
            ext = first(s, "extends")
            return symbol(libname, ext[1]) if ext else s
    raise KeyError(name)


def pins(s):
    out = []
    def walk(n):
        for c in n:
            if isinstance(c, list) and c:
                if c[0] == "pin":
                    out.append((first(c, "number")[1], first(c, "name")[1], c[1], c[2]))
                elif c[0] == "symbol":
                    walk(c)
    walk(s)
    return out


if __name__ == "__main__":
    for arg in sys.argv[1:]:
        lb, nm = arg.split(":")
        ps = pins(symbol(lb, nm))
        print(f"== {arg}: {len(ps)} pins")
        print("   " + "  ".join(f"{n}:{name}[{t[:3]}]" for n, name, t, _ in sorted(ps, key=lambda p: (len(p[0]), p[0]))))
