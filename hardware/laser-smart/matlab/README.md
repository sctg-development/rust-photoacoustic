# Calculation note of the Laser+Smart board

The calculations behind the choices of the board: supplies, laser current, modulation, TEC, heat, noise, microphones, gas cell. To
read it, open [laser_smart_note.pdf](laser_smart_note.pdf).

**Everything is calculated. No board exists: nothing has been measured.**

| File | Content |
|---|---|
| `laser_smart_note.m` | the only source: text, formulas and calculation |
| `readBoard.m` | reads values and connections in the KiCad net list |
| `addCheck.m` | compares a result with its limit |
| `make_note.m` | makes the four next files |
| `laser_smart_note.mlx`, `.pdf` | the same document, for the MATLAB Live Editor and for reading |
| `images/` | its four figures |
| `results.json` | main results, for the check in Python |
| `check_note.py` | calculates them again by other ways and compares |

## Build

```sh
matlab -batch make_note      # R2024b, no toolbox, about two minutes
python3 check_note.py        # numpy and KiCad 10
```

Never edit the `.mlx` or the `.pdf`: change `laser_smart_note.m` and build again. Then look at each page of the PDF.

The path of the board is written once in `laser_smart_note.m` (`netlist`) and once in `check_note.py` (`BOARD_DIR`).

## Criteria that are not met

The build stops when a limit is missed, except for the problems already confirmed. These stay in the note as **NOT MET**. When the
design is corrected, the build stops too and asks to remove the mark: the list cannot become wrong in silence.

| Problem | Result | Limit |
|---|---|---|
| Q2 shorted: current of a diode until the relays open | 5.8 times the limit of the key | 1 |
| Laser current at 10 kHz / current asked | 2.5 | 1.05 |
| U36 and U23: no capacitor at their output pin | 0 | 1 |
| U401 at 5 A: temperature, peak current | 132 degC, 5.6 A | 125 degC, 5.5 A |
| Load of the fuse F211 | 86 % | 75 % |
| Reference of U5 above its supply | 0.2 V | 0 V |
| Trip of the input above the operating limit of U9 and U10 | 13.6 V | 13.2 V |
| U36: no return diode, dropout with all switches of SW1 closed, lowest load with all open | see the note | |

Corrected on the board in December 2026, with the same limits:

| Problem | Before | After | Limit |
|---|---|---|---|
| Start of the 15 V converter, worst case: R211 82k, now 62k | 12.4 V | 9.7 V | 11.4 V |
| U4 with a laser diode of 0.3 A: a heat sink of 14 K/W is now named | 195 degC | 107 degC | 125 degC |
| Mean laser current too low: R5 120k, now 10M | 4.9 % | 0.06 % | 1 % |
| Harmonics of a diode at 2 kHz, cold Q2: C8 1 nF, now 470 pF, and modulation of 70 %, now limited to 30 % by the program | 4.6 % | 0.7 % | 2 % |

The note gives the calculation, the doubts, and the comparison with the simulations of the board.
