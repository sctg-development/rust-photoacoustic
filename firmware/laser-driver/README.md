# Firmware of the digital laser / TEC driver

Program of the RP2040 of the board [`hardware/laser-driver`](../../hardware/laser-driver/README.md).

**Status: never run on a real board**, which does not exist yet. The logic is tested on a computer; the access to the
hardware only compiles.

| Folder | Content |
|---|---|
| [`../laser-driver-core`](../laser-driver-core) | every decision and conversion, and the messages; tested on a computer, no hardware |
| `src/` | pins, converters, USB, UART: the part that only runs on the board |

## Build

The [toolchain archive](https://github.com/sctg-development/dtl-laser-driver-toolchain) contains everything for Linux,
macOS and Windows; `rustup` with the version of `rust-toolchain.toml`, `flip-link` and `elf2uf2-rs` also works.

```sh
(cd ../laser-driver-core && cargo test)        # logic, on the computer
cargo build --release                          # program
elf2uf2-rs target/thumbv6m-none-eabi/release/laser-driver laser-driver.uf2
```

## Install

Unplug the laser. Hold SW301 (BOOTSEL), press SW302 (reset): the board shows up as a USB disk. Copy `laser-driver.uf2`
on it. A board that already runs this program does the same on the order `Bootloader`. With a debug probe on the SWD
connector, `cargo run --release` writes the program directly.

## What protects the laser

1. The hardware, without any program: the resistor of the laser key limits the current, a latch opens the relays.
2. The state machine (`controller.rs`): limits of the key, supply voltage, temperature, measured current, silent host.
3. The watchdog: the board goes to its safe state when the program stops.

After any automatic stop the laser stays off until a person clears the fault and starts it again.

Two limits to know:

- **JP2 and JP4 both on the wrong position cannot be seen by the program**, because the two errors cancel. Check the
  jumpers when a laser is installed; the resistor of the key is then the only protection.
- **Plug the laser before the 12 V.** The TEC controller remembers a missing thermistor until the 12 V is removed.

## Use

The same messages go through the USB port (serial port, any speed) and the UART of the 40-pin connector (230400 baud,
8N1). They are described in `laser-driver-core/src/protocol.rs`, their coding in `link.rs`.

| Order | Condition |
|---|---|
| `Info`, `Status`, `Key` | always |
| `TecOn` | valid key, no fault |
| `LaserOn` | TEC `Ready` for three seconds, current within the limits of the key |
| `Modulation` | sine wave, 0.1 Hz to 20 kHz; mean and peak currents within the limits of the key |
| `LaserOff`, `ClearFault` | always |
| `TecOff` | laser off |
| `Cell` | 5 to 65 degrees Celsius, thermistors of the cell configured |
| `CellSensors` | always |
| `WriteKey`, `SetCellSensors`, `Bootloader` | everything off |

While the laser is on the host must speak at least every 5 seconds (`Lease` changes it). Repeating `Status` is enough.

LED: slow blinking, ready; steady, laser on; fast blinking, a fault waits to be cleared.

### Thermistors of the gas cell

A new board refuses `Cell` until the exact models are given once with `SetCellSensors`: one for the cell (J432, 1-2) and
one for the hot side of the Peltier (J432, 3-4), which may differ. Each one has a name of 16 characters, for the reader
only, and the coefficients A, B and C of Steinhart-Hart (temperature in kelvins, resistance in ohms). When the data
sheet only gives R25 and beta: B = 1 / beta, C = 0, A = 1 / 298.15 - ln(R25) / beta (`Thermistor::from_beta`).

The board keeps them without power, and a new program does not erase them. It refuses a model that it cannot measure from
0 degrees to the safety limits with its 10k resistors (R438, R439). 5k and 10k thermistors are suitable.

The model of the *laser* thermistor is not here: it is in the laser key.

## To check on the first board

Follow the [test procedure of the board](../../hardware/laser-driver/doc/test-procedure.md), which provokes each fault of
`controller.rs` on a dummy laser. Three points only concern the program:

- the audio DAC works at 46 875 Hz, a rate that its datasheet does not list but that lies in its range;
- the phase of MOD_SYNC against the light is only known by measuring it;
- the gains of the regulation of the gas cell are starting values, to be tuned on a real cell.

The USB numbers (1209:0001) are reserved for tests. The product needs its own before any distribution.
