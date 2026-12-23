# DTL100-A03 TEC / laser driver: interface specification

Reverse-engineered from the original DTL100-A03 schematic (4 pages, version A03, 2016, kept
outside this repository) and the LTC2641 datasheet
`resources/ltc2641-ltc2642.pdf`. This is what a host (microcontroller, Raspberry Pi, test
bench) must do to drive the board. Items marked **[verify]** could not be settled from the
documents and must be checked on the bench or against another datasheet.

The board is an analog driver: a TEC (Peltier) controller built around an LTC1923, and a
laser current generator. A host only provides setpoints (two SPI DACs), enables, and reads
back analog voltages.

## 1. Blocks

```mermaid
graph LR
    HOST["Host<br/>(MCU / Pi)"]
    subgraph BOARD["DTL100-A03"]
        U1["U1 LTC2641<br/>TEC setpoint DAC"]
        U12["U12 LTC2053<br/>error amplifier"]
        U11["U11 LTC1923<br/>TEC controller"]
        BR["U7/U8 + U9/U10<br/>H-bridge"]
        U5["U5 LTC2641<br/>laser setpoint DAC"]
        SUM["U56 / U57 LTC2050<br/>summer + current loop"]
        Q2["Q2 IRLB3034 + R23 1 ohm"]
        RAIL["U36 LM1084<br/>laser rail"]
    end
    EXT["TEC, thermistor, laser diode<br/>(J6)"]
    HOST -- "J5: SPI x2, enables, faults" --> BOARD
    BOARD -- "J3: analog readback" --> HOST
    U1 --> U12 --> U11 --> BR --> EXT
    U5 --> SUM --> Q2 --> EXT
    RAIL --> EXT
```

Supply: **+12 V** on J7/J8 (4-pin headers, pins 1-2 ground, 3-4 +12 V). A L7805 (U4) makes
**VCC = 5 V** for the logic and op-amps. Two references exist:

| Reference | Source | Used by |
|---|---|---|
| 5.000 V | U41 MAX6350 | REF of U5 (laser setpoint DAC) |
| VREF1 | VREF pin of U11 LTC1923 | REF of U1 (TEC setpoint DAC) and the thermistor bridge (R38, 10 kohm 0.1 %). Value **[verify]** in the LTC1923 datasheet |

## 2. Connectors

Odd pins of J5 and J3 are all connected to ground (every signal has a ground pin beside it).

### 2.1 J5: control (2 x 13, part 10073456-031LF), host to board

| Pin | Signal | Dir | Function |
|---|---|---|---|
| 2 | `ON/OFF_REG` | in | Laser rail shutdown. Drives Q13 (gate, 1 k in series, 10 k pull-down): high pulls the LM1084 adjust node to ground and the rail collapses to about 1.25 V. Low (default) = rail on. Polarity confirmed by transcribing the schematic (Q13 pulls the adjust node down when its gate is high) |
| 4 | `LASER_OFF` | in | Fast laser inhibit. High turns Q3 on, which forces the current-loop op-amp off: the laser current goes to zero. Independent of the relays |
| 6 | `DIN_TEC` | in | SPI data to U1 (TEC DAC) |
| 8 | `CLK_TEC` | in | SPI clock to U1 |
| 10 | `CONSIGNE/CS_TEC` | in | Chip select / load of U1 |
| 12 | `FAULT_TEC` | out | LTC1923 `/FAULT`, **active low** (see 2.3) |
| 14 | `H/C_TEC` | out | LTC1923 heat / cool status (see 2.3) |
| 16 | `CONSIGNE/CS_LAS` | in | Chip select / load of U5 (laser DAC) |
| 18 | `CLK_LAS` | in | SPI clock to U5 |
| 20 | `DIN_LAS` | in | SPI data to U5 |
| 22 | `ON/OFF_LAS` | in | Laser enable (relays) and `CLR` of U5 |
| 24 | `ON/OFF_TEC` | in | TEC power enable (relay) and `CLR` of U1 |
| 26 | n.c. | | not connected |

The two SPI links are independent (own DIN, CLK and CS). A host with one SPI port can tie
the two DIN lines together and the two CLK lines together, and use the two chip selects.

### 2.2 J3: readback (2 x 10, part 10056844-120ALF), board to host, except pin 2

| Pin | Signal | Dir | Scaling |
|---|---|---|---|
| 2 | `MODUL_LASER-1` | in | Laser modulation input, summed into the current setpoint through R25 120 k (R6 3.9 k to ground on the input side) |
| 4 | `THERMISTOR` | out | Thermistor node of the bridge VREF1 - R38 (10 k) - thermistor - ground |
| 6 | `THERMISTOR-` | - | Not a signal: ground side of the laser's built-in thermistor (which sits between GND and `THERMISTOR`), tied to ground on the DTL100 (confirmed by transcribing the schematic). The interface boards use the ADC input that would read it for a **second, independent thermistor** |
| 8 | `DELTA_T` | out | Buffer (U14 AD820) of the LTC1923 `CNTRL` node, i.e. the temperature error signal. Transfer **[verify]** with the LTC1923 datasheet |
| 10 | `RESERVE PI NUM` | out | Reserved; no connection on this schematic |
| 12 | `LASER1+` | out | Laser anode voltage through a 15 k / 10 k divider: **x 0.4** (note "Gain 0.4: 12 V -> 4.8 V") |
| 14 | `LASER1-` | out | Laser cathode voltage, same x 0.4 divider |
| 16 | `I_READ_LAS01` | out | Laser current, see 3.2 |
| 18 | `I_READ_TEC` | out | TEC current: LTC1923 `ITEC` x 4 (U6, R9 15 k / R11 45 k), then R39 1 k + C42 1 uF (about 160 Hz). Transfer **[verify]** |
| 20 | n.c. | | not connected |

The laser forward voltage is `(V12 - V14) / 0.4`. There is **no `V_TEC` signal** on J3.

### 2.3 Logic levels

* Inputs: the LTC2641 inputs are Schmitt triggers with VIH = 2.4 V, VIL = 0.8 V at 5 V
  supply (datasheet p. 4-5): **3.3 V logic is compatible**. The enable lines drive BS170
  gates (threshold up to 3 V) through 1 kohm with a 10 kohm pull-down: 3.3 V is enough to
  turn them on, with limited margin **[verify]**.
* Outputs `FAULT_TEC` and `H/C_TEC`: open-drain outputs of the LTC1923 pulled up to VCC
  (5 V) by 10 kohm (R31, R32), then divided by 20 kohm to ground (R4, R73). The high level
  is therefore **5 x 20 / 30 = 3.33 V**: safe for a 3.3 V host input. `/FAULT` is
  **active low**: 3.3 V = healthy, 0 V = fault.

## 3. Analog chains

### 3.1 Setpoints

**TEC.** U1 (LTC2641, REF = VREF1) -> R47 -> U12 LTC2053 (compares the setpoint with the
thermistor bridge) -> U11 LTC1923 -> two LTC1693 drivers -> FDD8424H MOSFET pairs (a
full bridge through 10 uH / 10 A inductors) -> TEC. The setpoint is a **temperature**
setpoint, expressed as a bridge voltage ratio; the code-to-temperature law depends on the
thermistor (J6, "CTN/RTD100") and on VREF1 **[verify]**.

**Laser.** U5 (LTC2641, REF = 5.000 V) -> R2 / R5 (x 120/130) -> U56 buffer -> R24 120 k ->
summing node, loaded by jumper JP2 and R25. U57 regulates the voltage across the 1 ohm /
20 W shunt R23 to the node voltage through Q2 (IRLB3034). Therefore
`I_laser = V_node / 1 ohm`.

| JP2 position | Load R | Marked | Computed transfer | Full scale (DAC 5 V) |
|---|---|---|---|---|
| R101 | 39 k | 1 V = 200 mA | about **0.18 A/V** | about **0.91 A** |
| R100 | 8.2 k | 1 V = 50 mA | about **0.055 A/V** | about **0.28 A** |

Computed from the resistors with a unity-gain U56 and the modulation input at ground or
floating (a +/- tolerance applies); the marking is the nominal value. FU1 (1 A) protects
the laser. The maximum current is therefore **below 1 A, not 10 A**.

LTC2641 resolution: 12-bit gives 1.22 mV per code, about 0.22 mA per code on the 200 mA
position. The part number on the schematic has no suffix, so the variant (-12, -14, -16)
**[verify]**; sending a left-justified 16-bit word works for all of them (3 below).

### 3.2 Laser current readback

`I_READ_LAS01 = I_laser x 1 ohm x G`, with U21 (buffer) and U28 (non-inverting amplifier,
R1 = 82 k):

| JP4 position | G = 1 + 82 k / R | V per A |
|---|---|---|
| R109 (18 k), 200 mA range | 5.56 | **5.56 V/A** |
| R108 (4.7 k), 50 mA range | 18.4 | **18.4 V/A** |

JP4 must match JP2 **[verify]**. R12 (10 k) and C13 (10 nF) filter the reading at about
1.6 kHz. In the 200 mA range, 0.91 A reads 5.06 V: above the +/-4.096 V range of an ADS1115
at gain 1 (saturation from 0.74 A).

## 4. Enables and hardware interlocks

| Signal (active high) | Does |
|---|---|
| `ON/OFF_TEC` | Q1 turns on the relay RL1: the power rail `+12V_PUIS_TEC1` (TEC bridge and laser relays) is switched on. Also releases `CLR` of U1 |
| `ON/OFF_LAS` | Q9 turns on the LEDs of the solid-state relays RL2 and RL3 (CN024D05), which connect the laser anode and cathode. Also releases `CLR` of U5 |
| `LASER_OFF` | Forces the laser current to zero (Q3) |
| `ON/OFF_REG` | Shuts down the laser supply rail (Q13): high = rail off |

**Interlock** (schematic note "SECURITE: SI TEC(x) OFF: PAS DE LASER"): the relay LEDs
are powered from `+12V_PUIS_TEC1`. The laser cannot be connected unless the TEC power rail
is on, whatever the host does.

**`CLR` is tied to the enables.** The datasheet (p. 9, 12): a low level on `CLR`
asynchronously clears the LTC2641 to code 0, and power-up also gives code 0. Consequences:

* with `ON/OFF_xxx` low the corresponding DAC is held at 0 V: a hardware "off" state;
* the setpoint is lost when the enable goes low: **after enabling, write the setpoint
  again**.

Suggested sequences (to confirm on the bench):

* **Start**: `LASER_OFF` high; `ON/OFF_TEC` high; write the TEC setpoint; wait for
  `FAULT_TEC` healthy and the temperature to settle; set the laser rail; `ON/OFF_LAS`
  high; write the laser setpoint (small); `LASER_OFF` low.
* **Stop**: `LASER_OFF` high; laser setpoint 0; `ON/OFF_LAS` low; then `ON/OFF_TEC` low.

## 5. SPI to the LTC2641

* 3 wires: `DIN`, `SCLK`, `CS`. Data is shifted **MSB first on each rising edge of SCLK
  while CS is low**; a low-to-high transition on CS latches the word and updates the output.
  SPI mode 0 is suitable (clock idles low, CS idles high).
* The word is **16 data bits, with no command bits**. The 12-bit variant is left-justified:
  `word = code12 << 4` (four don't-care bits after the LSB); the 14-bit one is `code14 << 2`.
  Fewer than 16 clocks while CS is low corrupt the transfer; more than 16 keeps the last 16.
* `VOUT = code / 2^N x VREF`, 0 V to VREF. Max clock 50 MHz (use a few MHz); CS high at
  least 10 ns.

## 6. What this changes in the existing project files

These points were found by cross-reading this schematic and `DTL150/ATMega32u4/main.c`
and `driver-analysis-doc.md`:

1. **DAC word.** The firmware sends `(0x3 << 12) | value`. There are no command bits: the
   output would be stuck between 18.75 % and 25 % of VREF and could never be zero. It must
   be `value << 4` (12-bit variant).
2. **Laser current scale.** The firmware assumes 10 A at full scale (and the documents
   quote 10 A). The board gives about 0.9 A at most; the overcurrent limit of 10 A can
   never trigger.
3. **Laser readback.** The firmware uses `I = V x 0.2 A/V`. The board gives 5.56 V/A or
   18.4 V/A (3.2). The "1 V = 200 mA" marking applies to the setpoint, not to the readback.
4. **Fault polarity.** The firmware treats a high `FAULT` pin as a fault. The LTC1923
   `/FAULT` is active low: the healthy state reads high, so the firmware would shut down
   immediately.
5. **Missing lines.** The planned pinout has `ON/OFF_TEC`, `ON/OFF_LAS` and `FAULT`, but not
   `LASER_OFF` (J5-4), `ON/OFF_REG` (J5-2), `H/C_TEC` (J5-14).
6. **`V_TEC`** does not exist. The ADS1115 channels should be `THERMISTOR`, `DELTA_T`,
   `I_READ_TEC`, `I_READ_LAS01`, and the two `LASER1+/-` pins (forward voltage).
7. **Range.** A 5 V signal does not fit the ADS1115 +/-4.096 V range at gain 1 (3.2 and
   `LASER1+`).
8. **Thermistor.** The firmware computes the temperature with a generic Steinhart-Hart law
   from a divider to 5 V. On this board the divider is fed by VREF1 and ratiometric with
   the DAC; the BAPI 10K-4 analysis (`thermistor_analysis.ipynb`) does not describe it.

## 7. Open questions

* LTC2641 variant fitted (-12, -14 or -16)? Part number and reference value of the LTC1923
  (VREF1, `CNTRL` / `ITEC` transfer functions).
* Which thermistor is wired on J6 (CTN or RTD100, jumper JP5), and the laser diode ratings.
* JP2 / JP4 positions used in the instrument, and the laser rail voltage (RV2, JP25).
* Purpose of the "Monostable" note beside `ON/OFF_REG` on page 1 (the polarity itself is settled: high = rail off).
