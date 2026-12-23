"""Circuit blocks shared by the two DTL100 interface boards (Raspberry Pi HAT, USB board).

Both boards drive the same DTL100-A03 TEC / laser driver through two ribbon cables (J5
control, J3 measurements, see hardware/doc/dtl100-a03-interface.md), so the circuit between
the host connector and the DTL100 is identical and declared here once:

* `dtl_interface`: J5 / J3 connectors, 5 V buffers (the DTL100 logic is 5 V), the laser
  safety gates and the hardware watchdog, fault inputs, indicator LEDs;
* `adc_block`: two ADS1115 reading the analog outputs of the DTL100;
* `dds_block`: AD9833 sine generator and its output stage feeding the laser modulation input.

Host-side nets (3.3 V logic, one per function, mapped to Raspberry Pi GPIO or RP2040 GPIO by
the board description):

    SPI_MOSI SPI_SCK CS_TEC_H CS_LAS_H FSYNC_H      SPI to the two LTC2641 and the AD9833
    ON_TEC_H ON_LAS_H LASER_RUN_H ON_REG_H          enables
    FAULT_H HC_H                                    DTL100 status inputs
    HEARTBEAT_H WD_OK_H                             watchdog
    I2C_SDA I2C_SCL ADC_ALERT                       ADS1115

Safety (see the interface document, section 4): the laser path is fail-safe in hardware. A
retriggerable monostable (74HCT123) must see a rising edge on HEARTBEAT_H at least every
~0.37 s, otherwise WD_OK drops, ON/OFF_LAS is forced low and LASER_OFF is forced high,
whatever the host does (crash, reset, boot, USB unplugged).
"""

from kd import C0603, C1206, IDC10, IDC13, MSOP10, R0603, SOIC8, SOIC16, SOT23, SOT23_5, TSSOP20

# DTL100 connector pinout (odd pins of both connectors are ground) --------------------------
J5_PINS = {  # pin: net on the DTL100 side
    "2": "ON_OFF_REG", "4": "LASER_OFF", "6": "DIN_TEC", "8": "CLK_TEC", "10": "CS_TEC",
    "12": "FAULT_TEC", "14": "HC_TEC", "16": "CS_LAS", "18": "CLK_LAS", "20": "DIN_LAS",
    "22": "ON_OFF_LAS", "24": "ON_OFF_TEC", "26": None,
}
J3_PINS = {
    "2": "MODUL_LASER", "4": "THERMISTOR", "6": "GND", "8": "DELTA_T", "10": None,
    "12": "LASER1P", "14": "LASER1N", "16": "I_READ_LAS", "18": "I_READ_TEC", "20": None,
}


def _connector(kit, sheet, group, lib, value, footprint, pins, n, mpn, desc, ref):
    m = {str(p): "GND" for p in range(1, n + 1, 2)}
    m.update(pins)
    kit.part(sheet, group, lib, value, footprint, m, mpn, desc, ref=ref)


def dtl_interface(kit, sheet="dtl"):
    S = sheet
    # ------------------------------------------------------------------ connectors
    G = "DTL100 connectors"
    _connector(kit, S, G, "Connector_Generic:Conn_02x13_Odd_Even", "J5 control", IDC13, J5_PINS, 25,
               "IDC 2x13 2.54 mm", "Ribbon cable to J5 of the DTL100 (odd pins = ground)", "J5")
    _connector(kit, S, G, "Connector_Generic:Conn_02x10_Odd_Even", "J3 measures", IDC10, J3_PINS, 19,
               "IDC 2x10 2.54 mm", "Ribbon cable to J3 of the DTL100 (odd pins = ground)", "J3")

    # ------------------------------------------------------------------ 5 V output buffers
    G = "Host to DTL100 buffers (3.3 V in, 5 V out)"
    ins = {"2": "SPI_MOSI", "4": "SPI_SCK", "6": "CS_TEC_H", "8": "ON_TEC_H",
           "17": "SPI_MOSI", "15": "SPI_SCK", "13": "CS_LAS_H", "11": "ON_REG_H"}
    outs = {"18": "B_DIN_TEC", "16": "B_CLK_TEC", "14": "B_CS_TEC", "12": "B_ON_OFF_TEC",
            "3": "B_DIN_LAS", "5": "B_CLK_LAS", "7": "B_CS_LAS", "9": "B_ON_OFF_REG"}
    pins = {**ins, **outs, "1": "GND", "19": "GND", "10": "GND", "20": "+5V"}
    kit.part(S, G, "74xx:74AHCT244", "74AHCT244", TSSOP20, pins, "SN74AHCT244PWR",
             "Octal buffer: 3.3 V inputs (VIH 2 V), 5 V outputs for the DTL100 logic")
    kit.C(S, G, "100nF", "+5V", "GND", desc="U buffer decoupling")
    for b, j in [("B_DIN_TEC", "DIN_TEC"), ("B_CLK_TEC", "CLK_TEC"), ("B_CS_TEC", "CS_TEC"),
                 ("B_ON_OFF_TEC", "ON_OFF_TEC"), ("B_DIN_LAS", "DIN_LAS"), ("B_CLK_LAS", "CLK_LAS"),
                 ("B_CS_LAS", "CS_LAS"), ("B_ON_OFF_REG", "ON_OFF_REG")]:
        kit.R(S, G, "100", b, j, desc="Series resistor: ribbon cable damping")

    # ------------------------------------------------------------------ safety gates
    G = "Laser safety gates (hardware watchdog)"
    kit.part(S, G, "74xGxx:74AHCT1G08", "74AHCT1G08", SOT23_5,
             {"1": "ON_LAS_H", "2": "WD_OK", "3": "GND", "4": "B_ON_OFF_LAS", "5": "+5V"},
             "SN74AHCT1G08DBVR", "ON_OFF_LAS = host request AND watchdog OK")
    kit.C(S, G, "100nF", "+5V", "GND", desc="AND gate decoupling")
    kit.R(S, G, "100", "B_ON_OFF_LAS", "ON_OFF_LAS", desc="Series resistor")
    kit.part(S, G, "74xGxx:74AHCT1G00", "74AHCT1G00", SOT23_5,
             {"1": "LASER_RUN_H", "2": "WD_OK", "3": "GND", "4": "B_LASER_OFF", "5": "+5V"},
             "SN74AHCT1G00DBVR", "LASER_OFF = NOT (host run request AND watchdog OK)")
    kit.C(S, G, "100nF", "+5V", "GND", desc="NAND gate decoupling")
    kit.R(S, G, "100", "B_LASER_OFF", "LASER_OFF", desc="Series resistor")
    # unit 1 retriggerable monostable; unit 2 unused (inputs tied low, outputs open)
    kit.part(S, G, "74xx:74HCT123", "74HCT123", SOIC16,
             {"1": "GND", "2": "HEARTBEAT_H", "3": "+5V", "4": None, "13": "WD_OK", "14": "WD_C",
              "15": "WD_RC", "9": "GND", "10": "GND", "11": "GND", "12": None, "5": None, "6": None,
              "7": None, "8": "GND", "16": "+5V"},
             # Nexperia part: stocked at LCSC / JLCPCB (C5961), the TI SN74HCT123D is not; same
             # pinout and same timing law (tW ~ 0.45 R C at 5 V).
             "74HCT123D,653",
             "Watchdog: Q stays high ~0.37 s after each rising edge on HEARTBEAT_H (0.45 x R x C)")
    kit.C(S, G, "100nF", "+5V", "GND", desc="Watchdog decoupling")
    kit.R(S, G, "820k", "+5V", "WD_RC", desc="Watchdog timing resistor (tW = 0.45 R C = 0.37 s)")
    kit.C(S, G, "1uF", "WD_C", "WD_RC", fp=C0603, desc="Watchdog timing capacitor, X7R, non-polarised")
    kit.R(S, G, "10k", "WD_OK", "WD_OK_H", desc="WD_OK to host: 10k / 20k divider = 3.33 V")
    kit.R(S, G, "20k", "WD_OK_H", "GND", desc="WD_OK divider")

    # ------------------------------------------------------------------ host side defaults
    G = "Safe defaults while the host is in reset"
    for net in ("ON_TEC_H", "ON_LAS_H", "LASER_RUN_H", "ON_REG_H", "HEARTBEAT_H"):
        kit.R(S, G, "100k", net, "GND", desc="Pull-down: off / no heartbeat while the host pins float")
    for net in ("CS_TEC_H", "CS_LAS_H", "FSYNC_H"):
        kit.R(S, G, "100k", "+3V3", net, desc="Pull-up: chip select idles high while the host pins float")

    # ------------------------------------------------------------------ DTL100 status inputs
    G = "DTL100 status inputs"
    kit.R(S, G, "1k", "FAULT_TEC", "FAULT_H", desc="/FAULT (active low, 3.33 V when healthy): GPIO protection")
    kit.R(S, G, "1k", "HC_TEC", "HC_H", desc="Heat / cool status: GPIO protection")

    # ------------------------------------------------------------------ indicators
    G = "Indicators"
    kit.R(S, G, "1k", "+3V3", "LED_FAULT_A", desc="Fault LED current limit")
    kit.LED(S, G, "red", "LED_FAULT_A", "FAULT_TEC", "FAULT: lit when the DTL100 pulls /FAULT low")
    kit.R(S, G, "1k", "ON_OFF_TEC", "LED_TEC_A", desc="TEC power LED current limit")
    kit.LED(S, G, "green", "LED_TEC_A", "GND", "TEC power enabled")
    kit.R(S, G, "1k", "ON_OFF_LAS", "LED_LAS_A", desc="Laser connected LED current limit")
    kit.LED(S, G, "yellow", "LED_LAS_A", "GND", "Laser relays on (ON/OFF_LAS)")
    kit.R(S, G, "1k", "LASER_OFF", "LED_INH_A", desc="Laser inhibit LED current limit")
    kit.LED(S, G, "red", "LED_INH_A", "GND", "LASER_OFF asserted: laser current forced to zero")
    kit.R(S, G, "1k", "WD_OK", "LED_WD_A", desc="Watchdog LED current limit")
    kit.LED(S, G, "green", "LED_WD_A", "GND", "Watchdog satisfied (host heartbeat present)")


def adc_block(kit, sheet="adc", i2c_pullups=False):
    """Two ADS1115 (0x48, 0x49) on the 3.3 V I2C bus reading the J3 analog outputs.

    The DTL100 nodes must not be loaded: the thermistor node is the middle of a 10 kohm bridge
    and LASER1+/- are already 15k/10k dividers. The ADS1115 input impedance is several megohms,
    so the thermistor channels are connected directly (1 kohm series, 100 nF, BAT54S clamp), and
    the channels that can exceed the 3.3 V supply (laser current 5 V, laser voltage 4.8 V, and
    the TEC signals whose range is not documented) go through a 100k / 100k divider (ratio 2,
    about 2 % gain error from the loading of the 6 kohm sources, to be calibrated in software).
    Use a low data rate (128 SPS or less): the source impedance is up to 50 kohm.
    """
    S = sheet
    chans = [("0x48", "ADC1", [("THERMISTOR", "direct"), ("THERMISTOR2", "direct"),
                               ("DELTA_T", "div"), ("I_READ_TEC", "div")],
              {"ADDR": "GND", "ALERT/RDY": "ADC_ALERT"}),
             ("0x49", "ADC2", [("I_READ_LAS", "div"), ("LASER1P", "div"), ("LASER1N", "div"), (None, None)],
              {"ADDR": "+3V3", "ALERT/RDY": None})]
    for addr, tag, signals, extra in chans:
        G = f"ADS1115 {addr}"
        pins = {"GND": "GND", "VDD": "+3V3", "SDA": "I2C_SDA", "SCL": "I2C_SCL", **extra}
        for i, (sig, _mode) in enumerate(signals):
            pins[f"AIN{i}"] = f"{tag}_IN{i}" if sig else "GND"
        kit.part(S, G, "Analog_ADC:ADS1115IDGS", "ADS1115", MSOP10, pins, "ADS1115IDGSR",
                 f"16-bit ADC, I2C address {addr}")
        kit.C(S, G, "100nF", "+3V3", "GND", desc=f"{tag} decoupling")
        kit.C(S, G, "1uF", "+3V3", "GND", desc=f"{tag} bulk")
        for i, (sig, mode) in enumerate(signals):
            if not sig:
                continue
            node = f"{tag}_IN{i}"
            if mode == "direct":
                kit.R(S, G, "1k", sig, node, desc=f"{sig}: series protection (no divider: the node must not be loaded)")
            else:
                kit.R(S, G, "100k 0.1%", sig, node, mpn="0603 0.1% 25 ppm", desc=f"{sig}: divider top (ratio 2, high impedance)")
                kit.R(S, G, "100k 0.1%", node, "GND", mpn="0603 0.1% 25 ppm", desc=f"{sig}: divider bottom")
            kit.C(S, G, "100nF", node, "GND", desc=f"{sig}: filter and charge reservoir for the ADC input")
            kit.part(S, G, "Diode:BAT54S", "BAT54S", SOT23,
                     {"1": "GND", "2": "+3V3", "3": node}, "BAT54S", f"{sig}: clamp to the rails")
    # J3 pin 6 ("THERMISTOR-") is not a signal: it is the ground return of the laser's built-in
    # thermistor (between GND and THERMISTOR), so it is tied to ground on the DTL100 side. The ADC
    # input that used to be reserved for it (AIN1 of the 0x48 ADS1115) is therefore free and serves
    # a second, independent thermistor wired to the header below.
    G = "Second thermistor input (AIN1 of ADS1115 0x48)"
    kit.part(S, G, "Connector_Generic:Conn_01x02", "THERMISTOR 2",
             "Connector_PinHeader_2.54mm:PinHeader_1x02_P2.54mm_Vertical",
             {"1": "THERMISTOR2", "2": "GND"}, "2-pin header",
             "Second NTC thermistor between pin 1 and ground (pin 2); read by AIN1 of the ADS1115 at 0x48")
    kit.R(S, G, "10k 0.1%", "+3V3", "THERMISTOR2", mpn="0603 0.1% 25 ppm",
          desc="Bias resistor of the second thermistor (10k NTC: mid-scale at 25 C); change it to match the sensor")

    G = "I2C and ALERT"
    kit.R(S, G, "10k", "+3V3", "ADC_ALERT", desc="ALERT/RDY is open drain")
    if i2c_pullups:
        kit.R(S, G, "4.7k", "+3V3", "I2C_SDA", desc="I2C pull-up (the host has none)")
        kit.R(S, G, "4.7k", "+3V3", "I2C_SCL", desc="I2C pull-up (the host has none)")


def dds_block(kit, sheet="mod"):
    """AD9833 DDS (SPI mode 2, FSYNC) and its AC-coupled output stage into MODUL_LASER.

    VOUT is about 0.6 V p-p; the stage gives 1.3 V p-p around a 2.5 V bias, then is
    AC-coupled so that no DC is injected in the laser current summing node (the DTL100 input
    is DC-coupled through 120 kohm). 1 V at MODUL_LASER is about 0.2 A of laser current.
    """
    S = sheet
    G = "AD9833 DDS"
    kit.part(S, G, "Interface:AD9833xRM", "AD9833", MSOP10,
             {"COMP": "DDS_COMP", "VDD": "+3V3", "CAP/2.5V": "DDS_CAP", "DGND": "GND",
              "MCLK": "DDS_MCLK", "SDATA": "SPI_MOSI", "SCLK": "SPI_SCK", "~{FSYNC}": "FSYNC_H",
              "AGND": "GND", "VOUT": "DDS_OUT"}, "AD9833BRMZ", "25 MHz DDS, 28-bit phase accumulator")
    kit.C(S, G, "100nF", "+3V3", "GND", desc="VDD decoupling")
    kit.C(S, G, "10nF", "+3V3", "GND", desc="VDD HF decoupling")
    kit.C(S, G, "10uF", "+3V3", "GND", fp=C0603, desc="VDD bulk")
    kit.C(S, G, "10nF", "DDS_COMP", "+3V3", desc="COMP decoupling (datasheet)")
    kit.C(S, G, "100nF", "DDS_CAP", "GND", desc="CAP/2.5V decoupling (datasheet)")
    kit.FLAG(S, "DDS_CAP")  # CAP/2.5V is the output of the internal 2.5 V regulator
    # TC32H4-25.000-33GNDTNL (LCSC C5119013) instead of the Abracon ASE, which LCSC does not stock.
    # Both are 3.2 x 2.5 mm 4-pad CMOS oscillators with the usual pinout (1 enable, 2 GND, 3 OUT,
    # 4 VDD), so the ASE symbol and land pattern are kept. Pin 1 is tied high: that enables the
    # output whether the part has an active-high enable, an active-low standby or no connection.
    kit.part(S, G, "Oscillator:ASE-xxxMHz", "25MHz", "Oscillator:Oscillator_SMD_Abracon_ASE-4Pin_3.2x2.5mm",
             {"EN": "+3V3", "GND": "GND", "OUT": "DDS_OSC", "Vdd": "+3V3"}, "TC32H4-25.000-33GNDTNL",
             "MCLK 25 MHz: frequency step 25e6 / 2^28 = 0.093 Hz")
    kit.C(S, G, "100nF", "+3V3", "GND", desc="Oscillator decoupling")
    kit.R(S, G, "33", "DDS_OSC", "DDS_MCLK", desc="Series damping of the clock")

    G = "Output stage"
    kit.C(S, G, "1uF", "DDS_OUT", "MOD_IN", desc="AC coupling of the DDS output")
    kit.R(S, G, "100k", "MOD_IN", "MOD_BIAS", desc="Op-amp input bias to mid-supply")
    kit.R(S, G, "100k", "+5V", "MOD_BIAS", desc="Mid-supply divider")
    kit.R(S, G, "100k", "MOD_BIAS", "GND", desc="Mid-supply divider")
    kit.C(S, G, "1uF", "MOD_BIAS", "GND", desc="Bias decoupling")
    kit.part(S, G, "Amplifier_Operational:MCP6002-xSN", "MCP6002", SOIC8,
             {"3": "MOD_IN", "2": "MOD_FB", "1": "MOD_OUT", "5": "GND", "6": "MOD_SPARE", "7": "MOD_SPARE",
              "4": "GND", "8": "+5V"}, "MCP6002-I/SN",
             "Rail-to-rail op-amp, gain 2 for AC around the bias; second half unused (follower on ground)")
    kit.C(S, G, "100nF", "+5V", "GND", desc="Op-amp decoupling")
    kit.R(S, G, "10k", "MOD_OUT", "MOD_FB", desc="Gain 1 + 10k/10k = 2 (AC)")
    kit.R(S, G, "10k", "MOD_FB", "MOD_BIAS", desc="Returned to the bias: DC gain 1")
    kit.C(S, G, "10uF 16V", "MOD_OUT", "MOD_C", fp=C1206, desc="Output AC coupling (fc = 4 Hz into 3.9 kohm)")
    kit.R(S, G, "100", "MOD_C", "MODUL_LASER", desc="Output protection")
