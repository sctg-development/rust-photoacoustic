"""Microphones of the gas cell: two electret microphones and the converter that reads them.

New: on the original system the microphones went to a sound card.  A sound card has its own clock, which drifts from the
one of the laser; here the converter shares the clocks of the modulation DAC, so that the light and the sound are
measured with the same time base and the synchronous detection can average for as long as wanted.

1. Supply.  An electret microphone holds a transistor fed through a resistor, 3.9 kohm to 5 V in its datasheet.  A
   ripple of this 5 V looks like sound.  The dangerous ripple is the one at the frequency of the laser: averaging never
   removes it.  R451 with C451, then one more filter for each microphone, divide a ripple at 2 kHz by more than 10000.

2. Differential input.  The cold wire has its own path to the converter, which subtracts what both wires received.  This
   works only if both wires see the same impedance: R456 and R462 imitate the 2.4 kohm of the microphone.  R454 and R460
   stop the current that would otherwise flow in the cable when the microphone case touches the metal of the cell.

3. Levels.  About 40 mV for 1 Pa.  With the 32 dB gain of the converter, full scale is 105 mV, or 2.6 Pa (102 dB SPL),
   and the noise of the converter (3.3 uV) is close to the one of the microphone (4 uV).

4. Clocks.  U451 is a slave: it makes its internal clock from DAC_BCK, which must be 64 times DAC_LRCK.  The program
   must therefore run the clocks of the DAC even when the laser is off.  The two microphones share the wire MIC_DATA,
   left = A, right = B.  Its I2C address is 0x4A; U331 and U332 use 0x48 and 0x49.

What the program must do at the start: select the differential inputs 1 and 2 and the gain, by I2C.  After a reset the
converter listens to other inputs, without gain.
"""
from schematic import G, Part
from sheets import C0805, R0805, at

C0603 = "Capacitor_SMD:C_0603_1608Metric"
C1210 = "Capacitor_SMD:C_1210_3225Metric"

# For each microphone: connector, first resistor, first capacitor, input of the converter (+ then -), top of the drawing.
MICROPHONES = {"A": ("J451", 452, 452, (3, 1), 0), "B": ("J452", 458, 457, (4, 2), 50)}


def microphone_parts():
    """Parts of the page, `{ref: Part}`, numbered from 451."""
    parts = {}

    def add(ref, sym, value, footprint, **fields):
        parts[ref] = Part(ref, sym, value, footprint, fields)

    def bulk(ref):
        """Same part as on the page of the gas cell: one line less in the bill of materials."""
        add(ref, "C_Polarized", "100u 35V", "Capacitor_SMD:CP_Elec_8x10", MPN="EEEFK1V101P")

    add("U451", "PCM1865_TSSOP30", "PCM1865", "Package_SO:TSSOP-30_4.4x7.8mm_P0.5mm", MPN="PCM1865DBTR")
    add("R451", "R", "220", R0805, Tolerance="1 %")
    bulk("C451")
    for name, (connector, r, c, _, _) in MICROPHONES.items():
        add(connector, "Conn_3", f"MICROPHONE {name}", "Connector_JST:JST_XH_B3B-XH-A_1x03_P2.50mm_Vertical", MPN="B3B-XH-A")
        # Thin film for the resistors that carry the signal: thick film adds its own noise when a current flows in it.
        for i, (value, tolerance) in enumerate((("470", "1 %"), ("3.9k", "0.1 %"), ("10", "1 %"), ("100", "1 %"),
                                                ("2.4k", "0.1 %"))):
            add(f"R{r + i}", "R", value, R0805, Tolerance=tolerance)
        bulk(f"C{c}")
        for i in (1, 2):
            add(f"C{c + i}", "C", "10u 50V", C1210, Dielectric="X7R")
        # Against radio waves only.  A larger value would form a filter with the 2.4 kohm and turn the phase.
        for i in (3, 4):
            add(f"C{c + i}", "C", "1n", C0603, Dielectric="C0G")
    # In series with the data wire: it damps the reflections of the clock edges, 100 mm away from the processor.
    add("R464", "R", "47", R0805, Tolerance="1 %")
    add("C462", "C", "1u", C0805, Dielectric="X7R")
    # Two values for each supply pin, as the datasheet asks: 100 nF at the pin for the fast currents, 10 uF beside it.
    for ref in ("C463", "C465", "C467", "C468"):
        add(ref, "C", "100n", C0603)
    for ref in ("C464", "C466", "C469"):
        add(ref, "C", "10u", C0805, Dielectric="X5R")
    return parts


def microphones(sh):
    """Places and joins the parts: microphones on the left, converter in the middle, processor side on the right."""

    def spot(x, y):
        """Like `at`, 20 cells lower: the filters stand above the microphones and would touch the frame of the sheet."""
        return at(x, y + 20)

    def place(ref, x, y, rot=0, text="auto", **options):
        sh.place(ref, *spot(x, y), rot=rot, text=text, **options)

    def net(name, pins, *paths):
        """Declares the pins of a net and draws its wires, each one a list of points."""
        sh.wire_net(name, pins.split())
        for points in paths:
            sh.route(name, [spot(x, y) for x, y in points])

    # ---------------------------------------------------------------- supply of both microphones
    sh.note("MICROPHONES", *spot(-16, -21), size=2.0)
    place("R451", 2, -13, 90, text="T")
    sh.rail("R451.1", "VCC")
    place("C451", 64, -10)
    sh.rail("C451.2", "GND")
    net("MIC_5V", "R451.2 C451.1 R452.1 R458.1", [(5, -13), (64, -13)], [(14, -13), (14, 46), (17, 46)], [(14, -4), (17, -4)])

    # ---------------------------------------------------------------- one block for each microphone
    place("U451", 130, 50, text=((9, -60, "left"), (9, -57.8, "left")))
    for name, (connector, r, c, (plus, minus), top) in MICROPHONES.items():
        bias, hot, cold = top - 4, top + 12, top + 26
        place(connector, 0, top + 14, mirror=True, text=((2.5, -5.4, "right"), (2.5, 5.4, "right")))
        place(f"R{r}", 20, bias, 90, text="T")
        place(f"C{c}", 38, bias + 3)
        place(f"R{r + 1}", 52, top + 6)
        sh.rail(f"C{c}.2", "GND")
        net(f"MIC_BIAS_{name}", f"R{r}.2 C{c}.1 R{r + 1}.1", [(23, bias), (52, bias), (52, top + 3)])
        place(f"C{c + 1}", 64, hot, 90, text="T")
        place(f"R{r + 3}", 78, hot, 90, text="T")
        place(f"C{c + 3}", 90, hot + 3)
        net(f"MIC_HOT_{name}", f"{connector}.1 R{r + 1}.2 C{c + 1}.1", [(4, hot), (61, hot)], [(52, hot - 3), (52, hot)])
        net(f"MIC_AC_{name}", f"C{c + 1}.2 R{r + 3}.1", [(67, hot), (75, hot)])
        net(f"MIC_{name}+", f"R{r + 3}.2 C{c + 3}.1 U451.{plus}", [(81, hot), (116, hot)])
        place(f"R{r + 2}", 24, cold + 3)
        place(f"C{c + 2}", 64, cold, 90, text="T")
        place(f"R{r + 4}", 78, cold, 90, text="T")
        place(f"C{c + 4}", 90, cold + 3)
        net(f"MIC_COLD_{name}", f"{connector}.2 R{r + 2}.1 C{c + 2}.1", [(4, top + 14), (12, top + 14), (12, cold), (61, cold)])
        net(f"MIC_AC0_{name}", f"C{c + 2}.2 R{r + 4}.1", [(67, cold), (75, cold)])
        net(f"MIC_{name}-", f"R{r + 4}.2 C{c + 4}.1 U451.{minus}", [(81, cold), (116, cold)])
        for pin in (f"{connector}.3", f"R{r + 2}.2", f"C{c + 3}.2", f"C{c + 4}.2"):
            sh.rail(pin, "GND")
    sh.note("1 signal   2 ground of the microphone   3 screen of the cable, joined here only\n"
            "Exchanging both microphones only changes the sign of the measurement.", *spot(-14, 92))

    # ---------------------------------------------------------------- converter
    # The datasheet asks to leave the free inputs open.  The bias output is not used: 2.6 V is too low for these microphones.
    for pin in (5, 9, 19, 20, 21, 22, 27, 28, 29, 30):
        sh.nc(f"U451.{pin}")
    place("C462", 104, 93)
    net("MIC_VREF", "U451.6 C462.1", [(104, 90), (116, 90)])
    sh.rail("U451.8", "+3V3A")
    # The digital part has the supply of the processor: its edges stay out of the clean one.
    sh.rail("U451.14", "+3V3", length=4 * G)
    net("+3V3", "U451.13", [(130, 5), (130, 3), (135, 3)])
    place("R464", 158, 22, 90, text="T")
    for name, pin, y in (("DAC_BCK", 17, 12), ("DAC_LRCK", 16, 16), ("I2C_SDA", 23, 30), ("I2C_SCL", 24, 34)):
        sh.port(name, *spot(168, y), 2, "bidirectional" if name == "I2C_SDA" else "input")
        net(name, f"U451.{pin}", [(144, y), (168, y)])
    net("MIC_DATA_U", "U451.18 R464.1", [(144, 22), (155, 22)])
    sh.port("MIC_DATA", *spot(168, 22), 2, "output")
    net("MIC_DATA", "R464.2", [(161, 22), (168, 22)])
    # On ground: address 0x4A, control by I2C, and no other clock than DAC_BCK.
    sh.rail("U451.10", "GND", length=4 * G, turn=(1, 2 * G))
    net("GND", "U451.25 U451.26 U451.15", [(144, 40), (148, 40), (148, 49)], [(144, 43), (148, 43)], [(144, 46), (148, 46)])
    place("C468", 158, 81)
    place("C469", 172, 81)
    net("MIC_LDO", "U451.11 C468.1 C469.1", [(144, 78), (172, 78)])
    for (first, second), rail, x in ((("C463", "C464"), "+3V3A", 200), (("C465", "C466"), "+3V3", 228)):
        place(first, x, 81)
        place(second, x + 12, 81)
        sh.rail(f"{first}.1", rail)
        net(rail, f"{first}.1 {second}.1", [(x, 78), (x + 12, 78)])
    place("C467", 252, 81)
    sh.rail("C467.1", "+3V3")
    sh.note("C463, C464: pin 8.   C465, C466: pin 13.   C467: pin 14", *spot(200, 92))
    sh.note("Keep this block away from the laser and TEC stages, over one unbroken ground plane.\n"
            "The current of the laser has the frequency of the sound: what it induces here cannot be averaged out.", *spot(180, 12))
    for pin in ("U451.7", "U451.12", "C462.2", *(f"C{i}.2" for i in range(463, 470))):
        sh.rail(pin, "GND")
