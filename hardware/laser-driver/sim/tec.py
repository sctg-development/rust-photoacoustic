"""Simulation of the TEC bridge: does the dead time prevent both transistors of a side from conducting together?

At each edge, the P transistor joins the 12 V to the output while the N one joins it to the ground.  When one has not
finished to turn off before the other turns on, both short the supply for some nanoseconds, 450 000 times per second.
The loss it makes is the best sign of it: this file compares the loss with the one of a very long dead time.

The regulation itself is not simulated: its speed depends on the mass of the laser module, which must be measured.
"""
from concurrent.futures import ProcessPoolExecutor

import numpy as np

import models
from spice import Board, Spice, cross

BOARD = Board()
SUPPLY = 12.0
# Resistance of the output stages of the LTC1693 and their propagation delay, typical values.
DRIVER_OHMS, DRIVER_DELAY = 3.0, 38e-9
# A TEC of a laser is close to 2 ohm.
TEC_OHMS = 2.0


def dead_time(resistor):
    """Dead time of the LTC1923 in seconds, formula of its data sheet."""
    return resistor / 1e3 * 5.75e-9 + 35e-9


def frequency():
    """Frequency of the bridge in hertz.

    The data sheet of the LTC1923 writes kHz for this formula, but its own example, 10k with 330 pF, gives 225 kHz only
    when the result is in hertz.
    """
    return 750e6 / (BOARD.value("R28") / 1e3 * BOARD.value("C28") * 1e12)


def switching(spice, model, sign):
    """Returns (delay, fall time, gate charge) in the test circuit of the data sheets: 20 V, 1 ohm, 3 ohm."""
    name = model.split()[1]
    time, volts, current = spice.run(f"""
{model}
Vdd supply 0 {sign * 20}
Rload supply d 1
Vgate g0 0 pulse(0 {sign * 10} 100n 1n 1n 400n 2u)
Rgate g0 g 3
M1 d g 0 {name}
""", "tran 0.2n 1.2u 0 0.5n", "time", "d", "vgate#branch")
    begin = 501e-9
    low, high = (cross(time, volts * sign, level, after=begin) for level in (2, 18))
    on = time < 500e-9
    return low - begin, high - low, abs(np.trapezoid(current[on], time[on]))


def leg(duty, dead, mismatch, period, gate_ohms):
    """Sources and drivers of both sides of the bridge, for a given share of the time at 12 V on the first one.

    `mismatch` makes the turn-off of the P transistor late and the turn-on of the N one early, the worst combination of
    the two channels of a driver.
    """
    lines = []
    for side, share, first, second in (("a", duty, "Q71", "Q72"), ("b", 1 - duty, "Q81", "Q82")):
        width = share * period
        # Gate of the P transistor: low to conduct.  It conducts from `dead` to `width`.
        lines.append(f"Vp{side} p{side} 0 pulse({SUPPLY} 0 {dead + DRIVER_DELAY} 10n 10n "
                     f"{width - dead + mismatch / 2 - 10e-9} {period})")
        lines.append(f"Vn{side} n{side} 0 pulse({SUPPLY} 0 {DRIVER_DELAY} 10n 10n "
                     f"{width + dead - mismatch / 2 - 10e-9} {period})")
        lines.append(f"Rp{side} p{side} {BOARD.net(first + '.1')} {gate_ohms}")
        lines.append(f"Rn{side} n{side} {BOARD.net(second + '.1')} {gate_ohms}")
        for ref, model in ((first, "aod4185"), (second, "aod4184a")):
            lines.append(f"M{ref} {BOARD.net(ref + '.2')} {BOARD.net(ref + '.1')} {BOARD.net(ref + '.3')} {model}")
    return "\n".join(lines)


def bridge(spice, dead, current=3.0, mismatch=0.0, gate_ohms=DRIVER_OHMS):
    """Runs the bridge at `current` amperes.  Returns (loss, ripple, largest supply current, mean current).

    The loss is that of the four transistors, with the sense resistors R33 and R64 excluded.
    """
    period = 1 / frequency()
    resistance = TEC_OHMS + BOARD.value("R59") + 0.05
    duty = 0.5 + current * resistance / SUPPLY / 2
    n = BOARD.net
    volts = current * TEC_OHMS / 2
    circuit = f"""
{models.AOD4184A}
{models.AOD4185}
Vsupply vin 0 {SUPPLY}
.options method=gear reltol=1e-4 abstol=1e-9
* 5 nH and 5 mohm: the path between the transistors and their own capacitors.
Lsupply vin vi2 5n
Rsupply vi2 {n("Q71.3")} 5m
Rdamp vi2 vin 1
{BOARD.passives("C17 C18 R59 R33 R64")}
* The coils start with their final current: the filter would otherwise ring during the whole simulation.
{BOARD.passives("L2")} ic={current}
{BOARD.passives("L3")} ic={-current}
.ic v({n("C17.1")})={SUPPLY / 2 - volts} v({n("C18.1")})={SUPPLY / 2 + volts} v(vi2)={SUPPLY} v({n("Q71.3")})={SUPPLY}
Rtec {n("R59.2")} {n("C18.1")} {TEC_OHMS}
{leg(duty, dead, mismatch, period, gate_ohms)}
"""
    # Only the last ten periods are kept, once the small error of the starting point has faded.
    time, supply, tec, output, sense = spice.run(
        circuit, f"tran 1n {60 * period} {50 * period} 2n uic", "time", "vsupply#branch", n("R59.2"), n("C18.1"),
        n("R33.1"))
    load = (output - tec) / TEC_OHMS

    def mean(values):
        return np.trapezoid(values, time) / (time[-1] - time[0])

    parallel = 1 / (1 / BOARD.value("R33") + 1 / BOARD.value("R64"))
    # What the TEC and the sense resistors receive; the rest of the supplied power is lost in the transistors.
    given = mean(load ** 2) * (TEC_OHMS + BOARD.value("R59")) + mean(sense ** 2) / parallel
    return mean(-supply) * SUPPLY - given, np.ptp(load), (-supply).max(), mean(load)


def case(settings):
    """Runs one bridge in a process of its own: ngspice cannot run two circuits at the same time in one process."""
    dead, mismatch, ohms = settings
    return bridge(Spice(), dead, mismatch=mismatch, gate_ohms=ohms)


def main():
    """Prints the results; returns False when one of them is outside its limit."""
    spice, good = Spice(), True

    def check(text, ok):
        nonlocal good
        good &= bool(ok)
        print(f"  {'ok  ' if ok else 'BAD '} {text}")

    print("models against the data sheets (typical values)")
    for model, sign, sheet in ((models.AOD4184A, 1, (30, 17, 27)), (models.AOD4185, -1, (55, 30, 42))):
        found = [value * 1e9 for value in switching(spice, model, sign)]
        check(f"{model.split()[1]}: delay {found[0]:.0f} ns ({sheet[0]}), fall {found[1]:.0f} ns ({sheet[1]}), "
              f"charge {found[2]:.0f} nC ({sheet[2]})", all(abs(f / s - 1) < 0.35 for f, s in zip(found, sheet)))

    dead = dead_time(BOARD.value("R28"))
    print(f"bridge: {frequency() / 1e3:.0f} kHz, dead time {dead * 1e9:.0f} ns")
    tries = (60e-9, dead_time(10e3), dead, 220e-9, 300e-9)
    conditions = (("typical", 0.0, 3.0), ("slow gates and 40 ns between the drivers", 40e-9, 6.0))
    with ProcessPoolExecutor(max_workers=5) as pool:
        results = list(pool.map(case, [(tried, *condition[1:]) for condition in conditions for tried in tries]))
    for name, *_ in conditions:
        print(f" {name}")
        group, results = results[:len(tries)], results[len(tries):]
        # At 300 ns both transistors can no longer conduct together: this loss is the normal one.
        reference = group[-1][0]
        for tried, (loss, ripple, peak, load) in zip(tries, group):
            text = (f"{tried * 1e9:4.0f} ns: loss {loss:5.2f} W ({loss - reference:+.2f}), supply peak {peak:5.1f} A, "
                    f"TEC {load:.2f} A, ripple {ripple * 1000:.0f} mA")
            if tried == dead:
                check(text, loss < reference + 0.2 and ripple < 0.05)
            else:
                print("       " + text)
    return good


if __name__ == "__main__":
    raise SystemExit(0 if main() else 1)
