// Copyright (c) 2026 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v1.0 (see LICENSE.md for details).

//! USB sound card with three channels: microphone A, microphone B, reference of the modulation.
//!
//! The computer needs no driver: this is the standard class "USB Audio 1.0", with a single
//! recording format (3 channels, 24 bits in 32, 46 875 Hz). There is no volume control on purpose:
//! a computer that remembers a volume would change the concentration without telling anybody. The
//! gains are only changed by the order `SetMicrophones`.
//!
//! The modulation task gives blocks and never waits. The task of this file cuts them into packets,
//! one per millisecond of the computer. The content of the frames, the size of the packets and the
//! descriptors come from `laser_driver_core::sound`.

use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use embassy_futures::select::select;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::signal::Signal;
use embassy_sync::zerocopy_channel::{Channel, Receiver, Sender};
use embassy_time::Timer;
use embassy_usb::control::{InResponse, OutResponse, Recipient, Request, RequestType};
use embassy_usb::descriptor::{SynchronizationType, UsageType};
use embassy_usb::driver::{Driver, Endpoint as _, EndpointIn};
use embassy_usb::types::InterfaceNumber;
use embassy_usb::{Builder, Handler};
use laser_driver_core::sound::{self, BLOCK_FRAMES, BLOCKS, Frame, PACKET_FRAMES, Pacer};
use laser_driver_core::synth::SAMPLE_RATE;
use static_cell::StaticCell;

use crate::links::UsbDriver;

/// Endpoint that carries the sound to the computer.
pub type Endpoint = <UsbDriver as Driver<'static>>::EndpointIn;
/// One block of the modulation task.
type Block = [Frame; BLOCK_FRAMES];
/// Both ends work at different priorities, hence the critical section. It only covers the counters,
/// never the copy of a block.
type Lock = CriticalSectionRawMutex;

/// A program of the computer records.
static LISTENING: AtomicBool = AtomicBool::new(false);
/// Tells [`run`] each change of [`LISTENING`].
static CHANGED: Signal<Lock, ()> = Signal::new();
/// Blocks thrown away while somebody was listening.
static LOST: AtomicU32 = AtomicU32::new(0);

/// True while a program of the computer records.
pub fn listening() -> bool {
    LISTENING.load(Ordering::Relaxed)
}

/// Blocks lost since the start because the computer did not take them.
pub fn lost_blocks() -> u32 {
    LOST.load(Ordering::Relaxed)
}

/// Remembers whether somebody listens, and wakes the task up when this changes.
fn set_listening(on: bool) {
    // A load and a store instead of an exchange, which this processor does not have. Only the USB
    // task writes here.
    if listening() != on {
        LISTENING.store(on, Ordering::Relaxed);
        CHANGED.signal(());
    }
}

/// Side of the modulation task.
pub struct Blocks(Sender<'static, Lock, Block>);

impl Blocks {
    /// Lets `fill` write the next block. Never waits.
    ///
    /// `fill` always runs, because it follows the reference from one block to the next.
    pub fn give(&mut self, fill: impl FnOnce(&mut [Frame])) {
        if let Some(block) = self.0.try_send() {
            fill(block);
            self.0.send_done();
        } else {
            // Written in a place that nobody reads: a hole in the sound is better than a hole in
            // the light.
            fill(&mut [Frame::default(); BLOCK_FRAMES]);
            if listening() {
                LOST.store(lost_blocks().wrapping_add(1), Ordering::Relaxed);
            }
        }
    }
}

/// Side of the USB port.
pub type Packets = Receiver<'static, Lock, Block>;

/// Creates the reserve between the two tasks. To be called once.
pub fn channel() -> (Blocks, Packets) {
    static BUFFER: StaticCell<[Block; BLOCKS]> = StaticCell::new();
    static CHANNEL: StaticCell<Channel<'static, Lock, Block>> = StaticCell::new();
    let buffer = BUFFER.init([[Frame::default(); BLOCK_FRAMES]; BLOCKS]);
    let (sender, receiver) = CHANNEL.init(Channel::new(buffer)).split();
    (Blocks(sender), receiver)
}

/// Follows what the computer does with the sound card.
struct Listener {
    /// Interface that carries the sound.
    interface: InterfaceNumber,
    /// Address of the endpoint, as the computer writes it.
    endpoint: u8,
}

impl Listener {
    /// True for a request of the audio class about our endpoint.
    fn concerns(&self, request: &Request) -> bool {
        request.request_type == RequestType::Class
            && request.recipient == Recipient::Endpoint
            && request.index == u16::from(self.endpoint)
    }
}

impl Handler for Listener {
    /// The number 0 has no endpoint: the computer chooses it to stop the sound.
    fn set_alternate_setting(&mut self, interface: InterfaceNumber, setting: u8) {
        if interface == self.interface {
            set_listening(setting != 0);
        }
    }

    // The three ways to lose the computer: removed cable, restart, other configuration.
    fn enabled(&mut self, _: bool) {
        set_listening(false);
    }

    fn reset(&mut self) {
        set_listening(false);
    }

    fn configured(&mut self, _: bool) {
        set_listening(false);
    }

    /// Some systems send the sample rate although the descriptors say that it is fixed. A refusal
    /// would make them give up, so the only good value is accepted.
    fn control_out(&mut self, request: Request, data: &[u8]) -> Option<OutResponse> {
        self.concerns(&request).then(|| {
            if data == &SAMPLE_RATE.to_le_bytes()[..3] {
                OutResponse::Accepted
            } else {
                OutResponse::Rejected
            }
        })
    }

    /// Same reason: whatever is asked about this endpoint, the answer is its rate.
    fn control_in<'a>(
        &'a mut self,
        request: Request,
        data: &'a mut [u8],
    ) -> Option<InResponse<'a>> {
        self.concerns(&request).then(|| {
            data[..3].copy_from_slice(&SAMPLE_RATE.to_le_bytes()[..3]);
            InResponse::Accepted(&data[..3])
        })
    }
}

/// Adds the sound card to the description of the board. To be called once.
pub fn add(builder: &mut Builder<'static, UsbDriver>) -> Endpoint {
    static LISTENER: StaticCell<Listener> = StaticCell::new();
    let mut function = builder.function(sound::CLASS_AUDIO, sound::SUBCLASS_CONTROL, 0);

    let mut control = function.interface();
    // The interfaces of one function always have consecutive numbers.
    let streaming = u8::from(control.interface_number()) + 1;
    let mut setting = control.alt_setting(sound::CLASS_AUDIO, sound::SUBCLASS_CONTROL, 0, None);
    setting.descriptor(sound::CS_INTERFACE, &sound::header(streaming));
    setting.descriptor(sound::CS_INTERFACE, &sound::INPUT_TERMINAL);
    setting.descriptor(sound::CS_INTERFACE, &sound::OUTPUT_TERMINAL);

    let mut stream = function.interface();
    let interface = stream.interface_number();
    // Setting 0, without endpoint: the port keeps its time for others when nobody records.
    stream.alt_setting(sound::CLASS_AUDIO, sound::SUBCLASS_STREAMING, 0, None);
    let mut setting = stream.alt_setting(sound::CLASS_AUDIO, sound::SUBCLASS_STREAMING, 0, None);
    setting.descriptor(sound::CS_INTERFACE, &sound::STREAM);
    setting.descriptor(sound::CS_INTERFACE, &sound::FORMAT);
    let endpoint = setting.endpoint_isochronous_in(
        None,
        sound::PACKET_BYTES,
        1,
        // The board has its own clock, and the computer must follow it.
        SynchronizationType::Asynchronous,
        UsageType::DataEndpoint,
        // Two fields that only audio endpoints have; unused for a microphone.
        &[0, 0],
    );
    setting.descriptor(sound::CS_ENDPOINT, &sound::ENDPOINT);
    // Gives the builder back, which the next line needs.
    drop(function);
    builder.handler(LISTENER.init(Listener {
        interface,
        endpoint: endpoint.info().addr.into(),
    }));
    endpoint
}

/// Sends the sound for ever, each time that somebody listens.
#[embassy_executor::task]
pub async fn run(mut endpoint: Endpoint, mut packets: Packets) -> ! {
    loop {
        if listening() {
            // A change stops the sending even in the middle of a wait: after a stop the computer
            // takes no packet any more, and this wait would have no end.
            select(send(&mut endpoint, &mut packets), CHANGED.wait()).await;
        } else {
            CHANGED.wait().await;
        }
    }
}

/// Sends packets as long as the endpoint accepts them.
async fn send(endpoint: &mut Endpoint, packets: &mut Packets) {
    // What waits is older than the request of the computer.
    while packets.try_receive().is_some() {
        packets.receive_done();
    }
    // A reserve of two blocks, in the middle of the range of the pacer.
    while packets.len() < 2 {
        Timer::after_millis(1).await;
    }
    let mut pacer = Pacer::default();
    let mut packet = [Frame::default(); PACKET_FRAMES];
    // Frames already sent of the oldest block.
    let mut used = 0;
    loop {
        let count = pacer.next(packets.len() * BLOCK_FRAMES - used);
        let mut filled = 0;
        while filled < count {
            // Cannot fail: the pacer never asks for more than what waits.
            let Some(block) = packets.try_receive() else {
                break;
            };
            let part = (count - filled).min(BLOCK_FRAMES - used);
            packet[filled..filled + part].copy_from_slice(&block[used..used + part]);
            filled += part;
            used += part;
            if used == BLOCK_FRAMES {
                packets.receive_done();
                used = 0;
            }
        }
        // Waits until the computer has taken the previous packet: this gives the rhythm.
        let bytes = packet[..filled].as_flattened().as_flattened();
        if endpoint.write(bytes).await.is_err() {
            return;
        }
    }
}
