"""Declaration helpers shared by the board descriptions.

A board description creates a `Kit`, declares its parts on it (`kit.part`, `kit.R`, `kit.C`,
...) and exposes `kit.PARTS` to the schematic generator. Blocks common to several boards
(see `dtl_common.py`) take the kit as an argument so that the same circuit is declared once.

Pin keys are pin numbers or, when unambiguous, pin names. `None` = not connected (a no-connect
flag is drawn). Nets named in POWER_NETS are drawn with power symbols; every other net used on
several sheets becomes a global label.
"""

# Footprints --------------------------------------------------------------------------------
R0603 = "Resistor_SMD:R_0603_1608Metric"
R0805 = "Resistor_SMD:R_0805_2012Metric"
C0603 = "Capacitor_SMD:C_0603_1608Metric"
C0805 = "Capacitor_SMD:C_0805_2012Metric"
C1206 = "Capacitor_SMD:C_1206_3216Metric"
L1206 = "Inductor_SMD:L_1206_3216Metric"
LED0603 = "LED_SMD:LED_0603_1608Metric"
SOT23 = "Package_TO_SOT_SMD:SOT-23"
SOT23_5 = "Package_TO_SOT_SMD:SOT-23-5"
SOT23_6 = "Package_TO_SOT_SMD:SOT-23-6"
SOIC8 = "Package_SO:SOIC-8_3.9x4.9mm_P1.27mm"
SOIC16 = "Package_SO:SOIC-16_3.9x9.9mm_P1.27mm"
TSSOP20 = "Package_SO:TSSOP-20_4.4x6.5mm_P0.65mm"
MSOP10 = "Package_SO:MSOP-10_3x3mm_P0.5mm"
SJ2 = "Jumper:SolderJumper-2_P1.3mm_Open_Pad1.0x1.5mm"
IDC13 = "Connector_IDC:IDC-Header_2x13_P2.54mm_Vertical"
IDC10 = "Connector_IDC:IDC-Header_2x10_P2.54mm_Vertical"

POWER_NETS = {"GND", "+3V3", "+5V"}


class Kit:
    def __init__(self):
        self.PARTS = []

    def part(self, sheet, group, lib_id, value, footprint, pins, mpn="", desc="", ref=None):
        """Declare a component. `ref` forces a reference, otherwise it is numbered per prefix."""
        self.PARTS.append(dict(sheet=sheet, group=group, lib_id=lib_id, value=value,
                               footprint=footprint, pins=pins, mpn=mpn, desc=desc, ref=ref))

    def R(self, sheet, group, value, a, b, fp=R0603, mpn="", desc="", ref=None):
        self.part(sheet, group, "Device:R", value, fp, {"1": a, "2": b}, mpn or "generic 1%", desc, ref=ref)

    def C(self, sheet, group, value, a, b, fp=C0603, mpn="", desc="", ref=None):
        self.part(sheet, group, "Device:C", value, fp, {"1": a, "2": b}, mpn or "generic X7R/X5R", desc, ref=ref)

    def LED(self, sheet, group, color, anode, cathode, desc=""):
        self.part(sheet, group, "Device:LED", f"LED {color}", LED0603, {"A": anode, "K": cathode},
                  f"generic 0603 {color} LED", desc)

    def FLAG(self, sheet, net):
        """PWR_FLAG: tells ERC that a power net is driven through passive parts."""
        self.part(sheet, "Power flags", "power:PWR_FLAG", "PWR_FLAG", "", {"1": net})


# Net classes / rules common to the boards (2-layer, JLCPCB capability) -----------------------
RULES = {"min_clearance": 0.127, "min_track_width": 0.15, "min_via_diameter": 0.5,
         "min_through_hole_diameter": 0.3, "min_copper_edge_clearance": 0.3,
         "min_hole_clearance": 0.25}
