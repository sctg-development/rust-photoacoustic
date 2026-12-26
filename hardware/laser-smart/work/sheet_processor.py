"""Processor of the board: RP2040, its program memory, its clock, the USB port and the 3.3 V supply.

New: nothing of this page exists on the original board, where another computer did this work through J3 and J5.

The circuit around the RP2040 follows "Hardware design with RP2040" of its manufacturer: same crystal, same resistor
values.  Do not change them without reading it, the clock may not start in the cold.

| GPIO | Use | GPIO | Use |
|---|---|---|---|
| 0, 1 | serial link to the Raspberry Pi | 14 to 16 | modulation DAC (I2S made by the PIO) |
| 2, 3, 5 | DAC of the laser current (SPI0) | 17 | modulation DAC on |
| 4 | memory of the laser key (1-Wire) | 18 to 21 | commands: laser, laser off, TEC, laser supply |
| 6 | USB cable present | 22, 23 | TEC fault, TEC heating or cooling |
| 7 | sound of the microphones (I2S, clocks of the DAC) | 24 | laser armed |
| 9 to 11 | DAC of the temperature (SPI1) | 25 | green LED |
| 12, 13 | measurements (I2C0) | 8 | square wave in phase with the modulation |
| 26, 27 | thermistors of the gas cell (ADC) | 28, 29 | gas cell: on, heating or cooling |

The two precise DACs have separate wires on purpose: writing the temperature must not send any edge to the DAC that
sets the laser current.

The USB port does not feed the board: its 5 V is only detected.  Everything needs the 12 V input.
"""
from schematic import G, Part
from sheets import C0805, R0805, at

C0603 = "Capacitor_SMD:C_0603_1608Metric"
# Small button, pushed from above.  The lid is open when it is used: programming is not a task of the customer.
PUSH = "Button_Switch_SMD:SW_SPST_PTS810"

# Net of each GPIO.  All are used: another function must go on the I2C bus or replace one of these.
GPIO = {0: "PI_RXD", 1: "PI_TXD", 8: "MOD_SYNC", 2: "CLK_LAS", 3: "DIN_LAS", 5: "CONSIGNE/CS_LAS", 4: "KEY_ID", 6: "VBUS_SENSE#2",
        7: "MIC_DATA", 9: "CONSIGNE/CS_TEC", 10: "CLK_TEC", 11: "DIN_TEC", 12: "I2C_SDA", 13: "I2C_SCL", 14: "DAC_BCK",
        15: "DAC_LRCK", 16: "DAC_DIN", 17: "DAC_ON", 18: "CMD_LAS", 19: "CMD_OFF", 20: "CMD_TEC", 21: "CMD_REG",
        22: "FAULT_TEC", 23: "H/C_TEC", 24: "ARMED_3V3", 26: "CELL_TEMP", 27: "SINK_TEMP", 28: "CMD_CELL",
        29: "CELL_HEAT"}
# Seen from the processor.  The direction only gives the shape of the label on the drawing.
INPUTS = ("PI_TXD", "VBUS_SENSE#2", "MIC_DATA", "FAULT_TEC", "H/C_TEC", "ARMED_3V3", "CELL_TEMP", "SINK_TEMP")
BOTH_WAYS = ("KEY_ID", "I2C_SDA")
# GPIO 0 to 29 are not in a continuous order around the package.
GPIO_PINS = (2, 3, 4, 5, 6, 7, 8, 9, 11, 12, 13, 14, 15, 16, 17, 18, 27, 28, 29, 30, 31, 32, 34, 35, 36, 37, 38, 39, 40, 41)
# Six supply pins for the signals: each one needs its own capacitor beside it, see `processor_parts`.
IOVDD = (1, 10, 22, 33, 42, 49)


def processor_parts():
    """Parts of the page, `{ref: Part}`, numbered from 301."""
    parts = {}

    def add(ref, sym, value, footprint, **fields):
        parts[ref] = Part(ref, sym, value, footprint, fields)

    add("U301", "RP2040_QFN56", "RP2040", "Package_DFN_QFN:QFN-56-1EP_7x7mm_P0.4mm_EP3.2x3.2mm", MPN="RP2040")
    # 2 Mbytes hold the program twice, which allows an update that can be undone.
    add("U302", "W25Q16_SO8", "W25Q16JV", "Package_SO:SOIC-8_5.3x5.3mm_P1.27mm", MPN="W25Q16JVSSIQ")
    add("U303", "USBLC6_SOT23_6", "USBLC6-2SC6", "Package_TO_SOT_SMD:SOT-23-6", MPN="USBLC6-2SC6")
    # A linear regulator again: a switching one would add its own noise beside the converters.
    add("U304", "AP2112K", "AP2112K-3.3", "Package_TO_SOT_SMD:SOT-23-5", MPN="AP2112K-3.3TRG1")
    add("Y301", "CRYSTAL_3225", "12 MHz", "Crystal:Crystal_SMD_3225-4Pin_3.2x2.5mm", MPN="ABM8-272-T3")
    add("J301", "Conn_3", "SWD", "Connector_PinHeader_2.54mm:PinHeader_1x03_P2.54mm_Vertical")
    add("J302", "USB_C_16P", "USB", "Connector_USB:USB_C_Receptacle_HRO_TYPE-C-31-M-12", MPN="TYPE-C-31-M-12")
    add("SW301", "SW_Push", "BOOTSEL", PUSH, MPN="PTS810SJM250SMTRLFS")
    add("SW302", "SW_Push", "RESET", PUSH, MPN="PTS810SJM250SMTRLFS")
    add("FB301", "FerriteBead", "600R 0.5A", "Inductor_SMD:L_0805_2012Metric", MPN="BLM21AG601SN1D")
    add("D301", "LED", "GREEN", "LED_SMD:LED_0805_2012Metric")
    for ref, value in (("R301", "10k"), ("R302", "1k"), ("R303", "10k"), ("R304", "1k"), ("R305", "27"), ("R306", "27"),
                       ("R307", "5.1k"), ("R308", "5.1k"), ("R309", "10k"), ("R310", "15k"), ("R311", "330")):
        add(ref, "R", value, R0805, Tolerance="1 %")
    for ref, value in (("C301", "15p"), ("C302", "15p"), ("C303", "1u"), ("C304", "100n"), ("C305", "100n"),
                       ("C315", "1u")):
        add(ref, "C", value, C0603)
    # Small parts, to be put close to the pins.  One for each supply pin of U301, and C314 for the memory.
    for i in range(306, 315):
        add(f"C{i}", "C", "100n", C0603)
    # Reserve of the regulator and of the two sides of FB301.
    for ref in ("C316", "C317", "C318"):
        add(ref, "C", "10u", C0805, Dielectric="X5R")
    return parts


def processor(sh):
    """Places and joins the parts: supplies at the top, memory, clock and USB on the left, signals on the right."""

    def place(ref, x, y, rot=0, text="auto", **options):
        sh.place(ref, *at(x, y), rot=rot, text=text, **options)

    def net(name, pins, *paths):
        """Declares the pins of a net and draws its wires, each one a list of points."""
        sh.wire_net(name, pins.split())
        for points in paths:
            sh.route(name, [at(x, y) for x, y in points])

    place("U301", 130, 64, text=((-25.4, 63.4, "left"), (-12.7, 63.4, "left")))

    # ---------------------------------------------------------------- supplies
    sh.note("3.3 V", *at(-16, -4), size=2.0)
    place("U304", 18, 14)
    place("C316", 0, 15)
    sh.rail("C316.1", "VCC")
    net("VCC", "U304.1 U304.3", [(0, 12), (12, 12)], [(12, 14), (9, 14), (9, 12)])
    sh.nc("U304.4")
    place("C317", 32, 15)
    sh.rail("C317.1", "+3V3")
    # The clean 3.3 V of the converters: FB301 stops the noise of the processor.
    place("FB301", 43, 12, 90, text="T")
    net("+3V3", "U304.5 FB301.1", [(24, 12), (40, 12)])
    place("C318", 54, 15)
    sh.rail("C318.1", "+3V3A", flag=True)
    net("+3V3A", "FB301.2 C318.1", [(46, 12), (54, 12)])

    sh.rail("U301.1", "+3V3", length=6 * G)
    supplies = [f"U301.{pin}" for pin in (*IOVDD[1:], 48, 43, 44)]
    net("+3V3", " ".join(supplies), [(112, 8), (136, 8)], *([(x, 8), (x, 12)] for x in range(115, 137, 3)))
    # 1.1 V of the processor core, made by the processor itself.  Nothing else may use it.
    for ref, x in (("C303", 158), ("C304", 170), ("C305", 182)):
        place(ref, x, 7)
        sh.rail(f"{ref}.2", "GND")
    net("CORE_1V1", "U301.45 U301.23 U301.50 C303.1 C304.1 C305.1", [(140, 12), (140, 4), (182, 4)],
        [(143, 12), (143, 4)], [(146, 12), (146, 4)])
    refs = [f"C{i}" for i in range(306, 316)]
    for i, ref in enumerate(refs):
        place(ref, 70 + 12 * i, 128)
        sh.rail(f"{ref}.2", "GND")
    sh.rail("C306.1", "+3V3")
    net("+3V3", " ".join(f"{ref}.1" for ref in refs[1:]), [(70, 125), (178, 125)])
    sh.note("One capacitor against each supply pin of U301 and U302", *at(70, 138))

    # ---------------------------------------------------------------- reset and debugger
    place("R303", 98, 12)
    sh.rail("R303.1", "+3V3")
    place("SW302", 74, 19)
    net("RUN", "U301.26 R303.2 SW302.2", [(78, 19), (108, 19)], [(98, 15), (98, 19)],
        [(88, 19), (88, 16)])
    # The Raspberry Pi can also reset and program this processor, to update an analyser from a distance.
    sh.port("RUN", *at(88, 16), 1, "input")
    # Order of the Raspberry Pi debug probe.
    place("J301", 84, 28, mirror=True, text=((-2.5, -5.4, "right"), (-2.5, -3.2, "right")))
    net("SWCLK", "U301.24 J301.1", [(88, 26), (92, 26), (92, 24), (108, 24)], [(92, 26), (98, 26)])
    net("SWDIO", "U301.25 J301.3", [(88, 30), (92, 30), (92, 33), (108, 33)], [(92, 30), (98, 30)])
    sh.port("SWCLK", *at(98, 26), 2, "input")
    sh.port("SWDIO", *at(98, 30), 2, "bidirectional")
    sh.rail("J301.2", "GND", length=2 * G)

    # ---------------------------------------------------------------- program memory
    place("U302", 50, 55, text=((-10.2, -15.4, "left"), (3, -15.4, "left")))
    sh.rail("U302.8", "+3V3")
    place("R301", 98, 44)
    sh.rail("R301.1", "+3V3")
    # Hold SW301 during a reset: the board then shows up as a USB disk that accepts a new program.
    place("R302", 84, 41, 90, text="T")
    place("SW301", 74, 41)
    # R301 keeps the memory asleep while its supply rises.
    net("QSPI_SS", "U301.56 U302.1 R301.2 R302.2", [(60, 48), (108, 48)], [(98, 47), (98, 48)],
        [(87, 41), (90, 41), (90, 48)])
    net("BOOT", "SW301.2 R302.1", [(78, 41), (81, 41)])
    for name, mcu, flash, y in (("QSPI_CLK", 52, 6, 51), ("QSPI_D0", 53, 5, 54), ("QSPI_D1", 55, 2, 57),
                                ("QSPI_D2", 54, 3, 60), ("QSPI_D3", 51, 7, 63)):
        net(name, f"U301.{mcu} U302.{flash}", [(60, y), (108, y)])

    # ---------------------------------------------------------------- clock
    place("Y301", 84, 78, text=((4.4, -1.6, "left"), (4.4, 0.6, "left")))
    place("C301", 66, 77, text="R")
    place("C302", 90, 85, text="R")
    place("R304", 98, 82, 90, text="T")
    # R304 limits the power in the crystal.  Its value and C301, C302 belong to this crystal: change them together.
    net("XIN", "U301.20 Y301.1 C301.1", [(66, 74), (108, 74)])
    net("XTAL", "Y301.3 C302.1 R304.1", [(84, 82), (95, 82)])
    net("XOUT", "R304.2 U301.21", [(101, 82), (108, 82)])
    sh.rail("Y301.4", "GND", length=2 * G, turn=(1, 2 * G))
    net("GND", "Y301.2", [(79, 77), (77, 77), (77, 79)])

    # ---------------------------------------------------------------- USB
    # U303 stands between the connector and everything else: a hand touching the cable must not reach the processor.
    place("J302", 14, 95, text=((-10.2, -25.4, "left"), (0, -25.4, "left")))
    place("U303", 74, 99, text=((3, 10.2, "left"), (3, 12.4, "left")))
    place("R305", 98, 97, 90, text="T")
    place("R306", 98, 101, 90, text="B")
    net("USB_D+", "J302.A6 J302.B6 U303.1", [(24, 97), (66, 97)], [(24, 99), (28, 99), (28, 97)])
    net("USB_D-", "J302.A7 J302.B7 U303.3", [(24, 101), (66, 101)], [(24, 103), (28, 103), (28, 101)])
    net("USB_P", "U303.6 R305.1", [(82, 97), (95, 97)])
    net("USB_M", "U303.4 R306.1", [(82, 101), (95, 101)])
    net("USB_DP", "R305.2 U301.47", [(101, 97), (108, 97)])
    net("USB_DM", "R306.2 U301.46", [(101, 101), (108, 101)])
    # They tell the computer that this is a device; without them a USB-C to USB-C cable gives nothing.
    place("R307", 36, 89, 90, text="T")
    place("R308", 49, 93, 90, text="T")
    net("CC1", "J302.A5 R307.1", [(24, 89), (33, 89)])
    net("CC2", "J302.B5 R308.1", [(24, 93), (46, 93)])
    net("VBUS", "J302.A4 J302.A9 J302.B4 J302.B9 U303.5 R309.2", [(24, 79), (60, 79), (60, 89), (74, 89), (74, 91)],
        [(27, 70), (27, 85), (24, 85)], [(24, 81), (27, 81)], [(24, 83), (27, 83)])
    # The USB standard forbids pulling D+ up while the cable is absent, so the program must know.  5 V becomes 3 V.
    place("R309", 27, 67, text="L")
    place("R310", 36, 67)
    net("VBUS_SENSE", "R309.1 R310.1", [(18, 64), (36, 64)])
    sh.port("VBUS_SENSE", *at(18, 64), 0, "output")
    for pin in ("A8", "B8"):
        sh.nc(f"J302.{pin}")
    # The metal shell is on the ground of the board: the computer and the analyser then share their grounds.
    sh.rail("J302.A1", "GND", length=4 * G)
    net("GND", "J302.A12 J302.B1 J302.B12 J302.SH", [(7, 115), (15, 115)], *([(x, 113), (x, 115)] for x in (9, 11, 13, 15)))

    # ---------------------------------------------------------------- signals
    for gpio, pin in enumerate(GPIO_PINS):
        y = 19 + 3 * gpio
        if gpio == 25:
            place("R311", 180, y, 90, text="T")
            place("D301", 192, y, 180, text="T")
            net("LED_CPU", f"U301.{pin} R311.1", [(152, y), (177, y)])
            net("LED_CPU_A", "R311.2 D301.2", [(183, y), (189, y)])
            sh.rail("D301.1", "GND")
        elif gpio in GPIO:
            name = GPIO[gpio]
            shape = "input" if name in INPUTS else "bidirectional" if name in BOTH_WAYS else "output"
            sh.port(name, *at(158, y), 2, shape)
            net(name, f"U301.{pin}", [(152, y), (158, y)])
        else:
            # Free GPIO.  Its programmable pull-down is on after a reset, so it does not float.
            sh.nc(f"U301.{pin}")

    for pin in ("C316.2", "U304.2", "C317.2", "C318.2", "SW301.1", "SW302.1", "U301.19", "U301.57", "U302.4", "C301.2",
                "C302.2", "U303.2", "R307.2", "R308.2", "R310.2"):
        sh.rail(pin, "GND")
