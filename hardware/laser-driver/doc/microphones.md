# Microphones

J451 and J452 receive the two electret microphones of the gas cell. U451 converts them with the clocks of the
modulation DAC, so that the light and the sound have the same time base. `../work/sheet_microphones.py` explains the
circuit.

**Status:** drawn, never tested. The program of the board reads U451 and shows the microphones as a USB sound card, see
[Sound card](../../../firmware/laser-driver/README.md#sound-card).

Datasheets: [converter](../../doc/resources/PCM1865-Datasheet.pdf), [microphone](../../doc/resources/EM172-Datasheet.pdf).

## Cable

| Contact | Wire |
|---|---|
| 1 | signal of the microphone |
| 2 | ground of the microphone, which is also its case |
| 3 | screen, connected on the side of the board only |

Use a twisted pair with a screen, away from the cables of the laser and of the Peltier module. Do not join contacts 2
and 3 in the cable: the current of the screen would then flow in the measurement.

If both microphones are exchanged, the measurement changes sign: the phase of the lock-in must be set again.

## Which microphones

Two-wire electret microphones that work with 3.9 kohm on 5 V and take 0.6 mA at most. For another one, change these
parts for both microphones:

| Part | Rule |
|---|---|
| R453, R459 | load given by the datasheet of the microphone |
| R456, R462 | output impedance of the microphone, so that both inputs of U451 see the same one |

## Gain

Set by the order `SetMicrophones`, in half decibels; 20 dB at each start of the board.

Computed for 40 mV/Pa, with differential inputs. A sound above full scale is cut and the measurement is refused.

| Gain of U451 | Full scale at the input | Loudest sound |
|---|---|---|
| 0 dB | 4.2 V | above the limit of the microphone (122 dB SPL) |
| 12 dB | 1.05 V | 26 Pa, 122 dB SPL |
| 20 dB | 420 mV | 10 Pa, 114 dB SPL |
| 32 dB | 105 mV | 2.6 Pa, 102 dB SPL |

Two microphones of the same model may differ by 6 dB (+/- 3 dB each). U451 has one gain for each, in steps of 0.5 dB;
the rest must be corrected by the program that subtracts them.

## To measure on the first board

1. **Interference of the laser.** Replace each microphone by a 2.4 kohm resistor, switch the laser on with its normal
   modulation, and read the lock-in. This value adds to every measurement and no average removes it. It must be well
   below the signal of the smallest concentration wanted. If it is not, move U451 and its parts to a small board near
   the microphones.
2. **Noise.** The same, laser off: about 3 to 5 uV at the input with a gain of 32 dB, over the audio band.
3. **Sample rate.** U451 runs at 46 875 Hz. Its datasheet lists 48 kHz: check that it locks on DAC_BCK, at the lowest
   and highest temperatures too.
