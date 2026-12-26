"""Checks of the two switching converters: U211 (15 V of the laser) and U401 (5 V of the Raspberry Pi).

The model is first compared with the measurements printed in the data sheets, then used on the values of this board.
See switching.py for the model itself.
"""
import math
import sys
from concurrent.futures import ProcessPoolExecutor

import numpy as np

from spice import Board
from switching import Boost, Buck, loop, margins

VALUE = Board().value
# A ceramic capacitor loses value with its voltage, its temperature and its age: everything must also work at half.
AGED = 0.5
# What the input protection accepts, see supply.py.
LOWEST, HIGHEST = 10.0, 13.4
# Slope inside U401, in A/s.  The data sheet does not give it, but gives the gain and the phase that it makes: see
# `calibration`.
RAMP = 4.5e6
# Usual limits for a stable supply: 45 degrees, 8 dB.
PHASE, GAIN = 45, 8
# With the laser off, U211 only feeds the 10 mA of R137.  Less margin is accepted there: nobody uses the 15 V then, and
# the model is 25 degrees too pessimistic, see `calibration`.
IDLE, PHASE_IDLE = 0.01, 35
# A Raspberry Pi complains below 4.75 V.  Upwards, 5.25 V is the limit for a lasting voltage, 5.5 V the one of the USB
# standard, which holds for a short peak.
PI_LOW, PI_HIGH = 4.75, 5.5
# Capacitors on the 5 V of a Raspberry Pi: an estimate, so the board is also checked without them.
PI_FARADS = 300e-6


def boost(supply, aged=1.0, **changed):
    """U211 with the values of the net list; `aged` multiplies the ceramic capacitors."""
    return Boost(supply, coil=VALUE("L211"),
                 first=aged * sum(VALUE(ref) for ref in ("C215", "C216", "C217")),
                 top=VALUE("R214"), bottom=VALUE("R215"), comp_r=VALUE("R216"), comp_c=VALUE("C218"),
                 comp_fast=VALUE("C219"), freq_r=VALUE("R213"), filter_coil=VALUE("L212"),
                 filter_c=aged * VALUE("C220"), bulk=VALUE("C221"), soft=VALUE("C214"), **changed)


def buck(supply, aged=1.0, board=0.0, **changed):
    """U401 with the values of the net list; `board` is the capacitance of the Raspberry Pi."""
    return Buck(supply, coil=VALUE("L402"), first=aged * (VALUE("C408") + VALUE("C409")), top=VALUE("R405"),
                bottom=VALUE("R406"), comp_r=VALUE("R403"), comp_c=VALUE("C410"), comp_fast=VALUE("C411"),
                filter_coil=VALUE("L401"), filter_c=aged * (VALUE("C402") + VALUE("C403")), bulk=VALUE("C404"),
                board=board, soft=VALUE("C406"), ramp=RAMP, **changed)


def calibration():
    """Design examples of the data sheets, whose loops were measured by the manufacturer.

    U211 is expected to be pessimistic: the real converter has 20 to 30 degrees more than the model.  U401 is only
    correct because RAMP was chosen for it, but one number gives both the gain and the phase.
    """
    example = Boost(15, 10e-6, 10.2e-6, 187e3, 10e3, 2550, 0.1e-6, 100e-12, 78.7e3)
    cross, margin, _ = margins(*loop(example, 0.8, np.geomspace(500, 100e3, 20), resistive=True)[:2])
    yield (f"U211, example of 24 V: crosses 0 dB at {cross / 1e3:.0f} kHz (measured: 20), {margin:.0f} degrees "
           f"(measured: about 70)", 14e3 < cross < 28e3 and 30 < margin < 75)
    example = Buck(12, 4.7e-6, 94e-6, 10.2e3, 1.96e3, 37.4e3, 2.2e-9, 22e-12, ramp=RAMP)
    _, _, stage = loop(example, 5, [20e3], size=1e-3, resistive=True)
    gain, phase = 20 * math.log10(abs(stage[0])), math.degrees(np.angle(stage[0]))
    yield (f"U401, example of 5 V at 20 kHz: {gain:.1f} dB (measured: 5.1), {phase:.0f} degrees (measured: -100)",
           abs(gain - 5.1) < 1 and abs(phase + 100) < 10)


def stability(kind, supply, aged, amperes, board):
    """Margins of one converter in one condition."""
    if kind == "U211":
        # The highest gain of its amplifier is the worst case at full load.
        converter = boost(supply, aged, gm=440e-6 if amperes > 0.3 else 360e-6)
        # With little current the output only falls slowly: the loop is ten times slower and needs a longer measurement.
        # Measured too early, the margin looks 10 degrees worse than it is.
        slow = amperes < 0.3
        tones = np.geomspace(50, 4e3, 14) if slow else np.geomspace(300, 150e3, 24)
        result = loop(converter, amperes, tones, size=4e-4,
                      settle=(70e-3 if amperes < 0.05 else 20e-3) if slow else 7e-3, window=20e-3 if slow else 3.5e-3)
    else:
        result = loop(buck(supply, aged, board), amperes, np.geomspace(500, 150e3, 24), size=3e-4)
    cross, phase, gain = margins(*result[:2])
    text = "" if math.isinf(gain) else f", {gain:.0f} dB"
    needed = PHASE_IDLE if amperes == IDLE else PHASE
    yield (f"{kind}, {supply} V, {amperes} A, capacitors {aged:.0%}{', with a Pi' if board else ''}: "
           f"{cross / 1e3:.1f} kHz, {phase:.0f} degrees{text}", phase > needed and gain > GAIN)


def start(kind):
    """Output voltage and coil current when the converter is enabled."""
    if kind == "U211":
        # The relays of the laser are open: only the 10 mA of R137.
        trace = boost(12, gm=360e-6).run(40e-3, lambda t, v: 0.01, start=True)
        goal, allowed = 1.229 * (1 + VALUE("R214") / VALUE("R215")), 3.0
    else:
        trace = buck(12, board=PI_FARADS).run(8e-3, lambda t, v: v / 5.0, start=True)
        goal, allowed = 0.8 * (1 + VALUE("R405") / VALUE("R406")), 5.0
    high, peak = max(trace.high), max(trace.peak)
    ready = trace.time[int(np.argmax(np.array(trace.out) > 0.97 * goal))]
    yield (f"{kind}, start: ready after {ready * 1e3:.0f} ms, {high:.2f} V at most for {goal:.2f} V, "
           f"{peak:.1f} A in the coil", high < 1.05 * goal and peak < allowed)


def step(kind):
    """Sudden change of the load, in both directions, with aged capacitors.

    Both are harder than the real use: the program changes the laser current slowly, and the 5 V is only loaded when a
    Raspberry Pi is there, with its own capacitors.
    """
    if kind == "U211":
        small, large, wait, converter = 0.03, 1.5, 25e-3, boost(12, AGED)
        # U36 needs 14 V for the laser of the highest voltage; D211 and the capacitors accept much more than 17 V.
        low, high = 14.0, 17.0
    else:
        small, large, wait, converter = 1.0, 4.0, 4e-3, buck(12, AGED, PI_FARADS)
        low, high = PI_LOW, PI_HIGH
    trace = converter.run(3 * wait, lambda t, v: large if wait < t < 2 * wait else small)
    after = np.array(trace.time) > 0.8 * wait
    lowest, highest = np.array(trace.low)[after].min(), np.array(trace.high)[after].max()
    yield (f"{kind}, {small} A to {large} A and back: {lowest:.2f} V to {highest:.2f} V "
           f"({low} to {high})", low < lowest and highest < high)


def modulation():
    """15 V while the current of a laser is modulated at 2 kHz, at the largest amplitude of the board."""
    trace = boost(12, AGED).run(14e-3, lambda t, v: 0.7 + 0.29 * math.sin(2 * math.pi * 2000 * t))
    out = np.array(trace.out)[np.array(trace.time) > 10e-3]
    ripple = (np.array(trace.high) - np.array(trace.low))[-50:].mean()
    yield (f"U211, laser modulated by 290 mA at 2 kHz: 15 V moves by {np.ptp(out) * 500:.0f} mV peak, "
           f"ripple at 587 kHz {ripple * 1000:.0f} mV", out.min() > 14.0 and ripple < 0.02)


def heat():
    """Temperature of U401, with the formulas and the thermal resistance of its data sheet (55 degrees/W)."""
    good = True
    texts = []
    for amperes in (3, 4, 5):
        # 0.12 ohm: the typical 0.08 ohm, hot.  50 degrees is the air inside a closed analyser.
        watts = (amperes ** 2 * 0.12 * 5.07 / 12 + 0.5e-9 * 12 ** 2 * amperes * 570e3 + 22.8e-9 * 570e3 + 0.11e-3 * 12)
        texts.append(f"{amperes} A: +{55 * watts:.0f}")
        good &= amperes != 3 or 50 + 55 * watts < 125
    yield "U401, heating in degrees, " + ", ".join(texts), good


def results(job):
    """Runs one check in a process of its own: returns the list of its results."""
    function, arguments = job
    return list(function(*arguments))


def main():
    """Runs every check in parallel, prints them in order; returns 0 when all of them pass."""
    loads = [("U211", supply, aged, amperes, 0.0) for supply, aged in ((LOWEST, AGED), (LOWEST, 1.0), (HIGHEST, AGED))
             for amperes in (0.03, 0.1, 0.5, 1.5)]
    loads += [("U211", LOWEST, aged, IDLE, 0.0) for aged in (AGED, 1.0)]
    loads += [("U401", supply, aged, 4.0, board) for supply in (LOWEST, HIGHEST) for aged in (AGED, 1.0)
              for board in (0.0, PI_FARADS)]
    jobs = [(calibration, ())] + [(stability, load) for load in loads]
    jobs += [(start, ("U211",)), (start, ("U401",)), (step, ("U211",)), (step, ("U401",)),
             (modulation, ()), (heat, ())]
    passed = True
    with ProcessPoolExecutor(max_workers=6) as pool:
        for found in pool.map(results, jobs):
            for text, good in found:
                passed &= bool(good)
                print(f"  {'ok ' if good else 'BAD'}   {text}", flush=True)
    return 0 if passed else 1


if __name__ == "__main__":
    sys.exit(main())
