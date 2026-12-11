//! Minimal pluggable logging (no `log` crate: the core is std-only).
//!
//! Hosts install one sink: the CLI prints to stderr, the Mac app forwards to its log file
//! (`~/Library/Application Support/Phonestra/phonestra.log`). Until a sink is set, messages at
//! `Warn` and above go to stderr.

use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, OnceLock, RwLock};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Debug,
    Info,
    Warn,
    Error,
}

impl Level {
    /// Lower-case name ("debug", "info", "warn", "error").
    pub fn as_str(self) -> &'static str {
        match self {
            Level::Debug => "debug",
            Level::Info => "info",
            Level::Warn => "warn",
            Level::Error => "error",
        }
    }

    fn from_u8(v: u8) -> Level {
        match v {
            0 => Level::Debug,
            1 => Level::Info,
            2 => Level::Warn,
            _ => Level::Error,
        }
    }
}

pub trait LogSink: Send + Sync {
    fn log(&self, level: Level, message: &str);
}

/// Default `Info` (= 1).
static LEVEL: AtomicU8 = AtomicU8::new(Level::Info as u8);

fn sink_slot() -> &'static RwLock<Option<Arc<dyn LogSink>>> {
    static SINK: OnceLock<RwLock<Option<Arc<dyn LogSink>>>> = OnceLock::new();
    SINK.get_or_init(|| RwLock::new(None))
}

/// Install the process-wide sink (replaces any previous one).
pub fn set_sink(sink: Box<dyn LogSink>) {
    let sink: Arc<dyn LogSink> = Arc::from(sink);
    match sink_slot().write() {
        Ok(mut slot) => *slot = Some(sink),
        Err(poisoned) => *poisoned.into_inner() = Some(sink),
    }
}

/// Lowest level that is passed to the sink (default `Info`).
pub fn set_level(level: Level) {
    LEVEL.store(level as u8, Ordering::Relaxed);
}

/// The current level filter.
pub fn level() -> Level {
    Level::from_u8(LEVEL.load(Ordering::Relaxed))
}

/// Whether a message at `level` would be passed on (lets callers skip expensive formatting).
pub fn enabled(level: Level) -> bool {
    level >= self::level()
}

/// Log one message. Use the macros below rather than calling this directly.
pub fn log(level: Level, message: std::fmt::Arguments<'_>) {
    if !enabled(level) {
        return;
    }
    // Clone the Arc and release the lock before calling out, so a sink may itself log or
    // replace the sink without deadlocking.
    let sink = match sink_slot().read() {
        Ok(slot) => slot.clone(),
        Err(poisoned) => poisoned.into_inner().clone(),
    };
    match sink {
        Some(sink) => sink.log(level, &message.to_string()),
        None => {
            if level >= Level::Warn {
                eprintln!("phonestra {}: {}", level.as_str(), message);
            }
        }
    }
}

#[macro_export]
macro_rules! debug { ($($t:tt)*) => { $crate::log::log($crate::log::Level::Debug, format_args!($($t)*)) } }
#[macro_export]
macro_rules! info { ($($t:tt)*) => { $crate::log::log($crate::log::Level::Info, format_args!($($t)*)) } }
#[macro_export]
macro_rules! warn { ($($t:tt)*) => { $crate::log::log($crate::log::Level::Warn, format_args!($($t)*)) } }
#[macro_export]
macro_rules! error { ($($t:tt)*) => { $crate::log::log($crate::log::Level::Error, format_args!($($t)*)) } }

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct Collect(Arc<Mutex<Vec<(Level, String)>>>);
    impl LogSink for Collect {
        fn log(&self, level: Level, message: &str) {
            self.0.lock().unwrap().push((level, message.to_string()));
        }
    }

    // The sink is process-wide, so everything about it is checked in this one test.
    #[test]
    fn sink_and_level_filter() {
        let got = Arc::new(Mutex::new(Vec::new()));
        set_sink(Box::new(Collect(got.clone())));
        set_level(Level::Info);
        crate::debug!("hidden {}", 1);
        crate::info!("shown {}", 2);
        crate::error!("shown {}", 3);
        set_level(Level::Debug);
        crate::debug!("now shown");
        set_level(Level::Info);
        let got = got.lock().unwrap().clone();
        let ours: Vec<_> = got.into_iter().filter(|(_, m)| m.contains("shown")).collect();
        assert_eq!(
            ours,
            vec![
                (Level::Info, "shown 2".to_string()),
                (Level::Error, "shown 3".to_string()),
                (Level::Debug, "now shown".to_string())
            ]
        );
    }
}
