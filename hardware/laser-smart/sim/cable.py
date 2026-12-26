"""How long may the cable of the laser be, and how deep may a diode be modulated?

The cable is a coil in series with the laser, inside the loop that regulates the current. `laser.py` checks a few cases; here the
parts, the temperature and the laser are drawn at random inside their limits, for several cables and several values of R21 and C8.

    python3 cable.py        writes cable_limits.json, read by ../doc/laser_cable_limits.ipynb      about 1 minute

Nothing here is measured. The lasers are described by three numbers, not by a model of their maker.
"""
import itertools
import json
import multiprocessing
import pathlib
import random

import numpy as np

import laser
import models
from spice import Spice

# (R21 in ohms, C8 in farads).  The first pair is the one of the board, the second one was there before.
PAIRS = ((1000, 470e-12), (1000, 1e-9), (470, 470e-12), (220, 470e-12), (220, 330e-12))
INDUCTANCES = (0.5e-6, 1e-6, 1.5e-6, 2e-6, 3e-6, 5e-6)
CORNERS = 200

# Same layout as laser.LASERS: jumper, threshold (V), resistance (ohm), supply (V), current (A).
# 1582 nm: 2.5 V at most for 300 mA (data sheet), 60 % of 250 mA leaves room for the modulation under the limit of the key.  2004 nm: 100 mA (data sheet), voltage not published, hence assumed.
DIODES = {"2004 nm": ("R100", 1.2, 4.0, 4.4, 0.10), "1582 nm": ("R100", 1.2, 4.3, 4.4, 0.25)}

# What changes from one board, one day or one laser to another.  The data sheets give few guaranteed limits: the ranges of the
# amplifier (gain-bandwidth product, second pole, output resistance) are assumptions, wide on purpose.
SPREAD = {
    "reverse": (2e-9, 6e-9, 9e-9),                              # drain-gate capacitance of Q2
    "cgs": (7.5, 9.4, 11.3),                                    # gate-source capacitance of Q2, nF
    "channel": ((2.44, 0.135), (2.415, 0.15), (1.95, 0.25)),    # threshold and slope of Q2: cold, 25 degrees, 175 degrees
    "gbw": (1.5, 3, 6),                                         # MHz
    "pole": (4e6, 10e6),
    "rout": (50, 500),
    "R21": (0.99, 1.01), "R22": (0.99, 1.01), "R23": (0.99, 1.01), "C8": (0.95, 1.05),
    "C40": (0.5, 1.0, 1.1),                                     # a ceramic capacitor loses value under voltage
}
TYPICAL = {"reverse": 6e-9, "cgs": 9.4, "channel": (2.415, 0.15), "gbw": 1.5, "pole": 4e6, "rout": 200,
           "R21": 1, "R22": 1, "R23": 1, "C8": 1, "C40": 1}
COLD, HOT = SPREAD["channel"][0], SPREAD["channel"][2]
Q2_TEXT, AMPLIFIER_TEXT = models.IRLB3034, models.OPAMP


def replaced(text, old, new):
    """Changes one parameter of a model.  Fails when it is not there: the corner would silently be the typical case."""
    if text.count(old) != 1:
        raise ValueError(f"{old} is not once in the model")
    return text.replace(old, new)


def options(corner, r21, c8, inductance):
    """Applies a corner to the models, and returns the arguments that `laser.deck` needs for the rest of it."""
    threshold, slope = corner["channel"]
    text = replaced(Q2_TEXT, "vto=2.415", f"vto={threshold}")
    text = replaced(text, "ksubthres=0.15", f"ksubthres={slope}")
    models.IRLB3034 = replaced(text, "cgs=9.4n", f"cgs={corner['cgs']}n")
    models.OPAMP = replaced(AMPLIFIER_TEXT, "18.85e-3", f"{18.85e-3 * corner['gbw'] / 3}")
    value = laser.BOARD.value
    return {"rout": corner["rout"], "pole": corner["pole"], "reverse": corner["reverse"], "inductance": inductance,
            "R21": r21 * corner["R21"], "C8": c8 * corner["C8"], "R22": value("R22") * corner["R22"],
            "R23": value("R23") * corner["R23"], "C40": value("C40") * corner["C40"]}


def loads():
    """Adds to `laser.LASERS` every laser that the supply can feed, from 10 to 900 mA, and returns their names."""
    names = []
    for kind, jumper, threshold, supply, resistances, currents in (
            ("diode", "R100", 1.2, 4.4, (0.5, 2, 5), (0.01, 0.025, 0.1, 0.25)),
            ("QCL", "R101", 9.0, 13.6, (1, 3, 5), (0.03, 0.06, 0.3, 0.7, 0.9))):
        for resistance, current in itertools.product(resistances, currents):
            # Q2 needs some volts to regulate.  Without them the loop is open and its stability means nothing.
            if supply - threshold - current * (resistance + laser.BOARD.value("R23")) > 0.4:
                name = f"{kind} {resistance} ohm {current} A"
                laser.LASERS[name] = (jumper, threshold, resistance, supply, current)
                names.append(name)
    return names


def is_stable(spice, name, **arguments):
    """Returns (stable, smallest distance to oscillation) from the Nyquist criterion.

    A phase margin is not enough here: with a long cable the gain comes back above 1 at a second frequency.  The curve of
    1 + loop gain must not turn around zero, and its smallest length says how close it comes (1 is comfortable, 0 oscillates).
    """
    _, inverting, feedback = spice.run(laser.deck(name, probe="dc 0 ac 1", **arguments), "ac dec 60 10 100meg",
                                       "frequency", "inn", laser.BOARD.net("U57.4"))
    distance = 1 - feedback / inverting
    # At 10 Hz the gain is real and large, at 100 MHz it is zero: without a turn both ends have the same angle.
    angle = np.unwrap(np.angle(distance))
    return bool(abs(angle[-1]) < np.pi / 2), float(np.abs(distance).min())


def stability(job):
    """One pair and one cable: number of unstable corners, smallest distance, highest resonance."""
    (r21, c8), inductance = job
    spice, names = Spice(), loads()
    # Same draw for every job, so that two cables or two pairs are compared on the same boards.
    draw, results = random.Random(11), []
    for _ in range(CORNERS):
        name, corner = draw.choice(names), {key: draw.choice(values) for key, values in SPREAD.items()}
        arguments = options(corner, r21, c8, inductance)
        stable, distance = is_stable(spice, name, **arguments)
        resonance = float(laser.response(spice, name, **arguments)[1].max())
        results.append((stable, distance, resonance))
    return {"r21": r21, "c8": c8, "inductance": inductance, "corners": len(results),
            "unstable": sum(not stable for stable, _, _ in results),
            "distance": min(distance for _, distance, _ in results),
            "resonance": max(resonance for *_, resonance in results)}


def harmonics(job):
    """One pair, one diode: harmonics in percent for several depths and frequencies, Q2 cold and hot, cable of 1 uH."""
    (r21, c8), diode = job
    spice, rows = Spice(), []
    laser.LASERS.update(DIODES)
    for current, share, frequency in itertools.product((0.6, 1.0), (0.1, 0.3, 0.5), (100, 1000, 2000)):
        *start, nominal = DIODES[diode]
        mean = current * nominal
        laser.LASERS["studied"] = (*start, mean)
        # The program stops at 30 %; 50 % shows why.  88 mA is the full scale of the modulation on the low range: no program can ask for more.
        peak, row = min(share * mean, 0.079), {}
        for label, channel in (("cold", COLD), ("hot", HOT)):
            worst = 0
            for reverse in (2e-9, 9e-9):
                arguments = options({**TYPICAL, "channel": channel, "reverse": reverse}, r21, c8, 1e-6)
                # A small sine wave gives the scale: volts of the audio DAC for the wanted current.
                scale = laser.modulation(spice, "studied", 100, 0.05, **arguments)[0] / 0.05
                worst = max(worst, laser.modulation(spice, "studied", frequency, peak / scale, **arguments)[1])
            row[label] = 100 * float(worst)
        rows.append({"r21": r21, "c8": c8, "diode": diode, "mean": mean, "peak": peak, "frequency": frequency, **row})
    return rows


def overshoot(job):
    """Highest current when the set-point DAC jumps to its maximum: (pair, capacitor, diode, current before, threshold).

    The capacitor would stand between pin 3 of U56 and ground.  It is not on the board (0 here).  A jump that starts from a
    low current is faster when it passes the threshold, so the current before the fault matters.
    """
    (r21, c8), capacitor, diode, before, threshold_current = job
    spice, peaks, deck = Spice(), [], laser.deck
    *model, _ = DIODES[diode]
    laser.LASERS["studied"] = (*model, before)
    added = f"\nCset {laser.BOARD.net('U56.3')} 0 {capacitor}" if capacitor else ""
    # The two guaranteed ends of the threshold of Q3, and the ends of Q2.
    for threshold, channel, reverse in itertools.product((0.8, 3.0), (COLD, HOT), (2e-9, 9e-9)):
        arguments = options({**TYPICAL, "channel": channel, "reverse": reverse}, r21, c8, 1e-6)
        # `laser.trip` calls `deck` itself and takes no part value: the corner is added on its way.
        laser.deck = lambda name, mean="", extra="", **_: deck(name, mean=mean, extra=extra + added, **arguments)
        peaks.append(float(laser.trip(spice, "studied", threshold_current, threshold, must_trip=False)[0]))
    laser.deck = deck
    return {"r21": r21, "c8": c8, "capacitor": capacitor, "diode": diode, "before": before, "threshold": threshold_current,
            "peak": max(peaks)}


def main():
    """Runs everything, one process per case, and writes the result file."""
    # ngspice stops without a message when it is started twice in a process: each case gets a new one.
    with multiprocessing.get_context("spawn").Pool(8, maxtasksperchild=1) as pool:
        first = pool.map_async(stability, list(itertools.product(PAIRS, INDUCTANCES)), chunksize=1)
        second = pool.map_async(harmonics, list(itertools.product(PAIRS, DIODES)), chunksize=1)
        faults = [(*case, "2004 nm", 0.1, 0.12) for case in itertools.product(PAIRS, (0, 10e-9, 100e-9))]
        # The 1582 nm diode is destroyed above 350 mA.  Limits of the key from 220 to 280 mA, each at the top of its
        # tolerance of 5 %: this is the threshold that the worst board really has.
        # Without the capacitor only: with it, the current is still rising at the end of the time simulated.
        faults += [(PAIRS[0], 0, "1582 nm", before, 1.05 * limit) for limit in (0.22, 0.23, 0.24, 0.26, 0.28)
                   for before in (0.02, 0.10)]
        third = pool.map_async(overshoot, faults, chunksize=1)
        results = {"stability": first.get(), "harmonics": sum(second.get(), []), "overshoot": third.get()}
    # Highest steady current of the low range: set-point DAC at its 5 V reference.  The modulation comes on top of it.
    results["low_range_maximum"] = 5 * laser.gain("R100")
    pathlib.Path(__file__).with_name("cable_limits.json").write_text(json.dumps(results, indent=1) + "\n")
    for row in results["stability"]:
        print("{r21:5} ohm {c8:.2e} F  cable {inductance:.1e} H: {unstable} unstable of {corners}, distance {distance:.2f}, "
              "resonance {resonance:.1f}".format(**row))
    for row in results["overshoot"]:
        print("{r21:5} ohm {c8:.2e} F  {diode}, {before:.2f} A before, threshold {threshold:.3f} A, set-point capacitor "
              "{capacitor:.0e} F: {peak:.3f} A".format(**row))
    # The board as it is must be stable with every cable studied: this is the only criterion that decides the exit code.
    return all(row["unstable"] == 0 for row in results["stability"] if (row["r21"], row["c8"]) == PAIRS[0])


if __name__ == "__main__":
    raise SystemExit(0 if main() else 1)
