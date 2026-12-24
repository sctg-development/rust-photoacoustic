// Copyright (c) 2025 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v2.0 (see LICENSE.md for details).

//! Keeping a sound card alive, and handing its samples over without delay
//!
//! An analyzer runs for months without anybody in front of it. Two events of the audio thread
//! must not end the measurement, or worse, falsify it without a word:
//!
//! - the sound card disappears (USB cable, reset of the bus): it is opened again as soon as it
//!   comes back, see [`supervise`];
//! - the program is late: the oldest samples cannot wait for ever. The queue holds a fixed
//!   duration, then samples are lost **and counted**, see [`ChunkSender`]. An unlimited queue lost
//!   nothing, but published old measurements as if they were current.
//!
//! Nothing here depends on the audio library, so that both can be tested without a sound card.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use log::{error, info, warn};

/// Samples of all the channels for a short duration.
#[derive(Debug, PartialEq)]
pub(super) struct Chunk {
    /// One vector per channel, all of the same length.
    pub channels: Vec<Vec<f32>>,
    /// Samples are missing just before this chunk. Whatever was kept from the previous ones must
    /// be thrown away: joining both would shift the phase of the signal.
    pub after_gap: bool,
}

/// Input of the queue, used by the audio thread, which must never wait.
#[derive(Clone)]
pub(super) struct ChunkSender {
    queue: SyncSender<Chunk>,
    /// Set when samples were lost, cleared by the next chunk that is accepted.
    gap: Arc<AtomicBool>,
    lost: Arc<AtomicU64>,
}

impl ChunkSender {
    /// Create a queue of `capacity` chunks.
    ///
    /// ### Returns
    ///
    /// Both ends, and the counter of the lost chunks.
    pub fn new(capacity: usize) -> (Self, Receiver<Chunk>, Arc<AtomicU64>) {
        let (queue, receiver) = mpsc::sync_channel(capacity);
        let lost = Arc::new(AtomicU64::new(0));
        let sender = Self {
            queue,
            gap: Arc::new(AtomicBool::new(false)),
            lost: Arc::clone(&lost),
        };
        (sender, receiver, lost)
    }

    /// Hand a chunk over, or count it as lost when the program is late.
    pub fn send(&self, channels: Vec<Vec<f32>>) {
        let after_gap = self.gap.swap(false, Ordering::Relaxed);
        let result = self.queue.try_send(Chunk {
            channels,
            after_gap,
        });
        if let Err(TrySendError::Full(_)) = result {
            self.gap.store(true, Ordering::Relaxed);
            self.lost.fetch_add(1, Ordering::Relaxed);
        }
        // `Disconnected`: the source was dropped, there is nobody left to listen.
    }

    /// Announce that the next samples do not follow the previous ones.
    pub fn mark_gap(&self) {
        self.gap.store(true, Ordering::Relaxed);
    }
}

/// What the callbacks of the audio library tell about the stream.
#[derive(Debug, Default)]
pub(super) struct StreamHealth {
    /// Number of calls with samples: a stream whose count stops is dead, even without any error.
    pub callbacks: AtomicU64,
    /// The library said that this stream will not work any more.
    pub broken: AtomicBool,
}

/// Delays of the supervision. They are parameters for the tests only.
#[derive(Debug, Clone, Copy)]
pub(super) struct Timing {
    /// Time between two checks.
    pub check: Duration,
    /// Without samples for this time, the stream is considered dead. Some drivers report nothing
    /// when the card is unplugged.
    pub silence: Duration,
    /// First delay before opening again, doubled after each failure...
    pub first_retry: Duration,
    /// ...up to this one, so that a card left unplugged does not fill the log.
    pub last_retry: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            check: Duration::from_millis(100),
            silence: Duration::from_secs(3),
            first_retry: Duration::from_secs(1),
            last_retry: Duration::from_secs(30),
        }
    }
}

/// Open a stream and open it again each time it dies, until the owner is dropped
///
/// The calling thread is occupied for the whole life of the source: the streams of the audio
/// library cannot move to another thread.
///
/// ### Parameters
///
/// * `owner` - Reference held by the source. When it disappears, the stream closes: the card is
///   free for another program.
/// * `timing` - Delays, see [`Timing`]
/// * `open` - Opens the card and returns the stream, closed when the value is dropped
pub(super) fn supervise<S>(
    owner: Weak<()>,
    timing: Timing,
    mut open: impl FnMut(Arc<StreamHealth>) -> anyhow::Result<S>,
) {
    let mut retry = timing.first_retry;
    while owner.strong_count() > 0 {
        let health = Arc::new(StreamHealth::default());
        match open(Arc::clone(&health)) {
            Ok(stream) => {
                info!("Audio stream started");
                let has_worked = wait_for_the_end(&owner, timing, &health);
                // Closed before the next attempt: most cards accept a single program at a time.
                drop(stream);
                if owner.strong_count() == 0 {
                    return;
                }
                error!("The audio stream has stopped: is the sound card still connected?");
                if has_worked {
                    retry = timing.first_retry;
                }
            }
            Err(e) => error!("Failed to open the audio stream: {e:#}"),
        }
        warn!("Opening the audio stream again in {retry:?}");
        sleep_while_owned(&owner, timing.check, retry);
        retry = (retry * 2).min(timing.last_retry);
    }
}

/// Watch a stream until it dies or its owner disappears.
///
/// Returns whether it gave at least some samples.
fn wait_for_the_end(owner: &Weak<()>, timing: Timing, health: &StreamHealth) -> bool {
    let mut seen = 0;
    let mut last_progress = Instant::now();
    while owner.strong_count() > 0 && !health.broken.load(Ordering::Relaxed) {
        std::thread::sleep(timing.check);
        let callbacks = health.callbacks.load(Ordering::Relaxed);
        if callbacks != seen {
            seen = callbacks;
            last_progress = Instant::now();
        } else if last_progress.elapsed() > timing.silence {
            break;
        }
    }
    seen > 0
}

/// Sleep in short steps, so that stopping the program does not wait for the whole delay.
fn sleep_while_owned(owner: &Weak<()>, step: Duration, total: Duration) {
    let start = Instant::now();
    while owner.strong_count() > 0 && start.elapsed() < total {
        std::thread::sleep(step.min(total));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    /// Same rules as the real delays, a hundred times faster.
    const FAST: Timing = Timing {
        check: Duration::from_millis(2),
        silence: Duration::from_millis(60),
        first_retry: Duration::from_millis(4),
        last_retry: Duration::from_millis(16),
    };

    /// A late program loses samples, knows it, and starts again on recent ones.
    #[test]
    fn a_full_queue_loses_samples_and_says_so() {
        let (sender, receiver, lost) = ChunkSender::new(2);
        for n in 0..5 {
            sender.send(vec![vec![n as f32]]);
        }
        assert_eq!(lost.load(Ordering::Relaxed), 3);
        let kept: Vec<Chunk> = receiver.try_iter().collect();
        assert_eq!(kept.len(), 2);
        assert!(kept.iter().all(|chunk| !chunk.after_gap));

        sender.send(vec![vec![5.0]]);
        sender.send(vec![vec![6.0]]);
        assert!(receiver.recv().unwrap().after_gap);
        assert!(!receiver.recv().unwrap().after_gap);
    }

    /// Start the supervision, wait until the card has been opened `count` times, then stop.
    fn openings_reached(
        count: usize,
        open: impl Fn(usize, Arc<StreamHealth>) -> anyhow::Result<()> + Send + 'static,
    ) -> bool {
        let owner = Arc::new(());
        let openings = Arc::new(AtomicUsize::new(0));
        let (weak, counter) = (Arc::downgrade(&owner), Arc::clone(&openings));
        let thread = std::thread::spawn(move || {
            supervise(weak, FAST, |health| {
                open(counter.fetch_add(1, Ordering::Relaxed), health)
            });
        });
        // Generous: only a failure waits that long.
        let deadline = Instant::now() + Duration::from_secs(20);
        while openings.load(Ordering::Relaxed) < count && Instant::now() < deadline {
            std::thread::sleep(FAST.check);
        }
        drop(owner);
        // The thread must end by itself, otherwise the card would stay occupied.
        thread.join().unwrap();
        openings.load(Ordering::Relaxed) >= count
    }

    #[test]
    fn an_unplugged_card_is_opened_again() {
        // Reported by the library.
        assert!(openings_reached(3, |_, health| {
            health.broken.store(true, Ordering::Relaxed);
            Ok(())
        }));
        // Silent death: some samples, then nothing.
        assert!(openings_reached(3, |_, health| {
            health.callbacks.fetch_add(1, Ordering::Relaxed);
            Ok(())
        }));
        // The card is not there yet at the first attempts.
        assert!(openings_reached(4, |attempt, _| {
            anyhow::ensure!(attempt >= 3, "no such card");
            Ok(())
        }));
    }
}
