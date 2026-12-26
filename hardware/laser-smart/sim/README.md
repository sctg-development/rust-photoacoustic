# Simulations of the laser / TEC driver

```sh
python3 laser.py     # current source: stability, modulation, hardware trip      about 10 s
python3 tec.py       # TEC bridge: dead time, losses, ripple                     about 20 s
python3 supply.py    # 12 V input: start, supply that fails and goes to 24 V     about 10 s
python3 cable.py     # cable of the laser, harmonics of two diodes, 5000 cases   about 1 min
python3 converters.py    # 15 V and 5 V converters: loops, start, load steps     about 40 s
```

They need KiCad 10, whose simulator (ngspice) is used, and numpy. The resistors, capacitors and coils are read from
`../kicad/laser_smart.net`: after a change of the schematic, build it and run them again. Each line marked `BAD` makes the
exit code 1. None does today. If one appears, the fault is in the circuit: do not change the limit.

| File | Content |
|---|---|
| `spice.py` | link with ngspice and with the net list |
| `models.py` | active parts, written from their data sheets, not supplied by the manufacturers |
| `laser.py`, `tec.py`, `supply.py`, `converters.py` | the circuits and their limits |
| `cable.py` | the current source with random parts, lasers and cables; writes `cable_limits.json` for [the notebook](../doc/laser_cable_limits.ipynb) |
| `switching.py` | simulator of the converters, cycle by cycle, without ngspice |

## Results (December 2026)

| Question | Answer |
|---|---|
| Is the current regulator stable? | yes, 60 degrees of phase margin for a laser diode and for a QCL |
| Does the slow start of the program overshoot? | no, less than 0.1 % |
| Is the mean current the one asked? | 0.06 % less, by the load of R5 on the DAC (4.9 % with the original 120k) |
| Is the modulation right up to 2 kHz? | within 2 %; harmonics of 0.8 % on a diode modulated at 30 %, 0.3 % on a QCL, for 3 % allowed (1.4 % with a hot Q2) |
| **And above?** | **no: resonance between 12 and 16 kHz, the current is up to 2.8 times the one asked** ([details](../doc/modulation.md)) |
| Set-point DAC suddenly at its maximum | 0.73 A for a limit of 0.51 A, back under the limit after 7 us; 0.99 A in the worst corner |
| How long may the cable of the laser be? | 2 m in a twisted pair of 0.34 mm2; stable up to 5 uH ([notebook](../doc/laser_cable_limits.ipynb)) |
| Does the TEC bridge short its supply? | no with R28 = 22k. The original 10k would add 2.6 W of loss in the worst case |
| Current when the 12 V is plugged | 1.4 A, 3.2 A with 2 A already taken; 12 V after 45 ms |
| 12 V supply that fails and goes to 24 V | 13.5 V at most on the board, for 14 V allowed; 23 V across Q213 for 40 V allowed |
| Ripple of the TEC current | 43 mA for 3 A |

## The two converters

The model gives back what the manufacturers measured on their own examples: 4.2 dB and -101 degrees for the 5 V (5.1 dB and
-100 degrees measured); for the 15 V the right crossover frequency, with 25 degrees less margin than the real one.
One value inside U401, its slope compensation, is not published: it was adjusted to obtain the first result.

| Question | 15 V of the laser (U211) | 5 V of the Raspberry Pi (U401) |
|---|---|---|
| Phase margin, 10 V to 13.4 V, new or aged capacitors | 49 degrees or more from 30 mA, 38 with the laser off (10 mA) | 50 degrees or more |
| Start | ready after 14 ms, 1.3 A in the coil | ready after 4 ms, 4.3 A in the coil |
| Sudden load | 0.03 A to 1.5 A: 14.0 V to 16.0 V | 1 A to 4 A: 4.88 V to 5.26 V |
| Laser modulated by 290 mA at 2 kHz | the 15 V moves by 0.1 V, before the regulator U36 | |
| Heating of the circuit | | 33 degrees at 3 A, 54 at 4 A, **82 at 5 A** |

- C218 was 220n and R216 1k: with the laser off, the margin of the 15 V was only 14 degrees. They are now 1u and 1.5k.
- 5 A during a long time is too much for U401 in a closed housing. 3 A is fine: the real current of the Raspberry Pi must be measured.
- These runs also showed that two capacitors had the same reference, C221. The build now refuses this.

## Corrections of December 2026

- The model of Q2 now follows the curve of its data sheet from 0.1 A to 250 A, within 23 mV. The first one gave 3.7 A/V at 0.1 A instead of
  1.3 A/V, so it announced harmonics of 1.7 % where 5.1 % are expected.
- The hardware trip used C221, which became the 100 uF of the 15 V. It now uses C227, the 1 nF of the comparator.

- C8 went from 1 nF to 470 pF: half the harmonics up to 2 kHz, but a stronger resonance above 10 kHz, and a higher peak when the
  set-point fails (0.99 A instead of 0.85 A in the same corner). The limit of a laser key must take this peak into account.

## Not covered

The interference that the converters radiate, the temperature loop, the relays and the
effect of the tracks. A simulation only finds errors of design: it does not replace the first tests on a dummy laser.
