"""Content of the sheets of the laser driver: parts, placement, connections and forced wire paths.

The sheets follow the original drawing (same split, same place for each part, same references and same net names), so
that a person can check them side by side, part by part.  Coordinates are in grid cells of 1.27 mm, x to the right and
y down; `at` adds the margins of the page.

The laser stage reproduces a circuit that is proven on real lasers.  Do not "improve" it here: a change belongs in the
rules of ../parity, with its reason, and only after a test on a dummy load.

Each sheet is made of two functions: `..._parts` lists the components, `...` places and joins them.  In the second one:

- `place` puts a part, `path` forces a wire through given points, `sh.port` draws a label that joins the sheets, and
  `sh.rail` draws a supply symbol on a pin;
- `sh.wire_net` declares which pins belong to a net.  It is the reference: a pin that no path reaches is joined by the
  automatic router, and a pin that is declared nowhere stops the build.  A path alone never connects anything;
- wires are nearly all forced, because the drawing must be read by a person.  The router only completes them.

To add a sheet: write both functions, add them to SHEETS in build.py, add the original references to `[only]` in
../parity/rules.toml, build, then run the parity check and look at the PDF.  The check does not see an ugly drawing.
"""
from schematic import G, Part

# Margins of the drawing in cells: they centre it on an A3 page, clear of the title block.
X0, Y0 = 30, 26

R0805 = "Resistor_SMD:R_0805_2012Metric"
C0805 = "Capacitor_SMD:C_0805_2012Metric"
SOT23_5 = "Package_TO_SOT_SMD:SOT-23-5"
TO220 = "Package_TO_SOT_THT:TO-220-3_Vertical"
HEADER3 = "Connector_PinHeader_2.54mm:PinHeader_1x03_P2.54mm_Vertical"


def at(x, y):
    """Grid cells of the drawing -> mm on the sheet.

    Every pin must fall on the grid: KiCad connects a wire to a pin only when both coordinates are equal, and a pin
    that is half a cell away looks connected on the screen but is not.
    """
    return (X0 + x) * G, (Y0 + y) * G


def current_source_parts():
    """Parts of the laser current source, `{ref: Part}`.

    Values come from the original bill of materials, which gives the tolerances that the drawing omits.  Where both
    disagree (R24 and R25: 120k or 100k) the drawing is followed, and ../parity reports the disagreement at each run.
    """
    parts = {}

    def add(ref, sym, value, footprint, mpn="", tolerance=""):
        fields = {k: v for k, v in (("MPN", mpn), ("Tolerance", tolerance)) if v}
        parts[ref] = Part(ref, sym, value, footprint, fields)

    # Set-point chain and current sense: the accuracy and the drift of the laser current depend on them.
    for ref, value, tol in (("R24", "120k", "0.1 %"), ("R100", "8.2k", "0.1 %"),
                            ("R101", "39k", "0.05 %"), ("R1", "82k", "0.05 %"), ("R108", "4.7k", "0.1 %"),
                            ("R109", "18k", "0.1 %")):
        add(ref, "R", value, R0805, tolerance=tol)
    # R5 loads the output of the DAC U5, which has no amplifier: 6.2 kohm, +/- 20 %.  With the original 120k the laser current
    # was 4.9 % too low; 10M leaves 0.06 %.  Its tolerance no longer matters.
    for ref, value in (("R5", "10M"), ("R25", "120k"), ("R6", "3.9k"), ("R2", "10k"), ("R3", "10k"), ("R7", "1k"), ("R8", "10k"),
                       ("R21", "1k"), ("R22", "10k"), ("R12", "10k")):
        add(ref, "R", value, R0805, tolerance="1 %")
    # 1 ohm, 20 W, TO-220 on the heat sink: its value must not move when the laser current heats it.
    add("R23", "R", "1R 20W", "Package_TO_SOT_THT:TO-220-2_Vertical", "MP820-1R-1%", "1 %")
    # C9, C10, C11 and C127 feed the fast current of one amplifier each.  C6, C8 and C13 decide the speed of a stage, so
    # their value matters; so does the one of C40, which is seen by the current regulator.
    for ref, value in (("C9", "100n"), ("C11", "100n"), ("C127", "100n"), ("C10", "100n"), ("C6", "1n"), ("C8", "470p"),
                       ("C40", "1u"), ("C13", "10n")):
        add(ref, "C", value, C0805)
    # The 0 to 70 C version is enough inside the instrument, and easy to find.
    add("U56", "OPAMP_SOT23_5", "LTC2050HV", SOT23_5, "LTC2050HVCS5#TRPBF")
    # U57 compares the voltage of R23 with the set-point: its offset (3 uV) is an error of the laser current, 3 uA.
    add("U57", "OPAMP_SOT23_5", "LTC2050HV", SOT23_5, "LTC2050HVCS5#TRPBF")
    add("U21", "OPAMP_SOT23_5", "OPA237NA", SOT23_5, "OPA237NA/250E4")
    add("U28", "OPAMP_SOT23_5", "OPA237NA", SOT23_5, "OPA237NA/250E4")
    # Used far below its 195 A, for the heat of its large case.  The price is a large gate capacitance, hence R21.
    add("Q2", "NMOS_GDS", "IRLB3034", TO220, "IRLB3034PBF")
    add("Q3", "BS170", "BS170", "Package_TO_SOT_THT:TO-92_Inline", "BS170")
    add("D212", "D_Schottky", "BAT54", "Diode_SMD:D_SOD-123", "BAT54T1G")
    add("JP2", "Jumper_3", "50 / 200 mA/V", HEADER3)
    add("JP4", "Jumper_3", "18.4 / 5.56 V/A", HEADER3)
    return parts


def current_source(sh):
    """Laser current source (page 4 of the original): summer, current regulator, current readback.

    How it works, from left to right:

    1. Set-point summer.  I_MOY_LASER is the mean current asked by the DAC (0 to 5 V), MODUL_LASER the small sine wave
       that sweeps the laser across the gas line.  U56 is a follower: it keeps the RC of the DAC side from loading the
       summing resistors.  R24 and R25 add both voltages on the net SUM_LAS, and the resistor chosen by JP2 divides
       the sum: it sets the full scale of the current.
    2. Current source.  U57 drives the gate of Q2 until the voltage across R23 equals the voltage of SUM_LAS.  R23 is
       1 ohm, so 1 V on SUM_LAS is 1 A in the laser, whatever the voltage of the laser is.  R21, C8 and R22 keep the
       loop stable with the large gate capacitance of Q2.
    3. Readback.  U21 copies the voltage of R23 without loading it, R12 and C13 remove the noise above 1.6 kHz, and U28
       amplifies it for the ADC.  The readback is thus independent from the set-point: a wrong set-point is visible.

    Known danger of the original circuit: with no jumper on JP2 nothing divides the sum, and a 5 V set-point asks for
    2.5 A.  The limit of the laser key now covers this case, but it must not be the normal way to work.
    """

    def place(ref, x, y, rot=0, text="auto"):
        sh.place(ref, *at(x, y), rot=rot, text=text)

    def path(net, *points):
        sh.route(net, [at(x, y) for x, y in points])

    def frame(title, x0, y0, x1, y1):
        sh.frame(*at(x0, y0), *at(x1, y1))
        sh.note(title, *at(x0 + 2, y0 + 1.5), size=2.0)

    def ground(*pins):
        for pin in pins:
            sh.rail(pin, "GND")

    # ---------------------------------------------------------------- summer of the current set-point
    frame("LASER CURRENT SET-POINT SUMMER", -4, 24, 99, 134)
    sh.port("MODUL_LASER", *at(12, 40), 0, "input")
    place("R25", 40, 40, 90)
    # R6 and R5 hold both inputs at zero when nothing drives them: a bad solder joint must not leave a set-point.  The input
    # current of U56, 0.1 nA at most, makes only 1 mV in the 10M of R5, that is 0.2 mA in the laser.
    place("R6", 22, 47)
    path("MODUL_LASER", (12, 40), (37, 40))
    path("MODUL_LASER", (22, 40), (22, 44))
    sh.wire_net("MODUL_LASER", ["R25.1", "R6.1"])
    sh.port("I_MOY_LASER", *at(12, 66), 0, "input")
    place("R5", 22, 73)
    place("R2", 33, 66, 90)
    path("I_MOY_LASER", (12, 66), (30, 66))
    path("I_MOY_LASER", (22, 66), (22, 70))
    sh.wire_net("I_MOY_LASER", ["R2.1", "R5.1"])
    place("U56", 52, 68, text=((3, -7.2, "left"), (3, -4.8, "left")))
    path("SET_IN", (36, 66), (46, 66))
    sh.wire_net("SET_IN", ["R2.2", "U56.3"])
    # Unity gain follower; the feedback is drawn under the amplifier, as on the original.
    place("R3", 52, 87, 90)
    place("C6", 52, 95, 90)
    path("U56_FB", (46, 70), (43, 70), (43, 95), (49, 95))
    path("U56_FB", (43, 87), (49, 87))
    sh.wire_net("U56_FB", ["U56.4", "R3.1", "C6.1"])
    path("U56_OUT", (58, 68), (67, 68))
    path("U56_OUT", (62, 68), (62, 95), (55, 95))
    path("U56_OUT", (62, 87), (55, 87))
    place("R24", 70, 68, 90)
    sh.wire_net("U56_OUT", ["U56.1", "R3.2", "C6.2", "R24.1"])
    place("C9", 38, 57, 90)
    sh.rail("C9.1", "GND")
    path("ALIM_AOP_LASER", (41, 57), (50, 57), (50, 62))
    sh.rail("U56.5", "ALIM_AOP_LASER", length=8 * G)
    sh.wire_net("ALIM_AOP_LASER", ["C9.2"])
    # Range selection: the resistor in circuit sets the current for 1 V of set-point.
    place("JP2", 84, 81, 180, text=((-5.5, -3.0, "right"), (0, 4.6, "center")))
    place("R100", 76, 98, text="L")
    place("R101", 92, 98, text="L")
    path("SUM_LAS", (73, 68), (84, 68), (84, 78))
    path("SUM_LAS", (43, 40), (84, 40), (84, 68))
    path("RANGE_50", (80, 81), (76, 81), (76, 95))
    path("RANGE_200", (88, 81), (92, 81), (92, 95))
    sh.wire_net("RANGE_50", ["JP2.3", "R100.1"])
    sh.wire_net("RANGE_200", ["JP2.1", "R101.1"])
    ground("R6.2", "R5.2", "R100.2", "R101.2", "U56.2")
    sh.note("1 V = 50 mA", *at(71, 109), size=1.27)
    sh.note("1 V = 200 mA", *at(86, 109), size=1.27)
    sh.note("SUM = U56 x (1/R24) / (1/R24 + 1/(R25+R6) + 1/R),  R = R100 or R101\n"
            "5 V set-point: 0.30 A (R100) or 0.99 A (R101), modulation input at rest", *at(2, 122))

    # ---------------------------------------------------------------- current regulator
    frame("LASER CURRENT SOURCE", 101, 24, 180, 134)
    place("U57", 132, 58, text=((3, -7.2, "left"), (3, -4.8, "left")))
    path("SUM_LAS", (84, 56), (126, 56))
    sh.wire_net("SUM_LAS", ["R25.2", "R24.2", "JP2.2", "U57.3"])
    place("C11", 121, 45, 90)
    sh.rail("C11.1", "GND")
    path("ALIM_AOP_LASER", (124, 45), (130, 45), (130, 52))
    sh.rail("U57.5", "ALIM_AOP_LASER", length=10 * G)
    # LASER_OFF: Q3 pulls the inverting input to the supply, so the amplifier closes Q2 whatever the set-point is.
    place("Q3", 110, 84, text="R")
    path("ALIM_AOP_LASER", (130, 49), (112, 49), (112, 80))
    sh.wire_net("ALIM_AOP_LASER", ["C11.2", "Q3.1"])
    place("R7", 120, 104, 90)
    place("R8", 127, 110)
    sh.port("LASER_OFF", *at(116, 104), 0, "input")
    path("LASER_OFF", (116, 104), (117, 104))
    sh.wire_net("LASER_OFF", ["R7.1"])
    path("Q3_GATE", (123, 104), (127, 104), (127, 107))
    path("Q3_GATE", (125, 104), (125, 96), (104, 96), (104, 84), (106, 84))
    sh.wire_net("Q3_GATE", ["R7.2", "R8.1", "Q3.2", "D212.1"])
    path("SENSE_LAS", (126, 60), (122, 60), (122, 76), (150, 76))
    path("SENSE_LAS", (112, 88), (112, 91), (132, 91), (132, 76))
    place("C8", 144, 67)
    # R21 separates U57 from the gate capacitance of Q2 (about 10 nF), which would make it oscillate.
    # C8 and R22 decide the frequency, 34 kHz, above which U57 no longer listens to Q2 and to the laser.  C8 was 1 nF, the
    # value of the original board: 470 pF divides the harmonics of the modulation by two.
    # A smaller C8 lets Q2 meet the inductance of the laser cable while the loop is still active.  Keep R21 at 1 kohm: with
    # it 470 pF stays stable up to 5 uH.  Do not reduce either after one good simulation: 220 ohm with 330 pF look perfect
    # with 1 uH of cable, and oscillate at full current with 5 uH and a laser of 1 ohm.  They also let the current go
    # higher before the hardware limit acts.  Try the whole range of cables, lasers, temperatures and amplifiers.
    place("R21", 151, 58, 90)
    place("R22", 153, 76, 90)
    path("U57_OUT", (138, 58), (148, 58))
    path("U57_OUT", (144, 58), (144, 64))
    path("SENSE_LAS", (144, 70), (144, 76))
    sh.wire_net("U57_OUT", ["U57.1", "C8.1", "R21.1"])
    sh.wire_net("SENSE_LAS", ["U57.4", "C8.2", "R22.1", "Q3.3"])
    place("Q2", 164, 58, text="R")
    path("Q2_GATE", (154, 58), (160, 58))
    sh.wire_net("Q2_GATE", ["R21.2", "Q2.1"])
    sh.port("COURANT_LASER", *at(166, 44), 1, "input")
    path("COURANT_LASER", (166, 44), (166, 54))
    sh.wire_net("COURANT_LASER", ["Q2.2"])
    # C40 is across the sense resistor (160 kHz with 1 ohm), not on the amplifier input: a filter there would hide the
    # 2 kHz modulation from the regulator.
    place("R23", 166, 90)
    place("C40", 158, 90, text="L")
    path("GENE_1", (166, 62), (166, 87))
    path("GENE_1", (156, 76), (166, 76))
    path("GENE_1", (166, 82), (158, 82), (158, 87))
    # The hardware limit reads the current here, and switches Q2 off through the same transistor as LASER_OFF.  D212 lets both
    # commands act without fighting each other.
    sh.port("GENE_1", *at(172, 82), 2, "output")
    path("GENE_1", (166, 82), (172, 82))
    place("D212", 118, 117, 180, text="B")
    sh.port("LAS_LOCK", *at(112, 117), 0, "input")
    path("LAS_LOCK", (112, 117), (115, 117))
    path("Q3_GATE", (121, 117), (125, 117), (125, 104))
    sh.wire_net("LAS_LOCK", ["D212.2"])
    ground("R8.2", "U57.2", "R23.2", "C40.2")
    sh.note("I laser = V(SUM) / R23\nC40 stays across R23", *at(138, 122))

    # ---------------------------------------------------------------- current readback
    frame("LASER CURRENT READBACK", 182, 24, 271, 134)
    place("U21", 200, 70, text=((3, -7.2, "left"), (3, -4.8, "left")))
    path("GENE_1", (166, 68), (194, 68))
    sh.wire_net("GENE_1", ["Q2.3", "R23.1", "C40.1", "R22.2", "U21.3"])
    path("U21_OUT", (194, 72), (190, 72), (190, 85), (209, 85), (209, 70))
    path("U21_OUT", (206, 70), (211, 70))
    place("R12", 214, 70, 90)
    sh.wire_net("U21_OUT", ["U21.1", "U21.4", "R12.1"])
    place("C127", 194, 57, 90, text="T")
    sh.rail("C127.1", "GND")
    path("ALIM_AOP_LASER", (197, 57), (198, 57), (198, 64))
    sh.rail("U21.5", "ALIM_AOP_LASER", length=11 * G)
    sh.wire_net("ALIM_AOP_LASER", ["C127.2"])
    # 1.6 kHz with R12: the readback gives the mean current.  It is too slow to show the modulation faithfully.
    place("C13", 222, 63)
    path("READ_FILT", (217, 70), (230, 70))
    path("READ_FILT", (222, 70), (222, 66))
    place("U28", 236, 72, text=((3, -7.2, "left"), (3, -4.8, "left")))
    sh.wire_net("READ_FILT", ["R12.2", "C13.2", "U28.3"])
    place("C10", 247, 59, 90)
    sh.rail("C10.2", "GND")
    path("ALIM_AOP_LASER", (244, 59), (234, 59), (234, 66))
    sh.rail("U28.5", "ALIM_AOP_LASER", length=13 * G)
    sh.wire_net("ALIM_AOP_LASER", ["C10.1"])
    sh.port("I_READ_LAS", *at(256, 72), 2, "output")
    path("I_READ_LAS", (242, 72), (256, 72))
    place("R1", 243, 88, 90)
    path("I_READ_LAS", (250, 72), (250, 88), (246, 88))
    path("U28_FB", (230, 74), (226, 74), (226, 95))
    path("U28_FB", (226, 88), (240, 88))
    sh.wire_net("I_READ_LAS", ["U28.1", "R1.2"])
    place("JP4", 226, 98, 180, text=((-5.5, -3.0, "right"), (0, 4.6, "center")))
    sh.wire_net("U28_FB", ["U28.4", "R1.1", "JP4.2"])
    place("R108", 218, 112, text="L")
    place("R109", 234, 112)
    path("GAIN_50", (222, 98), (218, 98), (218, 109))
    path("GAIN_200", (230, 98), (234, 98), (234, 109))
    sh.wire_net("GAIN_50", ["JP4.3", "R108.1"])
    sh.wire_net("GAIN_200", ["JP4.1", "R109.1"])
    ground("U21.2", "U28.2", "C13.1", "R108.2", "R109.2")
    sh.note("Gain = R23 x (1 + R1 / R),  R = R108 or R109\n"
            "18.4 V/A (R108, 50 mA) or 5.56 V/A (R109, 200 mA)\n"
            "JP4 must be set like JP2", *at(188, 124))


def laser_supply_parts():
    """Parts of the laser supply sheet, `{ref: Part}`: values of the original, except those listed in rules.toml."""
    parts = {}

    def add(ref, sym, value, footprint, mpn="", tolerance=""):
        fields = {k: v for k, v in (("MPN", mpn), ("Tolerance", tolerance)) if v}
        parts[ref] = Part(ref, sym, value, footprint, fields)

    add("JP25", "Jumper_3", "LASER SUPPLY", HEADER3)
    add("U36", "LM1084_ADJ", "LM1084-ADJ", TO220, "LM1084IT-ADJ/NOPB")
    # Voltage selection.  The resistors stand between OUT and ADJ: a closed switch raises the voltage, so an open or
    # dirty contact can only lower it.  R137 alone draws the 10 mA that the LM1084 needs to regulate.
    add("SW1", "SW_DIP_4", "LASER VOLTAGE", "Button_Switch_THT:SW_DIP_SPSTx04_Slide_9.78x12.34mm_W7.62mm_P2.54mm")
    for ref, value in (("R137", "124"), ("R201", "309"), ("R202", "154"), ("R203", "76.8"), ("R204", "38.3")):
        add(ref, "R", value, R0805, tolerance="1 %")
    # 0.9 W at the highest voltage.
    add("R136", "R", "174", "Resistor_SMD:R_2512_6332Metric", tolerance="1 %, 2 W")
    for ref, value in (("R138", "10k"), ("R139", "1k"), ("R116", "1k"), ("R117", "1k"), ("R118", "10k"),
                       ("R122", "470"), ("R123", "470")):
        add(ref, "R", value, R0805, tolerance="1 %")
    for ref, value in (("R81", "499"), ("R82", "49.9k"), ("R83", "8.45k")):
        add(ref, "R", value, R0805, tolerance="1 %")
    # L9 with C90 and L4 with C62 remove the ripple that the regulators let through at high frequency.
    add("L9", "L", "10u", "Inductor_SMD:L_12x12mm_H8mm", "7445610")
    add("L4", "L", "10u", "Inductor_SMD:L_1210_3225Metric")
    # 2200 uF: the voltage rises slowly at switch-on, and the laser is never hit by a step of the supply.
    add("C90", "C_Polarized", "2200u", "Capacitor_THT:CP_Radial_D16.0mm_P7.50mm")
    for ref, value in (("C91", "100n"), ("C86", "100n"), ("C3", "1u"), ("C62", "10u"), ("C63", "100n"), ("C104", "10u"),
                       ("C105", "100n"), ("C7", "1u"), ("C106", "10u"), ("C116", "100n"), ("C1", "100n")):
        add(ref, "C", value, C0805)
    # Test pad: measure the voltage here, with the laser unplugged, after each change of SW1.
    add("J9", "Conn_1", "TEST V LASER", "TestPoint:TestPoint_Pad_D2.0mm")
    # The pad stays on the board and in the drawing; only the purchase list ignores it.
    parts["J9"].in_bom = False    # a bare copper pad: nothing to buy
    for ref in ("Q13", "Q9"):
        add(ref, "BS170", "BS170", "Package_TO_SOT_THT:TO-92_Inline", "BS170")
    # Low threshold: it must close fully with the 5 V of the logic, less the drop of the key.
    add("Q212", "NMOS_GSD", "AO3400A", "Package_TO_SOT_SMD:SOT-23", "AO3400A")
    # Their control input accepts 3 to 12 V: R122 and R123 take about half of the 12 V supply, which leaves about 6 V.
    for ref in ("RL2", "RL3"):
        add(ref, "SSR_DC", "CN024D05", "laser_smart:Relay_SSR_Crydom_CN", "CN024D05")
    # Protects the board and the cable, not the laser: a fuse is far slower than the time that destroys a laser.
    add("FU1", "Fuse", "2A", "Fuse:Fuse_1812_4532Metric")
    # Its stand-off voltage must be above the laser voltage, or it would take a part of the laser current unseen.
    add("D1", "TVS", "SMBJ15A", "Diode_SMD:D_SMB", "SMBJ15A")
    add("U23", "LT3080_MS8E", "LT3080", "Package_SO:MSOP-8-1EP_3x3mm_P0.65mm_EP1.68x1.88mm", "LT3080EMS8E#PBF")
    # Buried zener reference, 1 ppm/K.  A cheaper one is not equivalent, whatever its initial accuracy is.
    add("U41", "MAX6350", "MAX6350", "Package_SO:SOIC-8_3.9x4.9mm_P1.27mm", "MAX6350ESA+")
    # Pins 7 and 8 were swapped in a previous KiCad port: 7 is VDD and 8 is GND in the datasheet and on the copper.
    add("U5", "LTC2641_MS8", "LTC2641-16", "Package_SO:MSOP-8_3x3mm_P0.65mm", "LTC2641CMS8-16#PBF")
    return parts


def laser_supply(sh):
    """Laser supply (page 3 of the original): voltage, safety relays, supply of the amplifiers, set-point DAC.

    1. Laser voltage.  U36 makes the voltage available for the laser, its cable, Q2 and R23.  It does not set the
       current: what the laser does not use is lost as heat in Q2.  It must still be chosen just above the need of the
       laser, because it is all that limits the current, with the fuse, if Q2 fails as a short circuit.
       U36 keeps 1.25 V between OUT and ADJ.  The current of R137 and of the closed branches of SW1 therefore flows
       in R136, and each branch adds its own fixed step to the output.
       Voltage for each setting, switches 4-3-2-1, 1 = closed:

           0000   3.0 V    0100   5.8 V    1000   8.7 V    1100  11.5 V
           0001   3.7 V    0101   6.5 V    1001   9.4 V    1101  12.2 V
           0010   4.4 V    0110   7.2 V    1010  10.1 V    1110  12.9 V
           0011   5.1 V    0111   7.9 V    1011  10.8 V    1111  13.6 V

       Count the voltage of the laser at its highest current, plus 1 V per ampere for R23, plus the relays and Q2.
       A trimmer did this on the original board.  Switches can be read, written in a report and set again without a
       meter, and they do not move with vibrations.
    2. Safety relays.  RL2 and RL3 cut both wires of the laser, so that one failed relay is not enough to light it.
       R116 discharges C86 when they open, and D1 absorbs the surges of the cable.
    3. Supply of the amplifiers.  U23 and L4 give the amplifiers of the current source a rail of their own: any noise
       on it would modulate the laser and be detected as gas.
    4. Set-point.  U5 is a 16-bit DAC whose reference is U41: the drift of this reference is the drift of the laser
       current, hence of the wavelength.  ON/OFF_LAS clears the DAC and opens the relays with one single signal.
    """

    def place(ref, x, y, rot=0, text="auto"):
        sh.place(ref, *at(x, y), rot=rot, text=text)

    def path(net, *points):
        sh.route(net, [at(x, y) for x, y in points])

    def frame(title, x0, y0, x1, y1):
        sh.frame(*at(x0, y0), *at(x1, y1))
        sh.note(title, *at(x0 + 2, y0 + 1.5), size=2.0)

    def ground(*pins):
        for pin in pins:
            sh.rail(pin, "GND")

    # The net names are those of the original, except +15V_LASER: the original took the laser current from +12V, which is
    # too low for some QCLs.  It now comes from the converter of its own sheet, and +12V is a true 12 V.
    # Several pieces of one net on the sheet are joined by their label; "#2" tells the router to leave them apart.
    # ---------------------------------------------------------------- laser voltage
    frame("LASER VOLTAGE, SET BY SW1", -18, -12, 130, 75)
    # JP25 feeds U36 with 5 V for the laser diodes: from 15 V, U36 would turn 12 V x 0.2 A into heat for nothing.
    place("JP25", 0, 10, 90, text=((-3.5, -0.8, "right"), (-3.5, 1.6, "right")))
    sh.rail("JP25.3", "VCC")
    sh.rail("JP25.1", "+15V_LASER")
    place("U36", 22, 10, text=((-6, -6.6, "left"), (0, -6.6, "left")))
    path("VIN1", (3, 10), (14, 10))
    sh.wire_net("VIN1", ["JP25.2", "U36.3"])
    path("VO1", (30, 10), (81, 10))
    path("ADJ_LAS", (22, 17), (22, 38))
    path("ADJ_LAS", (22, 33), (72, 33), (72, 39))
    place("R137", 36, 17)
    path("VO1", (36, 10), (36, 14))
    path("ADJ_LAS", (36, 20), (36, 33))
    place("SW1", 58, 25, text=((21, -1.5, "left"), (21, 1.5, "left")))
    # One branch per switch.  Each resistor is about half of the previous one, so each switch counts twice as much as the
    # one before it, and the 16 settings are evenly spaced.
    for i, (ref, upper, lower) in enumerate((("R201", 1, 8), ("R202", 2, 7), ("R203", 3, 6), ("R204", 4, 5))):
        x = 46 + 8 * i
        place(ref, x, 17)
        path("VO1", (x, 10), (x, 14))
        path(f"SW1_{upper}", (x, 20), (x, 21))
        path("ADJ_LAS", (x, 29), (x, 33))
        sh.wire_net(f"SW1_{upper}", [f"{ref}.2", f"SW1.{upper}"])
        sh.wire_net("VO1", [f"{ref}.1"])
        sh.wire_net("ADJ_LAS", [f"SW1.{lower}"])
    place("R136", 22, 41)
    # ON/OFF_REG high: Q13 pulls ADJ to ground and the rail falls to about 1.5 V.
    place("Q13", 70, 43, text="R")
    place("R139", 56, 43, 90)
    place("R138", 62, 50)
    sh.port("ON/OFF_REG", *at(49, 43), 0, "input")
    path("ON/OFF_REG", (49, 43), (53, 43))
    path("Q13_GATE", (59, 43), (66, 43))
    path("Q13_GATE", (62, 43), (62, 47))
    sh.wire_net("ON/OFF_REG", ["R139.1"])
    sh.wire_net("Q13_GATE", ["R139.2", "R138.1", "Q13.2"])
    place("L9", 84, 10, 90, text="T")
    place("C90", 94, 17)
    place("C91", 104, 17)
    sh.port("+VLASER_01", *at(114, 10), 2, "output")
    path("+VLASER_01", (87, 10), (114, 10))
    path("+VLASER_01", (94, 10), (94, 14))
    path("+VLASER_01", (104, 10), (104, 14))
    sh.wire_net("VO1", ["U36.2", "R137.1", "L9.1"])
    sh.wire_net("ADJ_LAS", ["U36.1", "R137.2", "R136.1", "Q13.1"])
    sh.wire_net("+VLASER_01", ["L9.2", "C90.1", "C91.1"])
    sh.port("+VLASER_01#2", *at(106, 30), 0, "input")
    place("J9", 116, 30, text=((-3, -4.6, "left"), (-3, -2.4, "left")))
    path("+VLASER_01#2", (106, 30), (112, 30))
    sh.wire_net("+VLASER_01#2", ["J9.1"])
    ground("R136.2", "R138.2", "Q13.3", "C90.2", "C91.2")
    sh.note("V = 1.25 V + 174 x 1.25 V x (1/124 + closed switches)\n"
            "SW1 all open: 3.0 V, lowest step.  SW1.1 alone: 3.7 V, laser diodes\n"
            "SW1.1: +0.7 V   SW1.2: +1.4 V   SW1.3: +2.8 V   SW1.4: +5.7 V\n"
            "SW1 all closed: 13.6 V, the highest that 15 V allow\n"
            "An open contact always lowers the voltage", *at(-14, 58))
    sh.note("JP25: 1-2 15 V converter, QCL\n      2-3 5 V, laser diodes", *at(82, 58))

    # ---------------------------------------------------------------- safety relays
    frame("SAFETY RELAYS: NO TEC SUPPLY, NO LASER", 134, -12, 250, 75)
    place("RL3", 176, 8, text=((-10, -9.4, "left"), (0, -9.4, "left")))
    place("RL2", 176, 30, text=((-10, -9.4, "left"), (0, -9.4, "left")))
    for pin in ("RL3.2", "RL2.2"):
        sh.rail(pin, "+12V_PUIS_TEC1", length=4 * G, turn=(3, 2 * G))
    # The fuse is on the supply side, so that a short circuit in the cable or in a relay is covered as well.
    place("FU1", 196, 4, 90)
    sh.port("+VLASER_01#3", *at(208, 4), 2, "input")
    path("FUSE_OUT", (186, 4), (193, 4))
    path("+VLASER_01#3", (199, 4), (208, 4))
    sh.wire_net("FUSE_OUT", ["RL3.3", "FU1.1"])
    sh.wire_net("+VLASER_01#3", ["FU1.2"])
    sh.port("LASER1+", *at(230, 12), 2, "output")
    sh.port("LASER1-", *at(230, 26), 2, "output")
    path("LASER1+", (186, 12), (230, 12))
    path("LASER1-", (186, 26), (230, 26))
    # Always across the laser, even with the relays open: they also protect it from static charges while it is handled.
    place("R116", 194, 19)
    place("C86", 204, 19)
    place("D1", 214, 19, 270, text="R")
    for x in (194, 204, 214):
        path("LASER1+", (x, 12), (x, 16))
        path("LASER1-", (x, 22), (x, 26))
    sh.wire_net("LASER1+", ["RL3.4", "R116.1", "C86.1", "D1.1"])
    sh.wire_net("LASER1-", ["RL2.3", "R116.2", "C86.2", "D1.2"])
    sh.port("COURANT_LASER", *at(214, 34), 2, "output")
    path("COURANT_LASER", (186, 34), (214, 34))
    sh.wire_net("COURANT_LASER", ["RL2.4"])
    place("R122", 152, 44, text="L")
    place("R123", 162, 44)
    path("RL3_LED", (166, 12), (152, 12), (152, 41))
    path("RL2_LED", (166, 34), (162, 34), (162, 41))
    sh.wire_net("RL3_LED", ["RL3.1", "R122.1"])
    sh.wire_net("RL2_LED", ["RL2.1", "R123.1"])
    # One transistor for both relays: they can only open together.
    place("Q9", 170, 57, text="R")
    path("RL_ON", (152, 47), (152, 50), (172, 50), (172, 53))
    path("RL_ON", (162, 47), (162, 50))
    sh.wire_net("RL_ON", ["R122.2", "R123.2", "Q9.1"])
    place("R117", 155, 57, 90)
    # R118 keeps the relays open while the processor starts or when its cable is unplugged.
    place("R118", 162, 62)
    sh.port("ON/OFF_LAS", *at(149, 57), 0, "input")
    path("ON/OFF_LAS", (149, 57), (152, 57))
    path("Q9_GATE", (158, 57), (166, 57))
    path("Q9_GATE", (162, 57), (162, 59))
    sh.wire_net("ON/OFF_LAS", ["R117.1"])
    sh.wire_net("Q9_GATE", ["R117.2", "R118.1", "Q9.2"])
    # Second transistor in series: the relays need the command of the program and the hardware protection to agree.
    sh.place("Q212", *at(174, 67), text=((1, -5.8, "left"), (1, -3.8, "left")), mirror=True)
    path("RL_COMMON", (172, 61), (172, 63))
    sh.wire_net("RL_COMMON", ["Q9.3", "Q212.3"])
    sh.port("LAS_KEY", *at(182, 67), 2, "input")
    path("LAS_KEY", (178, 67), (182, 67))
    sh.wire_net("LAS_KEY", ["Q212.1"])
    ground("R118.2", "Q212.2")
    sh.note("The relays cut both wires of the laser.\n"
            "Their LEDs are fed by the TEC supply: when it is off, the laser is off.\n"
            "Q212 opens them without the program: no laser key, too much current, TEC fault.", *at(184, 54))

    # ---------------------------------------------------------------- supply of the laser amplifiers
    frame("SUPPLY OF THE LASER AMPLIFIERS", -18, 78, 90, 138)
    place("U23", 30, 98, text=((-10, -13.2, "left"), (0, -13.2, "left")))
    place("C3", 4, 99)
    sh.rail("C3.1", "+12V", length=7 * G)
    path("+12V", (20, 92), (4, 92))
    path("+12V", (20, 96), (16, 96), (16, 92))
    path("+12V", (20, 100), (16, 100), (16, 96))
    sh.wire_net("+12V", ["U23.8", "U23.7", "U23.5"])
    path("LT3080_OUT", (40, 92), (59, 92))
    for y in (96, 100, 104):
        path("LT3080_OUT", (40, y), (44, y), (44, y - 4))
    # R81 also gives U23 its minimum load, together with the amplifiers.
    place("R81", 52, 99)
    path("LT3080_OUT", (52, 92), (52, 96))
    place("L4", 62, 92, 90, text="T")
    sh.wire_net("LT3080_OUT", ["U23.1", "U23.2", "U23.3", "U23.9", "R81.1", "L4.1"])
    # U23 sends 10 uA out of SET through R82: 0.5 V across R82, hence 1 mA in R81, which sets the drop across R83.
    place("R82", 42, 114, 90)
    place("R83", 52, 121)
    path("LT3080_SET", (30, 108), (30, 114), (39, 114))
    path("LT3080_REF", (45, 114), (52, 114))
    path("LT3080_REF", (52, 102), (52, 118))
    sh.wire_net("LT3080_SET", ["U23.4", "R82.1"])
    sh.wire_net("LT3080_REF", ["R82.2", "R81.2", "R83.1"])
    place("C62", 70, 99)
    place("C63", 80, 99)
    sh.rail("C63.1", "ALIM_AOP_LASER", length=7 * G)
    path("ALIM_AOP_LASER", (65, 92), (80, 92))
    path("ALIM_AOP_LASER", (70, 92), (70, 96))
    sh.wire_net("ALIM_AOP_LASER", ["L4.2", "C62.1"])
    ground("C3.2", "R83.2", "C62.2", "C63.2")

    # ---------------------------------------------------------------- set-point DAC
    frame("LASER CURRENT SET-POINT, 5 V REFERENCE AND 16-BIT DAC", 94, 78, 226, 138)
    place("U41", 128, 100, text=((-10, -10.7, "left"), (0, -10.7, "left")))
    place("C104", 98, 103)
    place("C105", 107, 103)
    sh.rail("C105.1", "+12V", length=6 * G)
    path("+12V", (118, 96), (107, 96))
    path("+12V", (107, 96), (98, 96), (98, 100))
    sh.wire_net("+12V", ["U41.2", "C104.1"])
    # C7 filters the reference inside U41; without it the noise at low frequency is higher.
    place("C7", 115, 110)
    path("REF_NR", (118, 102), (115, 102), (115, 107))
    sh.wire_net("REF_NR", ["U41.3", "C7.1"])
    sh.nc("U41.5")
    place("C106", 146, 103)
    place("C116", 156, 103)
    # The reference goes over U5 on purpose: on the board it must stay away from the clock and the data as well.
    path("VREF_LAS", (138, 96), (162, 96), (162, 88), (202, 88), (202, 112), (196, 112))
    path("VREF_LAS", (146, 96), (146, 100))
    path("VREF_LAS", (156, 96), (156, 100))
    # The same reference gives the hardware limit of the current, through the laser key.
    sh.port("VREF_LAS", *at(208, 96), 2, "output")
    path("VREF_LAS", (202, 96), (208, 96))
    place("U5", 186, 112, text=((3.5, 11, "left"), (3.5, 13, "left")))
    sh.wire_net("VREF_LAS", ["U41.6", "C106.1", "C116.1", "U5.1"])
    place("C1", 176, 101, 90, text="T")
    sh.rail("C1.1", "GND")
    sh.rail("U5.7", "VCC", length=4 * G)
    path("VCC", (179, 101), (186, 101))
    sh.wire_net("VCC", ["C1.2", "U5.7"])
    for net, pin, y in (("DIN_LAS", 4, 108), ("CLK_LAS", 3, 112), ("CONSIGNE/CS_LAS", 2, 116)):
        sh.port(net, *at(172, y), 0, "input")
        path(net, (172, y), (176, y))
        sh.wire_net(net, [f"U5.{pin}"])
    sh.port("I_MOY_LASER", *at(206, 108), 2, "output")
    path("I_MOY_LASER", (196, 108), (206, 108))
    sh.wire_net("I_MOY_LASER", ["U5.6"])
    sh.port("ON/OFF_LAS#2", *at(206, 116), 2, "input")
    path("ON/OFF_LAS#2", (196, 116), (206, 116))
    sh.wire_net("ON/OFF_LAS#2", ["U5.5"])
    ground("C104.2", "C105.2", "C7.2", "U41.4", "C106.2", "C116.2", "U5.8")
