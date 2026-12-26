# Laser+Smart: digital laser / TEC driver

Files and packages are named `laser-smart` or `laser_smart`, because `+` is not allowed in the name of a Rust package.
The older USB interface board with the same name (ATmega32U4) is in `../6C47543F-DEE8-4421-881E-CF5E1C8FF55D`.

One complete board that replaces the analog driver and its interface boards: used over USB in a laboratory, or with a
Raspberry Pi in an analyser. The laser stage reproduces the original circuit, which is proven on real lasers.

**Status: draft.** The laser and TEC stages, the laser key, the processor, the measurements, the modulation,
the USB port, the Raspberry Pi connector, the gas cell stage and the microphones are drawn. The board
is placed and routed (four layers, 180 x 160 mm). The power stages are simulated, the heat of the routed board is not, no person has
reviewed the layout yet and nothing has been tested. Do not manufacture.

| Folder | Content |
|---|---|
| `work/` | the scripts that draw the schematic (`sheets.py` holds the parts, their place and their wires), then place and route the board |
| `kicad/` | the generated KiCad project, its net list and a PDF; never edit these files by hand |
| `parity/` | the check against the original board |
| [`sim/`](sim/README.md) | simulations of the laser, TEC, input and converter stages |
| [`matlab/`](matlab/README.md) | calculation note of the board, in MATLAB and PDF |
| [`doc/`](doc/README.md) | the manual: modulation range, 12 V supply, safety of the gas cell, microphones, placement, routing, limits of the laser cable, test procedure of a board |
| [`../../firmware/laser-smart`](../../firmware/laser-smart/README.md) | the program of its processor |

## Drawing

```sh
python3 work/build.py     # needs KiCad 10 and numpy
```

The sheets keep the arrangement, the references and the net names of the original drawing, with real wires, so that a
person can check them side by side. The build stops when a pin is forgotten or when two nets would touch,
and fails when KiCad itself reports a wiring fault or when the pins of a symbol are not the pads of its footprint.

The footprints missing from KiCad are drawn by `work/footprints.py` from the layout recommended by the manufacturer.

## Laser key

The limits of a laser stay with the laser: a small connector fixed to its cable holds two resistors, a link and a memory.
Without it the laser stays off, and too much current switches it off without the program. `work/sheet_key.py` explains the
circuit and how to choose the resistors.

## Check against the original board

```sh
python3 parity/check_parity.py ORIGINAL_DIR kicad/laser_smart.net --rules parity/rules.toml
(cd parity && python3 -m unittest discover -s tests)
```

`ORIGINAL_DIR` holds the private files of the original board. They must stay outside this repository, and so must the
report, which quotes them.

1. The original net list is compared with the copper computed from the original gerbers and drill file.
2. The connections of the new board are compared with this net list, pin by pin.
3. The values are compared with the original drawing and bill of materials.

Every wanted difference is written in `parity/rules.toml` with its reason:

| Section | Meaning |
|---|---|
| `[only]` | compare these parts only, while the drawing is not complete |
| `[pins]` | the new package numbers its pins differently: `RL1 = {1 = 2, 2 = 5}` |
| `[dropped]` | an original part that the new board does not have |
| `[moved]` | a pin that is connected elsewhere on purpose: `"JP2.1" = "reason"` |
| `[split]` | an original part replaced by several: `U7 = {1 = "Q72.3", 5 = "Q71.2 Q72.2", reason = "..."}` |
| `[values]` | another value: `R101 = {new = "15k", reason = "..."}` |

What this check does not prove: that the pins of a symbol match the real package when the original part is replaced,
and that the added parts are right. Both need the datasheets, then a test on a dummy laser.
