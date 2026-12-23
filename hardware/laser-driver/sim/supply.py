"""Simulation of the 12 V input: does it start gently, and does it save the board from a 24 V supply?

U213 is replaced by what its data sheet says of its gate pin: a small current that opens Q213 and Q214 slowly, a large
one that closes them at once.  The worst values of the data sheet are used, not the typical ones: this circuit only
matters on a bad day.

A supply plugged at 24 V is the easy case: U213 waits 36 ms before it opens the way, and never does.  The hard one is a
supply that fails while the board works, because the way is open.
"""
import sys

import numpy as np

import models
from spice import Board, Spice, cross

BOARD = Board()
# Comparator threshold and its margin, with the two 0.1 % resistors.
THRESHOLD, THRESHOLD_MARGIN = 0.5, 0.017
# Longest time between the fault and the current that closes the transistors, and lowest value of this current.
REACTION, CLOSING = 4e-6, 31e-3
# The LTC1693 drivers of the TEC bridge are destroyed above this voltage.
LIMIT = 14.0
# A 12 V 10 A supply whose regulation fails: what its power stage can give, and the capacitors of its output.
SUPPLY_AMPERES, SUPPLY_FARADS = 25.0, 1000e-6
# Maximum of the AOD4184A.
TRANSISTOR_VOLTS = 40.0
GOOD = True


def check(text, good):
    """Prints a result and remembers a failure for the exit code."""
    global GOOD
    GOOD &= bool(good)
    print(f"  {'ok ' if good else 'BAD'}   {text}")


def limits():
    """Returns the lowest and the highest input voltage accepted, in volts."""
    top, middle, bottom = (BOARD.value(ref) for ref in ("R231", "R232", "R233"))
    total = top + middle + bottom
    return THRESHOLD * total / (middle + bottom), THRESHOLD * total / bottom


def deck(source, load, opening, cut=None):
    """Input stage.  `source` is the line of ngspice that feeds the node s0, `load` the resistance of the board.

    `opening` is the current of the gate pin in amperes.  At the time `cut` it is replaced by the closing current.
    """
    n = BOARD.net
    vin, out, gate, mid = n("U213.1"), n("U213.7"), n("U213.8"), n("Q213.3")
    # The data sheet: the gate stops 8.4 V above the output; closed, it stays at the lower of the input and the output.
    drive = f"-{opening}*0.5*(1+tanh(({out_level(out)}-v({gate}))/0.2))"
    if cut is not None:
        drive = f"time < {cut} ? {drive} : {CLOSING}*tanh((v({gate})-min(v({vin}),v({out})))/0.5)"
    # Two metres of cable.  D5 is drawn as its two junctions, with the 0.5 ohm that gives 35.5 V at its rated current.
    return f"""
{models.AOD4184A}
.model clamp d(bv=26 ibv=1m rs=0.25 is=1e-12)
{source}
Lcable s0 s1 1u
Rcable s1 {vin} 0.05
D5a d5 {vin} clamp
D5b d5 0 clamp
M213 {vin} {n("Q213.1")} {mid} aod4184a
M214 {out} {n("Q214.1")} {mid} aod4184a
Bgate {gate} 0 i={drive}
{BOARD.passives("R235 R236 R237 C226 L6 C57 C60")}
* The resistance of these large capacitors is an assumption, usual for their size.
C58 {out} c58 {BOARD.value("C58")}
R58 c58 0 0.03
C59 {n("C59.1")} c59 {BOARD.value("C59")}
R59 c59 0 0.03
Rload {out} 0 {load}
.options method=gear reltol=1e-3
"""


def out_level(out):
    """Highest gate voltage as a formula of ngspice."""
    return f"v({out})+8.4"


def start(spice):
    """Plugs a 12 V supply on the empty board.

    The gate current is the highest of the data sheet, which gives the highest current in the capacitors.
    """
    n = BOARD.net
    print("start on 12 V")
    for load, name in ((1e6, "nothing connected"), (6.0, "2 A already taken")):
        time, vin, out, amperes = spice.run(deck("Vsupply s0 0 pulse(0 12 1m 10u)", load, 30e-6),
                                            "tran 20u 250m 0 20u uic", "time", n("U213.1"), n("U213.7"),
                                            "vsupply#branch")
        amperes = -amperes
        # Q213 carries the same current with a few millivolts only: the slow part is shared by both, and one takes most.
        power = (vin - out) * amperes
        joules = np.sum(power[1:] * np.diff(time))
        # The first instants only show the 12 V itself rising, in 10 us, in the model of the supply.
        settled = time > 1.2e-3
        peak, heat = amperes[settled].max(), power[settled].max()
        check(f"{name}: {peak:.1f} A at most, 12 V after {cross(time, out, 11.4) * 1e3:.0f} ms, "
              f"{heat:.0f} W then {joules:.2f} J in the transistors", peak < 5 and heat < 25)


def wrong_supply(spice):
    """The supply rises to 24 V as fast as it can while the board works."""
    n = BOARD.net
    highest = limits()[1] * (1 + THRESHOLD_MARGIN)
    print("12 V supply that fails and goes to 24 V")
    begin = 200e-3
    for load, name in ((1.4, "8.6 A"), (1e6, "no load")):
        # The current is limited, so the voltage rises at the speed at which all the capacitors fill.
        source = (f"Vwanted w 0 pwl(0 12 {begin} 12 {begin + 1e-6} 24)\n"
                  f"Bsupply 0 s0 i={SUPPLY_AMPERES}*tanh((v(w)-v(s0))/0.2)\n"
                  f"Csupply s0 cs {SUPPLY_FARADS} ic=12\nRsupply cs 0 0.02")
        names = ("time", n("U213.1"), n("U213.7"), n("Q213.3"))
        # Until U213 reacts both runs are the same: the first one only finds the time of the fault.
        time, vin, *_ = spice.run(deck(source, load, 20e-6), f"tran 0.2u {begin + 3e-3} {begin - 2e-6} 20u uic", *names)
        fault = cross(time, vin, highest, after=begin)
        time, vin, out, mid = spice.run(deck(source, load, 20e-6, fault + REACTION),
                                        f"tran 0.1u {fault + 200e-6} {begin - 2e-6} 20u uic", *names)
        check(f"{name}: {out.max():.2f} V on the board (limit {LIMIT:.0f} V), {vin.max():.0f} V on the input, "
              f"{max(np.abs(vin - mid).max(), np.abs(out - mid).max()):.0f} V across a transistor",
              out.max() < LIMIT and max(np.abs(vin - mid).max(), np.abs(out - mid).max()) < TRANSISTOR_VOLTS)


def main():
    """Runs everything; returns 0 when all the checks pass."""
    low, high = limits()
    # 5 % is the usual tolerance of a 12 V supply; the cable may lose 0.5 V more at full load.
    check(f"accepted: {low:.2f} V to {high:.2f} V", low * (1 + THRESHOLD_MARGIN) < 12 * 0.95 - 0.5
          and high * (1 - THRESHOLD_MARGIN) > 12 * 1.05 and high * (1 + THRESHOLD_MARGIN) < LIMIT)
    spice = Spice()
    start(spice)
    wrong_supply(spice)
    return 0 if GOOD else 1


if __name__ == "__main__":
    sys.exit(main())
