# Simulations of the laser / TEC driver

```sh
python3 laser.py     # current source: stability, modulation, hardware trip      about 10 s
python3 tec.py       # TEC bridge: dead time, losses, ripple                     about 20 s
python3 supply.py    # 12 V input: start, supply that fails and goes to 24 V     about 10 s
```

They need KiCad 10, whose simulator (ngspice) is used, and numpy. The resistors, capacitors and coils are read from
`../kicad/laser_driver.net`: after a change of the schematic, build it and run them again. Each line marked `BAD` makes the
exit code 1.

| File | Content |
|---|---|
| `spice.py` | link with ngspice and with the net list |
| `models.py` | active parts, written from their data sheets, not supplied by the manufacturers |
| `laser.py`, `tec.py`, `supply.py` | the circuits and their limits |

## Results (December 2026)

| Question | Answer |
|---|---|
| Is the current regulator stable? | yes, 60 degrees of phase margin for a laser diode and for a QCL |
| Does the slow start of the program overshoot? | no, less than 0.1 % |
| Is the modulation right up to 2 kHz? | within 4 %; harmonics up to 1.7 % on a diode modulated at 70 % |
| **And above?** | **no: resonance near 10 kHz, the current is up to 1.9 times the one asked** ([details](../doc/modulation.md)) |
| Set-point DAC suddenly at its maximum | 0.77 A for a limit of 0.51 A, back under the limit after 7 us |
| Does the TEC bridge short its supply? | no with R28 = 22k. The original 10k would add 2.6 W of loss in the worst case |
| Current when the 12 V is plugged | 1.4 A, 3.2 A with 2 A already taken; 12 V after 45 ms |
| 12 V supply that fails and goes to 24 V | 13.5 V at most on the board, for 14 V allowed; 23 V across Q213 for 40 V allowed |
| Ripple of the TEC current | 43 mA for 3 A |

## Not covered

The two switching converters (15 V of the laser, 5 V of the Raspberry Pi), the temperature loop, the relays and the
effect of the tracks. A simulation only finds errors of design: it does not replace the first tests on a dummy laser.
