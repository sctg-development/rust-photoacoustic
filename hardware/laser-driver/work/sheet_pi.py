"""Raspberry Pi connector and its 5 V supply.  Used in an analyser; in a laboratory these parts may be left out.

The Raspberry Pi is not a safety device: it asks, the processor of this board decides, and the hardware of the laser key
has the last word.  The analyser therefore stays safe while Linux starts, stops or crashes.

| Pin | GPIO of the Pi | Use |
|---|---|---|
| 2, 4 | | 5 V given to the Pi |
| 8, 10 | 14, 15 | serial link with the processor |
| 11 | 17 | square wave in phase with the modulation, for the synchronous detection |
| 16 | 23 | reset of the processor, when high |
| 18, 22 | 24, 25 | program and debug the processor, on the pins that OpenOCD expects |
| 12, 35, 38, 40 | 18 to 21 | left free on purpose: I2S, for a sound card |

Supply: 5.07 V and 5 A, from the design example of the datasheet of U401.  Only the voltages changed:

- R405 and R406 give 5.07 V instead of 4.96 V, for the voltage lost in the connector: a Pi complains below 4.75 V;
- R401 and R402 start it above 10.1 V and stop it below 8.6 V, like the converter of the laser.

With a Raspberry Pi 5, set `usb_max_current_enable=1` in its configuration: it cannot ask this supply for its power, and
it limits its USB ports without this line.

Warning: never plug a USB supply into the Pi while it is on this board.  Its 5 V would go back through U401 and feed the
12 V side of the board with a wrong voltage.
"""
from schematic import G, Part
from sheets import C0805, R0805, at

C1210 = "Capacitor_SMD:C_1210_3225Metric"
# Signals of the connector: pin, resistor, net, side of its text.
LINKS = ((8, "R411", "PI_TXD", "T"), (10, "R412", "PI_RXD", "B"), (18, "R414", "SWDIO", "B"),
         (22, "R415", "SWCLK", "B"))
SHAPES = {"PI_RXD": "input", "SWDIO": "bidirectional"}
GROUNDS = (6, 9, 14, 20, 25, 30, 34, 39)


def pi_parts():
    """Parts of the page, `{ref: Part}`, numbered from 401."""
    parts = {}

    def add(ref, sym, value, footprint, **fields):
        parts[ref] = Part(ref, sym, value, footprint, fields)

    add("U401", "TPS54531_DDA", "TPS54531",
        "Package_SO:Texas_HTSOP-8-1EP_3.9x4.9mm_P1.27mm_EP2.95x4.9mm_Mask2.4x3.1mm_ThermalVias", MPN="TPS54531DDAR")
    # No footprint in the library for these two coils, as for L211 and L212.
    add("L401", "L", "2.2u 4A", "", MPN="SRP4020TA-2R2M")
    add("L402", "L", "4.7u 13A", "", MPN="SRP1265A-4R7M")
    add("D401", "D_Schottky", "B540C", "Diode_SMD:D_SMC", MPN="B540C-13-F")
    for ref in ("C401", "C402", "C403"):
        add(ref, "C", "10u 50V", C1210, Dielectric="X7R")
    # Its series resistance damps L401 with C402 and C403.  Not to be replaced by a ceramic one.
    add("C404", "C_Polarized", "100u 35V", "Capacitor_SMD:CP_Elec_8x10", MPN="EEEFK1V101P")
    for ref, value in (("C405", "100n"), ("C406", "10n"), ("C407", "100n"), ("C410", "2.2n")):
        add(ref, "C", value, C0805, Dielectric="X7R")
    add("C411", "C", "22p", C0805, Dielectric="C0G")
    for ref in ("C408", "C409"):
        add(ref, "C", "47u 10V", C1210, Dielectric="X7R", MPN="GRM32ER71A476KE15L")
    for ref, value in (("R401", "499k"), ("R402", "66.5k"), ("R403", "37.4k"), ("R405", "10.2k"), ("R406", "1.91k")):
        add(ref, "R", value, R0805, Tolerance="1 %")
    # In each signal: they limit the current when both sides drive the same wire, or when one side has no supply.  The
    # programming signals are the fastest ones, hence their lower value.
    for ref, value in (("R411", "1k"), ("R412", "1k"), ("R413", "1k"), ("R414", "330"), ("R415", "330"), ("R416", "1k"),
                       ("R417", "100k")):
        add(ref, "R", value, R0805, Tolerance="1 %")
    add("Q401", "NMOS_GSD", "AO3400A", "Package_TO_SOT_SMD:SOT-23", MPN="AO3400A")
    # On the solder side or not, the Pi must see its own pin 1: check the numbers on the board before the order.
    add("J401", "RASPBERRY_PI", "RASPBERRY PI", "Connector_PinSocket_2.54mm:PinSocket_2x20_P2.54mm_Vertical")
    return parts


def raspberry(sh):
    """Places and joins the parts: the supply at the top from left to right, the connector below."""

    def place(ref, x, y, rot=0, text="auto"):
        sh.place(ref, *at(x, y), rot=rot, text=text)

    def net(name, pins, *paths):
        """Declares the pins of a net and draws its wires, each one a list of points."""
        sh.wire_net(name, pins.split())
        for points in paths:
            sh.route(name, [at(x, y) for x, y in points])

    sh.note("5 V OF THE RASPBERRY PI", *at(-14, 4), size=2.0)
    place("U401", 86, 30, text=((-12.7, -17.8, "left"), (0, -17.8, "left")))

    # ---------------------------------------------------------------- input
    # U401 takes its current in pulses.  L401 keeps them out of the 12 V of the laser and of the amplifiers.
    place("C401", 0, 25)
    sh.rail("C401.1", "+12V")
    place("L401", 12, 22, 90, text="T")
    net("+12V", "C401.1 L401.1", [(0, 22), (9, 22)])
    for ref, x in (("C402", 20), ("C403", 31), ("C404", 43), ("C405", 56)):
        place(ref, x, 25)
        sh.rail(f"{ref}.2", "GND")
    place("R401", 70, 25, text="L")
    place("R402", 70, 31, text="L")
    net("PI_VIN", "L401.2 C402.1 C403.1 C404.1 C405.1 R401.1 U401.2", [(15, 22), (74, 22)])
    net("PI_EN", "R401.2 R402.1 U401.3", [(70, 28), (74, 28)])
    # The voltage rises in 4 ms, so the capacitors of the Pi do not take a current pulse from the 12 V.
    place("C406", 72, 47, text="L")
    net("PI_SS", "U401.4 C406.1", [(74, 38), (74, 44), (72, 44)])

    # ---------------------------------------------------------------- output
    # The loop C405, U401, D401 carries the fast edges.  On the board it must be the smallest loop of all.
    place("C407", 104, 25)
    place("D401", 114, 31, 270)
    place("L402", 126, 28, 90, text="T")
    net("PI_BOOT", "U401.1 C407.1", [(98, 22), (104, 22)])
    net("PI_SW", "U401.8 C407.2 D401.1 L402.1", [(98, 28), (123, 28)])
    place("C408", 138, 31)
    place("C409", 150, 31)
    place("R405", 166, 31)
    place("R406", 166, 37)
    sh.rail("C408.1", "+5V_PI", flag=True)
    net("+5V_PI", "L402.2 C409.1 R405.1", [(129, 28), (166, 28)])
    net("PI_FB", "R405.2 R406.1 U401.5", [(98, 34), (101, 34), (101, 67), (161, 67), (161, 34), (166, 34)])
    # Values of the datasheet for L402, C408 and C409.  The capacitors of the Pi make the loop slower, not unstable.
    place("C411", 108, 49)
    place("R403", 120, 49)
    place("C410", 120, 56)
    net("PI_COMP", "U401.6 C411.1 R403.1", [(98, 40), (104, 40), (104, 46), (120, 46)])
    net("PI_COMP_RC", "R403.2 C410.1", [(120, 52), (120, 53)])

    # ---------------------------------------------------------------- connector
    sh.note("RASPBERRY PI", *at(100, 73), size=2.0)
    place("J401", 150, 110, text=((-20.3, 51.8, "left"), (-10, 51.8, "left")))
    sh.rail("J401.2", "+5V_PI", length=6 * G, turn=(3, 3 * G))
    net("+5V_PI", "J401.4", [(168, 76), (174, 76), (174, 72)])
    for pin in GROUNDS:
        sh.rail(f"J401.{pin}", "GND")

    def row(pin):
        """Height of a pin: the odd pins are on the left, the even ones on the right, like on the connector."""
        return 72 + 4 * ((pin - 1) // 2)

    for pin, resistor, name, side in LINKS:
        y = row(pin)
        place(resistor, 184, y, 90, text=side)
        # The wire keeps a name of its own on the side of the Pi.
        net(f"PI_PIN{pin}", f"J401.{pin} {resistor}.1", [(168, y), (181, y)])
        sh.port(name, *at(196, y), 2, SHAPES.get(name, "output"))
        net(name, f"{resistor}.2", [(187, y), (196, y)])
    # Reset through a transistor.  With a plain wire, a Pi that is switched off would pull RUN down and stop the processor.
    y = row(16)
    place("R413", 184, y, 90, text="T")
    place("R417", 208, y + 3)
    place("Q401", 218, y, text=((4.5, -1.2, "left"), (4.5, 1.2, "left")))
    net("PI_PIN16", "J401.16 R413.1", [(168, y), (181, y)])
    net("PI_RESET", "R413.2 R417.1 Q401.1", [(187, y), (214, y)])
    sh.port("RUN", *at(228, y - 4), 2, "output")
    net("RUN", "Q401.3", [(220, y - 4), (228, y - 4)])
    y = row(11)
    place("R416", 118, y, 90, text="T")
    net("PI_PIN11", "J401.11 R416.2", [(121, y), (132, y)])
    sh.port("MOD_SYNC", *at(106, y), 0, "input")
    net("MOD_SYNC", "R416.1", [(106, y), (115, y)])
    # Pins 1 and 17 are the 3.3 V made by the Pi: two supplies must never be joined, so they stay free.
    used = {2, 4, 11, 16, *GROUNDS, *(pin for pin, *_ in LINKS)}
    for pin in range(1, 41):
        if pin not in used:
            sh.nc(f"J401.{pin}")
    sh.note("Never plug a USB supply into the Pi while it is on this board", *at(100, 156))

    for pin in ("C401.2", "R402.2", "C406.2", "D401.2", "C408.2", "C409.2", "R406.2", "R417.2", "Q401.2", "C411.2", "C410.2", "U401.7"):
        sh.rail(pin, "GND")
    # The pad under U401 is its heat sink as well as a ground.
    sh.rail("U401.9", "GND")
