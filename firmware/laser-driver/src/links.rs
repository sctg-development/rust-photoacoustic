// Copyright (c) 2026 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v2.0 (see LICENSE.md for details).

//! The two serial links with the host: USB (laboratory) and UART (analyser on the 40-pin port).
//!
//! Both speak the same protocol and may be used together, for instance to look at a running
//! analyser from a laptop. The orders go to the control task, which answers one at a time.
//!
//! A test needs no special program: any serial port library can send the bytes of
//! `laser_driver_core::link`. The speed chosen for the USB port has no effect.
//!
//! Each link has one exchange at a time: the next message is read after the answer to the previous
//! one. A host that sends without waiting only fills the buffer of the driver.
//!
//! Both links have the same rights. If two hosts give opposite orders the last one wins, but the
//! limits of the key hold for both, so the result may be surprising and never dangerous.
//!
//! The USB port is also a sound card, see [`crate::sound`]. Both parts are independent: the sound can
//! be recorded while another program sends orders.
//!
//! The USB cable does not feed the board: nothing answers on it without the 12 V input.

use embassy_executor::Spawner;
use embassy_futures::select::select;
use embassy_rp::gpio::Input;
use embassy_rp::peripherals::{PIN_0, PIN_1, UART0, USB};
use embassy_rp::uart::{self, BufferedUart};
use embassy_rp::{Peri, bind_interrupts, usb};
use embassy_sync::blocking_mutex::raw::ThreadModeRawMutex;
use embassy_sync::channel::Channel;
use embassy_sync::signal::Signal;
use embassy_time::Timer;
use embassy_usb::class::cdc_acm::{CdcAcmClass, State};
use embassy_usb::{Builder, UsbDevice};
use embedded_io_async::{Read, Write};
use laser_driver_core::link::{self, MAX_FRAME, Receiver};
use laser_driver_core::protocol::{Request, Response};
use static_cell::StaticCell;

use crate::sound;

bind_interrupts!(struct Irqs {
    UART0_IRQ => uart::BufferedInterruptHandler<UART0>;
    USBCTRL_IRQ => usb::InterruptHandler<USB>;
});

/// Speed of the UART: a status takes 3 ms, and both clocks reach it within 0.1 %.
const BAUD: u32 = 230_400;
/// Size of the USB packets, the largest one of a full speed device.
const PACKET: usize = 64;
/// Place of each link in [`ANSWERS`].
const UART_PORT: usize = 0;
const USB_PORT: usize = 1;

/// Orders waiting for the control task, with the link they come from.
pub static REQUESTS: Channel<ThreadModeRawMutex, (usize, Request), 2> = Channel::new();
/// Answers of the control task, one place per link.
pub static ANSWERS: [Signal<ThreadModeRawMutex, Response>; 2] = [Signal::new(), Signal::new()];

/// Receiving side of one link.
struct Host {
    /// Place of its answers.
    port: usize,
    /// Cuts the flow of bytes into messages.
    receiver: Receiver,
    /// Coded answer, kept here so that the caller can send it without a copy.
    frame: [u8; MAX_FRAME],
}

impl Host {
    const fn new(port: usize) -> Self {
        Self {
            port,
            receiver: Receiver::new(),
            frame: [0; MAX_FRAME],
        }
    }

    /// Adds a received byte. Returns the answer to send when it ends a valid order.
    ///
    /// A damaged message gets no answer: the host sends it again after its own delay. All the
    /// orders give a state and not a change, so doing one twice is harmless.
    async fn push(&mut self, byte: u8) -> Option<&[u8]> {
        let (number, request) = link::decode::<Request>(self.receiver.push(byte)?)?;
        // An answer left by a link that was cut in the middle of an exchange is not for us.
        ANSWERS[self.port].reset();
        // Waits when the control task is busy, for instance during the writing of a key. The bytes
        // that arrive meanwhile stay in the driver.
        REQUESTS.send((self.port, request)).await;
        let answer = ANSWERS[self.port].wait().await;
        let used = link::encode(number, &answer, &mut self.frame)?;
        Some(&self.frame[..used])
    }
}

/// Link with the analyser.
#[embassy_executor::task]
pub async fn uart(port: Peri<'static, UART0>, tx: Peri<'static, PIN_0>, rx: Peri<'static, PIN_1>) {
    /// The interrupt of the UART uses these buffers after any function has returned: they must live
    /// as long as the program.
    static TX: StaticCell<[u8; MAX_FRAME]> = StaticCell::new();
    static RX: StaticCell<[u8; MAX_FRAME]> = StaticCell::new();
    let mut config = uart::Config::default();
    config.baudrate = BAUD;
    let buffers = (TX.init([0; MAX_FRAME]), RX.init([0; MAX_FRAME]));
    let mut line = BufferedUart::new(port, tx, rx, Irqs, buffers.0, buffers.1, config);
    let mut host = Host::new(UART_PORT);
    let mut bytes = [0; 32];
    loop {
        // An error is a damaged byte, or an analyser that is switched off and holds the line
        // low. The checksum rejects the message; the pause avoids an endless loop.
        // The driver gives what has arrived, not a whole message.
        let Ok(count) = line.read(&mut bytes).await else {
            Timer::after_millis(1).await;
            continue;
        };
        for byte in &bytes[..count] {
            if let Some(answer) = host.push(*byte).await {
                // Nothing to do about an error: the host will ask again.
                let _ = line.write_all(answer).await;
            }
        }
    }
}

/// USB port of the chip, shared by the serial port and the sound card.
pub type UsbDriver = usb::Driver<'static, USB>;

/// Describes the board to the computer and starts the two USB tasks.
///
/// `id` is the number of the flash memory, unique for each board. Returns the endpoint of the sound
/// card, whose task needs another priority than the ones started here.
pub fn start_usb(
    spawner: Spawner,
    port: Peri<'static, USB>,
    cable: Input<'static>,
    id: [u8; 8],
) -> sound::Endpoint {
    /// The USB driver keeps references to all of them for ever.
    static SERIAL: StaticCell<[u8; 16]> = StaticCell::new();
    static CONFIG_DESCRIPTOR: StaticCell<[u8; 256]> = StaticCell::new();
    static BOS_DESCRIPTOR: StaticCell<[u8; 32]> = StaticCell::new();
    static CONTROL: StaticCell<[u8; 64]> = StaticCell::new();
    static STATE: StaticCell<State> = StaticCell::new();

    // As text, which is what the computer uses to give a stable name to the port.
    let serial = SERIAL.init([0; 16]);
    for (digits, byte) in serial.as_chunks_mut::<2>().0.iter_mut().zip(id) {
        *digits = [byte >> 4, byte & 15].map(|digit| b"0123456789abcdef"[usize::from(digit)]);
    }

    // Numbers reserved for tests by pid.codes. An own pair is needed before any distribution.
    let mut config = embassy_usb::Config::new(0x1209, 0x0001);
    config.manufacturer = Some("SCTG Development");
    config.product = Some("DTL laser driver");
    config.serial_number = core::str::from_utf8(serial).ok();
    // The board takes nothing from the USB port, only its detection.
    config.self_powered = true;
    config.max_power = 0;

    let mut builder = Builder::new(
        usb::Driver::new(port, Irqs),
        config,
        CONFIG_DESCRIPTOR.init([0; 256]),
        BOS_DESCRIPTOR.init([0; 32]),
        &mut [],
        CONTROL.init([0; 64]),
    );
    let class = CdcAcmClass::new(&mut builder, STATE.init(State::new()), PACKET as u16);
    // After the serial port, which keeps the interface numbers it had before the sound card.
    let endpoint = sound::add(&mut builder);
    // Each task exists once: see the comment of the spawns in main.rs.
    spawner.spawn(usb_device(builder.build(), cable).unwrap());
    spawner.spawn(usb_link(class).unwrap());
    endpoint
}

/// Keeps the USB port alive, only while a cable is present: a device that has its own supply
/// must not pull D+ up towards a computer that is switched off.
#[embassy_executor::task]
async fn usb_device(mut device: UsbDevice<'static, UsbDriver>, mut cable: Input<'static>) -> ! {
    loop {
        // R309 and R310 divide the 5 V of the port down to 3 V.
        cable.wait_for_high().await;
        select(device.run(), cable.wait_for_low()).await;
        device.disable().await;
    }
}

/// Link with the computer, seen there as a serial port.
#[embassy_executor::task]
async fn usb_link(mut class: CdcAcmClass<'static, UsbDriver>) -> ! {
    let mut packet = [0; PACKET];
    loop {
        // True once the computer has configured the device, before a program opens the port.
        class.wait_connection().await;
        // A new receiver for each connection: half a message may remain from the last one.
        let mut host = Host::new(USB_PORT);
        while let Ok(count) = class.read_packet(&mut packet).await {
            for byte in &packet[..count] {
                if let Some(answer) = host.push(*byte).await {
                    send(&mut class, answer).await;
                }
            }
        }
    }
}

/// Sends an answer in packets.
async fn send(class: &mut CdcAcmClass<'static, UsbDriver>, answer: &[u8]) {
    for part in answer.chunks(PACKET) {
        if class.write_packet(part).await.is_err() {
            // The cable was removed. The next read tells it to the caller.
            return;
        }
    }
    // A full last packet would let the computer wait for more.
    if answer.len().is_multiple_of(PACKET) {
        let _ = class.write_packet(&[]).await;
    }
}
