"""Simulation of the laser current source: stability, modulation, start and hardware trip.

The laser is a threshold voltage with a resistance in series, behind the inductance of its cable.  Two are used: a laser
diode (1.2 V, 2 ohm) and a quantum cascade laser (9 V, 3 ohm).

What the results depend on most is the capacitance of Q2, a very large transistor for such a small current.  The data
sheet gives it at 25 V, while Q2 works at 1 to 3 V, where it is several times larger.  It is therefore varied, and the
worst result is the one to keep.
"""
import numpy as np

import models
from spice import Board, Spice, cross

BOARD = Board()
# Range: jumper resistor, laser threshold, laser resistance, supply chosen with SW1, mean current.
LASERS = {"diode": ("R100", 1.2, 2.0, 4.4, 0.10), "QCL": ("R101", 9.0, 3.0, 13.6, 0.70)}
# U23 makes it: 10 uA in R82 give 0.5 V, hence 1 mA in R81 and R83.
AMPLIFIER_SUPPLY = 9.0
# Output of the LTC2641 (U5), which has no amplifier: 6.2 kohm, +/- 20 % (data sheet p. 4).  An ideal source hides what loads it.
DAC_OHMS = 6200
# Gate voltage of Q2 for some currents in amperes: figure 3 of the data sheet of the IRLB3034, 25 V and 25 degrees.
Q2_CURVE = {0.1: 2.01, 1: 2.185, 10: 2.39, 100: 2.70, 250: 3.00}


def deck(laser, mean="", modulation="0", rout=200, pole=6e6, inductance=1e-6, extra="", probe="0",
         reverse=6e-9, **changed):
    """Circuit from the two DACs to the laser.

    `mean` and `modulation` are ngspice sources.  `probe` is a source in series with the inverting input of U57: this
    input takes no current, so the ratio of both sides of the probe is exactly the gain of the loop.  `reverse` is the
    capacitance between drain and gate of Q2 at low voltage, that the data sheet only gives as a curve.
    """
    jumper, threshold, resistance, supply, current = LASERS[laser]
    n = BOARD.net
    # Without another request, the set-point that gives the mean current of this laser.
    if not mean:
        mean = f"dc {current / gain(jumper):.6f}"
    return f"""
{models.OPAMP}
{models.IRLB3034.format(reverse=reverse)}
.model knee d(n=0.1 is=1e-12)
{BOARD.passives("R2 R3 R5 R6 R24 R25 C6 R21 R22 C8 R23 C40 R345 C339 " + jumper, **changed)}
Rjumper {n(jumper + ".1")} {n("JP2.2")} 1m
Vamp {n("U57.5")} 0 {AMPLIFIER_SUPPLY}
XU56 {n("U56.3")} {n("U56.4")} {n("U56.5")} {n("U56.1")} opamp rout={rout} pole={pole}
XU57 {n("U57.3")} inn {n("U57.5")} {n("U57.1")} opamp rout={rout} pole={pole}
Vprobe inn {n("U57.4")} {probe}
Vmean dac 0 {mean}
Rdac dac {n("R2.1")} {DAC_OHMS}
Vmod {n("R345.1")} 0 {modulation}
MQ2 {n("Q2.2")} {n("Q2.1")} {n("Q2.3")} irlb3034
Vlaser laser 0 {supply}
Lcable laser l1 {inductance}
Rlaser l1 l2 {resistance}
Vthreshold l2 l3 {threshold}
Dlaser l3 {n("Q2.2")} knee
{extra}
"""


def gain(jumper):
    """Laser amperes for 1 V of set-point."""
    source = 1 / (1 / BOARD.value("R345") + 1 / BOARD.value("R6"))
    set_point = 1 / BOARD.value("R24")
    return set_point / (set_point + 1 / (BOARD.value("R25") + source) + 1 / BOARD.value(jumper))


def calibration(spice):
    """Compares Q2 with its data sheet.  Returns the largest error of the gate voltage in volts, and the transconductance at 0.1 A.

    The laser uses the lowest part of the curve, where the current follows an exponential law.  A model adjusted at 100 A only
    gives a transconductance three times too large there, and harmonics three times too small.
    """
    gate, current = spice.run(f"""
{models.IRLB3034.format(reverse=6e-9)}
Vdrain d 0 25
Vgate g 0 0
M1 d g 0 irlb3034
""", "dc vgate 1.5 4 0.002", "g", "vdrain#branch")
    gate, current = np.real(gate), -np.real(current)
    error = max(abs(np.interp(np.log(amperes), np.log(np.maximum(current, 1e-12)), gate) - volts)
                for amperes, volts in Q2_CURVE.items())
    return error, np.interp(0.1, current, np.gradient(current, gate))


def accuracy(spice, laser):
    """Returns the mean current divided by the one that the program computes, for the output resistance of the DAC."""
    volts, = spice.run(deck(laser), "op", BOARD.net("R23.1"))
    return np.real(volts[0]) / BOARD.value("R23") / LASERS[laser][4]


def stability(spice, laser, **options):
    """Returns (bandwidth in Hz, phase margin in degrees, gain margin in dB) of the current regulator."""
    frequency, inverting, feedback = spice.run(deck(laser, probe="dc 0 ac 1", **options), "ac dec 100 10 30meg",
                                               "frequency", "inn", BOARD.net("U57.4"))
    loop = -feedback / inverting
    frequency = np.real(frequency)
    phase = np.degrees(np.unwrap(np.angle(loop)))
    magnitude = 20 * np.log10(np.abs(loop))
    # The last crossing counts: a loop may come back above 1.
    unity = np.flatnonzero(magnitude > 0)[-1]
    inverted = np.flatnonzero(phase < -180)
    return frequency[unity], 180 + phase[unity], -magnitude[inverted[0]] if len(inverted) else np.inf


def modulation(spice, laser, frequency, peak=0.0, **changed):
    """Returns (peak current, harmonic distortion) for a sine wave of `peak` volts at the audio DAC."""
    peak = peak or 2.1 * np.sqrt(2)
    # Two periods to settle and four to measure.
    periods = 6
    time, volts = spice.run(deck(laser, modulation=f"sin(0 {peak} {frequency})", **changed),
                            f"tran {1 / frequency / 500} {periods / frequency} 0 {1 / frequency / 500}",
                            "time", BOARD.net("R23.1"))
    # Whole periods only, after the start: otherwise the transform sees harmonics that do not exist.
    grid = np.arange(2 * 512, periods * 512) / 512 / frequency
    spectrum = np.abs(np.fft.rfft(np.interp(grid, time, volts))) / len(grid) * 2
    # The transform holds `periods - 2` periods, so the sine wave falls exactly on this line and its multiples.
    tones = spectrum[(periods - 2) * np.arange(1, 8)] / BOARD.value("R23")
    return tones[0], np.sqrt(np.sum(tones[1:] ** 2)) / tones[0]


def response(spice, laser, **options):
    """Returns the frequencies and the laser current for a small modulation, 1 being the current at 10 Hz.

    A value above 1 is a current larger than the one that the program computes.
    """
    frequency, volts = spice.run(deck(laser, modulation="dc 0 ac 1", **options), "ac dec 200 10 200k",
                                 "frequency", BOARD.net("R23.1"))
    return np.real(frequency), np.abs(volts) / np.abs(volts[0])


def start(spice, laser, duration):
    """Returns the overshoot of a ramp of `duration` seconds from no current to the mean current, as a fraction."""
    jumper, *_, current = LASERS[laser]
    level = current / gain(jumper)
    # 2000 points on the ramp, but never finer than 200 ns: the loop has nothing faster, and the run would last minutes.
    step = max(200e-9, duration / 2000)
    _, volts = spice.run(deck(laser, mean=f"pulse(0 {level} 50u {duration} 100n 1 2)"),
                         f"tran {step} {duration + 2e-3} 0 {step}", "time", BOARD.net("R23.1"))
    return volts.max() / volts[-1] - 1


def trip(spice, laser, limit, gate_threshold=2.1, must_trip=True):
    """The set-point DAC jumps to its maximum by mistake: how far does the current go above the limit of the key?

    Returns (peak current, time above the limit in seconds).  U221 and U222 are replaced by their delay, 1.5 us in all:
    the LM393 is slow when its input passes the threshold by a few millivolts.  With `must_trip` false, a limit that the
    current never reaches is accepted: the peak is then the one of the regulator alone, and the time is 0.
    """
    jumper, *_, current = LASERS[laser]
    n = BOARD.net
    extra = f"""
{models.BS170.format(vto=gate_threshold)}
.model bat54 d(is=2e-7 n=1.05 rs=2 cjo=10p)
{BOARD.passives("R7 R8 R228 C227")}
Voff {n("R7.1")} 0 0
Mq3 {n("Q3.1")} {n("Q3.2")} {n("Q3.3")} bs170
Dd212 {n("D212.2")} {n("D212.1")} bat54
* The latch: once the current has passed the limit it stays set, as the real one.  The delay line starts from the source
* and not from the memory (hold): its 1 kohm would halve the memory, and the latch would open again by itself.
* The first 20 us keep it open: ngspice may otherwise start with a latch already set, which is also a stable state.
Bset set 0 v=v({n("R228.2")}) > {limit} ? 1 : 0
Bhold hold0 0 v=(time > 20u && (v(set) > 0.5 || v(hold) > 0.5)) ? 1 : 0
Rhold hold0 hold 1k
Chold hold 0 10p
Tdelay hold0 0 late 0 z0=1k td=1.5u
Rlate late 0 1k
Block {n("D212.2")}x 0 v=v(late) > 0.25 ? 5 : 0
Rlock {n("D212.2")}x {n("D212.2")} 50
"""
    level = current / gain(jumper)
    # 5 V is the reference of the DAC: no error of the program can ask for more.
    time, volts = spice.run(deck(laser, mean=f"pulse({level} 5 50u 100n 100n 1 2)", extra=extra),
                            "tran 20n 400u 0 50n", "time", n("R23.1"))
    # Both crossings are read on the voltage of R23, 1 ohm: volts and amperes have the same number.
    above = cross(time, volts, limit)
    if above is None and not must_trip:
        return volts.max(), 0.0
    if above is None:
        raise RuntimeError("the current never passed the limit: this test proves nothing")
    below = cross(time, volts, limit, rising=False, after=above + 1e-6)
    return volts.max(), (below or np.inf) - above


def main():
    """Prints the results; returns False when one of them is outside its limit."""
    spice, good = Spice(), True

    def check(text, ok):
        nonlocal good
        good &= bool(ok)
        print(f"  {'ok  ' if ok else 'BAD '} {text}")

    # The model of the transistor first: every other number depends on it.
    error, slope = calibration(spice)
    check(f"model of Q2: {error * 1000:.0f} mV from its data sheet, {slope:.2f} A/V at 0.1 A for 1.28 on the curve",
          error < 0.03 and 1.1 < slope < 1.45)
    for laser in LASERS:
        print(f"{laser}, {LASERS[laser][4] * 1000:.0f} mA")
        ratio = accuracy(spice, laser)
        check(f"mean current: {(ratio - 1) * 100:+.2f} % from the one asked", abs(ratio - 1) < 0.01)
        # The assumptions of the model and the cable are varied together: the answer must not depend on them.
        cases = [stability(spice, laser, rout=rout, pole=pole, inductance=inductance)
                 for rout in (50, 200, 500) for pole in (4e6, 10e6) for inductance in (0.1e-6, 5e-6)]
        check(f"bandwidth {min(c[0] for c in cases) / 1e3:.0f} to {max(c[0] for c in cases) / 1e3:.0f} kHz, "
              f"phase margin {min(c[1] for c in cases):.0f} degrees, gain margin {min(c[2] for c in cases):.0f} dB",
              min(c[1] for c in cases) > 45 and min(c[2] for c in cases) > 10)
        check(f"ramp of 10 ms: overshoot {start(spice, laser, 10e-3) * 100:.2f} %", start(spice, laser, 10e-3) < 0.01)
        print(f"       for comparison, a sudden step: overshoot {start(spice, laser, 1e-7) * 100:.0f} %")
        # Same variation as above, on the part that makes the resonance.
        curves = [response(spice, laser, reverse=reverse) for reverse in (2e-9, 4e-9, 6e-9, 9e-9)]
        for wanted in (1_000, 2_000, 5_000, 10_000, 20_000):
            values = [np.interp(wanted, *curve) for curve in curves]
            text = f"current at {wanted:6d} Hz: {min(values):.2f} to {max(values):.2f} of the computed one"
            if wanted <= 2_000:
                check(text, max(values) < 1.05 and min(values) > 0.95)
            else:
                print("       " + text)
        # Printed and not judged: it is above 10 kHz, where the board is not meant to work.
        tops = [(curve[1].max(), curve[0][curve[1].argmax()]) for curve in curves]
        print(f"       resonance: up to {max(tops)[0]:.2f} at {max(tops)[1] / 1000:.0f} kHz")
        # Above 2 kHz nothing is judged: the manual tells not to work there.
        # 30 % of the mean current, the most that the program accepts (MAX_DEPTH_PERCENT), or 90 % of the scale of the DAC.
        for wanted in (100, 2_000):
            peak = min(0.3 * LASERS[laser][4], 0.9 * 2.97 * modulation(spice, laser, 100, 0.3)[0] / 0.3)
            volts = 0.3 * peak / modulation(spice, laser, 100, 0.3)[0]
            peak, distortion = modulation(spice, laser, wanted, volts)
            check(f"modulation {wanted:5d} Hz: {peak * 1000:5.1f} mA peak, distortion {distortion * 100:.2f} %",
                  distortion < 0.03)
    print("DAC at its maximum by mistake, limit of the key 0.51 A (QCL range)")
    # The threshold of a BS170 is only guaranteed between these two extremes.
    for threshold in (0.8, 2.1, 3.0):
        peak, duration = trip(spice, "QCL-low", 0.51, threshold)
        check(f"Q3 threshold {threshold} V: peak {peak * 1000:.0f} mA, above the limit during {duration * 1e6:.1f} us",
              duration < 50e-6)
    print("R345: peak current at 1 kHz and full scale")
    # Same values as the table of ../doc/modulation.md, which was computed by hand: each one checks the other.
    for ohms in (1000, 2200, 3900, 8200, 22000):
        # A small sine wave, scaled afterwards: at full scale it would be larger than the mean current, and cut.
        values = [modulation(spice, name, 1000, 0.3, R345=ohms)[0] / 0.3 * 2.1 * np.sqrt(2)
                  for name in ("diode", "QCL")]
        print(f"       {ohms:6d} ohm: {values[0] * 1000:5.0f} mA low range, {values[1] * 1000:5.0f} mA high range")
    return good


# For the trip: a QCL that works well under the limit, so that the jump is large.
LASERS["QCL-low"] = ("R101", 9.0, 3.0, 13.6, 0.30)

if __name__ == "__main__":
    raise SystemExit(0 if main() else 1)
