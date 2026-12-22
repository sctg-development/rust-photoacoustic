"""Temperature of the gas cell: a Peltier that cools, a resistor that heats, and two thermistors.

The cell is a heavy block of steel kept between 30 and 60 degrees C.  It is slow, so the program of the processor does the
regulation; this page only holds the power switches and what must stay true when the program is wrong.

1. Never both.  U431 has one input and one enable for each load.  Both inputs receive CMD_CELL; the enables are opposite,
   because Q433 inverts CELL_HEAT.  Whatever the program writes, only one load can be on.

   | CMD_CELL | CELL_HEAT | Result |
   |---|---|---|
   | 0 | any | both off; also the state while the processor is absent or in reset |
   | 1 | 0 | cooling |
   | 1 | 1 | heating |

2. Never too hot.  A thermostat fixed on the cell cuts the supply of both loads, without any program.  It must open above
   the highest temperature in use, and carry 4 A.  Without a thermostat, the cable must join contacts 1 and 4.

3. Never noisy.  The microphones listen to a few kHz, so nothing here may switch near this frequency:

   - Peltier: 100 kHz on CMD_CELL.  L432, C434 and C435 turn the pulses into an almost continuous current (0.6 A of ripple
     in the coil, 50 mV on the Peltier).  A Peltier cools less with a pulsed current, and ages when switched slowly;
   - resistor: on and off, one period per second.  It has no filter, and its cable must not carry fast edges.

What the program must do: put CMD_CELL at 0 for 10 ms before it changes CELL_HEAT, so that L432 is empty; and stop when
a thermistor reads near 0 V (short circuit) or near 3.3 V (cut wire, which otherwise looks like a very cold cell).
"""
from schematic import G, Part
from sheet_pi import C1210
from sheets import C0805, R0805, at


def cell_parts():
    """Parts of the page, `{ref: Part}`, numbered from 431."""
    parts = {}

    def add(ref, sym, value, footprint, **fields):
        parts[ref] = Part(ref, sym, value, footprint, fields)

    # Six contacts, while the 12 V connectors J7 and J8 have four: the cables cannot be exchanged.
    add("J431", "CELL_LOADS", "GAS CELL", "Connector_Molex:Molex_Mini-Fit_Jr_5566-06A_2x03_P4.20mm_Vertical")
    add("J432", "Conn_4", "CELL SENSORS", "Connector_JST:JST_XH_B4B-XH-A_1x04_P2.50mm_Vertical", MPN="B4B-XH-A")
    # The resistor takes 2.5 A.  A short circuit in the cell must not blow F211, which feeds the laser too.
    add("F431", "Fuse", "4A slow", "Fuse:Fuse_Littelfuse-NANO2-451_453", MPN="0452004.MRL")
    add("U431", "UCC27524A_SO8", "UCC27524A", "Package_SO:SOIC-8_3.9x4.9mm_P1.27mm", MPN="UCC27524ADR")
    for ref in ("Q431", "Q432"):
        add(ref, "NMOS_GDS", "AOD4184A", "Package_TO_SOT_SMD:TO-252-2", MPN="AOD4184A")
    add("Q433", "NMOS_GSD", "AO3400A", "Package_TO_SOT_SMD:SOT-23", MPN="AO3400A")
    for ref in ("D431", "D432"):
        add(ref, "D_Schottky", "B540C", "Diode_SMD:D_SMC", MPN="B540C-13-F")
    # No footprint in the library for these two coils, as for L401 and L402.
    add("L431", "L", "2.2u 4A", "", MPN="SRP4020TA-2R2M")
    add("L432", "L", "47u 6.5A", "", MPN="SRP1265A-470M")
    for ref in ("C431", "C432", "C434", "C435"):
        add(ref, "C", "10u 50V", C1210, Dielectric="X7R")
    # Its series resistance damps L431, like C404 on the page of the Raspberry Pi.
    add("C433", "C_Polarized", "100u 35V", "Capacitor_SMD:CP_Elec_8x10", MPN="EEEFK1V101P")
    for ref, value in (("C436", "1u"), ("C437", "100n"), ("C438", "100n"), ("C439", "100n")):
        add(ref, "C", value, C0805, Dielectric="X7R")
    for ref, value in (("R431", "10"), ("R432", "10"), ("R433", "10k"), ("R434", "10k"), ("R435", "10k"),
                       ("R436", "10k"), ("R437", "10k"), ("R440", "4.7k"), ("R441", "4.7k")):
        add(ref, "R", value, R0805, Tolerance="1 %")
    # Above the thermistors: their error goes straight into the temperature.  Made for 10k thermistors.
    for ref in ("R438", "R439"):
        add(ref, "R", "10k", R0805, Tolerance="0.1 %")
    return parts


def cell(sh):
    """Places and joins the parts: commands on the left, loads on the right, thermistors below."""

    def place(ref, x, y, rot=0, text="auto", **options):
        sh.place(ref, *at(x, y), rot=rot, text=text, **options)

    def net(name, pins, *paths):
        """Declares the pins of a net and draws its wires, each one a list of points."""
        sh.wire_net(name, pins.split())
        for points in paths:
            sh.route(name, [at(x, y) for x, y in points])

    def port(name, x, y, out, shape):
        sh.port(name, *at(x, y), out, shape)

    # ---------------------------------------------------------------- supply of both loads
    sh.note("GAS CELL TEMPERATURE", *at(-14, -13), size=2.0)
    place("J431", 190, 20, text=((-12.7, 39.5, "left"), (0, 39.5, "left")))
    place("F431", 0, -6, 90, text="T")
    sh.rail("F431.1", "+12V")
    # The current goes through the thermostat of the cell before it reaches anything else.
    net("CELL_FUSED", "F431.2 J431.1", [(3, -6), (178, -6)])
    place("L431", 12, 6, 90, text="B")
    net("CELL_THERMOSTAT", "J431.4 L431.1", [(178, -2), (4, -2), (4, 6), (9, 6)])
    for ref, x in (("C431", 24), ("C432", 36), ("C433", 48)):
        place(ref, x, 9)
        sh.rail(f"{ref}.2", "GND")

    # ---------------------------------------------------------------- Peltier: step-down converter, load on the 12 V side
    place("D431", 120, 9, 270)
    place("L432", 134, 12, 90, text="B")
    place("C434", 146, 9)
    place("C435", 158, 9)
    place("Q431", 112, 30, text="R")
    net("PELTIER_SW", "Q431.2 D431.2 L432.1", [(114, 26), (114, 12), (131, 12)])
    net("PELTIER-", "L432.2 C434.2 C435.2 J431.5", [(137, 12), (178, 12)])
    # ---------------------------------------------------------------- resistor
    # D432 only takes the energy of the cable: a resistor has almost no inductance.
    place("D432", 126, 43, 270)
    place("Q432", 112, 54, text="R")
    net("HEATER-", "Q432.2 D432.2 J431.6", [(114, 50), (114, 46), (178, 46)])
    net("12V_CELL", "L431.2 C431.1 C432.1 C433.1 D431.1 C434.1 C435.1 J431.2 J431.3 D432.1", [(15, 6), (178, 6)],
        [(170, 6), (170, 40)], [(126, 40), (178, 40)])

    # ---------------------------------------------------------------- driver
    # Fed with 5 V and not 12 V: a surge of the 12 V may reach 24 V and the driver only accepts 20 V.
    place("U431", 74, 42, text=((-12.7, -22.5, "left"), (2.5, -22.5, "left")))
    sh.rail("U431.6", "VCC")
    for channel, pin, series, down, gate, y in (("A", 7, "R431", "R433", "Q431", 30), ("B", 5, "R432", "R434", "Q432", 54)):
        place(series, 93, y, 90, text="T")
        place(down, 102, y + 3, text="L")
        net(f"CELL_OUT{channel}", f"U431.{pin} {series}.1", [(86, y), (90, y)])
        net(f"CELL_GATE{channel}", f"{series}.2 {down}.1 {gate}.1", [(96, y), (108, y)])
        sh.rail(f"{down}.2", "GND")
        sh.rail(f"{gate}.3", "GND")
    port("CMD_CELL", 14, 40, 0, "input")
    port("CELL_HEAT", 14, 56, 0, "input")
    # Both commands are low while the processor starts.
    place("R435", 34, 43)
    place("R436", 34, 59)
    net("CMD_CELL", "R435.1 U431.2 U431.4", [(14, 40), (56, 40)], [(56, 34), (56, 50)], [(56, 34), (62, 34)],
        [(56, 50), (62, 50)])
    place("Q433", 36, 28, text="R")
    place("R437", 54, 21)
    sh.rail("R437.1", "+3V3")
    net("CELL_HEAT", "R436.1 U431.8 Q433.1", [(14, 56), (59, 56), (59, 54), (62, 54)], [(22, 56), (22, 28), (32, 28)])
    net("CELL_COOL", "Q433.3 R437.2 U431.1", [(38, 24), (54, 24), (54, 30), (62, 30)])
    # To be put against pins 6 and 3 of U431.
    place("C436", 130, 73)
    place("C437", 142, 73)
    sh.rail("C436.1", "VCC", length=3 * G)
    net("VCC", "C436.1 C437.1", [(130, 70), (142, 70)])

    # ---------------------------------------------------------------- thermistors
    sh.note("THERMISTORS 10k", *at(-14, 82), size=2.0)
    # Fed by the supply of the measurements, and compared by the processor with the same 3.3 V: its error cancels.
    place("J432", 0, 98, mirror=True, text=((2.5, 8.2, "right"), (2.5, 10.4, "right")))
    for signal, pin, upper, series, capacitor, y in (("CELL_TEMP", 1, "R438", "R440", "C438", 96),
                                                     ("SINK_TEMP", 3, "R439", "R441", "C439", 122)):
        place(upper, 26, y - 3)
        place(series, 42, y, 90, text="T")
        place(capacitor, 54, y + 3)
        sh.rail(f"{upper}.1", "+3V3A")
        bend = [(4, y)] if pin == 1 else [(4, 100), (16, 100), (16, y)]
        net(f"{signal}_NTC", f"J432.{pin} {upper}.2 {series}.1", [*bend, (39, y)])
        port(signal, 66, y, 2, "output")
        net(signal, f"{series}.2 {capacitor}.1", [(45, y), (66, y)])
        sh.rail(f"{capacitor}.2", "GND")
    sh.note("1-2: gas cell    3-4: hot side of the Peltier", *at(-14, 134))
    sh.note("Thermostat on the cell: contacts 1 and 4 of J431.\nWithout a thermostat, join them in the cable.", *at(176, 58))
    for pin in ("J432.2", "J432.4", "R435.2", "R436.2", "Q433.2", "C436.2", "C437.2", "U431.3"):
        sh.rail(pin, "GND")
