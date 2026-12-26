"""TEC sheet (page 2 of the original): temperature regulation of the laser.  See sheets.py for how a sheet is written.

Why this stage matters: the wavelength of a laser moves with its temperature, by about 0.1 nm/K for a diode.  An error of
a hundredth of a degree already moves the laser on the side of the gas line and changes the concentration read.

The loop, following the signal:

1. The thermistor of the laser and R38 divide VREF1.  Every voltage of the loop comes from this same reference, so its
   drift cancels.  R37 and C34 filter the result, VTHERM.
2. U1, a 16-bit DAC, gives the wanted value of this voltage: the set-point temperature.
3. U12 amplifies the difference by 1 + R36/R10, about 10, around VREF1.  U14 copies it for the ADC: DELTA_T.
4. The error amplifier of U11 integrates it.  C36 and C46 with R34 set the speed of the loop, which depends on the mass
   to regulate: C46 is an option for slow loads such as the gas cell.
5. U11 turns the result into two PWM signals.  U9 and U10 drive the gates, Q71, Q72, Q81 and Q82 form the bridge, so the
   current can flow both ways, to cool or to heat.  L2, L3, C17 and C18 smooth it: a TEC lasts longer without ripple.
6. R33 and R64 in parallel (0.05 ohm) measure the current of the bridge.  U11 uses it for its limit and gives a copy, ten
   times larger, that U6 sends to the ADC: I_READ_TEC.  R59 (0.1 ohm) is in series with the TEC and goes to no circuit:
   it is only there to check this measurement with a voltmeter.

Limits to respect when a part or a laser changes:

- U9 and U10 accept 13.2 V at most, so +12V_PUIS_TEC1 must be a true 12 V supply, not the 15 V of the laser input;
- the two transistors of one side must never conduct together: they would short the 12 V supply.  U11 waits between them
  for R28 (kohm) x 5.75 ns + 35 ns = 161 ns.  The AOD4185 needs about 85 ns to turn off, and more with a 12 V gate, so
  the 10k of the original (92 ns) left no margin.  R28 x C28 is unchanged, and so is the frequency, 227 kHz;
- the current limit is set by R62 and R63 for one kind of TEC.  A fibre diode accepts 1.6 A and a large module 3 A:
  the laser key adds its own resistor to R63 (sheet_key.py), and without a key the bridge gives no current;
- VTHERM too high or too low (thermistor cut or shorted) must stop the TEC: a cut thermistor reads as "very cold", and
  the loop would heat the laser without end.
"""
from schematic import G, Part
from sheets import C0805, R0805, at

SO8 = "Package_SO:SOIC-8_3.9x4.9mm_P1.27mm"
MSOP8 = "Package_SO:MSOP-8_3x3mm_P0.65mm"
C1210 = "Capacitor_SMD:C_1210_3225Metric"
R2512 = "Resistor_SMD:R_2512_6332Metric"

# Reference: value, tolerance.  The parts at 0.1 % set the temperature read, hence the wavelength.
RESISTORS = {
    "R9": ("15k", "0.1 %"), "R10": ("1k", "1 %"), "R11": ("45k", "1 %"), "R26": ("5.6k", "1 %"), "R27": ("5.6k", "1 %"),
    "R28": ("22k", "1 %"), "R29": ("10k", "1 %"), "R30": ("120k", "1 %"), "R31": ("10k", "1 %"), "R32": ("10k", "1 %"),
    "R34": ("1M", "0.1 %"), "R35": ("100M", "5 %"), "R36": ("9.09k", "1 %"), "R37": ("10k", "0.1 %"),
    "R38": ("10k", "0.1 %"), "R39": ("1k", "1 %"), "R47": ("10k", "0.1 %"), "R48": ("10k", "1 %"),
    "R49": ("10k", "1 %"), "R50": ("1k", "1 %"), "R58": ("1k", "1 %"), "R62": ("100k", "1 %"), "R63": ("100k", "1 %"),
}
CAPACITORS = {
    "100n": ("C19", "C20", "C21", "C27", "C30", "C31", "C32", "C33", "C35", "C38", "C44"),
    "1u": ("C25", "C26", "C34", "C42", "C77"), "1n": ("C39",),
}


def tec_parts():
    """Parts of the TEC sheet, `{ref: Part}`: values of the original drawing."""
    parts = {}

    def add(ref, sym, value, footprint, **fields):
        parts[ref] = Part(ref, sym, value, footprint, fields)

    for ref, (value, tolerance) in RESISTORS.items():
        add(ref, "R", value, R0805, Tolerance=tolerance)
    for value, refs in CAPACITORS.items():
        for ref in refs:
            add(ref, "C", value, C0805)
    for ref in ("C17", "C18", "C22", "C23", "C24", "C36"):
        add(ref, "C", "10u", C1210)
    # It sets the frequency: X7R would let it drift with the temperature.
    add("C28", "C", "150p", C0805, Dielectric="C0G")
    # Not fitted for a laser.  Film only: the leakage of another kind would shift the integrator.
    add("C46", "C", "10u film (NF)", "Capacitor_THT:C_Rect_L31.5mm_W11.0mm_P27.50mm_MKS4")
    for ref in ("R33", "R64", "R59"):
        add(ref, "R", "0R1 3W", R2512, Tolerance="1 %")
    # 10 A parts for 3 A at most: far from saturation, so the ripple stays low.
    for ref in ("L2", "L3"):
        add(ref, "L", "10u 10A", "Inductor_SMD:L_12x12mm_H8mm")
    add("U11", "LTC1923_GN", "LTC1923", "Package_SO:SSOP-28_3.9x9.9mm_P0.635mm", MPN="LTC1923EGN#PBF")
    add("U12", "LTC2053_MS8", "LTC2053", MSOP8, MPN="LTC2053CMS8#PBF")
    add("U1", "LTC2641_MS8", "LTC2641-16", MSOP8, MPN="LTC2641CMS8-16#PBF")
    for ref in ("U6", "U14"):
        add(ref, "OPAMP_SO8", "AD820AR", SO8, MPN="AD820ARZ")
    for ref in ("U9", "U10"):
        add(ref, "LTC1693_1", "LTC1693-1", SO8, MPN="LTC1693-1CS8#PBF")
    # They replace U7 and U8, two FDD8424H (one N and one P in a package), no longer made.  Two common parts instead:
    # several makers have them, and each one has its own copper to cool it.  40 V, because D5 lets a surge rise to 24 V.
    for side in ("7", "8"):
        add(f"Q{side}1", "PMOS_GDS", "AOD4185", "Package_TO_SOT_SMD:TO-252-2", MPN="AOD4185")
        add(f"Q{side}2", "NMOS_GDS", "AOD4184A", "Package_TO_SOT_SMD:TO-252-2", MPN="AOD4184A")
    return parts


def tec(sh):
    """Places and joins the parts, in the arrangement of the original sheet."""

    def place(ref, x, y, rot=0, text="auto", **options):
        sh.place(ref, *at(x, y), rot=rot, text=text, **options)

    def net(name, pins, *paths):
        """Declares the pins of a net and draws its wires, each one a list of points."""
        sh.wire_net(name, pins.split())
        for points in paths:
            sh.route(name, [at(x, y) for x, y in points])

    def ground(pins):
        for pin in pins.split():
            sh.rail(pin, "GND")

    def title(text, x, y):
        sh.note(text, *at(x, y), size=2.0)

    # The wires follow the original drawing.  Long ones are kept long on purpose: a label would be shorter, but the eye
    # could no longer follow the loop from the thermistor to the TEC and back.
    title("LASER TEMPERATURE REGULATION", -14, -10)
    # ---------------------------------------------------------------- controller
    place("U11", 100, 40, text=((-15.2, -39, "left"), (-15.2, -37, "left")))
    # Oscillator: R28 and C28 set the PWM frequency, C27 and R29 are the filter of the unused synchronisation.
    place("R29", 78, 14, 90)
    place("C27", 67, 14, 90)
    place("R30", 50, 18, 90)
    place("R28", 118, 5)
    place("C28", 123, 18, 90)
    net("PLLPF", "U11.1 R29.2", [(81, 14), (86, 14)])
    net("PLL_RC", "R29.1 C27.2", [(70, 14), (75, 14)])
    net("RSLEW", "U11.2 R30.2", [(53, 18), (86, 18)])
    net("RT", "U11.28 R28.2", [(114, 14), (118, 14), (118, 8)])
    net("CT", "U11.27 C28.1", [(114, 18), (120, 18)])
    sh.rail("U11.3", "VCC")
    sh.nc("U11.14")
    # C26 makes the current rise slowly at switch-on.
    place("C26", 74, 42, 90)
    net("SOFT_START", "U11.8 C26.2", [(77, 42), (86, 42)])
    # Current limit: half of VREF1.  The trimmer RV1 of the original board was never fitted.
    # Both resistors must stay equal in value to keep this ratio; only their ratio matters, not their value.
    place("R62", 60, 46, 90)
    place("R63", 66, 52)
    net("ILIM", "U11.9 R62.2 R63.1", [(63, 46), (86, 46)], [(66, 46), (66, 49)])
    # The original joined R63 to VREF1, a fixed limit of 3 A.  The resistor of the laser key now stands between both.
    sh.port("KEY_ILIM", *at(64, 57), 0, "input")
    net("KEY_ILIM", "R63.2", [(66, 55), (66, 57), (64, 57)])
    sh.rail("U11.10", "VREF1")
    # FAULT and H/C are open collectors: without R31 and R32 they would never go high.
    place("R31", 78, 78, text="L")
    place("R32", 84, 78)
    sh.port("FAULT_TEC", *at(68, 71), 0, "output")
    sh.port("H/C_TEC", *at(68, 67), 0, "output")
    net("FAULT_TEC", "U11.11 R31.1", [(86, 54), (78, 54), (78, 75)], [(68, 71), (78, 71)])
    net("H/C_TEC", "U11.13 R32.1", [(86, 62), (84, 62), (84, 75)], [(68, 67), (84, 67)])
    sh.rail("R31.2", "VCC")
    sh.rail("R32.2", "VCC")
    place("C25", 142, 22, 90)
    sh.rail("C25.1", "VREF1", length=3 * G, turn=(3, 2 * G))
    net("VREF1", "U11.26", [(114, 22), (139, 22)])
    place("C30", 134, 34, 90, text="B")
    sh.rail("C30.1", "VCC", length=3 * G, turn=(1, G))
    net("VCC", "U11.23", [(114, 34), (131, 34)])
    ground("C27.1 R30.1 R28.1 C28.2 C26.1 R62.1 C25.2 C30.2 U11.7 U11.22 U11.18")

    # ---------------------------------------------------------------- copy of the error for the ADC
    # Drawn from right to left, as on the original sheet.
    place("U14", 16, 28, text=((-7, -10, "right"), (-7, -7.8, "right")), mirror=True)
    # R48 equals R49 so that the input currents of U14 cancel; C39 keeps it stable.
    place("R49", 31, 26, 90)
    place("R48", 12, 44, 90)
    place("C39", 12, 52, 90)
    sh.rail("U14.7", "+12V")
    sh.port("DELTA_T", *at(0, 28), 0, "output")
    net("U14_IN", "R49.1 U14.3", [(28, 26), (22, 26)])
    net("DELTA_T", "U14.6 R48.1 C39.1", [(10, 28), (0, 28)], [(4, 28), (4, 52), (9, 52)], [(4, 44), (9, 44)])
    net("U14_FB", "U14.2 R48.2 C39.2", [(22, 30), (26, 30), (26, 52), (15, 52)], [(26, 44), (15, 44)])

    # ---------------------------------------------------------------- thermistor
    # R38 and the thermistor are equal at 25 C, where the sensitivity of the divider is the best.
    place("R38", -10, 86, 90)
    place("R37", 3, 86, 90)
    place("C38", -5, 92, text="L")
    place("C34", 2, 104, 90)
    sh.rail("R38.1", "VREF1")
    sh.port("THERMISTOR", *at(-5, 76), 1, "input")
    net("THERMISTOR", "R38.2 R37.1 C38.1", [(-7, 86), (0, 86)], [(-5, 76), (-5, 89)])
    net("VTHERM", "R37.2 C34.2 U12.3 U11.12", [(6, 86), (72, 86), (72, 58), (86, 58)], [(8, 86), (8, 108), (20, 108)],
        [(5, 104), (8, 104)])

    # ---------------------------------------------------------------- temperature set-point
    # R47 and C77 (16 Hz) remove the steps of the DAC.  With R37 and C34 on the other input, both sides of U12 have the
    # same impedance and the same delay, so a disturbance common to both is rejected.
    # ON/OFF_TEC clears the DAC: the set-point falls to 0 V.  It does not switch the bridge off by itself.
    place("U1", 20, 150, text=((3.5, 11, "left"), (3.5, 13, "left")))
    place("C32", 10, 139, 90)
    place("R47", 38, 146, 90)
    place("C35", 50, 157)
    place("C77", 60, 152)
    sh.rail("U1.7", "VCC", length=4 * G)
    net("VCC", "C32.2", [(13, 139), (20, 139)])
    for name, pin, y in (("DIN_TEC", 4, 146), ("CLK_TEC", 3, 150), ("CONSIGNE/CS_TEC", 2, 154)):
        sh.port(name, *at(6, y), 0, "input")
        net(name, f"U1.{pin}", [(6, y), (10, y)])
    sh.port("ON/OFF_TEC", *at(34, 154), 2, "input")
    net("ON/OFF_TEC", "U1.5", [(30, 154), (34, 154)])
    sh.rail("U1.1", "VREF1", length=24 * G)
    net("VREF1", "C35.1", [(50, 154), (50, 150)])
    net("TEC_DAC", "U1.6 R47.1", [(30, 146), (35, 146)])
    net("TEC_SET", "R47.2 C77.1 U12.2", [(41, 146), (60, 146), (60, 149)],
        [(44, 146), (44, 131), (14, 131), (14, 116), (20, 116)])

    # ---------------------------------------------------------------- error amplifier and compensation
    # U12 must have a very low offset: 0.1 mV at its input is about 2 mK on the laser.
    place("U12", 30, 112, text=((11.4, 2.6, "left"), (11.4, 4.8, "left")))
    place("C31", 19, 97, 90)
    sh.rail("U12.8", "VCC", length=8 * G)
    net("VCC", "C31.2", [(22, 97), (26, 97)])
    sh.rail("U12.5", "VREF1")
    place("R36", 50, 118)
    place("C33", 58, 118)
    place("R10", 66, 128)
    sh.rail("R10.2", "VREF1")
    net("CNTRL", "U12.7 R36.1 C33.1 R49.2 U11.4", [(40, 112), (58, 112), (58, 115)], [(50, 112), (50, 115)],
        [(40, 112), (40, 26), (86, 26)], [(40, 26), (34, 26)])
    net("U12_RG", "U12.6 R36.2 C33.2 R10.1", [(34, 121), (34, 125), (66, 125)], [(50, 121), (50, 125)],
        [(58, 121), (58, 125)])
    # Integrator.  R35 only bounds its gain at DC; its 100 Mohm need a clean board, free of flux and moisture.
    for ref, x in (("R35", 86), ("C36", 96), ("C46", 106)):
        place(ref, x, 102)
        net("EAOUT", f"{ref}.1", [(x, 96), (x, 99)])
        net("FB", f"{ref}.2", [(x, 105), (x, 108)])
    # R34 is large so that the capacitors can stay small: their leakage would be an error of temperature.
    place("R34", 78, 114)
    sh.rail("R34.2", "VREF1")
    net("EAOUT", "U11.5", [(86, 30), (44, 30), (44, 96), (106, 96)])
    net("FB", "U11.6 R34.1", [(86, 34), (48, 34), (48, 100), (78, 100), (78, 111)], [(78, 108), (106, 108)])
    ground("U14.4 C38.2 C34.1 C32.1 C35.2 C77.2 U1.8 C31.1 U12.4 U12.1")

    # ---------------------------------------------------------------- gate drivers
    # The outputs of U11 are 5 V logic; the P transistors of the bridge need 12 V on their gate to turn off.
    title("GATE DRIVERS", 160, 0)
    for ref, y in (("U9", 24), ("U10", 60)):
        place(ref, 172, y, text=((-10, -12, "left"), (0, -12, "left")))
        sh.rail(f"{ref}.2", "GND")
        sh.rail(f"{ref}.4", "GND", turn=(1, 2 * G))
        sh.rail(f"{ref}.8", "+12V_PUIS_TEC1", length=3 * G, turn=(3, 4 * G))
        net("+12V_PUIS_TEC1", f"{ref}.6", [(182, y + 2), (185, y + 2), (185, y - 6)])
    net("PDRVB", "U11.25 U9.1", [(114, 26), (152, 26), (152, 18), (162, 18)])
    net("NDRVB", "U11.24 U9.3", [(114, 30), (156, 30), (156, 26), (162, 26)])
    net("NDRVA", "U11.21 U10.1", [(114, 42), (152, 42), (152, 54), (162, 54)])
    net("PDRVA", "U11.20 U10.3", [(114, 46), (148, 46), (148, 62), (162, 62)])

    # ---------------------------------------------------------------- bridge
    title("H BRIDGE", 206, 0)
    for side, y in (("Q7", 24), ("Q8", 60)):
        # Turned over, so that the source of the P transistor is at the top, on the supply.
        place(f"{side}1", 214, y - 6, 180, mirror=True, text="R")
        place(f"{side}2", 214, y + 6, text="R")
        sh.rail(f"{side}1.3", "+12V_PUIS_TEC1")
    # Each driver commands one side of both half bridges: this crossing is wanted, it is on the original board.
    net("GATE_P1", "U9.7 Q71.1", [(182, 22), (206, 22), (206, 18), (210, 18)])
    net("GATE_N1", "U10.7 Q72.1", [(182, 58), (190, 58), (190, 26), (206, 26), (206, 30), (210, 30)])
    net("GATE_N2", "U9.5 Q82.1", [(182, 30), (198, 30), (198, 62), (206, 62), (206, 66), (210, 66)])
    net("GATE_P2", "U10.5 Q81.1", [(182, 66), (194, 66), (194, 58), (206, 58), (206, 54), (210, 54)])
    # The return of the bridge goes to R33 and R64, not to the ground: on the board these pads need a Kelvin connection.
    place("R33", 146, 83)
    place("R64", 158, 83)
    net("I_BRIDGE", "U11.19 R33.1 R64.1 Q72.3 Q82.3", [(114, 50), (138, 50), (138, 76), (202, 76), (202, 34), (216, 34)],
        [(202, 70), (216, 70)], [(146, 76), (146, 80)], [(158, 76), (158, 80)])
    ground("R33.2 R64.2")
    # Output filters, and dividers by 6.6 that bring the voltages of the TEC in the range of U11.
    for y, bridge, coil, cap, upper, lower, switch, output, sense in (
            (24, "Q7", "L2", "C18", "R26", "R58", "S1", "TEC-", "V_TEC-"),
            (60, "Q8", "L3", "C17", "R27", "R50", "S2", "S_TEC1+", "V_TEC+")):
        place(coil, 234, y, 90, text="T")
        place(cap, 244, y + 7)
        place(upper, 254, y + 7)
        place(lower, 254, y + 17)
        net(switch, f"{bridge}1.2 {bridge}2.2 {coil}.1", [(216, y), (231, y)], [(216, y - 2), (216, y + 2)])
        net(output, f"{coil}.2 {cap}.1 {upper}.1", [(237, y), (254, y), (254, y + 4)], [(244, y), (244, y + 4)])
        net(sense, f"{upper}.2 {lower}.1", [(254, y + 10), (254, y + 14)])
        ground(f"{cap}.2 {lower}.2")
    net("V_TEC-", "U11.15", [(254, 36), (270, 36), (270, 100), (130, 100), (130, 66), (114, 66)])
    net("V_TEC+", "U11.16", [(254, 72), (264, 72), (264, 96), (126, 96), (126, 62), (114, 62)])
    # R59 is after the dividers and the filter: it sees the current of the TEC only.
    place("R59", 262, 60, 90)
    sh.port("TEC-", *at(276, 24), 2, "output")
    sh.port("TEC+", *at(276, 60), 2, "output")
    net("TEC-", "", [(254, 24), (276, 24)])
    net("S_TEC1+", "R59.1", [(254, 60), (259, 60)])
    net("TEC+", "R59.2", [(265, 60), (276, 60)])
    # Drawn together, but each one belongs next to the pins it feeds: C19, C23: Q71, Q72; C20, C24: Q81, Q82; C21, C22: U9, U10.
    # Far from them the bridge would ring at each edge, and this noise would reach the laser current.
    bank = ("C19", "C23", "C20", "C24", "C21", "C22")
    for i, ref in enumerate(bank):
        x = 206 + 12 * i
        place(ref, x, 122)
        ground(f"{ref}.2")
        if ref != "C19":
            net("+12V_PUIS_TEC1", f"{ref}.1", [(x - 12, 116), (x, 116), (x, 119)])
    sh.rail("C19.1", "+12V_PUIS_TEC1", length=6 * G)
    sh.note("C19, C23 at Q71, Q72    C20, C24 at Q81, Q82    C21, C22 at U9 and U10", *at(204, 134))

    # ---------------------------------------------------------------- readback of the TEC current
    place("U6", 140, 118, text=((3, 3.6, "left"), (3, 5.8, "left")))
    place("C44", 150, 110, 90, text="T")
    sh.rail("U6.7", "+12V", length=4 * G)
    net("+12V", "C44.1 U6.7", [(147, 110), (138, 110)])
    # Gain 1 + R11/R9 = 4, to use the range of the ADC.
    place("R9", 120, 135, 90)
    place("R11", 140, 135, 90)
    # 160 Hz: the ADC must see the mean current, not the ripple of the bridge.
    place("R39", 160, 118, 90)
    place("C42", 168, 125)
    sh.port("I_READ_TEC", *at(176, 118), 2, "output")
    net("ITEC", "U11.17 U6.3", [(114, 58), (122, 58), (122, 116), (134, 116)])
    net("U6_FB", "U6.2 R9.2 R11.1", [(134, 120), (128, 120), (128, 135)], [(123, 135), (137, 135)])
    net("U6_OUT", "U6.6 R11.2 R39.1", [(146, 118), (157, 118)], [(152, 118), (152, 135), (143, 135)])
    net("I_READ_TEC", "R39.2 C42.1", [(163, 118), (176, 118)], [(168, 118), (168, 122)])
    ground("U6.4 C44.2 R9.1 C42.2")
    sh.note("TEC CURRENT, GAIN 4", *at(154, 142), size=1.6)
