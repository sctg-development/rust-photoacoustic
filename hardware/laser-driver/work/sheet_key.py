"""Laser key and hardware protection of the laser.  New: nothing of this page exists on the original board.

Why: one board drives lasers from 0.3 A to 1.3 A.  A wrong setting, a wrong program or the cable of another laser must
not destroy a laser that costs more than the board.  The limits therefore stay with the laser: a small connector, the
key, is fixed to its cable and holds two resistors, a link and a memory.

| Key contact | Content of the key |
|---|---|
| 1 to 3 | R_LAS: limit of the laser current |
| 10 to 5 | R_TEC: limit of the TEC current |
| 6 to 7 | link: without it, the laser stays off |
| 9 to 4 | DS2431 memory: type, serial number and calibration of the laser, read by the program |
| 2, 4, 8 | ground |

Rule followed everywhere: an open contact, a missing key or a missing supply gives less current, never more.  The
ground contacts stand around contact 3, so that a short circuit beside it lowers the limit as well.

How the protection works:

1. U221A compares the voltage of R23 (1 V per ampere) with the limit given by the key.  It sees the real current,
   modulation included, whatever the DAC or the program does.
2. U221B watches the fault output of the TEC controller: thermistor cut or shorted.
3. Either one clears U222.  It stays cleared until ON/OFF_LAS goes low then high: the laser never comes back alone.
4. LAS_LOCK then switches Q2 off in a few microseconds through Q3, and LAS_ARMED opens the two relays through the link.

Without a key the limit is 0 V.  R230 adds 11 mV to the measured side, so that U221A still trips at zero current in
spite of its own offset (9 mV at most).
"""
from schematic import G, Part
from sheets import C0805, R0805, at


def key_parts():
    """Parts of the page, `{ref: Part}`.  The parts inside the key are not here: the key is another assembly."""
    parts = {}

    def add(ref, sym, value, footprint, **fields):
        parts[ref] = Part(ref, sym, value, footprint, fields)

    # Locked and polarised, so that vibrations or a hurried hand cannot leave it half inserted.
    add("J211", "LASER_KEY", "LASER KEY", "Connector_Molex:Molex_Micro-Fit_3.0_43045-1012_2x05_P3.00mm_Vertical",
        MPN="43045-1012")
    add("U221", "LM393_SO8", "LM393", "Package_SO:SOIC-8_3.9x4.9mm_P1.27mm", MPN="LM393DR")
    add("U222", "74LVC1G74_DCU", "74LVC1G74", "Package_SO:VSSOP-8_2.3x2mm_P0.5mm", MPN="SN74LVC1G74DCUR")
    # R221 and R222 are 0.1 %: with R23 they set the accuracy of the limit.
    for ref, value, tolerance in (("R221", "23.2k", "0.1 %"), ("R222", "10k", "0.1 %"), ("R223", "1k", "1 %"),
                                  ("R224", "1k", "1 %"), ("R225", "10k", "1 %"), ("R226", "100", "1 %"),
                                  ("R228", "1k", "1 %"), ("R229", "10k", "1 %"), ("R230", "470k", "1 %")):
        add(ref, "R", value, R0805, Tolerance=tolerance)
    for ref, value in (("C221", "1n"), ("C222", "10n"), ("C223", "100n"), ("C224", "100n"), ("C225", "100n")):
        add(ref, "C", value, C0805)
    return parts


def key(sh):
    """Places and joins the parts: the key on the left, the protection on the right."""

    def place(ref, x, y, rot=0, text="auto"):
        sh.place(ref, *at(x, y), rot=rot, text=text)

    def net(name, pins, *paths):
        """Declares the pins of a net and draws its wires, each one a list of points."""
        sh.wire_net(name, pins.split())
        for points in paths:
            sh.route(name, [at(x, y) for x, y in points])

    def port(name, x, y, out, shape):
        sh.port(name, *at(x, y), out, shape)

    sh.note("LASER KEY AND HARDWARE LIMITS", *at(-14, -10), size=2.0)
    place("J211", 0, 64, text=((-12.7, -55.6, "left"), (0, -55.6, "left")))
    for pin in (2, 4, 8):
        sh.rail(f"J211.{pin}", "GND")

    # ---------------------------------------------------------------- limit of the laser current
    # R221 is on the board, not in the key: a key in short circuit still leaves a limit of 1.5 A.
    place("R221", 24, 26, 90)
    port("VREF_LAS", 34, 26, 2, "input")
    net("VREF_LAS", "R221.2", [(27, 26), (34, 26)])
    net("KEY_LAS_REF", "J211.1 R221.1", [(12, 26), (21, 26)])
    place("R222", 28, 39)
    place("C222", 40, 39)
    place("U221", 110, 40, text=((-12.7, -17.8, "left"), (3, -17.8, "left")))
    net("LAS_LIMIT", "J211.3 R222.1 C222.1 U221.3", [(12, 32), (98, 32)], [(28, 32), (28, 36)], [(40, 32), (40, 36)])
    # 1 us: it hides the spikes of the converters and is still far faster than the relays.
    place("R228", 70, 36, 90, text="B")
    place("C221", 77, 43)
    place("R230", 88, 24)
    port("GENE_1", 62, 36, 0, "input")
    net("GENE_1", "R228.1", [(62, 36), (67, 36)])
    net("LAS_SENSE", "R228.2 C221.1 R230.2 U221.2", [(73, 36), (98, 36)], [(77, 36), (77, 40)], [(88, 27), (88, 36)])
    sh.rail("R230.1", "VCC")

    # ---------------------------------------------------------------- latch
    port("FAULT_TEC", 95, 44, 0, "input")
    net("FAULT_TEC", "U221.5", [(95, 44), (98, 44)])
    sh.rail("U221.6", "VREF1")
    sh.rail("U221.8", "VCC")
    place("U222", 180, 40, text=((-10.2, -15.2, "left"), (3, -15.2, "left")))
    place("R229", 138, 38)
    sh.rail("R229.1", "VCC")
    net("LAS_SAFE", "U221.1 U221.7 R229.2 U222.6", [(122, 34), (130, 34), (130, 46)], [(122, 46), (170, 46)],
        [(138, 41), (138, 46)])
    sh.rail("U222.7", "VCC", length=4 * G, turn=(3, 3 * G))
    net("VCC", "U222.2 U222.7", [(170, 36), (166, 36), (166, 32)])
    sh.rail("U222.8", "VCC")
    port("ON/OFF_LAS", 166, 40, 0, "input")
    net("ON/OFF_LAS", "U222.1", [(166, 40), (170, 40)])
    port("LAS_ARMED", 198, 36, 2, "output")
    port("LAS_LOCK", 198, 44, 2, "output")
    net("LAS_ARMED", "U222.5", [(190, 36), (198, 36)])
    net("LAS_LOCK", "U222.3", [(190, 44), (198, 44)])
    for ref, x in (("C224", 150), ("C225", 164)):
        place(ref, x, 66)
        sh.rail(f"{ref}.1", "VCC")

    # ---------------------------------------------------------------- limit of the TEC current
    # R223 protects the reference of the TEC controller against a short circuit in the cable.
    place("R223", 24, 52, 90)
    net("KEY_TEC_REF", "J211.10 R223.1", [(12, 52), (21, 52)])
    sh.rail("R223.2", "VREF1")
    place("C223", 22, 65)
    port("KEY_ILIM", 36, 58, 2, "output")
    net("KEY_ILIM", "J211.5 C223.1", [(12, 58), (36, 58)], [(22, 58), (22, 62)])

    # ---------------------------------------------------------------- link and memory
    # The link carries the logic signal, not the current of the relays: a short circuit to ground opens them.
    place("R224", 24, 76, 90, text="B")
    port("LAS_ARMED#2", 34, 76, 2, "input")
    net("LAS_ARMED#2", "R224.2", [(27, 76), (34, 76)])
    net("KEY_LINK", "J211.6 R224.1", [(12, 76), (21, 76)])
    place("R225", 24, 89)
    port("LAS_KEY", 34, 82, 2, "output")
    net("LAS_KEY", "J211.7 R225.1", [(12, 82), (34, 82)], [(24, 82), (24, 86)])
    place("R226", 24, 100, 90, text="B")
    port("KEY_ID", 34, 100, 2, "bidirectional")
    net("KEY_ID", "R226.2", [(27, 100), (34, 100)])
    net("KEY_DATA", "J211.9 R226.1", [(12, 100), (21, 100)])

    for pin in ("R222.2", "C222.2", "C221.2", "C223.2", "R225.2", "U221.4", "U222.4", "C224.2", "C225.2"):
        sh.rail(pin, "GND")
    sh.note("R_LAS between contacts 1 and 3, in kohm:  R_LAS = 50 / (I + 0.011) - 33.2,  I in A, modulation included\n"
            "      0.33 A: 113k      0.51 A: 63.4k      1.35 A: 3.57k      no key: laser off\n"
            "\n"
            "R_TEC between contacts 10 and 5, in kohm:  R_TEC = 750 / I - 201\n"
            "      1.2 A: 422k       1.6 A: 267k        3.0 A: link        no key: no TEC current\n"
            "\n"
            "Take R_LAS below the absolute maximum of the laser, never above it.\n"
            "After a trip, ON/OFF_LAS must go low, then high.", *at(74, 88))
