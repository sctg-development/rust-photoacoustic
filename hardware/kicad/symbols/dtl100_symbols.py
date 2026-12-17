"""Descriptions of the custom symbols (see tools/symgen.py).

Each entry: name -> dict(ref, desc, footprint, pins=[(number, name, type, side)]).
Sides: L / R / T / B, listed top to bottom (left, right) or left to right (top, bottom).
Types: passive input output bidirectional power_in power_out no_connect.
"""

SYMBOLS = {
    # Pins read from the DTL100-A03 schematic (page 2) and the LTC1923 datasheet naming.
    "LTC1923": dict(
        ref="U", desc="LTC1923 thermoelectric cooler controller (H bridge PWM, 28 pins)",
        footprint="Package_SO:SSOP-28_5.3x10.2mm_P0.65mm",
        pins=[("1", "PLLPF", "passive", "L"), ("2", "RSLEW", "passive", "L"), ("3", "~{SDSYNC}", "input", "L"),
              ("4", "CNTRL", "input", "L"), ("5", "EAOUT", "output", "L"), ("6", "FB", "input", "L"),
              ("7", "AGND", "power_in", "L"), ("8", "SS", "passive", "L"), ("9", "ILIM", "input", "L"),
              ("10", "VSET", "input", "L"), ("11", "~{FAULT}", "output", "L"), ("12", "VTHERM", "input", "L"),
              ("13", "H/C", "output", "L"), ("14", "VTEC", "output", "L"),
              ("28", "RT", "passive", "R"), ("27", "CT", "passive", "R"), ("26", "VREF", "power_out", "R"),
              ("25", "PDRVB", "output", "R"), ("24", "NDRVB", "output", "R"), ("23", "VDD", "power_in", "R"),
              ("22", "PGND", "power_in", "R"), ("21", "NDRVA", "output", "R"), ("20", "PDRVA", "output", "R"),
              ("19", "CS+", "input", "R"), ("18", "CS-", "input", "R"), ("17", "ITEC", "output", "R"),
              ("16", "TEC+", "input", "R"), ("15", "TEC-", "input", "R")]),
    "LTC1693": dict(
        ref="U", desc="LTC1693 dual high speed MOSFET driver",
        footprint="Package_SO:SOIC-8_3.9x4.9mm_P1.27mm",
        pins=[("1", "INA", "input", "L"), ("2", "GNDA", "power_in", "L"), ("3", "INB", "input", "L"),
              ("4", "GNDB", "power_in", "L"),
              ("8", "VCCA", "power_in", "R"), ("7", "OUTA", "output", "R"), ("6", "VCCB", "power_in", "R"),
              ("5", "OUTB", "output", "R")]),
    "LTC2641": dict(
        ref="U", desc="LTC2641 16-bit unbuffered voltage output DAC, SPI (16-bit word, no command bits)",
        footprint="Package_SO:MSOP-8_3x3mm_P0.65mm",
        pins=[("1", "REF", "input", "L"), ("2", "~{CS}/LD", "input", "L"), ("3", "CLK", "input", "L"),
              ("4", "DIN", "input", "L"),
              ("8", "VCC", "power_in", "R"), ("7", "GND", "power_in", "R"), ("6", "VOUT", "output", "R"),
              ("5", "~{CLR}", "input", "R")]),
    "LTC2053": dict(
        ref="U", desc="LTC2053 zero-drift rail-to-rail instrumentation amplifier (pin 1 EN, 6 RG)",
        footprint="Package_SO:MSOP-8_3x3mm_P0.65mm",
        pins=[("1", "~{EN}", "input", "L"), ("2", "-IN", "input", "L"), ("3", "+IN", "input", "L"),
              ("4", "V-", "power_in", "L"),
              ("8", "V+", "power_in", "R"), ("7", "OUT", "output", "R"), ("6", "RG", "passive", "R"),
              ("5", "REF", "input", "R")]),
    "FDD8424H": dict(
        ref="U", desc="FDD8424H dual N and P channel MOSFET, common drain D1/2 (pin 5)",
        footprint="Package_TO_SOT_SMD:TO-252-4",
        pins=[("1", "S1", "passive", "L"), ("2", "G1", "input", "L"), ("3", "S2", "passive", "L"),
              ("4", "G2", "input", "L"), ("5", "D1/2", "passive", "R")]),
    "AD820": dict(
        ref="U", desc="AD820 single supply FET input rail-to-rail op amp (SOIC-8: 1, 5, 8 not connected)",
        footprint="Package_SO:SOIC-8_3.9x4.9mm_P1.27mm",
        pins=[("2", "-IN", "input", "L"), ("3", "+IN", "input", "L"), ("4", "V-", "power_in", "L"),
              ("1", "NC", "no_connect", "L"),
              ("7", "V+", "power_in", "R"), ("6", "OUT", "output", "R"), ("5", "NC", "no_connect", "R"),
              ("8", "NC", "no_connect", "R")]),
    "OPAMP_SOT23_5": dict(
        ref="U", desc="Single op amp in SOT-23-5 (LTC2050, OPA237NA): 1 OUT, 2 V-, 3 +IN, 4 -IN, 5 V+",
        footprint="Package_TO_SOT_SMD:SOT-23-5",
        pins=[("3", "+IN", "input", "L"), ("4", "-IN", "input", "L"),
              ("5", "V+", "power_in", "T"), ("2", "V-", "power_in", "B"), ("1", "OUT", "output", "R")]),
    "CN024D05": dict(
        ref="RL", desc="CN024D05 solid state relay (LED input pins 1-2, MOSFET output pins 13-14); "
                       "pin numbers as on the original schematic, the DIP-14 footprint is an approximation",
        footprint="Package_DIP:DIP-14_W7.62mm",
        pins=[("2", "LED+", "passive", "L"), ("1", "LED-", "passive", "L"),
              ("13", "OUT_A", "passive", "R"), ("14", "OUT_B", "passive", "R")]),
}
