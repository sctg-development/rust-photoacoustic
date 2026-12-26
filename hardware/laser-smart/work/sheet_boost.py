"""15 V supply of the laser, made from the single 12 V input of the board.  See sheets.py for how a sheet is written.

Why it exists: some lasers need 12 V across their pins, and U36, the relays, Q2 and R23 need 2 to 3 V more.  The
original board had one supply for everything.  Raising it to 15 V would destroy the gate drivers of the TEC (13.2 V
maximum), so only the laser gets the higher voltage.  Nothing of this sheet exists on the original board: the parity
check says nothing about it, and it must be checked against the datasheet of U211.

Design values, from the equations of this datasheet, for 1.5 A at the output:

| Input | Duty cycle | Input current | Peak in L211 |
|---|---|---|---|
| 10.0 V | 36 % | 2.5 A | 2.8 A |
| 11.4 V | 27 % | 2.2 A | 2.5 A |
| 12.6 V | 19 % | 2.0 A | 2.2 A |

U211 can switch at least 5.25 A, which leaves a margin of almost two.

Noise: the laser current must be free of anything near the modulation frequency, a few kHz.  The converter works at
600 kHz, far above.  Its ripple is reduced three times: C215 to C217, then the filter L212 with C220 (about 50 dB at
600 kHz), then the regulator U36 with L9 and C90.  At light load some converters skip cycles, which gives noise in the
audio band.  The 10 mA that R137 always draws put this one about at that limit, and any useful laser current is far
above it: do not reduce the current of R137.

What this supply does not do: a boost converter cannot cut its output.  When U211 is off, 12 V still go through L211 and
D211.  The laser is switched off by the relays RL2 and RL3, never by this sheet.
"""
from schematic import G, Part
from sheets import C0805, R0805, at

C1210 = "Capacitor_SMD:C_1210_3225Metric"


def boost_parts():
    """Parts of the laser converter, `{ref: Part}`.  They are numbered from 211, away from the original references."""
    parts = {}

    def add(ref, sym, value, footprint, **fields):
        parts[ref] = Part(ref, sym, value, footprint, fields)

    # The package with visible leads, not the QFN: it can be inspected and replaced by hand.
    add("U211", "TPS55340_PWP", "TPS55340",
        "laser_smart:Texas_HTSSOP-14_Vias0.3mm", MPN="TPS55340PWPR")
    # Its saturation current is above the highest current limit of U211 (7.75 A): it survives a short circuit.
    add("L211", "L", "10u 10A", "laser_smart:L_Bourns_SRP1265A", MPN="SRP1265A-100M")
    add("L212", "L", "2.2u 4A", "laser_smart:L_Bourns_SRP4020TA", MPN="SRP4020TA-2R2M")
    # 40 V for 15 V: the ringing of the switch node adds several volts.
    add("D211", "D_Schottky", "B540C", "Diode_SMD:D_SMC", MPN="B540C-13-F")
    # 50 V parts on purpose: a ceramic capacitor loses a large part of its value close to its rated voltage.
    for ref in ("C211", "C212", "C215", "C216", "C217", "C220"):
        add(ref, "C", "10u 50V", C1210, Dielectric="X7R")
    for ref, value in (("C213", "100n"), ("C214", "47n"), ("C218", "1u")):
        add(ref, "C", value, C0805, Dielectric="X7R")
    add("C219", "C", "100p", C0805, Dielectric="C0G")
    # Electrolytic because of its series resistance: it damps the resonance of L212 with C220.  Not to be replaced by a
    # ceramic one, however large.
    add("C221", "C_Polarized", "100u 35V", "Capacitor_SMD:CP_Elec_8x10", MPN="EEEFK1V101P")
    for ref, value in (("R211", "62k"), ("R212", "10k"), ("R213", "78.7k"), ("R214", "113k"), ("R215", "10k"),
                       ("R216", "1.5k")):
        add(ref, "R", value, R0805, Tolerance="1 %")
    return parts


def boost(sh):
    """Places and joins the parts: the power goes from left to right on one line, the settings are below."""

    def place(ref, x, y, rot=0, text="auto"):
        sh.place(ref, *at(x, y), rot=rot, text=text)

    def net(name, pins, *paths):
        """Declares the pins of a net and draws its wires, each one a list of points."""
        sh.wire_net(name, pins.split())
        for points in paths:
            sh.route(name, [at(x, y) for x, y in points])

    sh.note("LASER SUPPLY: 12 V TO 15 V CONVERTER", *at(-14, -10), size=2.0)
    place("U211", 90, 50, text=((-12.7, -20.4, "left"), (0, -20.4, "left")))

    # ---------------------------------------------------------------- power line
    # The loop U211, D211, C215 carries the fast edges.  On the board it must be the smallest loop of all.
    place("L211", 90, 20, 90, text="T")
    place("D211", 120, 20, 180, text="T")
    place("L212", 182, 20, 90, text="T")
    for ref, x in (("C211", 14), ("C212", 28), ("C213", 42), ("C215", 146), ("C216", 158), ("C217", 170),
                   ("C220", 196), ("C221", 208)):
        place(ref, x, 28)
        sh.rail(f"{ref}.2", "GND")
    sh.rail("C211.1", "+12V", length=9 * G)
    net("+12V", "C212.1 C213.1 R211.1 U211.3 L211.1", [(14, 20), (87, 20)], [(28, 20), (28, 25)], [(42, 20), (42, 25)],
        [(60, 20), (60, 32)], [(72, 20), (72, 40), (78, 40)])
    net("LAS_SW", "L211.2 D211.2 U211.1 U211.2", [(93, 20), (117, 20)], [(106, 20), (106, 42), (102, 42)],
        [(102, 40), (106, 40)])
    net("LAS_BOOST", "D211.1 R214.1 C215.1 C216.1 C217.1 L212.1", [(123, 20), (179, 20)], [(134, 20), (134, 33)],
        [(146, 20), (146, 25)], [(158, 20), (158, 25)], [(170, 20), (170, 25)])
    sh.rail("C221.1", "+15V_LASER", length=9 * G, flag=True)
    net("+15V_LASER", "L212.2 C220.1", [(185, 20), (208, 20)], [(196, 20), (196, 25)])

    # ---------------------------------------------------------------- settings of U211
    # Start at 7.8 V, stop at 6.7 V (typical).  The enable threshold of U211 varies much from one part to another (0.90 to
    # 1.30 V when rising): the start lies between 6.4 V and 9.73 V, resistors included.  The highest value must stay below
    # 9.82 V, the lowest input that U213 accepts, otherwise some boards would have no 15 V and no message: with the first
    # value, 82k, the worst part needed 12.4 V.  62k is the largest E24 value that respects this.
    # The lowest stop, 5.3 V, is above the 2.9 V that U211 needs, and at 1.5 A the coil then peaks at 4.7 A, under the
    # 5.25 A limit.  The weak supplies are the work of U213, which cuts the whole board below 10 V.
    place("R211", 60, 35)
    place("R212", 60, 54)
    net("LAS_EN", "R211.2 R212.1 U211.4", [(60, 38), (60, 51)], [(60, 46), (78, 46)])
    # The output rises in about 15 ms instead of hitting C90 at full current.
    place("C214", 68, 62)
    net("LAS_SS", "U211.5 C214.1", [(78, 51), (68, 51), (68, 59)])
    place("R213", 76, 74, text="L")
    net("LAS_FREQ", "U211.10 R213.1", [(78, 56), (76, 56), (76, 71)])
    # 1.229 V x (1 + 113 / 10) = 15.1 V.
    place("R214", 134, 36)
    place("R215", 134, 60)
    net("LAS_FB", "R214.2 R215.1 U211.9", [(134, 39), (134, 57)], [(102, 52), (134, 52)])
    # Values chosen with ../sim/converters.py, from 10 V to 13.4 V, from 0.01 A to 1.5 A, and with ceramic capacitors at
    # half their value.  C218 is large for the light loads (laser off): there the converter becomes slow, and with 220n
    # its voltage would swing for a long time after each change.  A larger R216 would take the margin of the high loads.
    place("R216", 112, 68)
    place("C218", 112, 80)
    place("C219", 122, 68)
    net("LAS_COMP", "U211.8 R216.1 C219.1", [(102, 58), (112, 58), (112, 65)], [(112, 58), (122, 58), (122, 65)])
    net("LAS_COMP_RC", "R216.2 C218.1", [(112, 71), (112, 77)])
    # SYNC is not used, and the datasheet asks to ground pin 11 even though it is not connected inside.
    # Power ground and signal ground meet under U211 only, at its thermal pad.
    sh.rail("U211.12", "GND", length=6 * G)
    net("GND", "U211.6 U211.11 U211.7 U211.13 U211.14 U211.15", [(81, 66), (81, 69), (99, 69), (99, 66)],
        *[[(x, 66), (x, 69)] for x in (84, 87, 90, 93, 96)])
    for pin in ("R212.2", "C214.2", "R213.2", "R215.2", "C218.2", "C219.2"):
        sh.rail(pin, "GND")
    sh.note("15.1 V, 1.5 A, 600 kHz\n"
            "Starts at 7.8 V, stops at 6.7 V (typical); 9.7 V at most: below 10 V, U213 cuts the board\n"
            "The output stays at 12 V when U211 is off: the relays switch the laser off, not this converter\n"
            "C221 damps L212 and C220: keep an electrolytic capacitor", *at(146, 56))
