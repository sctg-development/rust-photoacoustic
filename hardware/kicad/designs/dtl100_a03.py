"""KiCad port of the DTL100-A03 schematic (QCNOSE TEC / laser driver, 4 pages).

Source: hardware/doc/resources/SCH_QCNOSE-DTL100-A03.PDF (Aerovia 2015-2016, revision A03; the
IP now belongs to the project owners). The port is transcribed by hand from the PDF, page by
page, and checked with ERC and a netlist comparison; the original PCB layout and BOM are not
available, so footprints are reasonable approximations and part numbers are those printed on
the schematic. Net names keep the original ones, with "/" replaced by "_".

Pages (one KiCad sheet each):
  conn   page 1  connectors, 12 V input, TEC relay, 5 V regulator
  tec    page 2  TEC controller (LTC1923), H bridge, thermistor loop
  las    page 3  laser supplies (reference, LM1084 rail, LT3080), DAC, laser relays
  cur    page 4  laser current summer, current source, current readback

All four pages are ported. Port status is tracked in hardware/kicad/README.md.
"""

from kd import C0603, C1206, LED0603, R0603, IDC10, IDC13, Kit
from kd import RULES as RULES_
import dtl_common
from dtl_common import J3_PINS, J5_PINS

PROJECT = "dtl100-a03"
TITLE = "DTL100-A03 TEC / laser driver (port)"
COMPANY = "SCTG Development"
COMMENT = "Port of PCB_QCNOSE-DTL100-A03 (4 pages)"

SHEETS = [
    ("conn", "connectique_alim.kicad_sch", "Page 1: connectors and power"),
    ("tec", "regulation_tec.kicad_sch", "Page 2: TEC regulation"),
    ("las", "alimentation_laser.kicad_sch", "Page 3: laser supplies and relays"),
    ("cur", "modulation_laser.kicad_sch", "Page 4: laser current source"),
]

NOTES = (
    "KiCad port of the DTL100-A03 schematic (original: Aerovia, 2015-2016, revision A03).\n"
    "Hand transcription, verified by ERC and netlist comparison. Footprints are approximations.")

kit = Kit()
PARTS = kit.PARTS

NET_CLASSES = [
    ("Default", 0.2, 0.25, 0.6, 0.3, 2147483647),
    ("Power", 0.2, 1.0, 0.8, 0.4, 1),
]
NETCLASS_PATTERNS = [("Power", p) for p in ("+12V", "VCC", "+12V_PUIS_TEC1", "12V_REL_CELL")]
RULES = RULES_

# Nets that continue on pages that are not transcribed yet: none, the port is complete.
PENDING_NETS = set()

POWER_NETS = {"GND", "+12V", "VCC"}   # read by the generator in place of kd.POWER_NETS

# ------------------------------------------------------------------ page 1: connectique / alim
S = "conn"
G = "Host connectors"
kit.part(S, G, "Connector_Generic:Conn_02x13_Odd_Even", "10073456-031LF", IDC13,
         {**{str(p): "GND" for p in range(1, 26, 2)}, **J5_PINS}, "10073456-031LF",
         "J5: control connector (SPI, enables, status); odd pins are ground", ref="J5")
kit.part(S, G, "Connector_Generic:Conn_02x10_Odd_Even", "10056844-120ALF", IDC10,
         {**{str(p): "GND" for p in range(1, 20, 2)},
          **{**J3_PINS, "6": "GND", "12": "LASER1P_DIV", "14": "LASER1N_DIV"}},
         "10056844-120ALF",
         "J3: measures connector. Pin 6 (THERMISTOR-) is not a signal: it is the ground side of the laser thermistor, which sits between GND and THERMISTOR (pin 4); the pin is tied to ground on the board, so a host may use its input for a second thermistor", ref="J3")
kit.R(S, G, "15k 0.1%", "LASER1P", "LASER1P_DIV", desc="Laser voltage divider (gain 0.4: 12 V to 4.8 V)", ref="R69")
kit.R(S, G, "10k 0.1%", "LASER1P_DIV", "GND", desc="Laser voltage divider", ref="R70")
kit.R(S, G, "15k 0.1%", "LASER1N", "LASER1N_DIV", desc="Laser voltage divider (gain 0.4)", ref="R71")
kit.R(S, G, "10k 0.1%", "LASER1N_DIV", "GND", desc="Laser voltage divider", ref="R72")
kit.R(S, G, "20k", "FAULT_TEC", "GND", desc="Pull-down: with the 10k pull-up to VCC the level is 3.33 V", ref="R4")
kit.R(S, G, "20k", "HC_TEC", "GND", desc="Pull-down: with the 10k pull-up to VCC the level is 3.33 V", ref="R73")

G = "Process connector"
kit.part(S, G, "Connector_Generic:Conn_01x10", "LASER", "Connector_PinHeader_2.54mm:PinHeader_1x10_P2.54mm_Vertical",
         {"1": "TEC_N", "2": None, "3": None, "4": "LASER1P", "5": "THERMISTOR", "6": "GND",
          "7": "LASER1N", "8": None, "9": "JP5_B", "10": "TEC_P"}, "pin header",
         "J6: TEC, laser diode and thermistor (CTN / RTD100: between pin 5 THERMISTOR and pin 6 GND)", ref="J6")
kit.part(S, G, "Jumper:Jumper_2_Open", "JP5", "Connector_PinHeader_2.54mm:PinHeader_1x02_P2.54mm_Vertical",
         {"A": "VCC", "B": "JP5_B"}, "jumper", "Thermistor bias: VCC to J6 pin 9 (RTD100 / CTN selection)", ref="JP5")

G = "12 V input"
for ref in ("J7", "J8"):
    kit.part(S, G, "Connector_Generic:Conn_01x04", "CONN-H4",
             "Connector_PinHeader_2.54mm:PinHeader_1x04_P2.54mm_Vertical",
             {"1": "GND", "2": "GND", "3": "+12V", "4": "+12V"}, "4-pin header",
             "Power input (pins 1-2 ground, 3-4 +12 V); J7 and J8 are in parallel", ref=ref)
kit.part(S, G, "Device:D_Zener", "SMBJ15A", "Diode_SMD:D_SMB", {"K": "+12V", "A": "GND"}, "SMBJ15A",
         "Overvoltage protection above 15 V", ref="D5")
kit.C(S, G, "100n", "+12V", "GND", desc="Input decoupling", ref="C57")
kit.part(S, G, "Device:C_Polarized", "2200u", "Capacitor_THT:CP_Radial_D16.0mm_P7.50mm", {"1": "+12V", "2": "GND"},
         "electrolytic 25 V", "Input bulk capacitor", ref="C58")
kit.part(S, G, "Device:L", "100uH", "Inductor_THT:L_Radial_D12.0mm_P5.00mm_Fastron_11P", {"1": "+12V", "2": "12V_REL_CELL"},
         "100uH power inductor", "LC filter of the TEC power rail", ref="L6")
kit.part(S, G, "Device:C_Polarized", "2200u", "Capacitor_THT:CP_Radial_D16.0mm_P7.50mm",
         {"1": "12V_REL_CELL", "2": "GND"}, "electrolytic 25 V", "Filtered rail bulk capacitor", ref="C59")
kit.C(S, G, "100n", "12V_REL_CELL", "GND", desc="Filtered rail decoupling", ref="C60")

G = "TEC power relay"
kit.part(S, G, "Relay:G5LE-1", "G5CLE-1-DC12", "Relay_THT:Relay_SPDT_Omron-G5LE-1",
         {"1": "12V_REL_CELL", "2": "RL1_COIL_LOW", "3": "12V_REL_CELL", "4": "+12V_PUIS_TEC1", "5": "GND"},
         "G5CLE-1-DC12",
         "TEC power relay: rail +12V_PUIS_TEC1 is switched to 12V_REL_CELL when energised and "
         "grounded when released. Pin order 1-2 coil, 3 NO, 4 COM, 5 NC: verify on the datasheet",
         ref="RL1")
kit.part(S, G, "Device:D_Schottky", "1N5819", "Diode_SMD:D_SOD-123", {"K": "12V_REL_CELL", "A": "RL1_COIL_LOW"},
         "1N5819", "Relay coil flyback diode", ref="D2")
kit.part(S, G, "Transistor_FET:BS170", "BS170", "Package_TO_SOT_THT:TO-92_Inline",
         {"D": "RL1_COIL_LOW", "G": "Q1_GATE", "S": "GND"}, "BS170", "Relay coil driver", ref="Q1")
kit.R(S, G, "1k", "ON_OFF_TEC", "Q1_GATE", desc="Gate series resistor", ref="R45")
kit.R(S, G, "10k", "Q1_GATE", "GND", desc="Gate pull-down: relay off by default", ref="R46")
kit.R(S, G, "600", "+12V_PUIS_TEC1", "D3_A", desc="TEC rail LED current limit", ref="R65")
kit.part(S, G, "Device:LED", "LED", LED0603, {"A": "D3_A", "K": "GND"}, "LED", "TEC rail present", ref="D3")

G = "5 V regulator"
kit.part(S, G, "Regulator_Linear:L7805", "L7805CV", "Package_TO_SOT_THT:TO-220-3_Vertical",
         {"IN": "+12V", "GND": "GND", "OUT": "VCC"}, "L7805CV", "5 V logic supply", ref="U4")
kit.C(S, G, "100n", "+12V", "GND", desc="Regulator input decoupling", ref="C12")
kit.C(S, G, "100n", "VCC", "GND", desc="Regulator output decoupling", ref="C5")
kit.part(S, G, "Device:C_Polarized", "2200u", "Capacitor_THT:CP_Radial_D16.0mm_P7.50mm", {"1": "VCC", "2": "GND"},
         "electrolytic 10 V", "5 V bulk capacitor", ref="C4")
kit.R(S, G, "140", "VCC", "D4_A", desc="LED current limit", ref="R61")
kit.part(S, G, "Device:LED", "LED", LED0603, {"A": "D4_A", "K": "GND"}, "LED", "5 V present", ref="D4")
kit.FLAG(S, "+12V")
kit.FLAG(S, "GND")
kit.FLAG(S, "+12V_PUIS_TEC1")   # driven through the relay contact (passive)

# ------------------------------------------------------------------ page 2: regulation TEC
S = "tec"
TO252 = "Package_TO_SOT_SMD:TO-252-4"
L10U = "Inductor_SMD:L_12x12mm_H8mm"
R2512 = "Resistor_SMD:R_2512_6332Metric"
C_FILM = "Capacitor_THT:C_Rect_L31.5mm_W15.0mm_P27.50mm_MKS4"


def R(g, ref, value, a, b, desc="", fp=R0603):
    kit.R(S, g, value, a, b, fp=fp, desc=desc, ref=ref)


def C(g, ref, value, a, b, desc="", fp=C0603):
    kit.C(S, g, value, a, b, fp=fp, desc=desc, ref=ref)


G = "LTC1923 controller"
kit.part(S, G, "DTL100:LTC1923", "LTC1923", "Package_SO:SSOP-28_5.3x10.2mm_P0.65mm",
         {"1": "PLLPF_R", "2": "RSLEW_R", "3": "VCC", "4": "CNTRL", "5": "EA_T", "6": "FB_B", "7": "GND",
          "8": "SS_N", "9": "ILIM", "10": "VREF1", "11": "FAULT_TEC", "12": "TH_SENSE", "13": "HC_TEC", "14": None,
          "28": "RT_N", "27": "CT_N", "26": "VREF1", "25": "PDRVB", "24": "NDRVB", "23": "VCC", "22": "GND",
          "21": "NDRVA", "20": "PDRVA", "19": "CS_PLUS", "18": "GND", "17": "ITEC", "16": "TEC_SENSE_P",
          "15": "TEC_SENSE_N"}, "LTC1923", "TEC controller: PWM H-bridge, thermistor loop, current limit",
         ref="U11")
R(G, "R29", "10k", "PLLPF_R", "PLLPF_C", "PLL loop filter")
C(G, "C27", "100n", "PLLPF_C", "GND", "PLL loop filter")
R(G, "R30", "120k", "RSLEW_R", "GND", "Slew rate (oscillator frequency) setting")
R(G, "R28", "10k", "RT_N", "GND", "Oscillator RT")
C(G, "C28", "330p", "CT_N", "GND", "Oscillator CT")
C(G, "C25", "1u", "VREF1", "GND", "Reference decoupling")
C(G, "C30", "100n", "VCC", "GND", "VDD decoupling")
C(G, "C26", "1u", "SS_N", "GND", "Soft start")
R(G, "R62", "100k", "ILIM", "GND", "ILIM divider: ILIM = VREF1 / 2")
R(G, "R63", "100k", "VREF1", "ILIM", "ILIM divider")
kit.part(S, G, "Device:R_Potentiometer", "RV1 (not fitted)", "Potentiometer_THT:Potentiometer_Bourns_3296W_Vertical",
         {"1": "GND", "2": "VREF1", "3": "ILIM"}, "not fitted", "Optional ILIM adjustment (value NC on the schematic)",
         ref="RV1")
R(G, "R31", "10k", "VCC", "FAULT_TEC", "Pull-up of the open-drain /FAULT output")
R(G, "R32", "10k", "VCC", "HC_TEC", "Pull-up of the H/C output")

G = "Thermistor and error amplifier"
R(G, "R38", "10k 0.1%", "VREF1", "THERMISTOR", "Thermistor bias")
C(G, "C38", "100n", "THERMISTOR", "GND", "Thermistor filter")
R(G, "R37", "10k 0.1%", "THERMISTOR", "TH_SENSE", "Thermistor filter")
C(G, "C34", "1u", "TH_SENSE", "GND", "Thermistor filter")
kit.part(S, G, "DTL100:LTC2053", "LTC2053", "Package_SO:MSOP-8_3x3mm_P0.65mm",
         {"1": "GND", "2": "SETPOINT", "3": "TH_SENSE", "4": "GND", "5": "VREF1", "6": "U12_RG", "7": "CNTRL",
          "8": "VCC"}, "LTC2053", "Thermistor vs setpoint instrumentation amplifier (drives CNTRL)", ref="U12")
R(G, "R36", "9.09k", "CNTRL", "U12_RG", "Gain setting")
C(G, "C33", "100n", "CNTRL", "U12_RG", "Gain setting (bandwidth)")
R(G, "R10", "1k", "VREF1", "U12_RG", "Gain setting")
C(G, "C31", "100n", "VCC", "GND", "Amplifier decoupling")
R(G, "R35", "100M", "EA_T", "FB_B", "Integrator leakage (error amplifier EAOUT to FB)")
C(G, "C36", "10u", "EA_T", "FB_B", "Integrator capacitor")
C(G, "C46", "20u film", "EA_T", "FB_B", "Integrator capacitor (6.8 to 20 uF, film, 27.5 mm pitch)", fp=C_FILM)
R(G, "R34", "1M 0.1%", "FB_B", "VREF1", "FB bias")

G = "Setpoint DAC"
kit.part(S, G, "DTL100:LTC2641", "LTC2641", "Package_SO:MSOP-8_3x3mm_P0.65mm",
         {"1": "VREF1", "2": "CS_TEC", "3": "CLK_TEC", "4": "DIN_TEC", "5": "ON_OFF_TEC", "6": "DAC_TEC",
          "7": "GND", "8": "VCC"}, "LTC2641", "TEC setpoint DAC (SPI, 16-bit word); CLR low forces zero", ref="U1")
C(G, "C32", "100n", "VCC", "GND", "DAC decoupling")
C(G, "C35", "100n", "VREF1", "GND", "DAC reference decoupling")
R(G, "R47", "10k 0.1%", "DAC_TEC", "SETPOINT", "DAC output series resistor")
C(G, "C77", "1u", "SETPOINT", "GND", "Setpoint filter")

G = "Delta T buffer"
kit.part(S, G, "DTL100:AD820", "AD820AS", "Package_SO:SOIC-8_3.9x4.9mm_P1.27mm",
         {"1": None, "2": "U14_INM", "3": "CNTRL_R", "4": "GND", "5": None, "6": "DELTA_T", "7": "+12V",
          "8": None}, "AD820ASZ", "Buffer of the CNTRL voltage (temperature error monitor)", ref="U14")
R(G, "R49", "10k", "CNTRL", "CNTRL_R", "Input protection")
R(G, "R48", "10k", "DELTA_T", "U14_INM", "Feedback (unity gain follower)")
C(G, "C39", "1n", "DELTA_T", "U14_INM", "Feedback compensation")

G = "H bridge drivers"
for ref, ina, inb, ga, gb in (("U9", "PDRVB", "NDRVB", "U9_OUTA", "U9_OUTB"),
                             ("U10", "NDRVA", "PDRVA", "U10_OUTA", "U10_OUTB")):
    kit.part(S, G, "DTL100:LTC1693", "LTC1693", "Package_SO:SOIC-8_3.9x4.9mm_P1.27mm",
             {"1": ina, "2": "GND", "3": inb, "4": "GND", "5": gb, "6": "+12V_PUIS_TEC1", "7": ga,
              "8": "+12V_PUIS_TEC1"}, "LTC1693-1", "MOSFET gate driver of one bridge leg pair", ref=ref)
C(G, "C22", "10u", "+12V_PUIS_TEC1", "GND", "Driver supply decoupling")
C(G, "C21", "100n", "+12V_PUIS_TEC1", "GND", "Driver supply decoupling")

G = "H bridge power stage"
kit.part(S, G, "DTL100:FDD8424H", "FDD8424H", TO252,
         {"1": "CS_PLUS", "2": "U10_OUTA", "3": "+12V_PUIS_TEC1", "4": "U9_OUTA", "5": "S1"}, "FDD8424H",
         "Complementary MOSFET pair, TEC- side leg", ref="U7")
kit.part(S, G, "DTL100:FDD8424H", "FDD8424H", TO252,
         {"1": "CS_PLUS", "2": "U9_OUTB", "3": "+12V_PUIS_TEC1", "4": "U10_OUTB", "5": "S2"}, "FDD8424H",
         "Complementary MOSFET pair, TEC+ side leg", ref="U8")
kit.part(S, G, "Device:L", "10uH/10A", L10U, {"1": "S1", "2": "TEC_N"}, "10uH 10A", "Output filter, TEC- side", ref="L2")
kit.part(S, G, "Device:L", "10uH/10A", L10U, {"1": "S2", "2": "S_TEC1P"}, "10uH 10A", "Output filter, TEC+ side", ref="L3")
C(G, "C18", "10u", "TEC_N", "GND", "Output filter", fp=C1206)
C(G, "C17", "10u", "S_TEC1P", "GND", "Output filter", fp=C1206)
C(G, "C19", "100n", "+12V_PUIS_TEC1", "GND", "Bridge supply decoupling")
C(G, "C23", "10u", "+12V_PUIS_TEC1", "GND", "Bridge supply decoupling", fp=C1206)
C(G, "C24", "10u", "+12V_PUIS_TEC1", "GND", "Bridge supply decoupling", fp=C1206)
C(G, "C20", "100n", "+12V_PUIS_TEC1", "GND", "Bridge supply decoupling")
R(G, "R33", "0R1 3W", "CS_PLUS", "GND", "Bridge current sense (in parallel with R64)", fp=R2512)
R(G, "R64", "0R1 3W", "CS_PLUS", "GND", "Bridge current sense (in parallel with R33)", fp=R2512)
R(G, "R59", "0R1 3W", "S_TEC1P", "TEC_P", "TEC current sense resistor", fp=R2512)
R(G, "R26", "5.6K", "TEC_N", "TEC_SENSE_N", "TEC- voltage divider")
R(G, "R58", "1K", "TEC_SENSE_N", "GND", "TEC- voltage divider")
R(G, "R27", "5.6K", "S_TEC1P", "TEC_SENSE_P", "TEC+ voltage divider (bridge side of R59)")
R(G, "R50", "1K", "TEC_SENSE_P", "GND", "TEC+ voltage divider")

G = "TEC current readback"
kit.part(S, G, "DTL100:AD820", "AD820AS", "Package_SO:SOIC-8_3.9x4.9mm_P1.27mm",
         {"1": None, "2": "U6_INM", "3": "ITEC", "4": "GND", "5": None, "6": "U6_OUT", "7": "+12V", "8": None},
         "AD820ASZ", "ITEC amplifier, gain 4", ref="U6")
R(G, "R9", "15k 0.1%", "U6_INM", "GND", "Gain setting (gain = 1 + R11 / R9 = 4)")
R(G, "R11", "45k", "U6_OUT", "U6_INM", "Gain setting")
C(G, "C44", "100n", "+12V", "GND", "Amplifier decoupling")
R(G, "R39", "1k", "U6_OUT", "I_READ_TEC", "Low-pass filter, fc = 160 Hz")
C(G, "C42", "1u", "I_READ_TEC", "GND", "Low-pass filter, fc = 160 Hz")

# ------------------------------------------------------------------ page 3: alimentation laser
S = "las"
SOT23_5 = "Package_TO_SOT_SMD:SOT-23-5"
SOIC8 = "Package_SO:SOIC-8_3.9x4.9mm_P1.27mm"
MSOP8 = "Package_SO:MSOP-8_3x3mm_P0.65mm"
CP16 = "Capacitor_THT:CP_Radial_D16.0mm_P7.50mm"

G = "5 V reference"
kit.part(S, G, "Reference_Voltage:MAX6350", "MAX6350", SOIC8,
         {"1": None, "2": "+12V", "3": "MAX_NR", "4": "GND", "5": None, "6": "VREF_LAS", "7": None, "8": None},
         "MAX6350ESA", "5.000 V precision reference of the laser DAC", ref="U41")
C(G, "C104", "10u", "+12V", "GND", "Input decoupling", fp=C1206)
C(G, "C105", "100n", "+12V", "GND", "Input decoupling")
C(G, "C7", "1u", "MAX_NR", "GND", "Noise reduction")
C(G, "C106", "10u", "VREF_LAS", "GND", "Output decoupling", fp=C1206)
C(G, "C116", "100n", "VREF_LAS", "GND", "Output decoupling")

G = "Laser setpoint DAC"
kit.part(S, G, "DTL100:LTC2641", "LTC2641", MSOP8,
         {"1": "VREF_LAS", "2": "CS_LAS", "3": "CLK_LAS", "4": "DIN_LAS", "5": "ON_OFF_LAS", "6": "I_MOY_LASER",
          "7": "GND", "8": "VCC"}, "LTC2641", "Laser current setpoint DAC (reference 5 V); CLR low forces zero",
         ref="U5")
C(G, "C1", "100n", "VCC", "GND", "DAC decoupling")

G = "Op amp supply (LT3080)"
kit.part(S, G, "Regulator_Linear:LT3080xDD", "LT3080", "Package_DFN_QFN:DFN-8-1EP_3x3mm_P0.5mm_EP1.65x2.38mm",
         {"1": "LT_OUT", "2": "LT_OUT", "3": "LT_OUT", "4": "LT_SET", "5": "+12V", "6": None, "7": "+12V",
          "8": "+12V", "9": "LT_OUT"}, "LT3080EDD", "Adjustable linear regulator for the laser op amps (about 5.6 V)",
         ref="U23")
C(G, "C3", "1u", "+12V", "GND", "Input decoupling")
R(G, "R81", "499", "LT_OUT", "LT_N", "Output divider")
R(G, "R82", "49.9K", "LT_SET", "LT_N", "SET resistor (SET current source is 10 uA)")
R(G, "R83", "8.45k", "LT_N", "GND", "Output divider")
kit.part(S, G, "Device:L", "10uH", "Inductor_SMD:L_1206_3216Metric", {"1": "LT_OUT", "2": "ALIM_AOP_LASER"}, "10uH",
         "Supply filter of the laser op amps", ref="L4")
C(G, "C62", "10u", "ALIM_AOP_LASER", "GND", "Op amp supply decoupling", fp=C1206)
C(G, "C63", "100n", "ALIM_AOP_LASER", "GND", "Op amp supply decoupling")

G = "Laser rail (LM1084)"
kit.part(S, G, "Jumper:Jumper_3_Open", "JP25 (select Vlaser max)", "Connector_PinHeader_2.54mm:PinHeader_1x03_P2.54mm_Vertical",
         {"1": "VCC", "2": "LM_VIN", "3": "+12V"}, "3-pin header", "Selects the LM1084 input: VCC (5 V) or +12 V", ref="JP25")
kit.part(S, G, "Regulator_Linear:LM1084-ADJ", "LM1084", "Package_TO_SOT_THT:TO-220-3_Vertical",
         {"1": "LM_ADJ", "2": "LM_VO", "3": "LM_VIN"}, "LM1084IT-ADJ", "Adjustable laser supply, 5 A max", ref="U36")
R(G, "R137", "100", "LM_VO", "LM_ADJ", "Output set resistor")
R(G, "R136", "1.5K", "LM_ADJ", "GND", "Output set resistor")
kit.part(S, G, "Device:R_Potentiometer", "RV2 5K", "Potentiometer_THT:Potentiometer_Bourns_3296W_Vertical",
         {"1": "LM_ADJ", "2": "GND", "3": "GND"}, "5k trimmer", "Laser rail voltage adjustment (wiper tied to pin 2)", ref="RV2")
kit.part(S, G, "Device:L", "10uH 7445610", "Inductor_SMD:L_12x12mm_H8mm", {"1": "LM_VO", "2": "VLASER_FILT"}, "7445610",
         "Laser rail filter (20 V max)", ref="L9")
kit.part(S, G, "Device:C_Polarized", "2200u", CP16, {"1": "VLASER_FILT", "2": "GND"}, "electrolytic 25 V",
         "Laser rail bulk capacitor", ref="C90")
C(G, "C91", "100n", "VLASER_FILT", "GND", "Laser rail decoupling")
kit.part(S, G, "Transistor_FET:BS170", "BS170", "Package_TO_SOT_THT:TO-92_Inline",
         {"D": "LM_ADJ", "G": "Q13_GATE", "S": "GND"}, "BS170",
         "ON_OFF_REG high pulls ADJ to ground: the rail falls to about 1.25 V (laser rail shutdown)", ref="Q13")
R(G, "R139", "1k", "ON_OFF_REG", "Q13_GATE", "Gate series resistor")
R(G, "R138", "10k", "Q13_GATE", "GND", "Gate pull-down: rail enabled by default")
kit.part(S, G, "Connector_Generic:Conn_01x01", "CONN-SIL1", "Connector_PinHeader_2.54mm:PinHeader_1x01_P2.54mm_Vertical",
         {"1": "VLASER_FILT"}, "pin", "Test point on the laser rail", ref="J9")

G = "Laser relays (safety)"
kit.part(S, G, "DTL100:CN024D05", "CN024D05", "Package_DIP:DIP-14_W7.62mm",
         {"2": "+12V_PUIS_TEC1", "1": "RLY_LED_K", "13": "VLASER_FUSED", "14": "LASER1P"}, "CN024D05",
         "Solid state relay connecting the laser anode: powered from the TEC rail, no TEC = no laser", ref="RL3")
kit.part(S, G, "DTL100:CN024D05", "CN024D05", "Package_DIP:DIP-14_W7.62mm",
         {"2": "+12V_PUIS_TEC1", "1": "RLY_LED_K2", "13": "LASER1N", "14": "COURANT_LASER_1"}, "CN024D05",
         "Solid state relay connecting the laser cathode to the current sink", ref="RL2")
kit.part(S, G, "Device:Fuse", "1A", "Fuse:Fuse_1206_3216Metric", {"1": "VLASER_FILT", "2": "VLASER_FUSED"}, "1A fuse",
         "Laser anode fuse", ref="FU1")
R(G, "R122", "470", "RLY_LED_K", "Q9_D", "RL3 LED current limit")
R(G, "R123", "470", "RLY_LED_K2", "Q9_D", "RL2 LED current limit")
kit.part(S, G, "Transistor_FET:BS170", "BS170", "Package_TO_SOT_THT:TO-92_Inline",
         {"D": "Q9_D", "G": "Q9_GATE", "S": "GND"}, "BS170", "Relay LED driver (ON_OFF_LAS)", ref="Q9")
R(G, "R117", "1k", "ON_OFF_LAS", "Q9_GATE", "Gate series resistor")
R(G, "R118", "10k", "Q9_GATE", "GND", "Gate pull-down: laser relays off by default")
R(G, "R116", "1k", "LASER1P", "LASER1N", "Laser bleed resistor")
C(G, "C86", "100n", "LASER1P", "LASER1N", "Laser noise filter")
kit.part(S, G, "Device:D_Zener", "SMBJ10A_E3", "Diode_SMD:D_SMB", {"K": "LASER1P", "A": "LASER1N"}, "SMBJ10A",
         "Laser overvoltage protection", ref="D1")

# ------------------------------------------------------------------ page 4: modulation laser
S = "cur"
OPAMP = "DTL100:OPAMP_SOT23_5"

G = "Current setpoint summer"
R(G, "R6", "3.9K", "MODUL_LASER", "GND", "Modulation input divider")
R(G, "R25", "120K", "MODUL_LASER", "SUM_LAS", "Modulation to summing node")
R(G, "R5", "120k", "I_MOY_LASER", "GND", "Mean current divider")
R(G, "R2", "10k", "I_MOY_LASER", "U56_INP", "Mean current input")
kit.part(S, G, OPAMP, "LTC2050", SOT23_5,
         {"3": "U56_INP", "4": "U56_INM", "5": "ALIM_AOP_LASER", "2": "GND", "1": "U56_OUT"}, "LTC2050HVCS5",
         "Unity gain buffer of the mean current setpoint", ref="U56")
R(G, "R3", "10k", "U56_OUT", "U56_INM", "Feedback")
C(G, "C6", "1n", "U56_OUT", "U56_INM", "Feedback compensation")
C(G, "C9", "100n", "ALIM_AOP_LASER", "GND", "Op amp decoupling")
R(G, "R24", "120k", "U56_OUT", "SUM_LAS", "Mean current to summing node")
kit.part(S, G, "Jumper:Jumper_3_Open", "JP2", "Connector_PinHeader_2.54mm:PinHeader_1x03_P2.54mm_Vertical",
         {"1": "JP2_A", "2": "SUM_LAS", "3": "JP2_B"}, "3-pin header",
         "Current range: shunt on pins 1-2 = R100 (1 V = 50 mA), on pins 2-3 = R101 (1 V = 200 mA)", ref="JP2")
R(G, "R100", "8.2k", "JP2_A", "GND", "Range resistor (1 V = 50 mA)")
R(G, "R101", "39K", "JP2_B", "GND", "Range resistor (1 V = 200 mA)")

G = "Current source"
kit.part(S, G, OPAMP, "LTC2050", SOT23_5,
         {"3": "SUM_LAS", "4": "SENSE_LAS", "5": "ALIM_AOP_LASER", "2": "GND", "1": "U57_OUT"}, "LTC2050HVCS5",
         "Laser current regulator: drives Q2 so that the voltage on R23 follows the setpoint", ref="U57")
C(G, "C11", "100n", "ALIM_AOP_LASER", "GND", "Op amp decoupling")
R(G, "R21", "1k", "U57_OUT", "Q2_GATE", "Gate series resistor")
C(G, "C8", "1n", "U57_OUT", "SENSE_LAS", "Loop compensation")
kit.part(S, G, "Transistor_FET:IRLZ44N", "IRLB3034", "Package_TO_SOT_THT:TO-220-3_Vertical",
         {"G": "Q2_GATE", "D": "COURANT_LASER_1", "S": "GENE_1"}, "IRLB3034", "Laser current sink", ref="Q2")
R(G, "R22", "10k", "SENSE_LAS", "GENE_1", "Feedback resistor from the sense node to the regulator input (with C8)")
# On the original page 4 the C40 junction dot sits on the GENE_1 side of R22 (between R22 and the
# R23 / Q2 source node), so C40 decouples the sense resistor itself, not the op amp input.
C(G, "C40", "1u", "GENE_1", "GND", "Sense node decoupling, in parallel with R23")
R(G, "R23", "1R 20W", "GENE_1", "GND", "Current sense resistor (1 V = 1 A)", fp="Resistor_THT:R_Axial_DIN0922_L20.0mm_D9.0mm_P25.40mm_Horizontal")
kit.part(S, G, "Transistor_FET:BS170", "BS170", "Package_TO_SOT_THT:TO-92_Inline",
         {"D": "ALIM_AOP_LASER", "G": "Q3_GATE", "S": "SENSE_LAS"}, "BS170",
         "LASER_OFF high forces the regulator output low: the laser current goes to zero", ref="Q3")
R(G, "R7", "1k", "LASER_OFF", "Q3_GATE", "Gate series resistor")
R(G, "R8", "10k", "Q3_GATE", "GND", "Gate pull-down")

G = "Current readback"
kit.part(S, G, OPAMP, "OPA237NA", SOT23_5,
         {"3": "GENE_1", "4": "U21_OUT", "5": "ALIM_AOP_LASER", "2": "GND", "1": "U21_OUT"}, "OPA237NA/3K",
         "Buffer of the sense voltage", ref="U21")
C(G, "C127", "100n", "ALIM_AOP_LASER", "GND", "Op amp decoupling")
R(G, "R12", "10k", "U21_OUT", "RB_FILT", "Low-pass filter (with C13)")
C(G, "C13", "10n", "RB_FILT", "GND", "Low-pass filter")
kit.part(S, G, OPAMP, "OPA237NA", SOT23_5,
         {"3": "RB_FILT", "4": "U28_INM", "5": "ALIM_AOP_LASER", "2": "GND", "1": "I_READ_LAS"}, "OPA237NA/3K",
         "Non-inverting amplifier of the laser current readback", ref="U28")
C(G, "C10", "100n", "ALIM_AOP_LASER", "GND", "Op amp decoupling")
R(G, "R1", "82k", "I_READ_LAS", "U28_INM", "Gain setting: gain = 1 + R1 / R(JP4)")
kit.part(S, G, "Jumper:Jumper_3_Open", "JP4", "Connector_PinHeader_2.54mm:PinHeader_1x03_P2.54mm_Vertical",
         {"1": "JP4_A", "2": "U28_INM", "3": "JP4_B"}, "3-pin header",
         "Readback gain: shunt on pins 1-2 = R108 (18.4 V/A), on pins 2-3 = R109 (5.56 V/A)", ref="JP4")
R(G, "R108", "4.7k", "JP4_A", "GND", "Gain resistor")
R(G, "R109", "18k", "JP4_B", "GND", "Gain resistor")

# Nets driven through passive parts (inductor, jumper): ERC needs a power flag
kit.FLAG("las", "ALIM_AOP_LASER")
kit.FLAG("las", "LM_VIN")
