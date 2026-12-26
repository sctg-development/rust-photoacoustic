# Routing of the board

Four layers. What needs judgement is drawn by rule in `work/copper_plan.py`; a router does the small tracks; checks written
before the first routing decide.

```sh
mkdir -p /abs/trial
ROUTE_DIR=/abs/trial sh work/route_board.sh      # about 12 minutes
```

The board of the project, `kicad/laser_smart.kicad_pcb`, is written only when every check passes. The folder keeps each step:
`placed`, `prepared` (copper by rule), `routed` (router), `final` (ground, texts), and the reports.

| Tool | Version | Why it matters |
|---|---|---|
| KiCad | 10.0.x | fills the areas and checks the rules |
| KiCadRoutingTools | commit `fc10aef4f` | another version may give another board: the checks decide |

## Layers

| Layer | Content |
|---|---|
| F.Cu | parts, large currents, signals, ground |
| In1.Cu | ground only, **never cut**: each signal has its return just under it |
| In2.Cu | +12V, 5 V and 3.3 V, the clean 3.3 V of the converters, two areas of the gas cell, ground in the rest, a few signals |
| B.Cu | signals, second path of the large currents, ground |

## Rules

| | Value | Reason |
|---|---|---|
| Via | 0.6 mm, hole 0.3 mm | smaller costs more at the factory |
| Track and clearance | 0.2 mm and 0.15 mm | the same; 0.15 mm tracks only where the router has no other way |
| Supplies | 0.4 mm and 0.5 mm, areas above 1 A | heat and drop |
| Copper to edge | 0.5 mm | cut of the board |

- **Large currents are areas**, joined to the pads by their whole edge, with groups of vias when they change layer. The planes keep
  spokes, for the soldering iron.
- **Each ground pad has its own via** beside it, and each supply pin over its plane too. No via in a pad.
- **Switching nodes** stay on the top, short, and the other tracks avoid the microphones and the thermistor by 1 mm.
- The metal tab of each transistor on a heat sink has its own voltage: the copper under the heat sink is of the same net.

## Three traps of the router, and the answer

- **It does not see the areas as obstacles.** It drew signals through them, and KiCad then filled around the tracks: one supply
  of 4.5 A was left with a single via, while the voltage drop was still small. `route_prepare.py` therefore covers each area with
  *guard* tracks of the same net, 0.41 mm wide, and `route_finish.py` removes them by this width: **do not use 0.41 mm for a track**.
- **It is sensitive.** Moving one capacitor changes the tracks everywhere, and one to five connections may stay open at another
  place. Correct the cause (`router.log`), run again, and expect three or four runs after a change of the placement.
- **It closes the way of a pin before it routes it.** Around the processor and around U5, short tracks to a via are drawn before it
  (`ESCAPES` and `TRACKS` in `copper_plan.py`). The vias that it did not use are removed at the end. When a net stays open, read
  in `router.log` which end is "stuck": it is often not the end that one suspects.

The cost of a track on the supply plane is 3. With 6 the processor kept two to four open connections; with 2 there were still
four, elsewhere.

## Checks

1. Rules of KiCad, every severity, with the comparison with the schematic: `work/read_drc.py`. The only accepted fault is the
   drawing of the USB socket, which passes over the edge as its maker asks.
2. Voltage drop of 33 paths at full current, and no track nor via above its rated current: `work/route_check.py`. The limits are
   in the file, with their reasons. The second part is needed: a drop can be correct with one via that is too hot.
3. Two runs give the same file: done on the present board.
4. A person looks at each layer. The programs do not see a strange detour.

## Pinouts

Compared by position with the drawing of each maker, in top view: every integrated circuit, transistor and relay of the board,
except the static relays RL2 and RL3 (CN024D05), **still to be checked by a person on the part**. The LT3080 was read on the sheet of
the LT3080-1, which has the same package, and the W25Q16JV on the sheet of the W25Q32JV.

## From scripts to hand work

Once a track is moved by hand in KiCad, the board file becomes the source: write it here, and do not run `route_board.sh` any
more. The checks still apply.
