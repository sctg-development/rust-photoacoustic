# Test procedure of a board

From a bare board to a board that may receive a real laser. Do the stages in order: each one relies on the previous one.

**Status: never performed**, since no board exists yet (December 2026). The expected values come from the schematic, from
the simulations and from the program. The limits marked (*) are starting values, to be reviewed on the first board.

| Stage | Subject | Power |
|---|---|---|
| 1 | inspection | none |
| 2 | supplies | 12 V, nothing plugged |
| 3 | processor, test key, laser voltage | 12 V |
| 4 | regulation of the laser temperature | dummy TEC |
| 5 | laser current, laser diode range | dummy laser |
| 6 | protections | dummy laser |
| 7 | laser current, QCL range | dummy laser |
| 8 | modulation, microphones | dummy laser |
| 9 | gas cell and 5 V of the Raspberry Pi | dummy loads |
| 10 | a real laser | laser |

## Rules

- **No real laser before stage 10.**
- **Never raise a limit to make a test pass.** All the tests fit inside the limits of the test key, so there is nothing to
  open before and nothing to restore afterwards. A limit opened for a calibration and then forgotten destroys lasers.
- Remove the 12 V before moving a jumper, a switch, a key or a cable, unless the step says otherwise. Wait until D4 is off.
- The heat sinks must be mounted: U4, U36, Q2 and R23 heat within seconds. The tabs of U36 and Q2 are not at ground; the one of U4
  is. For U4: Fischer Elektronik SK 104 25,4 STS, 14 K/W, with an M3 screw and thermal grease, without insulator.
- Stop at the first result out of its limits. Do not adjust a part to hide it: look for the cause.
- Fill the [record sheet](#record-sheet) during the tests, failures included.

## Equipment

| Item | Use |
|---|---|
| laboratory supply, 0 to 15 V, 10 A, with an adjustable current limit | 12 V input |
| two multimeters, one of them with an ammeter of 0.2 % or better up to 1 A | reference of all the currents |
| oscilloscope, 2 channels, 20 MHz or more | modulation, start, trip |
| dummy laser diode: 10 ohm, 5 W | stages 5, 6 and 8 |
| dummy QCL: 15 ohm, 25 W, on a heat sink | stage 7 |
| dummy TEC: 4.7 ohm, 50 W, on a heat sink | stages 4 to 8 |
| 10.0 kohm, 0.1 % resistor, and a 33 kohm one | dummy laser thermistor |
| Peltier module of 1.5 A or more on a heat sink, with a 10 kohm thermistor (beta 3950) glued on its other side | direction and stability of the regulation |
| two resistors of 4.7 ohm, 50 W, on a heat sink | dummy loads of the cell, then load of the 5 V |
| two resistors of 10 kohm, 1 %, and one of 1.2 kohm | dummy thermistors of the cell |
| test key, below | all the stages from 3 on |
| computer with a program that sends the messages of the board | all the stages from 3 on |

The dummy lasers drop about the same voltage as real ones, so that Q2 heats as it will in use. A 1 ohm resistor in place of
a QCL would leave nearly all the power to Q2.

The program of the computer is not written yet. Any program that uses the crate
[`laser-smart-core`](../../../firmware/laser-smart-core) can do the work.
Below, `LaserOn 100 mA` means the message `LaserOn` with this value, and `Status` the answer to that message. The board wants a message at least every 5 seconds while the laser is on: repeat
`Status` every second, except where the step says otherwise.

### Test key

One connector for J211, with R_LAS on a screw terminal so that it can be changed, a link between contacts 6 and 7, a
DS2431 between 9 and 4, and R_TEC = 422k between 10 and 5 (TEC current limited to 1.2 A). Label it "TEST, NEVER WITH A LASER".

| | Content D (diode) | Content Q (QCL) |
|---|---|---|
| `range` | `Low` | `High` |
| `max_mean_ua` / `max_peak_ua` | 250 mA / 300 mA | 600 mA / 700 mA |
| `supply_min_mv` / `supply_max_mv` | 3.3 V / 4.2 V | 11.5 V / 13.0 V |
| `min_mk` / `default_mk` / `max_mk` | 22 / 25 / 28 degrees | 22 / 25 / 28 degrees |
| `thermistor` | 10 kohm at 25 degrees, beta 3950 | the same |
| R_LAS, normal (hardware limit) | 113k (0.331 A) | 30.9k (0.769 A) |
| R_LAS, trip test (hardware limit) | 422k (0.099 A) | 63.4k (0.507 A) |
| JP2, JP4 | 2-3 | 1-2 |
| JP25 | 2-3 (5 V) | 1-2 (15 V) |
| SW1, voltage on J9 | 1 closed, 2 to 4 open: 3.7 V | 1, 3, 4 closed, 2 open: 12.2 V |
| Dummy laser | 10 ohm | 15 ohm |

These two contents pass the check `LaserKey::check` of the program.

### Wiring of the dummy laser

On J6: the dummy laser between 4 (LASER1+) and 7 (LASER1-), with the ammeter in series on the side of contact 4; the 10.0k
resistor between 5 and 6; the dummy TEC between 1 and 10. JP5 stays open.

## 1. Inspection, without power

1. Compare the parts with the schematic: direction of D5, D211, of the polarized capacitors and of the integrated circuits.
2. Clean the area of U12, U11, R34 and R35: flux residues there move the temperature of the laser.
3. Read the value of **R345** on the part. It must be the one of the program (3.9k), see [modulation.md](modulation.md).
4. Measure R23 with four wires: 1.00 ohm +/- 1 %. Write the value down: it explains most of the error of stage 5.
5. Measure the resistance to ground of +12V (J8, 3-4), 5 V (JP5.2), +15 V (JP25.1), 3.3 V (C317) and 5 V of the Raspberry Pi
   (J401.2), once the capacitors are charged by the ohmmeter: none may stay below 20 ohm (*).
6. Remove JP25, put JP2 and JP4 on 2-3, open JP5 and the four switches of SW1. Nothing on J6, J211, J401, J431.

## 2. Supplies

Current limit of the supply: 2 A. The start alone takes up to 1.4 A for some tens of milliseconds.

| Step | Do | Expect |
|---|---|---|
| 2.1 | plug only the USB cable | no light: the USB port does not feed the board |
| 2.2 | unplug it, apply 12.0 V on J7 (3-4 positive, 1-2 ground) | D4 on, D3 off; less than 0.5 A (*) once started |
| 2.3 | measure the voltages of the table below | inside the limits |
| 2.4 | lower the input slowly | J8 is cut between 10.2 V and 9.8 V; it then falls slowly, because of its capacitors |
| 2.5 | raise it slowly to 12.0 V, with a voltmeter on JP25.1 | J8 is back below 10.7 V (*), and JP25.1 goes to 15 V at the same time, not later |
| 2.6 | raise it slowly, **never above 13.8 V** | J8 is cut between 13.2 V and 13.65 V |
| 2.7 | lower it slowly to 12.0 V | J8 comes back before the input is under 12.3 V |
| 2.8 | remove the 12 V, wait for D4, reverse the two wires, 12.0 V with a limit of 0.2 A | J8 at zero, no current, F211 good |

If J8 still follows the input at 13.7 V in step 2.6, stop: the protection does not work, and the drivers of the TEC bridge are
destroyed at 14 V.

| Point | Voltage |
|---|---|
| J8, 3-4 | input voltage, less 0.1 V at most |
| JP5.2 (5 V) | 4.8 V to 5.2 V |
| C317 (3.3 V) | 3.23 V to 3.37 V |
| J451.1 and J452.1 (supply of the microphones, nothing plugged) | 4.7 V to 5.2 V |
| JP25.1 (15 V) | 14.7 V to 15.5 V (*) |
| U41, pin 6 (reference of the laser) | 4.99 V to 5.01 V (*) |
| U11, pin 26 (reference of the TEC) | 2.45 V to 2.55 V (*) |
| J401.2 (Raspberry Pi) | 4.95 V to 5.20 V |

## 3. Processor, test key and laser voltage

1. Install the program ([how](../../../firmware/laser-smart/README.md#install)). D301 must blink slowly, about once every two
   seconds.
2. `Info` gives the version and the commit of the program: write them down. `Key` answers `Missing`.
3. Without a key, `TecOn 25` must be refused with `Key(Missing)`. D3 stays off.
4. Check the test key with an ohmmeter: 1-3 R_LAS, 5-10 R_TEC, 6-7 less than 1 ohm, no contact with ground (2, 4, 8) except
   through the memory. Remove the 12 V, plug the key with R_LAS = 113k, put the 12 V back.
5. `WriteKey` with content D, then `Key`: the answer must be identical. Remove the 12 V for ten seconds and read it again.
6. Laser voltage, on J9, still with nothing on J6. Put JP25 on 1-2 and measure each switch alone, then all together. Remove the
   12 V at each change; the voltage falls slowly, because of C90.

| Closed switches of SW1 | none | 1 | 2 | 3 | 4 | 1, 3, 4 | all |
|---|---|---|---|---|---|---|---|
| J9, +/- 4 % | 3.00 V | 3.71 V | 4.42 V | 5.84 V | 8.68 V | 12.22 V | 13.63 V |

7. For each setting, `laser_supply_mv` of `Status` must agree with J9 within 1 %. Check `input_mv` against J8 and `logic_mv` against
   JP5.2 in the same way.
8. Finish with the settings of content D: JP25 on 2-3, only switch 1 closed, 3.7 V on J9.

## 4. Regulation of the laser temperature

Plug the wiring of the dummy laser **before** the 12 V: U11 keeps a thermistor fault until the 12 V is removed.

### With the dummy TEC

The loop is open here, because the dummy TEC does not heat the 10.0k resistor. A small error therefore grows until
the current limit: this is normal, and it is used in step 4.3.

| Step | Do | Expect |
|---|---|---|
| 4.1 | `TecOn 25` | D3 on; `laser_mk` between 24.8 and 25.2 degrees |
| 4.2 | `TecOn` with the temperature just read | `tec` is `Ready` after about 5 seconds |
| 4.3 | `TecOn 26`, and measure the voltage of R59 | `tec_heats` true, 1.2 A +/- 10 % (*): 0.12 V on R59 |
| 4.4 | compare with `tec_ua` | the same within 5 % (*) |
| 4.5 | wait | fault `Temperature` about two minutes after the order, D3 off |
| 4.6 | `ClearFault`, `TecOn 24` | `tec_heats` false, the sign of the voltage on R59 is reversed |
| 4.7 | `TecOff`, `TecOn 29` | refused with `OutOfRange`: outside the limits of the key |

R59 (0.1 ohm) only serves this comparison: the board measures the current with R33 and R64. The two results are
independent.

### With the Peltier module

Remove the 12 V. Replace the dummy TEC by the Peltier module and the 10.0k resistor by its thermistor: J6.10 (TEC+) on the wire
that **cools** the side of the thermistor when it is positive.

| Step | Do | Expect |
|---|---|---|
| 4.8 | `TecOn 25`, a hand near the 12 V | `laser_mk` goes to 25 degrees. If it moves away, remove the 12 V: the module is reversed |
| 4.9 | wait for `Ready`, then 30 minutes | still `Ready`; `laser_mk` within +/- 0.05 degree |
| 4.10 | `TecOn 23`, then `TecOn 27` | `Ready` again each time in less than one minute (*), without lasting oscillation |

Write down the TEC current once stable. A module chosen for this test needs less than 0.5 A at room temperature. Then
put the dummy TEC and the 10.0k resistor back.

## 5. Laser current, laser diode range

Settings of content D. Obtain `Ready` as in steps 4.1 and 4.2.

1. With the laser still off, the ammeter reads zero and `current_ua` stays under 2 mA.
2. Oscilloscope on R23 (1 V = 1 A), then `LaserOn 100 mA`. The current first stays at 25 mA for 0.1 s: this is the test of
   the jumpers. It then rises by 100 mA per second, without step or overshoot.
3. `laser_mv` must be the voltage measured between J6.4 and J6.7, within 2 % (*).
4. Take one line for each current: 25, 50, 100, 150, 200 and 250 mA. Wait 10 seconds before reading.
5. `LaserOn 251 mA` must be refused with `OutOfRange`, and the current must not change.
6. Leave 250 mA for 30 minutes, then measure the tab of U4, which feeds this laser: about 62 degrees in a room at 25, 80 degrees at
   most (*).
7. `LaserOff`: the ammeter falls to zero.

A `Current` fault here means that *read* is more than 1.5 % + 3 mA away from *asked*: look for a wrong resistor, or for something
that loads the output of U5. Do not raise this limit.

### Verdict

*asked* is the order, *real* the ammeter, *read* `current_ua`.

| | Diode range | QCL range |
|---|---|---|
| *real* against *asked*, without correction | 1.5 % + 1 mA (*) | 1.5 % + 1 mA (*) |
| *read* against *real*, without correction | 1.5 % + 2 mA (*) | 1.5 % + 2 mA (*) |
| distance of each point to the best straight line | **1 mA** | **2 mA** |

For the last line, compute the best straight line through all the points (function `LINEST` or trend line of a spreadsheet) for each
of the two relations:

```
asked = A1 x real + B1        what to ask in order to obtain a current
real  = A2 x read + B2        what a reading really means
```

A1 and A2 must be between 0.985 and 1.015. A slope outside means a wrong resistor, not a board to be corrected.

**The program does not apply these coefficients yet**: it uses the nominal values. Keep them in the record of the board. The first
boards will show if a correction is worth being added to the program.

## 6. Protections

Laser at 100 mA on the 10 ohm dummy, unless written otherwise. After each step: `ClearFault`, check that **the laser stays off**,
then start again. In each case the ammeter must fall to zero, and never go above the value asked before that.

| Step | Provoke | Expect |
|---|---|---|
| 6.1 | send nothing for 6 seconds | `LinkLost`; `tec` keeps running |
| 6.2 | join the 33k resistor across the 10.0k one | `Temperature`, TEC off |
| 6.3 | lower the input to 10.3 V | `InputSupply`, TEC off; come back to 12.0 V |
| 6.4 | hold SW302 (reset) | current at zero and D3 off at once; nothing starts again after the release |
| 6.5 | unplug the USB cable | current at zero after 5 seconds at most |
| 6.6 | pull the key out | current at zero at once, `HardwareTrip` |
| 6.7 | cut the thermistor wire, J6.5 | current at zero, `Thermistor` or `HardwareTrip`. The fault comes back until the 12 V is removed |

These need the 12 V to be removed for the change:

| Step | Change | Expect at `LaserOn 100 mA` |
|---|---|---|
| 6.8 | SW1 all open (3.0 V) | `LaserSupply`, **no current at all** |
| 6.9 | SW1 with only switch 2 closed (4.4 V) | the same |
| 6.10 | JP4 alone on 1-2 | `Current`, never more than 30 mA |
| 6.11 | JP4 back on 2-3, JP2 alone on 1-2 | `Current`, never more than 90 mA |
| 6.12 | JP2 back on 2-3, all settings of content D | starts normally |

**JP2 and JP4 both on the wrong position are not detected**: the two errors cancel. This is why stage 10 checks them by eye.

### Hardware limit

This protection works without the program, so it is tested below the limits of the program: R_LAS = 422k.

1. Start at 70 mA, then add 1 mA at a time with `LaserOn`. The laser must stop with `HardwareTrip` between 86 mA and 112 mA. Write
   the value down.
2. `ClearFault`, start again at 80 mA, or 10 mA below the value just found if it is lower, then `Modulation 1 kHz, 40 mA`. It must
   trip at once: the protection sees the peaks, not the mean value.
3. Record this last trip with the oscilloscope on R23, one shot. The current is cut less than 50 us (*) after it has passed the limit;
   the simulation gives 7 us at the limit of 0.51 A.
4. Put R_LAS = 113k back.

## 7. Laser current, QCL range

Remove the 12 V. Settings of content Q: jumpers, SW1, 15 ohm dummy, R_LAS = 30.9k. Put the 12 V back, `WriteKey` with content Q,
and check 12.2 V on J9 **before** the first `LaserOn`.

1. Do stage 5 again, with 50, 100, 200, 300, 400, 500 and 600 mA. The current stays at 60 mA during the test of the jumpers, and 601 mA must
   be refused.
2. Leave 600 mA for 30 minutes. The current must not drift by more than 1 mA (*). Measure the temperature of U36, Q2 and R23: 80 degrees at
   most (*) on their case.
3. Hardware limit, with R_LAS = 63.4k: from 460 mA, by steps of 1 mA. It must trip between 485 mA and 529 mA.

## 8. Modulation

Back to content D, all its settings and the 10 ohm dummy. `LaserOn 150 mA`, oscilloscope on R23.

1. `Modulation 1 kHz, 44 mA`, which starts 0.15 s after the end of a ramp: a clean sine wave of 88 mV peak to peak, +/- 10 % (*), and the mean value on the ammeter moves by less than 1 mA.
2. Change only the frequency, and write the amplitude relative to the one at 1 kHz.

| Frequency | 100 Hz | 1 kHz | 2 kHz | 5 kHz | 10 kHz | 20 kHz |
|---|---|---|---|---|---|---|
| Expected | 1.00 | 1 | 0.97 to 1.04 (*) | to be recorded | to be recorded | to be recorded |

   Above 2 kHz the simulations only give a range ([modulation.md](modulation.md)): these measurements will replace it. Stay at 44 mA:
   twice this amplitude at the resonance would still be under the hardware limit.
3. Second channel on J401.11: a square wave of the same frequency, without any jump during ten seconds. Write its phase against the
   current at 1 kHz.
4. `Modulation 1 kHz, 0 mA`, `LaserOn 50 mA` then `Modulation 1 kHz, 16 mA`: refused, because the program accepts 30 % of the mean
   current at most. 15 mA is accepted.
5. `LaserOn 150 mA`, `Modulation 2 kHz, 44 mA` during one minute: no `Current` fault. The program compares the mean current more
   closely above 177 Hz, and the noise of a real board was not simulated.
6. `Modulation` with 0 mA: the sine wave stops, the mean current stays.

### Microphones

A 2.4 kohm resistor between contacts 1 and 2 of J451, another on J452. USB cable on a computer that records three channels at
46 875 Hz.

| Step | Action | Expected |
|---|---|---|
| 8.1 | `Microphones`, two seconds after the start | `Running`, gains 40 and 40 (20 dB) |
| 8.2 | record 10 minutes, `Modulation 1 kHz, 44 mA` | no hole, `lost_blocks` does not grow |
| 8.3 | channel 3 of this recording | a square wave at 1 kHz, half of the full scale |
| 8.4 | `SetMicrophones` 64 and 64 (32 dB), recording on | three channels at zero for one or two seconds, then sound again |
| 8.5 | a microphone on J451, speak; then on J452 | channel 1 only, then channel 2 only |
| 8.6 | `LaserOff`, remove the USB cable, plug it again, record | same as 8.3 |

Then do the measurements of [microphones.md](microphones.md#to-measure-on-the-first-board), and write them down.

## 9. Gas cell and 5 V of the Raspberry Pi

### Gas cell

Remove the 12 V. On J431: contacts 1 and 4 joined by a wire, one 4.7 ohm resistor between 2 and 5 (Peltier), the other between 3 and 6 (heating).
On J432: 10k between 1 and 2 (cell), 10k between 3 and 4 (hot side). Set the current limit of the supply to 5 A.

| Step | Do | Expect |
|---|---|---|
| 9.1 | new board: `Cell 30` | refused with `CellSensorsUnknown` |
| 9.2 | `SetCellSensors`, both 10 kohm with beta 3950; remove the 12 V, then `CellSensors` | the same content |
| 9.3 | `Status` | `cell_mk` and `sink_mk` at 25 degrees, +/- 0.5 |
| 9.4 | `Cell 31` | about 12 V on 3-6, zero on 2-5 |
| 9.5 | `Cell 19` | after one second: about 12 V on 2-5, zero on 3-6. **Never both** |
| 9.6 | `Cell 31`, then cut the wire of J432.1 | both at zero, `CellSensor` |
| 9.7 | the same with J432.3 | both at zero, `SinkSensor` |
| 9.8 | `Cell 31`, then join 1.2k across J432 1-2 | both at zero, `CellTooHot` |
| 9.9 | the same across J432 3-4 | both at zero, `SinkTooHot` |
| 9.10 | `Cell 31`, then open the wire 1-4 of J431 | both at zero, without any fault: the thermostat works without the program |
| 9.11 | `Cell 31`, then hold SW302 | both at zero |

The resistors heat up: 30 W each. Before the real cell is used, `SetCellSensors` must receive the models really fitted, and
[gas-cell-safety.md](gas-cell-safety.md) must have been read.

### 5 V of the Raspberry Pi

Never with the Raspberry Pi in place. Load J401 between 2-4 and 6-9 with the two resistors of 4.7 ohm in parallel, 2.1 A: between 4.88 V and
5.26 V, still true after 15 minutes. The case of U401 must stay under 80 degrees (*).

## 10. First start with a real laser

Only with a board that has passed all the stages, and with the key of **this** laser.

| Check | |
|---|---|
| R_LAS and R_TEC of the key, measured with an ohmmeter, agree with the limits of the data sheet | |
| `Key` gives the serial number of this laser, and limits below the hardware ones | |
| JP2 and JP4 are **both** on 2-3 (diode) or **both** on 1-2 (QCL), as the key says. Seen by a second person | |
| JP25 on 2-3 (diode) or 1-2 (QCL) | |
| J9 measured with nothing on J6: the operating voltage of the laser, plus 1 V per ampere, plus 0.5 V (*) | |
| no dummy left on J6, the test key put away | |
| wrist strap, grounded bench, beam blocked, eye protection for this wavelength | |

Then, with the 12 V removed, plug the laser. Regulate its temperature for 10 minutes before the first `LaserOn`, start a little
above its threshold, and raise the current by steps up to the value of its data sheet. No limit has to be opened at any moment.

## Record sheet

Copy this part for each board. Do not keep the records in this repository: they carry serial numbers.

```
Board number: ................  Date: ............  Operator: ....................
Program version / commit: ....................  R345 fitted: ........  R23: ......... ohm
Ammeter used, and date of its last check: ..............................

Stage 2   J8 ...... V   5 V ...... V   3.3 V ...... V   15 V ...... V   U41 ...... V   U11 ...... V   Pi ...... V
          low limit ...... V    high limit ...... V    current without load ...... A
Stage 3   J9: none ......  1 ......  2 ......  3 ......  4 ......  1-3-4 ......  all ......
Stage 4   TEC limit: R59 ...... V   tec_ua ...... A     stable TEC current ...... A   largest error in 30 min ...... K

Stages 5 and 7
  Diode   asked    25    50   100   150   200   250          A1 ........  B1 ........ mA
          real   .....  .....  .....  .....  .....  .....    A2 ........  B2 ........ mA
          read   .....  .....  .....  .....  .....  .....    largest distance to the line ...... mA
  QCL     asked    50   100   200   300   400   500   600    A1 ........  B1 ........ mA
          real   .....  .....  .....  .....  .....  .....  .....   A2 ........  B2 ........ mA
          read   .....  .....  .....  .....  .....  .....  .....   largest distance to the line ...... mA

Stage 6   steps 6.1 to 6.12 good: ......   hardware trip at ...... mA (86 to 112), cut in ...... us
Stage 7   hardware trip at ...... mA (485 to 529)    temperatures: U36 ......  Q2 ......  R23 ......
          U4 (stage 5, 250 mA) ......
Stage 8   amplitude 100 Hz ....  2 kHz ....  5 kHz ....  10 kHz ....  20 kHz ....   phase of J401.11 ...... deg
          microphones: steps 8.1 to 8.6 good: ......   interference of the laser ...... uV   noise A ...... B ...... uV
Stage 9   steps 9.1 to 9.11 good: ......   5 V of the Pi at 2.1 A ...... V

Remarks: ...............................................................................
Accepted / refused: ..............  Signature: ..............
```
