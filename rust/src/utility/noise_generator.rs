// Copyright (c) 2025 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v2.0 (see LICENSE.md for details).

//! # Photoacoustic Signal Generator
//!
//! This module provides implementations for generating:
//!
//! 1. Gaussian white noise - for basic testing and calibration
//! 2. Mock photoacoustic signals - simulated signals with periodic pulses overlaid on white noise
//!
//! These signal generators are commonly used in photoacoustic signal processing for:
//!
//! - Testing and calibration of signal processing algorithms
//! - Simulating background noise in photoacoustic signals
//! - Generating synthetic photoacoustic responses with known parameters
//! - Evaluating filter performance and signal-to-noise ratio
//! - Creating test signals with controlled noise characteristics
//!
//! ## Features
//!
//! * Fast XORShift pseudo-random number generation
//! * Box-Muller transform for Gaussian distribution
//! * Support for mono and stereo noise generation
//! * Configurable amplitude scaling
//! * Correlated stereo noise generation with adjustable correlation coefficient
//! * Mock photoacoustic signal generation with:
//!   * Configurable pulse frequency
//!   * Adjustable pulse width
//!   * Random pulse amplitude within a specified range
//!   * Background white noise with controllable amplitude
//!   * Support for mono, stereo, and correlated stereo signals
//!
//! ## White Noise Examples
//!
//! ```rust
//! use rust_photoacoustic::utility::noise_generator::NoiseGenerator;
//!
//! // Create a noise generator with system time as seed
//! let mut generator = NoiseGenerator::new_from_system_time();
//!
//! // Generate 1 second of mono noise at 48kHz with 50% amplitude
//! let mono_samples = generator.generate_mono(48000, 0.5);
//!
//! // Generate stereo noise with correlation coefficient of 0.7
//! let stereo_correlated = generator.generate_correlated_stereo(48000, 0.5, 0.7);
//! ```
//!
//! ## Mock Photoacoustic Signal Examples
//!
//! ```rust
//! use rust_photoacoustic::utility::noise_generator::NoiseGenerator;
//!
//! // Create a noise generator with system time as seed
//! let mut generator = NoiseGenerator::new_from_system_time();
//!
//! // Generate 1 second of mono mock photoacoustic signal at 48kHz
//! // with 30% noise amplitude, 2kHz pulse frequency, 40ms pulse width,
//! // and pulse amplitude between 80% and 100%
//! let mono_mock = generator.generate_mock_photoacoustic_mono(
//!     48000,    // num_samples (1 second at 48kHz)
//!     48000,    // sample_rate
//!     0.3,      // noise_amplitude
//!     2000.0,   // pulse_frequency (Hz)
//!     0.04,     // pulse_width (seconds)
//!     0.8,      // min_pulse_amplitude
//!     1.0       // max_pulse_amplitude
//! );
//!
//! // Generate correlated stereo mock photoacoustic signal
//! let correlated_mock = generator.generate_mock_photoacoustic_correlated(
//!     48000,    // num_samples
//!     48000,    // sample_rate
//!     0.3,      // noise_amplitude
//!     2000.0,   // pulse_frequency
//!     0.04,     // pulse_width
//!     0.8,      // min_pulse_amplitude
//!     1.0,      // max_pulse_amplitude
//!     0.7       // correlation coefficient
//! );
//! ```

use std::time::SystemTime;

use serde::{Deserialize, Serialize};

/// Random number generator using XORShift algorithm for generating noise samples.
///
/// This struct implements a fast and lightweight pseudo-random number generator
/// based on the XORShift algorithm. It's suitable for generating noise samples
/// but should not be used for cryptographic purposes.
///
/// The generator maintains an internal state that evolves with each random
/// number generated, producing a sequence of pseudo-random values.
///
/// ### Examples
///
/// ```
/// use rust_photoacoustic::utility::noise_generator::NoiseGenerator;
///
/// // Create a generator with a specific seed
/// let mut generator = NoiseGenerator::new(12345);
///
/// // Generate a random float between -1.0 and 1.0
/// let random_value = generator.random_float();
///
/// // Generate a random value from a Gaussian distribution
/// let gaussian_value = generator.random_gaussian();
/// ```
#[derive(Serialize, Deserialize, Debug, Clone, Copy)]
pub struct NoiseGenerator {
    /// Internal state of the XORShift random number generator.
    /// This value evolves with each random number generation.
    rng_state: u32,

    /// What must continue from one call to the next, as the sources ask for one frame at a time
    #[serde(default)]
    state: SimulationState,
}

/// Memory of the simulated signals between two calls
///
/// Without it every frame would start again from the phase zero. The jump between two frames spreads
/// the line over the whole spectrum, which no real cell does.
#[derive(Serialize, Deserialize, Debug, Clone, Copy)]
struct SimulationState {
    /// Samples already generated, for the pulses and the hum of the mains
    position: u64,
    /// Phase of the laser, in turns between 0 and 1. In `f64`: an error would add up for hours.
    laser_turns: f64,
    /// Amplitude of the current pulse in each microphone
    pulse_amplitudes: [f32; 2],
    /// Gas concentration, 1.0 being the nominal one
    concentration: f32,
    /// Phase error between the microphones due to the temperature, in radians
    phase_drift: f32,
    /// Distance to the nominal resonance, in Hz
    frequency_drift: f32,
    /// Memory of the filter that turns white noise into pink noise
    pink_noise: [f32; 6],
    /// Slow part of the pink noise, which a microphone does not transmit
    slow_noise: f32,
}

impl Default for SimulationState {
    fn default() -> Self {
        Self {
            position: 0,
            laser_turns: 0.0,
            pulse_amplitudes: [0.0; 2],
            concentration: 1.0,
            phase_drift: 0.0,
            frequency_drift: 0.0,
            pink_noise: [0.0; 6],
            slow_noise: 0.0,
        }
    }
}

impl NoiseGenerator {
    /// Creates a new noise generator with a given seed.
    ///
    /// The seed determines the initial state of the random number generator,
    /// and thus the entire sequence of random numbers that will be generated.
    /// Using the same seed will produce the same sequence of random numbers.
    ///
    /// ### Arguments
    ///
    /// * `seed` - A 32-bit unsigned integer used to initialize the generator state
    ///
    /// ### Returns
    ///
    /// A new `NoiseGenerator` instance initialized with the specified seed
    ///
    /// ### Examples
    ///
    /// ```
    /// use rust_photoacoustic::utility::noise_generator::NoiseGenerator;
    ///
    /// // Create a generator with seed 12345
    /// let generator = NoiseGenerator::new(12345);
    /// ```
    pub fn new(seed: u32) -> Self {
        Self {
            // This kind of generator stays at zero forever when it starts from zero.
            rng_state: if seed == 0 { 0x9E37_79B9 } else { seed },
            state: SimulationState::default(),
        }
    }

    /// Creates a new noise generator with a seed derived from the system time.
    ///
    /// This constructor uses the current system time in milliseconds since the Unix epoch
    /// as the seed value. This provides a different seed each time the generator is created,
    /// which is useful for applications that need different noise patterns on each run.
    ///
    /// ### Returns
    ///
    /// A new `NoiseGenerator` instance initialized with a time-based seed
    ///
    /// ### Panics
    ///
    /// Panics if the system time is before the Unix epoch (extremely unlikely)
    ///
    /// ### Examples
    ///
    /// ```
    /// use rust_photoacoustic::utility::noise_generator::NoiseGenerator;
    ///
    /// // Create a generator with a seed from the current time
    /// let generator = NoiseGenerator::new_from_system_time();
    /// ```
    pub fn new_from_system_time() -> Self {
        let seed = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .expect("Time went backwards")
            .as_millis() as u32;
        Self::new(seed)
    }

    /// Generates a random floating-point number between -1.0 and 1.0.
    ///
    /// This method uses the XORShift algorithm to update the internal state
    /// and produce a pseudo-random number. The resulting 32-bit value is
    /// normalized to the range [-1.0, 1.0].
    ///
    /// ### Returns
    ///
    /// A random f32 value in the range [-1.0, 1.0]
    ///
    /// ### Examples
    ///
    /// ```
    /// use rust_photoacoustic::utility::noise_generator::NoiseGenerator;
    ///
    /// let mut generator = NoiseGenerator::new(12345);
    /// let random_value = generator.random_float();
    /// assert!(random_value >= -1.0 && random_value <= 1.0);
    /// ```
    pub fn random_float(&mut self) -> f32 {
        // XOR Shift algorithm for pseudo-random numbers
        self.rng_state ^= self.rng_state << 13;
        self.rng_state ^= self.rng_state >> 17;
        self.rng_state ^= self.rng_state << 5;

        // Convert to float between -1.0 and 1.0
        (self.rng_state as f32 / u32::MAX as f32) * 2.0 - 1.0
    }

    /// Generates a random value from a standard Gaussian (normal) distribution.
    ///
    /// This method uses the Box-Muller transform to convert uniformly distributed
    /// random numbers into normally distributed random numbers. The resulting
    /// distribution has a mean of 0 and a standard deviation of 1.
    ///
    /// ### Returns
    ///
    /// A random f32 value from a standard Gaussian distribution
    ///
    /// ### Mathematical Background
    ///
    /// The Box-Muller transform converts uniform random variables to normally
    /// distributed random variables using the formula:
    /// ```text
    /// z = sqrt(-2 * ln(u1)) * cos(2 * π * u2)
    /// ```
    /// where u1 and u2 are uniform random variables in the range (0,1).
    ///
    /// ### Examples
    ///
    /// ```
    /// use rust_photoacoustic::utility::noise_generator::NoiseGenerator;
    ///
    /// let mut generator = NoiseGenerator::new(12345);
    /// let gaussian_value = generator.random_gaussian();
    /// ```
    pub fn random_gaussian(&mut self) -> f32 {
        // Use Box-Muller transform to generate gaussian distributed values
        let u1 = (self.random_float() + 1.0) / 2.0; // remap to (0,1)
        let u2 = (self.random_float() + 1.0) / 2.0;

        // Avoid ln(0)
        let u1 = if u1 < 0.0001 { 0.0001 } else { u1 };

        (-2.0 * u1.ln()).sqrt() * (2.0 * std::f32::consts::PI * u2).cos()
    }

    /// Generates a buffer of mono (single channel) Gaussian white noise.
    ///
    /// This method creates a vector of 16-bit integer samples representing
    /// Gaussian white noise with the specified amplitude. The samples are
    /// suitable for use in audio applications or signal processing.
    ///
    /// ### Arguments
    ///
    /// * `num_samples` - The number of samples to generate
    /// * `amplitude` - The amplitude scaling factor in the range [0.0, 1.0]
    ///
    /// ### Returns
    ///
    /// A vector of i16 samples containing the generated noise
    ///
    /// ### Sample Values
    ///
    /// The output samples are scaled to utilize the full i16 range [-32768, 32767],
    /// with the amplitude parameter controlling the overall level. An amplitude of 1.0
    /// will generate noise that uses the full available range.
    ///
    /// ### Examples
    ///
    /// ```
    /// use rust_photoacoustic::utility::noise_generator::NoiseGenerator;
    ///
    /// let mut generator = NoiseGenerator::new(12345);
    ///
    /// // Generate 1 second of mono noise at 48kHz with 50% amplitude
    /// let samples = generator.generate_mono(48000, 0.5);
    /// assert_eq!(samples.len(), 48000);
    /// ```
    pub fn generate_mono(&mut self, num_samples: u32, amplitude: f32) -> Vec<i16> {
        let mut samples = Vec::with_capacity(num_samples as usize);

        for _ in 0..num_samples {
            let sample = self.random_gaussian() * amplitude;
            let value = (sample * 32767.0).clamp(-32768.0, 32767.0) as i16;
            samples.push(value);
        }

        samples
    }

    /// Generates a buffer of stereo (two channel) Gaussian white noise with independent channels.
    ///
    /// This method creates a vector of 16-bit integer samples representing
    /// two channels of independent Gaussian white noise. The samples are
    /// interleaved in the output vector (L,R,L,R,...).
    ///
    /// ### Arguments
    ///
    /// * `num_samples` - The number of samples to generate per channel
    /// * `amplitude` - The amplitude scaling factor in the range [0.0, 1.0]
    ///
    /// ### Returns
    ///
    /// A vector of i16 samples containing interleaved stereo noise samples.
    /// The length of the vector will be 2 * num_samples.
    ///
    /// ### Interleaving
    ///
    /// The samples are interleaved in the standard audio format:
    /// [left_0, right_0, left_1, right_1, ...].
    ///
    /// ### Examples
    ///
    /// ```
    /// use rust_photoacoustic::utility::noise_generator::NoiseGenerator;
    ///
    /// let mut generator = NoiseGenerator::new(12345);
    ///
    /// // Generate 1 second of stereo noise at 44.1kHz with 70% amplitude
    /// let samples = generator.generate_stereo(44100, 0.7);
    /// assert_eq!(samples.len(), 88200); // 2 channels * 44100 samples
    /// ```
    pub fn generate_stereo(&mut self, num_samples: u32, amplitude: f32) -> Vec<i16> {
        let mut samples = Vec::with_capacity((num_samples * 2) as usize);

        for _ in 0..num_samples {
            let sample_left = self.random_gaussian() * amplitude;
            let sample_right = self.random_gaussian() * amplitude;

            let value_left = (sample_left * 32767.0).clamp(-32768.0, 32767.0) as i16;
            let value_right = (sample_right * 32767.0).clamp(-32768.0, 32767.0) as i16;

            samples.push(value_left);
            samples.push(value_right);
        }

        samples
    }

    /// Generates a buffer of stereo Gaussian white noise with controlled correlation between channels.
    ///
    /// This method creates a vector of 16-bit integer samples representing
    /// two channels of Gaussian white noise with a specified correlation coefficient.
    /// This is useful for simulating partially correlated noise sources or
    /// testing stereo processing algorithms with different degrees of channel correlation.
    ///
    /// ### Arguments
    ///
    /// * `num_samples` - The number of samples to generate per channel
    /// * `amplitude` - The amplitude scaling factor in the range [0.0, 1.0]
    /// * `correlation` - The correlation coefficient between channels in the range [-1.0, 1.0]
    ///
    /// ### Returns
    ///
    /// A vector of i16 samples containing interleaved stereo noise samples.
    /// The length of the vector will be 2 * num_samples.
    ///
    /// ### Correlation Coefficient
    ///
    /// The correlation coefficient controls the statistical similarity between channels:
    /// - 1.0: Perfectly correlated (identical channels)
    /// - 0.0: Uncorrelated (independent channels)
    /// - -1.0: Perfectly anti-correlated (inverted channels)
    ///
    /// ### Mathematical Implementation
    ///
    /// For two uncorrelated random variables X and Y, we create a new variable Z
    /// that has correlation ρ with X using the formula:
    /// ```text
    /// Z = ρX + √(1-ρ²)Y
    /// ```
    ///
    /// ### Examples
    ///
    /// ```
    /// use rust_photoacoustic::utility::noise_generator::NoiseGenerator;
    ///
    /// let mut generator = NoiseGenerator::new(12345);
    ///
    /// // Generate 1 second of stereo noise at 48kHz with 50% amplitude
    /// // and 0.8 correlation between channels
    /// let samples = generator.generate_correlated_stereo(48000, 0.5, 0.8);
    /// assert_eq!(samples.len(), 96000); // 2 channels * 48000 samples
    /// ```
    pub fn generate_correlated_stereo(
        &mut self,
        num_samples: u32,
        amplitude: f32,
        correlation: f32,
    ) -> Vec<i16> {
        let mut samples = Vec::with_capacity((num_samples * 2) as usize);
        let sqrt_one_minus_corr_squared = (1.0 - correlation * correlation).sqrt();

        for _ in 0..num_samples {
            // Mix the *unscaled* unit-variance variables, then apply the amplitude once.
            // Reusing the already-scaled `sample1` here applied the amplitude twice to the
            // correlated term, so the measured correlation depended on the amplitude
            // (0.71 instead of 0.9 for amplitude 0.5).
            let unit1 = self.random_gaussian();
            let independent_sample = self.random_gaussian();
            let sample1 = unit1 * amplitude;
            let sample2 = (correlation * unit1 + sqrt_one_minus_corr_squared * independent_sample)
                * amplitude;

            let value1 = (sample1 * 32767.0).clamp(-32768.0, 32767.0) as i16;
            let value2 = (sample2 * 32767.0).clamp(-32768.0, 32767.0) as i16;

            samples.push(value1);
            samples.push(value2);
        }

        samples
    }

    /// Generates a mono (single channel) mock photoacoustic signal.
    ///
    /// This method creates a vector of 16-bit integer samples representing
    /// a synthetic photoacoustic signal consisting of white noise with
    /// periodic pulsed sinusoidal signals overlaid at the specified frequency.
    ///
    /// ### Arguments
    ///
    /// * `num_samples` - The number of samples to generate
    /// * `sample_rate` - The sample rate in Hz
    /// * `noise_amplitude` - The amplitude of the background white noise in the range [0.0, 1.0]
    /// * `pulse_frequency` - The frequency of the pulses in Hz
    /// * `pulse_width` - The width of each pulse in seconds
    /// * `min_pulse_amplitude` - The minimum amplitude of pulses in the range [0.0, 1.0]
    /// * `max_pulse_amplitude` - The maximum amplitude of pulses in the range [0.0, 1.0]
    ///
    /// ### Returns
    ///
    /// A vector of i16 samples containing the generated mock signal
    ///
    /// ### Examples
    ///
    /// ```
    /// use rust_photoacoustic::utility::noise_generator::NoiseGenerator;
    ///
    /// let mut generator = NoiseGenerator::new(12345);
    ///
    /// // Generate 1 second of mono mock photoacoustic signal at 48kHz
    /// // with 30% noise amplitude, 2kHz pulse frequency, 40ms pulse width,
    /// // and pulse amplitude between 80% and 100%
    /// let samples = generator.generate_mock_photoacoustic_mono(
    ///     48000,     // num_samples (1 second at 48kHz)
    ///     48000,     // sample_rate
    ///     0.3,       // noise_amplitude
    ///     2000.0,    // pulse_frequency
    ///     0.04,      // pulse_width (40ms)
    ///     0.8,       // min_pulse_amplitude
    ///     1.0        // max_pulse_amplitude
    /// );
    /// ```
    pub fn generate_mock_photoacoustic_mono(
        &mut self,
        num_samples: u32,
        sample_rate: u32,
        noise_amplitude: f32,
        pulse_frequency: f32,
        pulse_width: f32,
        min_pulse_amplitude: f32,
        max_pulse_amplitude: f32,
    ) -> Vec<i16> {
        // Generate the white noise background
        let mut result = self.generate_mono(num_samples, noise_amplitude);
        let range = (min_pulse_amplitude, max_pulse_amplitude);
        self.add_pulses(
            &mut result,
            1,
            sample_rate,
            pulse_frequency,
            pulse_width,
            range,
            None,
        );
        result
    }

    /// Generates a stereo (two channel) mock photoacoustic signal with independent channels.
    ///
    /// This method creates a vector of 16-bit integer samples representing
    /// a stereo synthetic photoacoustic signal with independent noise and
    /// pulse signals in each channel.
    ///
    /// ### Arguments
    ///
    /// * `num_samples` - The number of samples to generate per channel
    /// * `sample_rate` - The sample rate in Hz
    /// * `noise_amplitude` - The amplitude of the background white noise in the range [0.0, 1.0]
    /// * `pulse_frequency` - The frequency of the pulses in Hz
    /// * `pulse_width` - The width of each pulse in seconds
    /// * `min_pulse_amplitude` - The minimum amplitude of pulses in the range [0.0, 1.0]
    /// * `max_pulse_amplitude` - The maximum amplitude of pulses in the range [0.0, 1.0]
    ///
    /// ### Returns
    ///
    /// A vector of i16 samples containing interleaved stereo mock signal samples.
    /// The length of the vector will be 2 * num_samples.
    ///
    /// ### Examples
    ///
    /// ```
    /// use rust_photoacoustic::utility::noise_generator::NoiseGenerator;
    ///
    /// let mut generator = NoiseGenerator::new(12345);
    ///
    /// // Generate 1 second of stereo mock photoacoustic signal at 48kHz
    /// let samples = generator.generate_mock_photoacoustic_stereo(
    ///     48000,     // num_samples (1 second at 48kHz)
    ///     48000,     // sample_rate
    ///     0.3,       // noise_amplitude
    ///     2000.0,    // pulse_frequency
    ///     0.04,      // pulse_width (40ms)
    ///     0.8,       // min_pulse_amplitude
    ///     1.0        // max_pulse_amplitude
    /// );
    /// ```
    pub fn generate_mock_photoacoustic_stereo(
        &mut self,
        num_samples: u32,
        sample_rate: u32,
        noise_amplitude: f32,
        pulse_frequency: f32,
        pulse_width: f32,
        min_pulse_amplitude: f32,
        max_pulse_amplitude: f32,
    ) -> Vec<i16> {
        // Generate the white noise background (stereo)
        let mut result = self.generate_stereo(num_samples, noise_amplitude);
        let range = (min_pulse_amplitude, max_pulse_amplitude);
        self.add_pulses(
            &mut result,
            2,
            sample_rate,
            pulse_frequency,
            pulse_width,
            range,
            None,
        );
        result
    }

    /// Generates a stereo mock photoacoustic signal with controlled correlation between channels.
    ///
    /// This method creates a vector of 16-bit integer samples representing a stereo
    /// synthetic photoacoustic signal with correlated noise and pulse signals between channels.
    ///
    /// ### Arguments
    ///
    /// * `num_samples` - The number of samples to generate per channel
    /// * `sample_rate` - The sample rate in Hz
    /// * `noise_amplitude` - The amplitude of the background white noise in the range [0.0, 1.0]
    /// * `pulse_frequency` - The frequency of the pulses in Hz
    /// * `pulse_width` - The width of each pulse in seconds
    /// * `min_pulse_amplitude` - The minimum amplitude of pulses in the range [0.0, 1.0]
    /// * `max_pulse_amplitude` - The maximum amplitude of pulses in the range [0.0, 1.0]
    /// * `correlation` - The correlation coefficient between channels in the range [-1.0, 1.0]
    ///
    /// ### Returns
    ///
    /// A vector of i16 samples containing interleaved stereo mock signal samples with the specified correlation.
    /// The length of the vector will be 2 * num_samples.
    ///
    /// ### Examples
    ///
    /// ```
    /// use rust_photoacoustic::utility::noise_generator::NoiseGenerator;
    ///
    /// let mut generator = NoiseGenerator::new(12345);
    ///
    /// // Generate 1 second of correlated stereo mock photoacoustic signal at 48kHz with correlation 0.7
    /// let samples = generator.generate_mock_photoacoustic_correlated(
    ///     48000,     // num_samples (1 second at 48kHz)
    ///     48000,     // sample_rate
    ///     0.3,       // noise_amplitude
    ///     2000.0,    // pulse_frequency
    ///     0.04,      // pulse_width (40ms)
    ///     0.8,       // min_pulse_amplitude
    ///     1.0,       // max_pulse_amplitude
    ///     0.7        // correlation
    /// );
    /// ```
    pub fn generate_mock_photoacoustic_correlated(
        &mut self,
        num_samples: u32,
        sample_rate: u32,
        noise_amplitude: f32,
        pulse_frequency: f32,
        pulse_width: f32,
        min_pulse_amplitude: f32,
        max_pulse_amplitude: f32,
        correlation: f32,
    ) -> Vec<i16> {
        // Generate the correlated white noise background
        let mut result = self.generate_correlated_stereo(num_samples, noise_amplitude, correlation);
        let range = (min_pulse_amplitude, max_pulse_amplitude);
        let link = Some(correlation);
        self.add_pulses(
            &mut result,
            2,
            sample_rate,
            pulse_frequency,
            pulse_width,
            range,
            link,
        );
        result
    }

    /// Add a train of sine pulses to a noise that was already generated
    ///
    /// The three "mock" signals share it, so that they have the same pulses.
    ///
    /// ### Arguments
    ///
    /// * `buffer` - Interleaved samples, modified in place
    /// * `channels` - 1 or 2
    /// * `sample_rate` - In Hz
    /// * `frequency` - Pulses per second, also the frequency of the sine inside a pulse
    /// * `width` - Duration of a pulse in seconds. Longer than a period, the sine never stops.
    /// * `range` - Lowest and highest amplitude, drawn again for each pulse
    /// * `correlation` - Link between the amplitudes of the two channels, or `None` to draw them
    ///   independently
    #[allow(clippy::too_many_arguments)]
    fn add_pulses(
        &mut self,
        buffer: &mut [i16],
        channels: usize,
        sample_rate: u32,
        frequency: f32,
        width: f32,
        (min, max): (f32, f32),
        correlation: Option<f32>,
    ) {
        // At least one sample: a frequency above the sample rate would otherwise divide by zero.
        let period = ((sample_rate as f32 / frequency) as u64).max(1);
        let width = (width * sample_rate as f32) as u64;
        let turns_per_sample = frequency as f64 / sample_rate as f64;

        for frame in buffer.chunks_exact_mut(channels) {
            let position = self.state.position;
            self.state.position += 1;

            if position % period == 0 {
                for channel in 0..channels {
                    self.state.pulse_amplitudes[channel] =
                        min + (max - min) * self.random_float().abs();
                }
            }
            if position % period >= width {
                continue;
            }

            let mut amplitudes = self.state.pulse_amplitudes;
            if let Some(correlation) = correlation {
                let independent = (max - min) * self.random_float().abs();
                amplitudes[1] = (correlation * amplitudes[0]
                    + (1.0 - correlation * correlation).sqrt() * independent)
                    .clamp(min, max);
            }
            let turns = (position as f64 * turns_per_sample).fract();
            let shape = (2.0 * std::f64::consts::PI * turns).sin() as f32;
            for (sample, amplitude) in frame.iter_mut().zip(amplitudes) {
                let value = *sample as f32 / 32767.0 + shape * amplitude;
                *sample = (value * 32767.0).clamp(-32768.0, 32767.0) as i16;
            }
        }
    }

    /// Generates a stereo modulated photoacoustic signal simulating a Helmholtz resonance cell system.
    ///
    /// This method creates a more realistic simulation of a photoacoustic analyzer using
    /// a Helmholtz resonance cell. The system features two microphones positioned in
    /// approximate phase opposition, with additional realistic characteristics:
    ///
    /// - Gas flow background noise with 1/f characteristics
    /// - Laser modulation at resonance frequency (~2kHz)
    /// - Phase opposition between channels (with temperature/gas-dependent variations)
    /// - Environmental perturbations and system noise
    /// - Frequency response characteristics of the resonance cell
    /// - Molecular concentration variations (random walk simulation)
    ///
    /// ### Arguments
    ///
    /// * `num_samples` - The number of samples to generate per channel
    /// * `sample_rate` - The sample rate in Hz
    /// * `background_noise_amplitude` - Base amplitude of gas flow noise [0.0, 1.0]
    /// * `resonance_frequency` - Cell resonance frequency in Hz (typically ~2000Hz)
    /// * `laser_modulation_depth` - Depth of laser modulation [0.0, 1.0]
    /// * `signal_amplitude` - Amplitude of the photoacoustic signal [0.0, 1.0]
    /// * `phase_opposition_degrees` - Phase difference between mics in degrees (180° = perfect opposition)
    /// * `temperature_drift_factor` - Factor affecting phase and frequency stability [0.0, 0.1]
    /// * `gas_flow_noise_factor` - Factor controlling 1/f gas flow noise characteristics [0.0, 1.0]
    /// * `snr_factor` - Signal-to-noise ratio of a signal at full scale, in dB
    ///
    /// ### Returns
    ///
    /// A vector of i16 samples containing interleaved stereo samples simulating the
    /// Helmholtz cell system. The length will be 2 * num_samples.
    ///
    /// ### Physical System Simulation
    ///
    /// The function simulates the following physical phenomena:
    /// - **Helmholtz Resonance**: Enhanced signal at the resonance frequency
    /// - **Gas Flow Noise**: 1/f noise characteristics from gas circulation
    /// - **Microphone Phase Opposition**: Constructive interference in the differential signal
    /// - **Temperature Effects**: Slight variations in resonance frequency and phase
    /// - **Environmental Perturbations**: External acoustic interference
    /// - **Laser Modulation**: Periodic modulation creating the photoacoustic effect
    /// - **Molecular Concentration**: Random walk variations simulating changing analyte concentration (90%-110% of nominal)
    ///
    /// ### Examples
    ///
    /// ```
    /// use rust_photoacoustic::utility::noise_generator::NoiseGenerator;
    ///
    /// let mut generator = NoiseGenerator::new(12345);
    ///
    /// // Generate 1 second of realistic Helmholtz cell photoacoustic signal
    /// let samples = generator.generate_modulated_photoacoustic_stereo(
    ///     48000,  // num_samples (1 second at 48kHz)
    ///     48000,  // sample_rate
    ///     0.15,   // background_noise_amplitude (15% background)
    ///     2000.0, // resonance_frequency (2kHz typical)
    ///     0.8,    // laser_modulation_depth (80% modulation)
    ///     0.6,    // signal_amplitude (60% signal level)
    ///     175.0,  // phase_opposition_degrees (5° off perfect opposition)
    ///     0.02,   // temperature_drift_factor (2% variation)
    ///     0.7,    // gas_flow_noise_factor (70% 1/f characteristic)
    ///     20.0,   // snr_factor (20dB SNR)
    /// );
    /// assert_eq!(samples.len(), 96000); // 2 channels * 48000 samples
    /// ```
    pub fn generate_modulated_photoacoustic_stereo(
        &mut self,
        num_samples: u32,
        sample_rate: u32,
        background_noise_amplitude: f32,
        resonance_frequency: f32,
        laser_modulation_depth: f32,
        signal_amplitude: f32,
        phase_opposition_degrees: f32,
        temperature_drift_factor: f32,
        gas_flow_noise_factor: f32,
        snr_factor: f32,
    ) -> Vec<i16> {
        // The continuous laser is one of the two modes of the universal simulation.
        self.generate_universal_photoacoustic_stereo(
            num_samples,
            sample_rate,
            background_noise_amplitude,
            resonance_frequency,
            laser_modulation_depth,
            signal_amplitude,
            phase_opposition_degrees,
            temperature_drift_factor,
            gas_flow_noise_factor,
            snr_factor,
            "amplitude",
            0.0,
            0.0,
        )
    }

    /// Universal Photoacoustic Signal Generator for Helmholtz Resonance Cell Simulation
    ///
    /// This method implements a comprehensive numerical simulation of a photoacoustic spectrometer
    /// based on a Helmholtz resonance cell with differential dual-microphone configuration.
    /// The simulation integrates the main physical phenomena involved in photoacoustic detection:
    /// acoustic resonance, laser modulation (both amplitude and pulsed modes), molecular
    /// concentration variations, thermal drifts, and gas flow noise with 1/f characteristics.
    ///
    /// ## Physical System Modeled
    ///
    /// **For Physics Experts:**
    /// The simulation models a classical photoacoustic analyzer consisting of:
    /// - A Helmholtz resonance cell (Q-factor ≈ 50) tuned to a specific frequency (typically 2 kHz)
    /// - Two microphones positioned in approximate phase opposition (θ ≈ 175°-185°)
    /// - A modulated laser source creating photoacoustic waves through molecular absorption
    /// - Gas flow system introducing 1/f noise characteristics
    /// - Environmental perturbations and thermal effects
    ///
    /// **For Developers:**
    /// This function generates interleaved stereo i16 samples representing the differential
    /// microphone signals in a photoacoustic cell. The algorithm implements multiple
    /// signal processing stages to create realistic sensor data for testing purposes.
    ///
    /// ## Mathematical Foundation
    ///
    /// ### Photoacoustic Signal Generation
    /// The core photoacoustic signal follows:
    /// ```text
    /// S_PA(t) = A_sig · C(t) · f_mod(φ(t), mode, depth), φ(t) = 2π·∫f_eff(t)dt
    /// ```
    /// Where:
    /// - `A_sig`: Signal amplitude scaling factor
    /// - `C(t)`: Time-varying molecular concentration (random walk, 90%-110% nominal)
    /// - `f_mod`: Modulation function (amplitude or pulsed mode)
    /// - `f_eff(t)`: Effective resonance frequency with thermal drift
    ///
    /// ### Helmholtz Resonance Response
    /// The resonance cell transfer function:
    /// ```text
    /// H(f) = 1 / sqrt(1 + ((|f - f₀|) / (f₀/Q))²)
    /// ```
    /// Where Q = 50 represents the quality factor of the resonance.
    ///
    /// ### Differential Configuration
    /// The microphone signals are modeled as:
    /// ```text
    /// Mic₁(t) = S_PA(t) + N_total(t)
    /// Mic₂(t) = S_PA(t)·cos(θ_opp(t)) + N_total(t)·0.95
    /// ```
    /// Resulting differential signal:
    /// ```text
    /// S_diff(t) = Mic₁(t) - Mic₂(t) = S_PA(t)·(1 - cos(θ_opp(t))) + N_total(t)·0.05
    /// ```
    ///
    /// ## Parameters
    ///
    /// * `num_samples` - Number of samples per channel to generate
    /// * `sample_rate` - Audio sample rate (Hz), typically 48kHz for photoacoustic applications
    /// * `background_noise_amplitude` - Base amplitude for environmental noise (0.0-1.0)
    /// * `resonance_frequency` - Helmholtz cell resonance frequency (Hz), typically 1.5-3 kHz
    /// * `laser_modulation_depth` - Modulation depth (0.0-1.0), affects signal visibility
    /// * `signal_amplitude` - Photoacoustic signal strength (0.0-1.0)
    /// * `phase_opposition_degrees` - Microphone phase offset (degrees), ideal ~180°
    /// * `temperature_drift_factor` - Thermal stability coefficient (0.0-0.1)
    /// * `gas_flow_noise_factor` - 1/f noise intensity from gas circulation (0.0-1.0)
    /// * `snr_factor` - Ratio in dB between a signal at full scale and the noise left in the difference
    ///   of the channels. The noise does not depend on `signal_amplitude`: a weaker signal has a
    ///   lower ratio, as in a real cell.
    /// * `modulation_mode` - Laser modulation type: "amplitude" or "pulsed"
    /// * `pulse_width_seconds` - For pulsed mode: pulse duration (seconds)
    /// * `pulse_frequency_hz` - For pulsed mode: pulse repetition rate (Hz)
    ///
    /// ## Returns
    ///
    /// A `Vec<i16>` containing interleaved stereo samples (Left, Right, Left, Right, ...)
    /// representing the two microphone signals in the differential photoacoustic cell.
    /// Total length: `num_samples * 2`
    ///
    /// ## Physical Phenomena Simulated
    ///
    /// 1. **Molecular Concentration Variations**: Random walk simulation (90%-110% nominal)
    /// 2. **Thermal Effects**: Frequency drift (±5% max) and phase variations
    /// 3. **Gas Flow Turbulence**: Pink noise (1/f spectrum) from circulation system
    /// 4. **Laser Modulation**: Amplitude modulation or pulsed operation modes
    /// 5. **Helmholtz Resonance**: Frequency-selective amplification with Q-factor
    /// 6. **Environmental Perturbations**: Low-frequency acoustic interference
    /// 7. **Differential Detection**: Phase-opposed microphone configuration
    ///
    /// ## Examples
    ///
    /// ### Basic Amplitude Modulated Signal
    /// ```rust,no_run
    /// use rust_photoacoustic::utility::noise_generator::NoiseGenerator;
    ///
    /// let mut generator = NoiseGenerator::new_from_system_time();
    ///
    /// // Generate 1 second of amplitude-modulated photoacoustic signal
    /// let samples = generator.generate_universal_photoacoustic_stereo(
    ///     48000,          // 1 second at 48kHz
    ///     48000,          // sample_rate
    ///     0.1,            // 10% background noise
    ///     2000.0,         // 2kHz resonance (typical)
    ///     0.8,            // 80% modulation depth
    ///     0.6,            // 60% signal amplitude
    ///     178.0,          // 2° off perfect opposition
    ///     0.02,           // 2% temperature drift
    ///     0.5,            // 50% gas flow noise
    ///     25.0,           // 25dB SNR target
    ///     "amplitude",    // amplitude modulation mode
    ///     0.0,            // pulse_width (unused for amplitude mode)
    ///     0.0,            // pulse_frequency (unused for amplitude mode)
    /// );
    ///
    /// assert_eq!(samples.len(), 96000); // 2 channels × 48000 samples
    /// ```
    ///
    /// ### Pulsed Operation Mode
    /// ```rust,no_run
    /// use rust_photoacoustic::utility::noise_generator::NoiseGenerator;
    ///
    /// let mut generator = NoiseGenerator::new(42);
    ///
    /// // Generate pulsed photoacoustic signal with 5ms pulses at 100Hz
    /// let pulsed_samples = generator.generate_universal_photoacoustic_stereo(
    ///     96000,          // 2 seconds at 48kHz
    ///     48000,          // sample_rate
    ///     0.15,           // 15% background noise
    ///     2100.0,         // 2.1kHz resonance
    ///     0.9,            // 90% modulation depth
    ///     0.7,            // 70% signal amplitude
    ///     175.0,          // 5° off perfect opposition
    ///     0.01,           // 1% temperature drift
    ///     0.3,            // 30% gas flow noise
    ///     20.0,           // 20dB SNR target
    ///     "pulsed",       // pulsed modulation mode
    ///     0.005,          // 5ms pulse width
    ///     100.0,          // 100Hz pulse frequency
    /// );
    ///
    /// assert_eq!(pulsed_samples.len(), 192000); // 2 channels × 96000 samples
    /// ```
    ///
    /// ## Applications
    ///
    /// This generator is particularly useful for:
    /// - Algorithm development and testing for photoacoustic signal processing
    /// - Performance evaluation of noise reduction techniques
    /// - Simulation of different operating conditions and environmental factors
    /// - Training data generation for machine learning applications
    /// - System calibration and validation procedures
    ///
    /// ## Technical Notes
    ///
    /// **For Physics Experts:**
    /// - The quality factor Q=50 is typical for gas-phase photoacoustic cells
    /// - Concentration variations simulate real analytical conditions
    /// - Temperature effects model thermal expansion and gas property changes
    /// - The 1/f noise characteristics match observed gas flow turbulence spectra
    ///
    /// **For Developers:**
    /// - All floating-point calculations use f32 for performance
    /// - Pink noise generation uses a 6-stage IIR filter implementation
    /// - Soft clipping (tanh) prevents harsh digital distortion
    /// - Mean reversion prevents frequency drift from accumulating indefinitely
    pub fn generate_universal_photoacoustic_stereo(
        &mut self,
        num_samples: u32,
        sample_rate: u32,
        background_noise_amplitude: f32,
        resonance_frequency: f32,
        laser_modulation_depth: f32,
        signal_amplitude: f32,
        phase_opposition_degrees: f32,
        temperature_drift_factor: f32,
        gas_flow_noise_factor: f32,
        snr_factor: f32,
        modulation_mode: &str,
        pulse_width_seconds: f32,
        pulse_frequency_hz: f32,
    ) -> Vec<i16> {
        const PI: f32 = std::f32::consts::PI;
        /// Quality factor of the cell
        const Q_FACTOR: f32 = 50.0;
        /// Part of the noise that the second microphone does not share with the first one. It is
        /// all that remains after the difference of the channels.
        const UNSHARED_NOISE: f32 = 0.05;

        let mut result = Vec::with_capacity(num_samples as usize * 2);
        let nominal_opposition = phase_opposition_degrees * PI / 180.0;
        let max_frequency_drift = resonance_frequency * 0.05;

        // The level of the noise never depends on the signal: a cell without gas must show the noise
        // alone, otherwise the detection limit would look perfect. The ratio is therefore the one of
        // a signal at full scale, measured on the difference of the channels.
        let noise_scale = 10.0f32.powf(-snr_factor / 20.0) / UNSHARED_NOISE;

        /// Lowest frequency transmitted by the microphones, in Hz
        const LOWEST_FREQUENCY: f32 = 20.0;
        let microphone_cut = 1.0 - (-2.0 * PI * LOWEST_FREQUENCY / sample_rate as f32).exp();

        let pulsed = modulation_mode == "pulsed" && pulse_frequency_hz > 0.0;
        // At least one sample, for a pulse frequency above the sample rate.
        let pulse_period = ((sample_rate as f32 / pulse_frequency_hz) as u64).max(1);
        let pulse_width = (pulse_width_seconds * sample_rate as f32) as u64;

        for _ in 0..num_samples {
            let position = self.state.position;
            self.state.position += 1;

            // Slow random walk of the concentration, between 90 % and 110 % of the nominal one.
            let step = (self.random_gaussian() * 0.00005).tanh();
            self.state.concentration = (self.state.concentration + step).clamp(0.9, 1.1);

            // The temperature moves the phase, and the resonance around its nominal frequency.
            let temperature = self.random_gaussian() * temperature_drift_factor;
            // The factor brings both back slowly, as the regulation of a real cell does. Without it,
            // the opposition of the microphones would be lost after some hours.
            self.state.phase_drift = (self.state.phase_drift + temperature * 0.001) * 0.9999;
            self.state.frequency_drift = ((self.state.frequency_drift + temperature * 0.1)
                * 0.9999)
                .clamp(-max_frequency_drift, max_frequency_drift);
            let frequency = resonance_frequency + self.state.frequency_drift;

            // Noise of the gas flow, in 1/f: the filter of Paul Kellet applied to a white noise.
            let white = self.random_gaussian() * gas_flow_noise_factor;
            const POLES: [(f32, f32); 6] = [
                (0.99886, 0.0555179),
                (0.99332, 0.0750759),
                (0.96900, 0.1538520),
                (0.86650, 0.3104856),
                (0.55000, 0.5329522),
                (-0.7616, 0.0168700),
            ];
            for (memory, (pole, gain)) in self.state.pink_noise.iter_mut().zip(POLES) {
                *memory = pole * *memory + white * gain;
            }
            let turbulence = self.state.pink_noise.iter().sum::<f32>() + white * 0.5362;
            // A 1/f noise is strongest near zero, where it moves the whole signal away from its
            // centre. Microphones do not transmit these slow changes.
            self.state.slow_noise += (turbulence - self.state.slow_noise) * microphone_cut;
            let gas_flow = turbulence - self.state.slow_noise;

            // The phase is advanced step by step. Computed from the time, a small drift of the
            // frequency would be multiplied by all the seconds since the start.
            let laser = if pulsed && position % pulse_period >= pulse_width {
                0.0
            } else {
                let phase = 2.0 * PI * self.state.laser_turns as f32;
                (phase.sin() * laser_modulation_depth).sin()
            };
            self.state.laser_turns =
                (self.state.laser_turns + frequency as f64 / sample_rate as f64).fract();

            let detuning = self.state.frequency_drift / (resonance_frequency / Q_FACTOR);
            let resonance_gain = 1.0 / (1.0 + detuning * detuning).sqrt();
            let signal = laser * resonance_gain * self.state.concentration * signal_amplitude;

            // Hum of the mains (50 Hz and its third harmonic), then noise of the electronics.
            let time = position as f64 / sample_rate as f64;
            let hum =
                |hertz: f64| (2.0 * std::f64::consts::PI * (hertz * time).fract()).sin() as f32;
            let environment = hum(50.0) * 0.1 * self.random_gaussian()
                + hum(150.0) * 0.05 * self.random_gaussian();
            let electronics = self.random_gaussian() * 0.3;
            let noise =
                (gas_flow + environment + electronics) * background_noise_amplitude * noise_scale;

            // At 180 degrees the cosine is -1: the signals are opposed, so that their difference
            // (left - right) doubles the signal and cancels the shared noise.
            let opposition = nominal_opposition + self.state.phase_drift;
            let left = signal + noise;
            let right = signal * opposition.cos() + noise * (1.0 - UNSHARED_NOISE);

            // tanh limits softly, as a microphone does before its maximum.
            result.push((left.tanh() * 32767.0) as i16);
            result.push((right.tanh() * 32767.0) as i16);
        }

        result
    }
}
