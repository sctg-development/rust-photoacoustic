"""Measurements, modulation of the laser and commands: everything between the processor and the analog pages.

New: on the original system these functions were on other boards, behind J3 and J5.

1. Measurements.  U331 and U332 measure eight voltages with 16 bits.  They are slow (860 per second at most, for all
   the inputs of one chip together) and precise: they watch the mean values, not the modulation.  Each input has a
   divider, because their supply is 3.3 V and the signals go higher, and a capacitor that removes the modulation.

   | Input | Signal | Volts at the input for 1 V of signal |
   |---|---|---|
   | U331 0 | laser current | 0.600 |
   | U331 1 | laser temperature | 0.600 |
   | U331 2 | TEC current | 0.577, R39 included |
   | U331 3 | 12 V input | 0.204 |
   | U332 0, 1 | both wires of the laser | 0.194 of the real voltage, R69 to R72 included |
   | U332 2 | laser supply before the relays | 0.204 |
   | U332 3 | 5 V | 0.500 |

   U332 input 2 shows the position of SW1 while the relays are still open.  The program must compare it with the memory
   of the laser key, and refuse to start a 2 V laser on a 13 V supply.

2. Modulation.  U333 is an audio DAC: a sine wave of a few kHz is its trade, and its own noise is far below the one of
   the laser current.  It has no output capacitor: its output is centred on 0 V, so it does not move the mean current.
   R345 makes a divider with R6 of the current source.  Full scale is 1.46 V peak on MODUL_LASER, which is 88 mA or
   289 mA peak according to JP2.  The program sets the real amplitude, much smaller.  ../doc/modulation.md gives the
   value of R345 for another range; the program must know it too.

   DAC_BCK and DAC_LRCK also clock the converter of the microphones, on their own page: they must never stop.

3. Commands.  The processor gives 3.3 V, too low for the BS170 transistors and for the latch of the laser key, which
   need up to 3.5 V.  U334 accepts 3.3 V and gives 5 V.  The two precise DACs do not need it: 2.4 V is enough for them.
   When the processor is absent, starting or in reset, R347 to R350 choose: laser off, TEC off, laser supply on, and
   Q2 held off.
"""
from schematic import G, Part
from sheets import C0805, R0805, at

C0603 = "Capacitor_SMD:C_0603_1608Metric"

# For each input: signal, resistor above, value, resistor below, value, filter capacitor.
CHANNELS = {"U331": (("I_READ_LAS", "R331", "10k", "R332", "15k", "C331"), ("DELTA_T", "R333", "10k", "R334", "15k", "C332"),
                     ("I_READ_TEC", "R335", "10k", "R336", "15k", "C333"), ("+12V", "R337", "39k", "R338", "10k", "C334")),
            "U332": (("V_LASER+", "R339", "10k", "R340", "15k", "C335"), ("V_LASER-", "R341", "10k", "R342", "15k", "C336"),
                     ("+VLASER_01", "R343", "39k", "R344", "10k", "C337"), ("VCC", "R351", "10k", "R352", "10k", "C338"))}
RAILS = ("+12V", "VCC")
# Command of the processor, 5 V output, input and output pins of U334, resistor, level at rest.
COMMANDS = (("CMD_LAS", "ON/OFF_LAS", 2, 18, "R347", "GND"), ("CMD_OFF", "LASER_OFF", 3, 17, "R348", "+3V3"),
            ("CMD_TEC", "ON/OFF_TEC", 4, 16, "R349", "GND"), ("CMD_REG", "ON/OFF_REG", 5, 15, "R350", "GND"))


def converter_parts():
    """Parts of the page, `{ref: Part}`, numbered from 331."""
    parts = {}

    def add(ref, sym, value, footprint, **fields):
        parts[ref] = Part(ref, sym, value, footprint, fields)

    for chip, channels in CHANNELS.items():
        add(chip, "ADS1115_MSOP10", "ADS1115", "Package_SO:MSOP-10_3x3mm_P0.5mm", MPN="ADS1115IDGSR")
        for _, upper, upper_value, lower, lower_value, capacitor in channels:
            # 0.1 %: the error of the dividers goes straight into the measurements.
            add(upper, "R", upper_value, R0805, Tolerance="0.1 %")
            add(lower, "R", lower_value, R0805, Tolerance="0.1 %")
            add(capacitor, "C", "100n", C0603)
    # The PCM5102A has the same pins and less noise (112 dB, not 100): fit it instead if the modulation is too noisy.
    add("U333", "PCM5102_TSSOP20", "PCM5100A", "Package_SO:TSSOP-20_4.4x6.5mm_P0.65mm", MPN="PCM5100APWR")
    add("U334", "74AHCT541_TSSOP20", "74AHCT541", "Package_SO:TSSOP-20_4.4x6.5mm_P0.65mm", MPN="SN74AHCT541PWR")
    for ref, value in (("R345", "3.9k"), ("R346", "2.2k"), ("R347", "10k"), ("R348", "10k"), ("R349", "10k"),
                       ("R350", "10k"), ("R353", "4.7k"), ("R354", "4.7k"), ("R355", "10k"), ("R356", "20k")):
        add(ref, "R", value, R0805, Tolerance="1 %")
    # C0G: other ceramics change with the voltage and would distort the sine wave.
    add("C339", "C", "2.2n", C0805, Dielectric="C0G")
    for ref in ("C340", "C341"):
        add(ref, "C", "2.2u", C0805, Dielectric="X7R")
    for ref in ("C342", "C343", "C344", "C345", "C347", "C348", "C349"):
        add(ref, "C", "100n", C0603)
    add("C346", "C", "10u", C0805, Dielectric="X5R")
    return parts


def converters(sh):
    """Places and joins the parts: measurements on the left, modulation and commands on the right."""

    def place(ref, x, y, rot=0, text="auto"):
        sh.place(ref, *at(x, y), rot=rot, text=text)

    def net(name, pins, *paths):
        """Declares the pins of a net and draws its wires, each one a list of points."""
        sh.wire_net(name, pins.split())
        for points in paths:
            sh.route(name, [at(x, y) for x, y in points])

    def port(name, x, y, out, shape):
        sh.port(name, *at(x, y), out, shape)

    # ---------------------------------------------------------------- measurements
    sh.note("MEASUREMENTS", *at(-16, -12), size=2.0)
    for chip, top in (("U331", 0), ("U332", 64)):
        place(chip, 58, top + 20, text=((3, -34, "left"), (3, -31.8, "left")))
        for i, (signal, upper, _, lower, _, capacitor) in enumerate(CHANNELS[chip]):
            y = top + 13 * i
            place(upper, 10, y, 90, text="T")
            place(lower, 22, y + 3)
            place(capacitor, 34, y + 3)
            if signal in RAILS:
                sh.rail(f"{upper}.1", signal)
            else:
                port(signal, 2, y, 0, "input")
                net(signal, f"{upper}.1", [(2, y), (7, y)])
            net(f"{chip}_IN{i}", f"{upper}.2 {lower}.1 {capacitor}.1 {chip}.{4 + i}", [(13, y), (48, y)])
            sh.rail(f"{lower}.2", "GND")
            sh.rail(f"{capacitor}.2", "GND")
        sh.rail(f"{chip}.8", "+3V3A")
        sh.rail(f"{chip}.3", "GND")
    # The ADDR pin gives each chip its own address: 0x48 and 0x49.
    sh.rail("U331.1", "GND")
    sh.rail("U332.1", "+3V3A")
    # The program waits for the known duration of a conversion: the ready outputs would need two more GPIO.
    sh.nc("U331.2")
    sh.nc("U332.2")
    place("R353", 78, 9, text="L")
    place("R354", 84, 9)
    sh.rail("R353.1", "+3V3", length=2 * G)
    sh.rail("R354.1", "+3V3", length=2 * G)
    port("I2C_SDA", 90, 50, 2, "bidirectional")
    port("I2C_SCL", 90, 44, 2, "input")
    net("I2C_SDA", "U331.9 U332.9 R353.2", [(78, 12), (78, 84), (68, 84)], [(68, 20), (78, 20)], [(78, 50), (90, 50)])
    net("I2C_SCL", "U331.10 U332.10 R354.2", [(84, 12), (84, 80), (68, 80)], [(68, 16), (84, 16)], [(84, 44), (90, 44)])

    # ---------------------------------------------------------------- modulation
    sh.note("LASER MODULATION", *at(112, -12), size=2.0)
    place("U333", 150, 20, text=((-15.2, -25.4, "left"), (10, -25.4, "left")))
    for name, pin, y in (("DAC_BCK", 13, 6), ("DAC_DIN", 14, 10), ("DAC_LRCK", 15, 14), ("DAC_ON", 17, 18)):
        port(name, 128, y, 0, "input")
        net(name, f"U333.{pin}", [(128, y), (136, y)])
    # Pin 12 on ground: the DAC makes its own clock from DAC_BCK.  The three others: I2S format, linear phase filter.
    sh.rail("U333.10", "GND", length=4 * G, turn=(1, 3 * G))
    net("GND", "U333.12 U333.16 U333.11", [(136, 24), (132, 24), (132, 33)], [(136, 27), (132, 27)], [(136, 30), (132, 30)])
    sh.rail("U333.1", "+3V3A", length=4 * G)
    net("+3V3A", "U333.8 U333.20", [(145, -2), (155, -2), (155, 0)], [(150, -2), (150, 0)])
    sh.rail("U333.3", "GND", length=4 * G)
    net("GND", "U333.9 U333.19", [(145, 41), (155, 41), (155, 39)], [(150, 41), (150, 39)])
    place("R345", 178, 6, 90, text="T")
    sh.note("R345 sets the modulation range: 88 mA (JP2 low) or 289 mA (JP2 high) peak.\nOther values: doc/modulation.md", *at(168, -8))
    place("C339", 190, 9)
    port("MODUL_LASER", 202, 6, 2, "output")
    net("DAC_OUT", "U333.6 R345.1", [(164, 6), (175, 6)])
    net("MODUL_LASER", "R345.2 C339.1", [(181, 6), (202, 6)])
    sh.nc("U333.7")
    # Charge pump of the DAC: it makes the negative supply that lets the output be centred on 0 V.
    place("C340", 176, 21)
    net("PUMP+", "U333.2 C340.1", [(164, 18), (176, 18)])
    net("PUMP-", "U333.4 C340.2", [(164, 24), (176, 24)])
    place("C341", 190, 32)
    net("DAC_NEG", "U333.5 C341.1", [(164, 29), (190, 29)])
    place("C342", 176, 37)
    net("DAC_1V8", "U333.18 C342.1", [(164, 34), (176, 34)])
    for ref, x in (("C343", 212), ("C344", 224), ("C345", 236), ("C346", 248), ("C347", 260), ("C348", 272)):
        place(ref, x, 32)
        sh.rail(f"{ref}.2", "GND")
    sh.rail("C343.1", "+3V3A")
    net("+3V3A", "C344.1 C345.1 C346.1 C347.1 C348.1", [(212, 29), (272, 29)])
    sh.note("C343 to C346: U333.   C347: U331.   C348: U332", *at(212, 42))

    # ---------------------------------------------------------------- commands
    sh.note("COMMANDS, 3.3 V TO 5 V", *at(112, 49), size=2.0)
    place("U334", 150, 92, text=((-12.7, -47.4, "left"), (3, -47.4, "left")))
    sh.rail("U334.20", "VCC")
    sh.rail("U334.10", "GND")
    for i, (command, output, pin_in, pin_out, resistor, rest) in enumerate(COMMANDS):
        y = 60 + 13 * i
        port(command, 104, y, 0, "input")
        up = rest != "GND"
        place(resistor, 124 if up else 116, y - 3 if up else y + 3)
        sh.rail(f"{resistor}.{1 if up else 2}", rest)
        net(command, f"U334.{pin_in} {resistor}.{2 if up else 1}", [(104, y), (138, y)])
        port(output, 170, y, 2, "output")
        net(output, f"U334.{pin_out}", [(162, y), (170, y)])
    # Free inputs must not float: they would oscillate and heat the chip.
    sh.rail("U334.19", "GND", length=4 * G, turn=(1, 3 * G))
    net("GND", "U334.6 U334.7 U334.8 U334.9 U334.1", [(138, 109), (134, 109), (134, 125)],
        *([(138, y), (134, y)] for y in (112, 115, 118, 122)))
    for pin in (11, 12, 13, 14):
        sh.nc(f"U334.{pin}")
    place("C349", 190, 116)
    sh.rail("C349.1", "VCC")

    # ---------------------------------------------------------------- laser key, processor side
    sh.note("LASER KEY", *at(212, 49), size=2.0)
    place("R346", 232, 67)
    sh.rail("R346.1", "+3V3")
    port("KEY_ID", 226, 74, 0, "bidirectional")
    net("KEY_ID", "R346.2", [(226, 74), (232, 74), (232, 70)])
    # 5 V to 3.3 V: the inputs of the processor do not accept 5 V.
    port("LAS_ARMED", 226, 88, 0, "input")
    place("R355", 238, 88, 90, text="T")
    place("R356", 250, 91)
    port("ARMED_3V3", 258, 88, 2, "output")
    net("LAS_ARMED", "R355.1", [(226, 88), (235, 88)])
    net("ARMED_3V3", "R355.2 R356.1", [(241, 88), (258, 88)])
    for pin in ("C339.2", "C341.2", "C342.2", "C349.2", "R356.2"):
        sh.rail(pin, "GND")
