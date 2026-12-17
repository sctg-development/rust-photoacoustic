"""DTL100 USB interface board: host interface of the DTL100-A03 TEC / laser driver over USB.

Same function and same DTL100 side as the Raspberry Pi HAT (dtl100_hat.py): both boards use the
shared blocks of dtl_common.py (ribbon connectors, 5 V buffers, laser watchdog, ADS1115 readback,
AD9833 modulation). Only the host side differs: an RP2040 microcontroller replaces the Pi
header. The RP2040 firmware exposes the SPI / GPIO / I2C resources to the PC (USB) and must
keep toggling HEARTBEAT, otherwise the hardware watchdog switches the laser off.

Power: USB VBUS through a resettable fuse and a ferrite bead gives +5 V (the DTL100 buffers
need 5 V); an AP2112K LDO makes +3.3 V for the RP2040, the ADCs and the DDS.

GPIO map (RP2040): SPI0 GPIO18 SCK / GPIO19 MOSI, GPIO17 CS_TEC, GPIO21 CS_LAS (software chip
select), GPIO22 AD9833 FSYNC, I2C0 GPIO4 SDA / GPIO5 SCL, GPIO6 ADS1115 ALERT, GPIO8 ON_TEC,
GPIO9 ON_LAS, GPIO10 LASER_RUN, GPIO11 ON_REG, GPIO12 FAULT (in), GPIO13 H/C (in), GPIO14
HEARTBEAT, GPIO15 WD_OK (in), GPIO25 status LED. RP2040 pins are referred to by number because
several pins share a name (IOVDD, DVDD).
"""

from kd import C1206, C0603, L1206, POWER_NETS, SJ2, SOIC8, SOT23_5, SOT23_6, Kit
from kd import RULES as RULES_
import dtl_common

PROJECT = "dtl100-usb"
TITLE = "DTL100 USB interface"
COMPANY = "SCTG Development"
COMMENT = "USB (RP2040) interface board for the DTL100-A03 TEC / laser driver"

SHEETS = [
    ("usb", "usb_mcu.kicad_sch", "USB-C, power and RP2040"),
    ("dtl", "dtl_interface.kicad_sch", "DTL100 interface and laser safety"),
    ("adc", "adc.kicad_sch", "Analog readback (ADS1115)"),
    ("mod", "modulation.kicad_sch", "Laser modulation (AD9833)"),
]

NOTES = (
    "DTL100 USB interface board (RP2040)\n"
    "\n"
    "Drives a DTL100-A03 TEC / laser driver through J5 (control, 2x13) and J3 (measures, 2x10).\n"
    "Interface description: hardware/doc/dtl100-a03-interface.md.\n"
    "\n"
    "SAFETY: ON/OFF_LAS = ON_LAS and WD_OK; LASER_OFF = NOT (LASER_RUN and WD_OK).\n"
    "WD_OK is the output of a retriggerable monostable (74HCT123, about 0.37 s): the RP2040 firmware\n"
    "must toggle GPIO14 (HEARTBEAT) at 10 Hz or more, otherwise the laser is switched off in hardware.\n"
    "At boot every enable is pulled low and the laser stays off until the heartbeat starts.\n"
    "\n"
    "GPIO map: SPI0 GPIO18 SCK / GPIO19 MOSI, GPIO17 CS_TEC, GPIO21 CS_LAS, GPIO22 FSYNC,\n"
    "I2C0 GPIO4/5, GPIO6 ADS1115 ALERT, GPIO8 ON_TEC, GPIO9 ON_LAS, GPIO10 LASER_RUN, GPIO11 ON_REG,\n"
    "GPIO12 FAULT in, GPIO13 H/C in, GPIO14 HEARTBEAT, GPIO15 WD_OK in, GPIO25 LED.\n"
    "I2C: ADS1115 0x48 and 0x49. SPI modes: LTC2641 mode 0 (16 bits, no command bits), AD9833 mode 2.\n"
    "Programming: hold BOOTSEL while plugging USB (UF2 mass storage) or use the SWD header.")

kit = Kit()
PARTS = kit.PARTS

NET_CLASSES = [  # name, clearance, track, via, drill, priority
    ("Default", 0.15, 0.25, 0.6, 0.3, 2147483647),
    ("Power", 0.15, 0.6, 0.8, 0.4, 1),
]
NETCLASS_PATTERNS = [("Power", p) for p in ("+5V", "+3V3", "VBUS", "VBUS_F", "DVDD")]
RULES = RULES_

S = "usb"

# ---- USB-C connector and ESD protection --------------------------------------------------
G = "USB-C"
kit.part(S, G, "Connector:USB_C_Receptacle_USB2.0_16P", "USB-C",
         "Connector_USB:USB_C_Receptacle_HRO_TYPE-C-31-M-12",
         {"A1": "GND", "B1": "GND", "A12": "GND", "B12": "GND", "SH": "GND",
          "A4": "VBUS", "A9": "VBUS", "B4": "VBUS", "B9": "VBUS",
          "A5": "CC1", "B5": "CC2", "A6": "USB_DP_RAW", "B6": "USB_DP_RAW",
          "A7": "USB_DM_RAW", "B7": "USB_DM_RAW", "A8": None, "B8": None},
         "TYPE-C-31-M-12", "USB 2.0 device connector (D+/D- pairs of both orientations tied)", ref="J1")
kit.R(S, G, "5.1k", "CC1", "GND", desc="Device identification (UFP) on CC1")
kit.R(S, G, "5.1k", "CC2", "GND", desc="Device identification (UFP) on CC2")
kit.part(S, G, "Power_Protection:USBLC6-2SC6", "USBLC6-2SC6", SOT23_6,
         {"1": "USB_DP_RAW", "6": "USB_DP_RAW", "3": "USB_DM_RAW", "4": "USB_DM_RAW",
          "2": "GND", "5": "VBUS"}, "USBLC6-2SC6", "ESD protection of the USB data lines")
kit.R(S, G, "27R", "USB_DP_RAW", "USB_DP", desc="USB D+ series termination (RP2040 datasheet)")
kit.R(S, G, "27R", "USB_DM_RAW", "USB_DM", desc="USB D- series termination (RP2040 datasheet)")

# ---- power -------------------------------------------------------------------------------
G = "Power"
# The MF-FSMF050X-2 is an 0603 part (LCSC C210357), hence the 0603 footprint.
kit.part(S, G, "Device:Polyfuse", "500mA", "Fuse:Fuse_0603_1608Metric", {"1": "VBUS", "2": "VBUS_F"},
         "MF-FSMF050X-2", "Resettable fuse: the board must not draw more than a USB port allows")
kit.part(S, G, "Device:FerriteBead", "BLM31 120R 2A", L1206, {"1": "VBUS_F", "2": "+5V"},
         "BLM31PG121SN1L", "Isolates the USB cable from the HAT switching noise")
kit.C(S, G, "10uF 10V", "+5V", "GND", C1206, desc="5 V bulk")
kit.C(S, G, "100nF", "+5V", "GND", desc="5 V decoupling")
kit.part(S, G, "Regulator_Linear:AP2112K-3.3", "AP2112K-3.3", SOT23_5,
         {"1": "+5V", "2": "GND", "3": "+5V", "4": None, "5": "+3V3"}, "AP2112K-3.3TRG1",
         "3.3 V LDO, 600 mA: RP2040, ADCs, DDS, logic")
kit.C(S, G, "1uF", "+5V", "GND", desc="LDO input")
kit.C(S, G, "10uF 10V", "+3V3", "GND", C1206, desc="3.3 V bulk")
kit.C(S, G, "100nF", "+3V3", "GND", desc="3.3 V decoupling")
# No flag on +3V3: it is already driven by the LDO output (a flag would be a second power output).
for net in ("VBUS", "+5V", "GND"):
    kit.FLAG(S, net)

# ---- RP2040 -------------------------------------------------------------------------------
G = "RP2040"
kit.part(S, G, "MCU_RaspberryPi:RP2040", "RP2040",
         "Package_DFN_QFN:QFN-56-1EP_7x7mm_P0.4mm_EP3.2x3.2mm",
         {"1": "+3V3", "10": "+3V3", "22": "+3V3", "33": "+3V3", "42": "+3V3", "49": "+3V3",
          "43": "+3V3", "44": "+3V3", "48": "+3V3", "45": "DVDD", "23": "DVDD", "50": "DVDD",
          "19": "GND", "57": "GND", "20": "XIN", "21": "XOUT", "24": "SWCLK", "25": "SWDIO",
          "26": "RUN", "46": "USB_DM", "47": "USB_DP",
          "51": "QSPI_SD3", "52": "QSPI_SCLK", "53": "QSPI_SD0", "54": "QSPI_SD2",
          "55": "QSPI_SD1", "56": "QSPI_SS",
          # GPIO assignment (see module docstring)
          "6": "I2C_SDA", "7": "I2C_SCL", "8": "ADC_ALERT",
          "11": "ON_TEC_H", "12": "ON_LAS_H", "13": "LASER_RUN_H", "14": "ON_REG_H",
          "15": "FAULT_H", "16": "HC_H", "17": "HEARTBEAT_H", "18": "WD_OK_H",
          "28": "CS_TEC_H", "29": "SPI_SCK", "30": "SPI_MOSI", "32": "CS_LAS_H", "34": "FSYNC_H",
          "37": "LED_GPIO",
          # unused GPIO
          "2": None, "3": None, "4": None, "5": None, "9": None, "27": None, "31": None,
          "35": None, "36": None, "38": None, "39": None, "40": None, "41": None},
         "RP2040", "Dual-core Cortex-M0+ microcontroller with native USB")
for i in range(6):
    kit.C(S, G, "100nF", "+3V3", "GND", desc="IOVDD decoupling (one per supply pin)")
kit.C(S, G, "1uF", "DVDD", "GND", desc="Internal regulator output (DVDD)")
kit.C(S, G, "1uF", "DVDD", "GND", desc="DVDD decoupling")
kit.C(S, G, "1uF", "+3V3", "GND", desc="Internal regulator input")
kit.C(S, G, "100nF", "+3V3", "GND", desc="USB_VDD / ADC_AVDD decoupling")
kit.part(S, G, "Device:Crystal_GND24", "12 MHz", "Crystal:Crystal_SMD_3225-4Pin_3.2x2.5mm",
         {"1": "XIN", "3": "XTAL_B", "2": "GND", "4": "GND"}, "ABM8G-12.000MHZ-18-D2Y-T",
         "12 MHz crystal required by the USB boot ROM")
kit.R(S, G, "1k", "XTAL_B", "XOUT", desc="Drive-level limiting resistor (RP2040 hardware design guide)")
# Load capacitors for the ABM8G (CL = 18 pF, LCSC C596904): CL = C/2 + Cstray, with about 5 pF of
# stray capacitance (RP2040 XIN/XOUT pins + traces), gives C = 2 x (18 - 5) = 26 pF -> 27 pF C0G.
kit.C(S, G, "27pF", "XIN", "GND", mpn="C0G/NP0", desc="Crystal load capacitor (CL 18 pF)")
kit.C(S, G, "27pF", "XTAL_B", "GND", mpn="C0G/NP0", desc="Crystal load capacitor (CL 18 pF)")
kit.R(S, G, "10k", "+3V3", "RUN", desc="RUN pull-up (reset released)")
kit.part(S, G, "Switch:SW_Push", "RESET", "Button_Switch_SMD:SW_Push_1P1T_NO_CK_KMR2",
         {"1": "RUN", "2": "GND"}, "KMR2", "Reset button")
kit.part(S, G, "Switch:SW_Push", "BOOTSEL", "Button_Switch_SMD:SW_Push_1P1T_NO_CK_KMR2",
         {"1": "BOOTSEL", "2": "GND"}, "KMR2", "Hold while powering up to start the USB bootloader")
kit.R(S, G, "1k", "QSPI_SS", "BOOTSEL", desc="Pulls flash CS low at reset: boot ROM enters USB mass storage")
kit.part(S, G, "Memory_Flash:W25Q16JVSS", "W25Q16JV", SOIC8,
         {"1": "QSPI_SS", "2": "QSPI_SD1", "3": "QSPI_SD2", "4": "GND", "5": "QSPI_SD0",
          "6": "QSPI_SCLK", "7": "QSPI_SD3", "8": "+3V3"}, "W25Q16JVSNIQ",
         "2 MB QSPI flash holding the firmware")
kit.C(S, G, "100nF", "+3V3", "GND", desc="Flash decoupling")
kit.part(S, G, "Connector_Generic:Conn_01x03", "SWD", "Connector_PinHeader_2.54mm:PinHeader_1x03_P2.54mm_Vertical",
         {"1": "SWCLK", "2": "GND", "3": "SWDIO"}, "pin header", "Serial wire debug / programming")
kit.LED(S, G, "green", "LED_A", "GND", desc="Firmware status LED on GPIO25")
kit.R(S, G, "1k", "LED_GPIO", "LED_A", desc="LED current limit")

dtl_common.dtl_interface(kit, "dtl")
dtl_common.adc_block(kit, "adc", i2c_pullups=True)
dtl_common.dds_block(kit, "mod")
