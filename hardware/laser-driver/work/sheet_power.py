"""Power input, TEC relay, 5 V supply and laser connector (page 1 of the original).  See sheets.py for the method.

What changed from the original page:

- J3 and J5 went to the acquisition boards.  The processor is now on this board, so their signals stay inside it;
- F211 protects the input.  With a reversed supply, D5 conducts and F211 blows: nothing else sees the reversed voltage;
- RL1 has a current equivalent, with another pin order (see ../parity/rules.toml).

The TEC relay is also a safety device: it feeds the relays of the laser.  Without the TEC supply there is no laser,
because a laser that is not cooled is destroyed in seconds.
"""
from schematic import G, Part
from sheets import C0805, R0805, TO220, at

# Four contacts of 4.2 mm pitch, two for each pole: the cables of the original board fit.
MPC4 = "Connector_Molex:Molex_Mini-Fit_Jr_5566-04A_2x02_P4.20mm_Vertical"


def power_parts():
    """Parts of the page, `{ref: Part}`: values of the original, except those listed in rules.toml."""
    parts = {}

    def add(ref, sym, value, footprint, **fields):
        parts[ref] = Part(ref, sym, value, footprint, fields)

    add("J7", "Conn_4", "12 V INPUT", MPC4)
    add("J8", "Conn_4", "12 V OUTPUT", MPC4)
    # Everything at its maximum takes 8.6 A: laser 1.7, its TEC 1.5, gas cell 2.5, Raspberry Pi 2.4, the rest 0.5.  In normal
    # use it is about 6 A.  The current that fills the 2200 uF is not checked: look at it at first power-up.
    # A mini car fuse in its holder: found everywhere, and changed without a soldering iron.
    add("F211", "Fuse", "10A", "Fuse:Fuseholder_Blade_Mini_Keystone_3568", MPN="3568 + mini blade fuse 10 A")
    add("D5", "TVS", "SMBJ15A", "Diode_SMD:D_SMB", MPN="SMBJ15A")
    add("D2", "D_Schottky", "1N5819", "Diode_SMD:D_SOD-123", MPN="1N5819HW-7-F")
    for ref in ("D3", "D4"):
        add(ref, "LED", "LED", "LED_SMD:LED_0805_2012Metric")
    for ref in ("C58", "C59", "C4"):
        add(ref, "C_Polarized", "2200u", "Capacitor_THT:CP_Radial_D16.0mm_P7.50mm")
    for ref in ("C5", "C12", "C57", "C60"):
        add(ref, "C", "100n", C0805)
    # Keeps the current pulses of the TEC bridge out of the 12 V of the laser and of the amplifiers.
    # Same value as the original toroid (100 uH, 5 A), but surface mounted and shielded.
    add("L6", "L", "100u", "Inductor_SMD:L_Bourns_SRP1770TA_16.9x16.9mm", MPN="SRP1770TA-101M")
    add("RL1", "G5LE", "G5LE-1 DC12", "Relay_THT:Relay_SPDT_Omron-G5LE-1", MPN="G5LE-1 DC12")
    add("Q1", "BS170", "BS170", "Package_TO_SOT_THT:TO-92_Inline", MPN="BS170")
    # Its tab is on ground, so it can be screwed to the housing without insulation, unlike U36 and Q2.
    add("U4", "L7805", "L7805CV", TO220, MPN="L7805CV")
    for ref, value, tolerance in (("R45", "1k", "1 %"), ("R46", "10k", "1 %"), ("R61", "140", "1 %"),
                                  ("R65", "600", "1 %"), ("R4", "20k", "1 %"), ("R73", "20k", "1 %"),
                                  ("R69", "15k", "0.1 %"), ("R70", "10k", "0.1 %"), ("R71", "15k", "0.1 %"),
                                  ("R72", "10k", "0.1 %")):
        add(ref, "R", value, R0805, Tolerance=tolerance)
    # Same contacts as the original, so that the existing laser cables can be used and tested on the new board.
    add("J6", "Conn_10", "LASER", "Connector_PinHeader_2.54mm:PinHeader_1x10_P2.54mm_Vertical")
    add("JP5", "Jumper_2", "RTD SUPPLY", "Connector_PinHeader_2.54mm:PinHeader_1x02_P2.54mm_Vertical")
    return parts


def power(sh):
    """Places and joins the parts, in the arrangement of the original page."""

    def place(ref, x, y, rot=0, text="auto", **options):
        sh.place(ref, *at(x, y), rot=rot, text=text, **options)

    def net(name, pins, *paths):
        """Declares the pins of a net and draws its wires, each one a list of points."""
        sh.wire_net(name, pins.split())
        for points in paths:
            sh.route(name, [at(x, y) for x, y in points])

    def port(name, x, y, out, shape):
        sh.port(name, *at(x, y), out, shape)

    def frame(title, x0, y0, x1, y1):
        sh.frame(*at(x0, y0), *at(x1, y1))
        sh.note(title, *at(x0 + 2, y0 + 1.5), size=2.0)

    # ---------------------------------------------------------------- 12 V input and TEC relay
    frame("12 V INPUT AND TEC SUPPLY", -18, -12, 142, 70)
    place("J7", -8, 26, mirror=True, text=((2.5, 8.2, "right"), (2.5, 10.4, "right")))
    sh.rail("J7.1", "GND", length=2 * G, turn=(3, 2 * G))
    net("GND", "J7.2", [(-4, 26), (-2, 26), (-2, 24)])
    place("F211", 9, 20, 90, text="T")
    net("12V_IN", "J7.3 J7.4 F211.1", [(-4, 28), (0, 28), (0, 20), (6, 20)], [(-4, 30), (0, 30), (0, 28)])
    # D5 absorbs the surges of the cable.  It lets up to 24 V pass for a moment: it does not replace a good 12 V supply.
    place("D5", 20, 27, 270)
    place("C57", 32, 27)
    place("C58", 42, 27)
    place("L6", 57, 20, 90, text="T")
    place("C59", 66, 27)
    place("C60", 78, 27)
    sh.rail("C57.1", "+12V", length=10 * G, flag=True)
    net("+12V", "F211.2 D5.1 C58.1 L6.1", [(12, 20), (54, 20)], [(20, 20), (20, 24)], [(42, 20), (42, 24)])
    place("RL1", 104, 32, text=((11.5, -7, "left"), (11.5, -4.6, "left")))
    # K of D2 on the 12 V side: it carries the current of the coil when Q1 opens, else Q1 would be destroyed.
    place("D2", 92, 32, 270, text="L")
    net("12V_REL_CELL", "L6.2 C59.1 C60.1 D2.1 RL1.5 RL1.3", [(60, 20), (110, 20), (110, 26)], [(66, 20), (66, 24)],
        [(78, 20), (78, 24)], [(92, 20), (92, 29)], [(100, 20), (100, 26)])
    # At rest the relay joins the TEC supply to ground: the capacitors are empty at once and the laser relays open.
    sh.rail("RL1.4", "GND", length=G)
    place("Q1", 98, 48, text="R")
    net("TEC_COIL", "RL1.2 D2.2 Q1.1", [(100, 38), (100, 44)], [(100, 40), (92, 40), (92, 35)])
    place("R45", 78, 48, 90)
    # R46 keeps the relay open while the processor starts.
    place("R46", 87, 55)
    port("ON/OFF_TEC", 72, 48, 0, "input")
    net("ON/OFF_TEC", "R45.1", [(72, 48), (75, 48)])
    net("TEC_GATE", "R45.2 R46.1 Q1.2", [(81, 48), (94, 48)], [(87, 48), (87, 52)])
    # D3 is on when the TEC has its supply, hence when the laser can be switched on.
    place("R65", 126, 49)
    place("D3", 126, 59, 90, text="R")
    sh.rail("R65.1", "+12V_PUIS_TEC1", length=10 * G, flag=True)
    net("+12V_PUIS_TEC1", "RL1.1 R65.1", [(108, 38), (108, 42), (126, 42)])
    net("LED_TEC", "R65.2 D3.2", [(126, 52), (126, 56)])

    # ---------------------------------------------------------------- 5 V
    frame("5 V", -18, 73, 90, 118)
    # A linear regulator on purpose, although it wastes 7 V: this 5 V feeds the DACs and the analog circuits, and the
    # laser itself when it is a diode (up to 0.3 A, so 2 W in U4, plus 0.7 W for
    # the processor and the converters: it needs the heat sink).  The Raspberry Pi must have
    # another supply, its current would overheat U4 and its noise would reach the laser.
    place("C12", 4, 95)
    place("U4", 22, 88, text=((-6, -7.6, "left"), (0, -7.6, "left")))
    sh.rail("C12.1", "+12V", length=8 * G)
    net("+12V", "U4.1", [(4, 88), (16, 88)])
    place("C5", 38, 95)
    place("C4", 50, 95)
    place("R61", 66, 95)
    place("D4", 66, 105, 90, text="R")
    sh.rail("R61.1", "VCC", length=8 * G)
    net("VCC", "U4.3 C5.1 C4.1", [(28, 88), (66, 88)], [(38, 88), (38, 92)], [(50, 88), (50, 92)])
    net("LED_5V", "R61.2 D4.2", [(66, 98), (66, 102)])

    # ---------------------------------------------------------------- second connector, for the other loads
    frame("12 V FOR THE OTHER BOARDS", 93, 73, 142, 118)
    # After the fuse: J8 is protected too, but its load counts in the 10 A.
    place("J8", 122, 94)
    sh.rail("J8.1", "GND", length=4 * G, turn=(3, 2 * G))
    net("GND", "J8.2", [(118, 94), (114, 94), (114, 92)])
    sh.rail("J8.4", "+12V", length=4 * G, turn=(1, 2 * G))
    net("+12V", "J8.3", [(118, 96), (114, 96), (114, 98)])

    # ---------------------------------------------------------------- levels for the processor
    frame("LEVELS FOR THE PROCESSOR", 145, -12, 270, 70)
    # With the 10k pull-ups of the TEC page, these resistors give 3.3 V: the processor does not accept 5 V.
    for name, ref, x in (("FAULT_TEC", "R4", 176), ("H/C_TEC", "R73", 216)):
        place(ref, x, 13)
        port(name, x - 6, 4, 0, "input")
        net(name, f"{ref}.1", [(x - 6, 4), (x, 4), (x, 10)])
    # Voltage of the laser, read on both wires.  A laser that ages or a broken wire shows here first.
    for name, upper, lower, out, x in (("LASER1+", "R69", "R70", "V_LASER+", 176), ("LASER1-", "R71", "R72", "V_LASER-", 216)):
        place(upper, x, 39)
        place(lower, x, 51)
        port(name, x - 6, 32, 0, "input")
        net(name, f"{upper}.1", [(x - 6, 32), (x, 32), (x, 36)])
        port(out, x + 6, 45, 2, "output")
        net(out, f"{upper}.2 {lower}.1", [(x, 42), (x, 48)], [(x, 45), (x + 6, 45)])
    sh.note("x 0.4: 13.6 V gives 5.4 V, to be divided again before the ADC", *at(160, 62))

    # ---------------------------------------------------------------- laser connector
    frame("LASER CONNECTOR", 145, 73, 270, 130)
    # Contact 6 is the ground of the thermistor.  No other current may use this wire, or it would shift the temperature.
    place("J6", 224, 98, text=((-2, -16.4, "left"), (-2, -14.2, "left")))
    for name, pin, y, shape in (("TEC-", 1, 90, "input"), ("LASER1+", 4, 96, "input"), ("THERMISTOR", 5, 98, "output"),
                                ("LASER1-", 7, 102, "input"), ("TEC+", 10, 108, "input")):
        # The laser wires are already on this page: "#2" keeps both pieces apart, joined by their label.
        name += "#2" if name.startswith("LASER") else ""
        port(name, 200, y, 0, shape)
        net(name, f"J6.{pin}", [(200, y), (220, y)])
    sh.rail("J6.6", "GND", length=4 * G)
    for pin in (2, 3, 8):
        sh.nc(f"J6.{pin}")
    place("JP5", 176, 106, 180)
    sh.rail("JP5.2", "VCC")
    net("RTD_SUPPLY", "JP5.1 J6.9", [(180, 106), (220, 106)])
    sh.note("Pinout of the HHL laser housings.\n"
            "Cut pin 2: the cable has a plug there, so it cannot be reversed.\n"
            "JP5 open for a laser: only an RTD adapter needs 5 V on pin 9.", *at(150, 118))

    for pin in ("D5.2", "C57.2", "C58.2", "C59.2", "C60.2", "R46.2", "Q1.3", "D3.1", "C12.2", "U4.2", "C5.2", "C4.2",
                "D4.1", "R4.2", "R73.2", "R70.2", "R72.2"):
        sh.rail(pin, "GND", flag=pin == "C58.2")
