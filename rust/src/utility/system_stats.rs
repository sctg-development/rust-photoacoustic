// Copyright (c) 2025 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v2.0 (see LICENSE.md for details).

//! System statistics collection module
//!
//! This module provides cross-platform system monitoring capabilities for the
//! rust-photoacoustic application, including CPU usage, memory consumption,
//! and thread count monitoring.

use anyhow::Result;
use rocket_okapi::JsonSchema;
use serde::{Deserialize, Serialize};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};

/// Comprehensive system statistics for the current process
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SystemStats {
    /// CPU usage percentage (0.0 to 100.0)
    pub cpu_usage_percent: f32,
    /// Physical memory usage in megabytes
    pub memory_usage_mb: u64,
    /// Virtual memory usage in megabytes
    pub virtual_memory_mb: u64,
    /// Number of threads in the current process
    ///
    /// Only known on Linux, `null` elsewhere
    pub thread_count: Option<usize>,
    /// Total number of CPU cores in the system
    pub total_cpu_cores: usize,
    /// Available system memory in megabytes
    pub available_memory_mb: u64,
    /// System uptime in seconds
    pub uptime_seconds: u64,
    /// Process uptime in seconds
    pub process_uptime_seconds: u64,
    /// Timestamp when these statistics were collected
    pub timestamp: u64,
}

/// Reads the statistics of this program again and again
///
/// The CPU usage is a difference between two readings: the same collector must serve all of them.
pub struct SystemStatsCollector {
    system: System,
    current_pid: Pid,
    /// Time and CPU milliseconds of the previous reading, from which the CPU usage is counted
    reference: (Instant, u64),
    /// Last result, given again when a new reading would come too soon
    last: Option<(Instant, SystemStats)>,
}

impl SystemStatsCollector {
    /// Create a collector and make the first reading, which the CPU usage needs
    pub fn new() -> Result<Self> {
        let current_pid = sysinfo::get_current_pid()
            .map_err(|e| anyhow::anyhow!("Failed to get current process PID: {}", e))?;
        let mut collector = Self {
            system: System::new(),
            current_pid,
            reference: (Instant::now(), 0),
            last: None,
        };
        collector.refresh();
        // Without it, the first result would count the CPU time since the start of the program.
        if let Some(process) = collector.system.process(current_pid) {
            collector.reference = (Instant::now(), process.accumulated_cpu_time());
        }
        Ok(collector)
    }

    /// Read again this program only: reading all those of the computer takes tenths of a second
    fn refresh(&mut self) {
        self.system.refresh_memory();
        self.system.refresh_processes_specifics(
            ProcessesToUpdate::Some(&[self.current_pid]),
            true,
            ProcessRefreshKind::nothing()
                .with_cpu()
                .with_memory()
                .with_tasks(),
        );
    }

    /// Collect current system statistics
    ///
    /// ### Returns
    ///
    /// The statistics. Two calls closer than the interval that the CPU usage needs (a fraction of a
    /// second) give the same result. Right after the creation of the collector, the CPU usage is the
    /// average since the start of the program.
    pub fn collect_stats(&mut self) -> Result<SystemStats> {
        if let Some((read_at, stats)) = &self.last {
            if read_at.elapsed() < sysinfo::MINIMUM_CPU_UPDATE_INTERVAL {
                return Ok(stats.clone());
            }
        }
        self.refresh();
        let process = self
            .system
            .process(self.current_pid)
            .ok_or_else(|| anyhow::anyhow!("Cannot find current process"))?;
        let cores = std::thread::available_parallelism().map_or(1, |cores| cores.get());

        // `Process::cpu_usage` is not used: on Windows, its second reading is an average since the
        // start of the computer, so a busy program seems idle. This counter is right everywhere.
        let now = Instant::now();
        let cpu_ms = process.accumulated_cpu_time();
        let (read_at, previous_ms) = self.reference;
        let elapsed = now.duration_since(read_at);
        let (used_ms, period_ms) = if elapsed >= sysinfo::MINIMUM_CPU_UPDATE_INTERVAL {
            (cpu_ms.saturating_sub(previous_ms), elapsed.as_millis())
        } else {
            // Just created: the counter has not moved enough. The average since the start of the
            // program is the best known value. Its duration is in whole seconds, maybe zero.
            (cpu_ms, u128::from(process.run_time().max(1)) * 1000)
        };
        self.reference = (now, cpu_ms);

        let stats = SystemStats {
            // Each core brings its own milliseconds. Divided, 100 % means that the computer is full.
            cpu_usage_percent: (used_ms as f64 * 100.0 / period_ms as f64 / cores as f64) as f32,
            memory_usage_mb: process.memory() / 1024 / 1024,
            virtual_memory_mb: process.virtual_memory() / 1024 / 1024,
            thread_count: process.tasks().map(|tasks| tasks.len()),
            total_cpu_cores: cores,
            available_memory_mb: self.system.available_memory() / 1024 / 1024,
            uptime_seconds: System::uptime(),
            process_uptime_seconds: process.run_time(),
            timestamp: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
        };
        self.last = Some((Instant::now(), stats.clone()));
        Ok(stats)
    }
}

impl SystemStats {
    /// Create a static snapshot of current system statistics
    ///
    /// The collector is shared by the whole program and kept between the calls.
    pub fn current() -> Result<Self> {
        static COLLECTOR: Mutex<Option<SystemStatsCollector>> = Mutex::new(None);
        // A panic of another reader leaves nothing half written: the collector is still usable.
        let mut shared = COLLECTOR.lock().unwrap_or_else(|e| e.into_inner());
        if shared.is_none() {
            *shared = Some(SystemStatsCollector::new()?);
        }
        match shared.as_mut() {
            Some(collector) => collector.collect_stats(),
            None => anyhow::bail!("No collector of the system statistics"),
        }
    }

    /// Check if memory usage is above a threshold (percentage of available memory)
    ///
    /// ### Returns
    ///
    /// `true` above the threshold, and `false` when the memory of the computer is unknown.
    pub fn is_memory_high(&self, threshold_percent: f32) -> bool {
        let total_memory = self.memory_usage_mb + self.available_memory_mb;
        if total_memory == 0 {
            return false;
        }
        let usage_percent = (self.memory_usage_mb as f32 / total_memory as f32) * 100.0;
        usage_percent > threshold_percent
    }

    /// Check if CPU usage is above a threshold
    ///
    /// The threshold is a percentage of the whole computer: on four cores, one full core is 25 %.
    pub fn is_cpu_high(&self, threshold_percent: f32) -> bool {
        self.cpu_usage_percent > threshold_percent
    }

    /// Get memory usage as percentage of total system memory
    ///
    /// The total is what this program uses plus what is still free: the memory taken by the other
    /// programs cannot be obtained, so 100 % means that nothing is left.
    pub fn memory_usage_percent(&self) -> f32 {
        let total_memory = self.memory_usage_mb + self.available_memory_mb;
        if total_memory == 0 {
            return 0.0;
        }
        (self.memory_usage_mb as f32 / total_memory as f32) * 100.0
    }

    /// Format statistics for logging
    ///
    /// ### Returns
    ///
    /// A single line, so that a search in the log finds the date with the values.
    pub fn format_for_logging(&self) -> String {
        format!(
            "CPU: {:.1}%, RAM: {} MB ({:.1}%), Threads: {}, Uptime: {}s",
            self.cpu_usage_percent,
            self.memory_usage_mb,
            self.memory_usage_percent(),
            self.threads_text(),
            self.process_uptime_seconds
        )
    }

    /// Number of threads as a text, for the systems that do not give it
    fn threads_text(&self) -> String {
        self.thread_count
            .map_or("unknown".to_string(), |count| count.to_string())
    }
}

/// Several lines, for a person reading a terminal. The log uses `format_for_logging`.
impl std::fmt::Display for SystemStats {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "System Statistics:\n\
             CPU Usage:        {:.1}%\n\
             Memory Usage:     {} MB\n\
             Virtual Memory:   {} MB\n\
             Available Memory: {} MB\n\
             Thread Count:     {}\n\
             CPU Cores:        {}\n\
             Process Uptime:   {} seconds\n\
             System Uptime:    {} seconds",
            self.cpu_usage_percent,
            self.memory_usage_mb,
            self.virtual_memory_mb,
            self.available_memory_mb,
            self.threads_text(),
            self.total_cpu_cores,
            self.process_uptime_seconds,
            self.uptime_seconds
        )
    }
}

/// Periodic system statistics monitor
///
/// It has its own collector: its readings do not shorten the interval over which the web interface
/// measures the CPU usage.
pub struct SystemMonitor {
    collector: SystemStatsCollector,
    monitoring_interval: Duration,
}

impl SystemMonitor {
    /// Create a new system monitor with specified refresh interval
    ///
    /// ### Parameters
    ///
    /// * `monitoring_interval` - Time between two readings
    ///
    /// ### Errors
    ///
    /// Returns an error if the system does not tell the identity of this program.
    pub fn new(monitoring_interval: Duration) -> Result<Self> {
        Ok(Self {
            collector: SystemStatsCollector::new()?,
            monitoring_interval,
        })
    }

    /// Start monitoring in a background task (returns handle for stopping)
    ///
    /// Never returns: run it in its own task, and abort the task to stop it.
    pub async fn start_monitoring<F>(&mut self, mut callback: F) -> Result<()>
    where
        F: FnMut(SystemStats) + Send + 'static,
    {
        let mut interval = tokio::time::interval(self.monitoring_interval);

        loop {
            interval.tick().await;

            match self.collector.collect_stats() {
                Ok(stats) => {
                    callback(stats);
                }
                Err(e) => {
                    // One failed reading is not a reason to stop: the next one may succeed.
                    log::warn!("Failed to collect system statistics: {}", e);
                }
            }
        }
    }

    /// Get current statistics
    ///
    /// Same rules as `SystemStatsCollector::collect_stats`: two close calls give the same result.
    pub fn get_current_stats(&mut self) -> Result<SystemStats> {
        self.collector.collect_stats()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn test_system_stats_creation() {
        let stats = SystemStats::current().expect("Should be able to get system stats");

        assert!(stats.cpu_usage_percent >= 0.0);
        assert!(stats.memory_usage_mb > 0);
        assert_ne!(stats.thread_count, Some(0));
        assert!(stats.total_cpu_cores > 0);
        assert!(stats.timestamp > 0);

        println!("System stats: {}", stats);
    }

    /// The second reading comes too soon for the CPU usage: it must repeat the first one.
    #[test]
    fn test_system_stats_collector() {
        let mut collector =
            SystemStatsCollector::new().expect("Should be able to create collector");

        let stats1 = collector
            .collect_stats()
            .expect("Should be able to collect stats");
        let stats2 = collector
            .collect_stats()
            .expect("Should be able to collect stats again");

        assert!(stats1.memory_usage_mb > 0);
        assert!(stats2.memory_usage_mb > 0);
        assert_eq!(stats1.total_cpu_cores, stats2.total_cpu_cores);
    }

    #[test]
    fn test_threshold_checks() {
        let stats = SystemStats::current().expect("Should be able to get system stats");

        // These should not panic and return reasonable results
        // The computer that runs the tests may be busy or not: only the absence of a panic is checked.
        let _high_memory = stats.is_memory_high(90.0);
        let _high_cpu = stats.is_cpu_high(90.0);
        let _memory_percent = stats.memory_usage_percent();

        assert!(stats.memory_usage_percent() >= 0.0);
        assert!(stats.memory_usage_percent() <= 100.0);
    }

    #[tokio::test]
    async fn test_system_monitor() {
        let mut monitor = SystemMonitor::new(Duration::from_millis(100))
            .expect("Should be able to create monitor");

        let stats = monitor
            .get_current_stats()
            .expect("Should be able to get current stats");

        assert!(stats.memory_usage_mb > 0);
    }

    #[test]
    fn test_stats_formatting() {
        let stats = SystemStats::current().expect("Should be able to get system stats");

        let formatted = stats.format_for_logging();
        assert!(formatted.contains("CPU:"));
        assert!(formatted.contains("RAM:"));
        assert!(formatted.contains("Threads:"));

        let display = format!("{}", stats);
        assert!(display.contains("System Statistics:"));
        assert!(display.contains("CPU Usage:"));
    }

    /// A new collector at each call used to report zero seconds and a CPU usage without meaning.
    #[test]
    fn the_uptime_and_the_cpu_usage_are_measured() {
        let mut collector = SystemStatsCollector::new().unwrap();
        let start = Instant::now();
        // Busy for longer than a second, the unit of the uptime.
        while start.elapsed() < Duration::from_millis(1500) {
            std::hint::black_box(start.elapsed());
        }
        let stats = collector.collect_stats().unwrap();
        assert!(stats.process_uptime_seconds >= 1);
        // Never above the whole computer, with a margin for the precision of the system.
        assert!(stats.cpu_usage_percent <= 110.0, "{stats}");
        // One core was busy: about 100 % of it, or less if other programs wanted it too. An average
        // since the start of the computer, as on Windows before, would be close to zero.
        let of_one_core = stats.cpu_usage_percent * stats.total_cpu_cores as f32;
        assert!(of_one_core >= 20.0, "{stats}");
    }
}
