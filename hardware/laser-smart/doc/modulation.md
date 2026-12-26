# Range of the laser modulation

The laser current is the sum of a mean value (DAC U5) and of a sine wave (audio DAC U333). The largest sine wave depends
on two things only: the position of JP2 and JP4, and one resistor, **R345**.

```
U333 --- R345 ---+---- R25 (120k) ----+---- current source, 1 V = 1 A
 2.97 V peak     |                    |
           R6 (3.9k), C339       R24 (set-point), R100 or R101 (JP2)
             (2.2 nF)
```

The value fitted, 3.9k, suits all the lasers known today. Change it only when a laser needs more, or when a very small
modulation must use more of the scale of the DAC.

## Exchange table

Peak current at full scale; double it for the peak-to-peak value.

| R345 (1 %) | JP2/JP4 low range (laser diode) | JP2/JP4 high range (QCL) | Amplitude at 20 kHz | Phase delay at 2 kHz |
|---|---|---|---|---|
| 1k | 141 mA | 463 mA | 98 % | 1.3 deg |
| 1.5k | 128 mA | 419 mA | 96 % | 1.7 deg |
| 2.2k | 113 mA | 370 mA | 93 % | 2.2 deg |
| 3.3k | 95 mA | 313 mA | 90 % | 2.8 deg |
| **3.9k (fitted)** | **88 mA** | **289 mA** | **88 %** | **3.1 deg** |
| 5.6k | 72 mA | 237 mA | 84 % | 3.6 deg |
| 8.2k | 56 mA | 185 mA | 81 % | 4.2 deg |
| 12k | 43 mA | 141 mA | 78 % | 4.7 deg |
| 22k | 26 mA | 86 mA | 74 % | 5.2 deg |

The two last columns only count the filter of R345, R6 and C339. The current source adds its own effect, below.

## Use it up to 2 kHz

The current source, which is the one of the original board, resonates between 7 and 10 kHz: C8 with R22 on one side, R21 with the
gate of Q2 on the other. Current really given, compared with the one that the program computes (`../sim/laser.py`):

| Frequency | Laser diode, 100 mA | QCL, 700 mA |
|---|---|---|
| 1 kHz | 1.00 to 1.01 | 1.00 to 1.01 |
| 2 kHz | 1.00 to 1.02 | 1.01 to 1.04 |
| 5 kHz | 1.01 to 1.12 | 1.06 to 1.30 |
| 10 kHz | 0.97 to 1.08 | 1.19 to 1.78 |
| 20 kHz | 0.40 to 0.62 | 0.40 to 1.11 |

The range comes from the capacitance of Q2, which varies from one part to another. **The program does not know this
effect**: between 5 and 15 kHz the peak current may pass the limit that it has checked, and only the hardware limit of the
laser key remains. These values are simulated and must be measured on the first board.

**Harmonics.** A laser diode at 100 mA modulated by 70 mA at 2 kHz has 5 % of harmonics, mostly the second one, which a
detection at twice the frequency reads as gas. It is 0.25 % at 100 Hz, and 0.7 % for a QCL at 700 mA. This is not
corrected yet: a smaller C8 and R21 lower them, but the pair 220 ohm and 330 pF makes the current source oscillate with a
cable of 5 uH and a laser of 1 ohm (simulated). With a diode, prefer a lower frequency or a smaller amplitude: 10 % of the mean
current, which a detection at twice the frequency needs, gives less than 1 % ([limit values](laser_cable_limits.ipynb)).

The program starts the sine wave 0.15 s after the end of a ramp. It first checks the mean current within 1.5 % + 3 mA, which
the sine wave would hide.

Do not go below 1k: R345 also isolates the output of the audio DAC from C339 and from the track.

For another value, with R = 8.2k (low range) or 39k (high range) and resistors in ohms:

```
Rs    = R345 x 3900 / (R345 + 3900)
peak  = 2.97 x 3900 / (R345 + 3900) x 1/(120000 + Rs) / (1/120000 + 1/(120000 + Rs) + 1/R)      in amperes
```

## Limits that R345 does not change

- The peak cannot be larger than the mean current: a laser current never goes below zero, and the sine wave would be cut.
- Mean plus peak must stay under the limit of the laser key, for the program and for the hardware latch.
- The laser supply (SW1) must cover the voltage of the laser at mean plus peak, plus 1 V per ampere for R23.

## How to change it

**The resistor and the program must always change together.** The board cannot measure R345. With a smaller resistor than
the program believes, the laser receives more current than asked, and only the hardware limit of the laser key remains.

1. Unplug the laser and remove the 12 V.
2. In `firmware/laser-smart-core/src/scale.rs`, set `R345_OHMS` to the new value. The test
   `full_scales_match_the_schematic` then fails: give it the two currents of the table.
3. Build and install the program ([how](../../../firmware/laser-smart/README.md#install)).
4. Replace R345 (0805, 1 %), and write its value on the board.
5. On a dummy laser, ask for a modulation of half the scale and check it with an oscilloscope on R23: 1 V is 1 A.
6. Only then plug the real laser.
