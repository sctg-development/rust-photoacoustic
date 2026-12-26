# Placement of the board

The board is made by scripts. `work/placement.py` holds the decisions, with their reasons beside them; `work/place_board.py`
applies them. This page explains the choices that a change could break.

## Size and enclosure

No size is imposed: the board only has to enter the round enclosure.

| | Value | Source |
|---|---|---|
| Board | 180 x 160 mm, corners of 3 mm, diagonal 241 mm | our choice |
| Inside of the enclosure | 248 x 270 mm, 133 mm deep | drawing of the maker |
| Plate inside the enclosure | 200 x 220 mm | drawing of the maker |
| Window | diameter 195 mm, no other opening | drawing of the maker |

The board stands on the plate, and leaves 20 mm on each side of it for the wires.

**To check before the order:** the maker does not give the diameter of the threaded opening under the lid. The board must pass
through it. Cut a piece of cardboard of 180 x 160 mm and try it.

## Raspberry Pi

It lies **under** the board, components towards the board, as with any HAT. Its sockets (USB, network) are higher than the 40-pin
connector: the board has a notch of 22 x 57 mm in front of them, so the cables also have their place.

- J401 is soldered on the **bottom** side. The script tries the four turns and keeps the only one that puts pins 1, 2 and 3 where
  the Raspberry Pi has them; no correct turn stops the script.
- Four M2.5 holes at the places of the HAT drawing (58 x 49 mm).
- Five M3 holes hold the board on the plate. The spacers must be longer than the stack: height of the 40-pin connector, printed
  board of the Raspberry Pi, and its bottom side. With a cooler, a taller connector is needed. **Measure before buying them.**

## Where each function is, and why

```
 gas cell          5 V of the Pi  |  Raspberry Pi connector        |
 (Peltier, heater)                |  processor, converters         | notch
 12 V input, fuse, filter         |                                |______
 TEC relay                        |  5 V regulator, converters            USB
 TEC regulation     15 V of the laser, laser regulator             laser key
 TEC bridge                       |  reading of the current
 LASER connector    relays, current source, Q2 and R23             microphones
```

| Rule | Reason |
|---|---|
| Microphones in the corner opposite to the Peltier and the converters | 4 uV of noise: they are the weakest signal of the board |
| J7, F211, Q213, Q214 in line | 8.6 A, the shortest path |
| D1 against the laser connector | a surge from the cable meets it before the laser |
| Q2 and R23 face to face | the laser current goes from one to the other in 7 mm |
| Diode, circuit and first capacitor of each converter together | this loop carries the fast edges, and radiates by its surface |
| R33 and R64 between the two low transistors of the TEC bridge | the voltage on them is the measure of the current |
| D401, C408, C409 beside the 5 V pins of the Raspberry Pi | 5 A |

The 170 or so parts with a reason are fixed in `placement.py`. The others are put by a program inside the area of their function;
its result is in `placement_auto.json`, so the board does not change from one run to the next.

## Heat sinks

U4, U36, Q2 and R23 each have the same footprint: 35 x 13 mm, two solder pins 25.4 mm apart. The profile exists in several heights:
25.4 mm (14 K/W), 38.1 mm (11 K/W), 50.8 mm (9 K/W). The enclosure has room for all of them.

- The heat sink takes the voltage of the metal tab. They are **not** joined together, and nothing metallic may touch two of them.
- The copper under each one has the same voltage as it, so a scratch in the varnish has no effect. The tab of R23 is insulated:
  there is no copper on the top under its heat sink.

**To check before the order:** the tab of the resistor chosen for R23 must be insulated, and the holes of the heat sink pins are
2.5 mm in the KiCad library, for a model with another ending of the reference. Compare both with the drawings of the parts.

## Change the placement

1. A part with a reason: change its line in `POSES`, run `route_board.sh`, read the checks.
2. Many parts: build the pile (`place_board.py <file> --pile`), run the placement program of KiCadRoutingTools
   (`place_simple.py`, about 15 minutes per try, several tries together), keep the best with `keep_placement.py`.
