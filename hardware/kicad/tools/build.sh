#!/bin/sh
# Regenerates a KiCad project from its Python description and checks it.
#
#   hardware/kicad/tools/build.sh dtl100-hat            (description: designs/dtl100_hat.py)
#
# Steps: schematic generation -> ERC -> netlist export + comparison with the description.
# The board placement, when the project has one, is a separate step (see the project README).
# Requires KiCad 9 or 10 (kicad-cli). Override KICAD_APP if it is installed elsewhere.
set -eu

KICAD_APP="${KICAD_APP:-/Applications/KiCad/KiCad.app/Contents}"
KC="$KICAD_APP/MacOS/kicad-cli"
SYMDIR="${KICAD_SYMBOL_DIR:-$KICAD_APP/SharedSupport/symbols}"

TOOLS="$(cd "$(dirname "$0")" && pwd)"
ROOT="$TOOLS/.."
NAME="$1"
DESIGN="$ROOT/designs/$(echo "$NAME" | tr '-' '_').py"
PRJ="$ROOT/$NAME"
OUT="$PRJ/output"
mkdir -p "$OUT"

echo "== schematic"
python3 "$TOOLS/gen_schematic.py" "$DESIGN" "$PRJ" "$SYMDIR"

echo "== ERC"
# ERC needs the symbol library table: run it on a temporary copy with KiCad's default table so
# the result does not depend on the user's global configuration.
TMP="$(mktemp -d)"
cp "$PRJ"/*.kicad_sch "$PRJ"/*.kicad_pro "$TMP"/
cp "$KICAD_APP/SharedSupport/template/sym-lib-table" "$TMP"/
# project symbols (symbols/DTL100.kicad_sym) must be in the library table for ERC to resolve them
python3 - "$TMP/sym-lib-table" "$ROOT/symbols" <<'PY'
import glob, os, sys
table, symdir = sys.argv[1:3]
text = open(table).read().rstrip()
assert text.endswith(")")
extra = "".join(f'  (lib (name "{os.path.splitext(os.path.basename(f))[0]}")(type "KiCad")(uri "{os.path.abspath(f)}")(options "")(descr "project"))\n'
                for f in sorted(glob.glob(os.path.join(symdir, "*.kicad_sym"))))
open(table, "w").write(text[:-1] + extra + ")\n")
PY
"$KC" sch erc --format json --severity-all -o "$OUT/erc.json" "$TMP/$NAME.kicad_sch" >/dev/null 2>&1 || true
# ERC_IGNORE: comma-separated violation types to skip, e.g. isolated_pin_label while a partial
# port still has labels whose other end is on a page that is not transcribed yet.
python3 - "$OUT/erc.json" "${ERC_IGNORE:-}" <<'PY' || { rm -rf "$TMP"; exit 1; }
import json, sys
d = json.load(open(sys.argv[1]))
ignore = set(filter(None, sys.argv[2].split(",")))
n = 0
for sh in d.get("sheets", []):
    for v in sh.get("violations", []):
        if v["type"] in ignore:
            continue
        n += 1
        print("   ", v["severity"], v["type"], "|", v["description"], "|", [i["description"] for i in v["items"]][:2])
if n:
    print(f"   {n} ERC violation(s)")
    sys.exit(1)
PY
rm -rf "$TMP"
echo "   ERC clean"

echo "== netlist"
"$KC" sch export netlist --format kicadsexpr -o "$PRJ/$NAME.net" "$PRJ/$NAME.kicad_sch" >/dev/null
python3 "$TOOLS/check_netlist.py" "$PRJ/$NAME.net" "$PRJ/intended_nets.txt"

# ---------------------------------------------------------------------------- board (optional)
LAYOUT="$ROOT/layouts/$(echo "$NAME" | tr '-' '_').py"
if [ -f "$LAYOUT" ]; then
    KPY="$KICAD_APP/Frameworks/Python.framework/Versions/Current/bin/python3"
    echo "== board (placement)"
    "$KPY" "$LAYOUT" "$PRJ/$NAME.net" 2>&1 | grep -v wxApp || true

    echo "== outputs"
    "$KC" sch export bom --fields 'Reference,Value,Footprint,MPN,LCSC,${QUANTITY},Description' \
        --labels 'Designator,Value,Footprint,MPN,LCSC Part #,Qty,Description' --group-by 'Value,Footprint,MPN' \
        --ref-range-delimiter '' -o "$OUT/bom.csv" "$PRJ/$NAME.kicad_sch" >/dev/null 2>&1
    "$KC" sch export pdf -o "$OUT/$NAME-schematic.pdf" "$PRJ/$NAME.kicad_sch" >/dev/null 2>&1
    "$KC" pcb render --side top --width 1800 --height 2100 --quality basic -o "$OUT/render-top.png" \
        "$PRJ/$NAME.kicad_pcb" >/dev/null 2>&1

    echo "== DRC (errors only; unrouted connections are expected)"
    "$KC" pcb drc --format json --severity-error -o "$OUT/drc.json" "$PRJ/$NAME.kicad_pcb" >/dev/null 2>&1 || true
    python3 - "$OUT/drc.json" <<'PY'
import json, sys
d = json.load(open(sys.argv[1]))
errors = [v for v in d["violations"] if v["severity"] == "error"]
for v in errors:
    print("   ", v["type"], [i["description"] for i in v["items"]])
print(f"   {len(errors)} placement error(s), {len(d.get('unconnected_items', []))} unrouted connection(s)")
sys.exit(1 if errors else 0)
PY

fi
