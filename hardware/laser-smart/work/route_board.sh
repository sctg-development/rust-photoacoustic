#!/bin/sh
# Routes the Laser+Smart board from the placement, and checks it.
#
#   ROUTE_DIR=/absolute/folder sh route_board.sh
#
# Steps: placement, copper drawn by rule, router, ground of the outer layers, checks.  The board of the project is written
# only when every check passes; the folder keeps the files of each step, to understand a failure.
#
# KiCad 10 and KiCadRoutingTools (commit fc10aef4f) are needed.  Another version of the router may give another board: the
# checks decide, not the version.
set -e
HERE="$(cd "$(dirname "$0")" && pwd)"
D="${ROUTE_DIR:?give an absolute folder in ROUTE_DIR}"
APP="${KICAD_APP:-/Applications/KiCad/KiCad.app/Contents}"
KPY="$APP/Frameworks/Python.framework/Versions/Current/bin/python3"
KRT="${KRT:-$HERE/../../../../KiCadRoutingTools}"
KRT_PY="${KRT_PY:-/opt/anaconda3/envs/KiCadRoutingTools/bin/python}"
PROJECT="$HERE/../kicad/laser_smart.kicad_pro"
mkdir -p "$D"

# The rules live in the project file, and KiCad reads the one that has the name of the board: each step needs its copy.
rules() { cp "$PROJECT" "$D/$1.kicad_pro"; }

"$KPY" "$HERE/place_board.py" "$D/placed.kicad_pcb" 2> "$D/kicad.log"
"$KPY" "$HERE/route_prepare.py" "$D/placed.kicad_pcb" "$D/prepared.kicad_pcb" 2>> "$D/kicad.log"
rules placed; rules prepared

# --keep-input-copper: without it the router removes the areas and the vias drawn by rule.
# --layer-costs: no track on the ground plane (-1), few on the supply plane (3), else both would be cut in
# pieces.  With 6 two to four connections stayed open around the processor; with 2 there were still four, elsewhere.
# --escalation board: never below the minimums of the project.  --same-net-pad-clearance: no via in a pad.
# JLCPCB wants 0.102 mm there.  Not asked here, because any change of the input can close the way out of the processor:
# route_finish.py moves these vias by some hundredths of a millimetre afterwards.
# --keep-away: the switched nodes stay at 1 mm from the microphones and from the measure of the thermistor.
"$KRT_PY" -X utf8 "$KRT/py_router/route.py" "$D/prepared.kicad_pcb" "$D/routed.kicad_pcb" --nets "*" "!GND" \
  --keep-input-copper --track-width 0.2 --class-track-widths --clearance 0.15 --via-size 0.6 --via-drill 0.3 \
  --board-edge-clearance 0.5 --escalation board --no-fix-drc-settings --same-net-pad-clearance 0.1 \
  --layers F.Cu In1.Cu In2.Cu B.Cu --layer-costs 1.0 -1 3 1.0 \
  --keep-away "Net-(Q?1-D),Net-(D211-A),Net-(D401-K),Net-(D431-A):Net-(J45*,Net-(C45*,Net-(U451-VIN*,THERMISTOR:1" \
  --max-ripup 10 --max-iterations 1000000 --json-out "$D/router.json" > "$D/router.log" 2>&1 || echo "router: see router.log"
rules routed

# Ground of the outer layers, texts, identifiers.
"$KPY" "$HERE/route_finish.py" "$D/routed.kicad_pcb" "$D/final.kicad_pcb" 2>> "$D/kicad.log" || FAULT=1
# The comparison with the schematic and with the libraries needs them beside the board: a copy of the project receives it.
mkdir -p "$D/project"
cp -R "$HERE/../kicad/." "$D/project/"
cp "$D/final.kicad_pcb" "$D/project/laser_smart.kicad_pcb"
"$APP/MacOS/kicad-cli" pcb drc --severity-all --schematic-parity --format json -o "$D/drc.json" \
  "$D/project/laser_smart.kicad_pcb" > /dev/null
python3 "$HERE/read_drc.py" "$D/drc.json" || FAULT=1
"$KRT_PY" -X utf8 "$HERE/route_check.py" "$D/final.kicad_pcb" "$D" || FAULT=1
# What the factory refuses and KiCad accepts.
"$KPY" "$HERE/maker_check.py" "$D/final.kicad_pcb" 2>> "$D/kicad.log" || FAULT=1

if [ -n "$FAULT" ]; then
  echo "NOT WRITTEN in the project: a check failed.  The board is $D/final.kicad_pcb"
  exit 1
fi
cp "$D/final.kicad_pcb" "$HERE/../kicad/laser_smart.kicad_pcb"
echo "every check passed: kicad/laser_smart.kicad_pcb written"
