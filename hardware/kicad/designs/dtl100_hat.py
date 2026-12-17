"""DTL100 Raspberry Pi HAT: host interface of the DTL100-A03 TEC / laser driver.

The HAT does not carry the TEC / laser power stage: it drives an existing DTL100-A03 board
through two ribbon cables (J5 control, J3 measurements) and gives the Pi:

* two SPI chip selects for the two LTC2641 setpoint DACs of the DTL100 (TEC and laser);
* the enables (TEC power, laser relays, laser inhibit, laser rail) with a hardware watchdog
  that forces the laser off when the Pi stops sending a heartbeat (see dtl_common.py);
* two ADS1115 reading thermistor, TEC error, TEC current, laser current and laser voltage;
* an AD9833 sine generator feeding the laser modulation input.

The Pi supplies +5 V and +3.3 V; the DTL100 has its own +12 V supply. A HAT ID EEPROM makes
the board recognisable by the Raspberry Pi firmware.

GPIO map (BCM): SPI0 GPIO10 MOSI / GPIO11 SCLK / GPIO8 CE0 = CS_TEC / GPIO7 CE1 = CS_LAS,
GPIO25 AD9833 FSYNC, GPIO17 ON_TEC, GPIO27 ON_LAS, GPIO22 LASER_RUN, GPIO23 ON_REG,
GPIO24 FAULT (in), GPIO5 H/C (in), GPIO6 HEARTBEAT, GPIO12 WD_OK (in), GPIO4 ADS1115 ALERT,
GPIO2/3 I2C1 (the Pi has the pull-ups), GPIO0/1 ID EEPROM.
"""

from kd import C1206, L1206, POWER_NETS, SJ2, SOIC8, Kit
from kd import RULES as RULES_
import dtl_common

PROJECT = "dtl100-hat"
TITLE = "DTL100 Raspberry Pi HAT"
COMPANY = "SCTG Development"
COMMENT = "Raspberry Pi HAT interfacing the DTL100-A03 TEC / laser driver"

SHEETS = [
    ("rpi", "raspberry_pi.kicad_sch", "Raspberry Pi header, power, ID EEPROM"),
    ("dtl", "dtl_interface.kicad_sch", "DTL100 interface and laser safety"),
    ("adc", "adc.kicad_sch", "Analog readback (ADS1115)"),
    ("mod", "modulation.kicad_sch", "Laser modulation (AD9833)"),
]

NOTES = (
    "DTL100 Raspberry Pi HAT (non-official outline, HAT ID EEPROM fitted)\n"
    "\n"
    "Drives a DTL100-A03 TEC / laser driver through J5 (control, 2x13) and J3 (measures, 2x10).\n"
    "Interface description: hardware/doc/dtl100-a03-interface.md.\n"
    "\n"
    "SAFETY: ON/OFF_LAS = ON_LAS and WD_OK; LASER_OFF = NOT (LASER_RUN and WD_OK).\n"
    "WD_OK is the output of a retriggerable monostable (74HCT123, about 0.37 s): the Pi must toggle\n"
    "GPIO6 (HEARTBEAT) at 10 Hz or more, otherwise the laser is switched off in hardware.\n"
    "At boot every enable is pulled low and the laser stays off until the heartbeat starts.\n"
    "\n"
    "GPIO map (BCM): SPI0 GPIO10/11 + CE0 (CS_TEC) GPIO8 + CE1 (CS_LAS) GPIO7, GPIO25 AD9833 FSYNC,\n"
    "GPIO17 ON_TEC, GPIO27 ON_LAS, GPIO22 LASER_RUN, GPIO23 ON_REG, GPIO24 FAULT in, GPIO5 H/C in,\n"
    "GPIO6 HEARTBEAT, GPIO12 WD_OK in, GPIO4 ADS1115 ALERT, GPIO2/3 I2C.\n"
    "I2C: ADS1115 0x48 and 0x49, HAT EEPROM 0x50 on ID_SD / ID_SC.\n"
    "SPI modes: LTC2641 mode 0 (16 bits, no command bits), AD9833 mode 2.\n"
    "The DTL100 logic is 5 V: 74AHCT buffers translate the 3.3 V Pi outputs. FAULT and H/C come back\n"
    "at 3.33 V from the DTL100 (10k pull-up to 5 V, 20k pull-down).")

kit = Kit()
PARTS = kit.PARTS

NET_CLASSES = [  # name, clearance, track, via, drill, priority
    ("Default", 0.15, 0.25, 0.6, 0.3, 2147483647),
    ("Power", 0.15, 0.6, 0.8, 0.4, 1),
]
NETCLASS_PATTERNS = [("Power", p) for p in ("+5V", "+3V3", "+5V_PI")]
RULES = RULES_

# Raspberry Pi 40-pin header: pin -> net (None = unused GPIO, left open) ----------------------
PI = {
    "1": "+3V3", "2": "+5V_PI", "3": "I2C_SDA", "4": "+5V_PI", "5": "I2C_SCL", "6": "GND",
    "7": "ADC_ALERT", "8": None, "9": "GND", "10": None, "11": "ON_TEC_H", "12": None,
    "13": "ON_LAS_H", "14": "GND", "15": "LASER_RUN_H", "16": "ON_REG_H", "17": "+3V3",
    "18": "FAULT_H", "19": "SPI_MOSI", "20": "GND", "21": None, "22": "FSYNC_H", "23": "SPI_SCK",
    "24": "CS_TEC_H", "25": "GND", "26": "CS_LAS_H", "27": "ID_SD", "28": "ID_SC", "29": "HC_H",
    "30": "GND", "31": "HEARTBEAT_H", "32": "WD_OK_H", "33": None, "34": "GND", "35": None,
    "36": None, "37": None, "38": None, "39": "GND", "40": None,
}

S = "rpi"
G = "Raspberry Pi header"
kit.part(S, G, "Connector_Generic:Conn_02x20_Odd_Even", "Raspberry Pi 40-pin",
         "Connector_PinSocket_2.54mm:PinSocket_2x20_P2.54mm_Vertical", PI, "2x20 female socket, bottom side",
         "Raspberry Pi GPIO header (socket mounted under the board)", ref="J1")

G = "Power from the Pi"
kit.part(S, G, "Device:FerriteBead", "BLM31 120R 2A", L1206, {"1": "+5V_PI", "2": "+5V"},
         "BLM31PG121SN1L", "Isolates the Pi 5 V rail from the switching noise of the HAT")
kit.C(S, G, "10uF 10V", "+5V", "GND", C1206, desc="5 V bulk")
kit.C(S, G, "100nF", "+5V", "GND", desc="5 V decoupling")
kit.C(S, G, "10uF 10V", "+3V3", "GND", C1206, desc="3.3 V bulk")
kit.C(S, G, "100nF", "+3V3", "GND", desc="3.3 V decoupling")
for net in ("+5V", "+3V3", "GND"):
    kit.FLAG(S, net)

G = "HAT ID EEPROM"
kit.part(S, G, "Memory_EEPROM:CAT24C128", "CAT24C128", SOIC8,
         {"A0": "GND", "A1": "GND", "A2": "GND", "GND": "GND", "SDA": "ID_SD", "SCL": "ID_SC",
          "WP": "EE_WP", "VCC": "+3V3"}, "CAT24C128WI-GT3",
         "HAT identification EEPROM, I2C 0x50 on ID_SD / ID_SC (Raspberry Pi HAT specification)")
kit.C(S, G, "100nF", "+3V3", "GND", desc="EEPROM decoupling")
kit.R(S, G, "10k", "+3V3", "EE_WP", desc="Write protect by default")
kit.part(S, G, "Jumper:SolderJumper_2_Open", "WP", SJ2, {"A": "EE_WP", "B": "GND"}, "solder jumper",
         "Bridge to GND to program the ID EEPROM")

dtl_common.dtl_interface(kit, "dtl")
dtl_common.adc_block(kit, "adc", i2c_pullups=False)
dtl_common.dds_block(kit, "mod")
