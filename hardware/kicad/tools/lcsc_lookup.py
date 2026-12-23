"""Build the LCSC part number table used to fill the "LCSC" field of every symbol.

JLCPCB assembly matches BOM lines to its stock through the LCSC part number ("Cxxxx"). This
script reads a BOM exported by KiCad (Value, Footprint, MPN columns), looks every distinct line
up in the public JLCPCB parts index mirror (jlcsearch.tscircuit.com) and writes a JSON table
`{"<value>|<footprint name>|<mpn>": "C1234", ...}` that the schematic generator reads.

Why a generated table rather than codes typed in the design: the codes change when parts go out
of stock; re-running this script (and reviewing the diff) refreshes them in one step. Entries
already present in the output file are kept, so a code chosen or corrected by hand wins.

Selection rules (deliberately simple, review the result):
* parts with a real MPN: the in-stock part whose manufacturer number starts with the MPN, most
  stock first;
* generic resistors / capacitors: same package, same value, tolerance at least as good as
  asked (0.1 % when the value says so, else 1 %), JLCPCB "basic" parts first, then stock;
  capacitors also need a voltage rating at least as high as asked (16 V when none is given)
  and C0G below 1 nF.

Usage: python3 lcsc_lookup.py <bom.csv> [<bom.csv> ...] <out.json>
Lines that find nothing are printed and left out: fill them by hand in the JSON file.
"""
import csv
import json
import os
import re
import sys
import urllib.parse
import urllib.request

API = "https://jlcsearch.tscircuit.com"
PKG = re.compile(r"(?:R|C|LED|Fuse)_(0402|0603|0805|1206|1210|2512)_")
GENERIC = ("generic", "0603 0.1%", "C0G", "2512 1 W")
SI = {"p": 1e-12, "n": 1e-9, "u": 1e-6, "µ": 1e-6, "k": 1e3, "M": 1e6, "R": 1, "": 1}


def get(path, **params):
    """GET a JSON document from the index; return {} on any network error."""
    url = f"{API}{path}?{urllib.parse.urlencode(params)}"
    try:
        with urllib.request.urlopen(urllib.request.Request(url, headers={"User-Agent": "kicad-bom"}),
                                    timeout=20) as r:
            return json.load(r)
    except Exception:  # noqa: BLE001 - a failed lookup is reported, not fatal
        return {}


def parse_value(text):
    """Return the numeric value of '4.7k', '100nF', '220R', '1.91k 0.1%' (None if not a number)."""
    m = re.match(r"\s*(\d+(?:\.\d+)?)\s*([pnuµkMR]?)", text)
    return float(m.group(1)) * SI[m.group(2)] if m else None


def best(items, key):
    """Highest-ranked in-stock item or None."""
    items = [i for i in items if (i.get("stock") or 0) > 0]
    return max(items, key=key) if items else None


def lookup(value, footprint, mpn):
    """Return the LCSC code (e.g. 'C25804') for one BOM line, or None."""
    m = PKG.search(footprint)
    generic = not mpn or mpn.startswith(GENERIC)
    if m and generic and footprint.startswith("R_"):
        ohms = parse_value(value)
        tol = 0.001 if "0.1%" in value else 0.01
        rows = get("/resistors/list.json", package=m.group(1), resistance=ohms).get("resistors", [])
        rows = [r for r in rows if r.get("resistance") == ohms and (r.get("tolerance_fraction") or 1) <= tol]
        r = best(rows, lambda r: (bool(r.get("is_basic")), r.get("stock") or 0))
        return f"C{r['lcsc']}" if r else None
    if m and generic and footprint.startswith("C_"):
        farads = parse_value(value)
        volts = float(re.search(r"(\d+)V", value).group(1)) if re.search(r"(\d+)V", value) else 16
        rows = get("/capacitors/list.json", package=m.group(1), capacitance=farads).get("capacitors", [])
        rows = [c for c in rows if c.get("capacitance_farads") and abs(c["capacitance_farads"] / farads - 1) < 0.01
                and (c.get("voltage_rating") or 0) >= volts
                and (farads >= 1e-9 or "C0G" in (c.get("temperature_coefficient") or "")
                     or "NP0" in (c.get("temperature_coefficient") or ""))
                and (farads < 1e-9 or (c.get("temperature_coefficient") or "") in ("X7R", "X5R", "X7S", "X6S"))]
        c = best(rows, lambda c: (bool(c.get("is_basic")), c.get("stock") or 0))
        return f"C{c['lcsc']}" if c else None
    if mpn and not generic:
        rows = get("/components/list.json", search=mpn.split(",")[0], limit=50).get("components", [])
        key = mpn.split(",")[0].upper()
        rows = [c for c in rows if (c.get("mfr") or "").upper().startswith(key)]
        c = best(rows, lambda c: c.get("stock") or 0)
        return f"C{c['lcsc']}" if c else None
    return None


def main(argv):
    """Read the BOMs, update the JSON table, print what could not be found."""
    *boms, out = argv
    table = json.load(open(out)) if os.path.exists(out) else {}
    for bom in boms:
        for row in csv.DictReader(open(bom, encoding="utf-8")):
            key = f"{row['Value']}|{row['Footprint'].split(':')[-1]}|{row['MPN']}"
            if key in table:
                continue
            code = lookup(row["Value"], row["Footprint"].split(":")[-1], row["MPN"])
            if code:
                table[key] = code
            else:
                print("not found:", key)
    with open(out, "w", encoding="utf-8") as f:
        json.dump(dict(sorted(table.items())), f, indent=1, ensure_ascii=False)
        f.write("\n")


if __name__ == "__main__":
    main(sys.argv[1:])
