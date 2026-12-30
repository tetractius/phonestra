//! # phonestra-core
//!
//! The portable heart of Phonestra. It finds phones over adb, starts scrcpy-server on them,
//! demuxes the video stream and controls a session. There is no UI, codec or OS-specific code
//! here, only `std`. The protocol it speaks is documented, with source references, in
//! `PROTOCOL.md` at the repository root. That file is the authority for every byte this crate
//! reads or writes.
//!
//! The usual flow:
//! ```no_run
//! use std::sync::Arc;
//! use phonestra_core::{device, resources::ResourceLocator, session::{Session, SessionEvent, SessionListener, SessionOptions}};
//!
//! struct Printer;
//! impl SessionListener for Printer {
//!     fn on_event(&self, event: SessionEvent) { println!("{event:?}"); }
//! }
//!
//! let res = ResourceLocator::default().locate()?;            // adb + scrcpy-server
//! let adb = phonestra_core::adb::Adb::new(res.adb.clone());
//! let devices = device::discover(&adb)?;                       // one entry per phone (ro.serialno)
//! let endpoint = devices[0].preferred_endpoint().unwrap();     // USB before Wi-Fi
//! let session = Session::start(&adb, &res, endpoint, SessionOptions::default(), Arc::new(Printer))?;
//! session.set_preset(phonestra_core::preset::Preset::parse("1920x1080/200")?)?; // live, D-012
//! let report = session.stop()?;                                // display removed, settings restored
//! # Ok::<(), phonestra_core::Error>(())
//! ```
//!
//! Threading: [`session::Session::start`] blocks until the stream is connected (or fails), then
//! delivers events from its own reader thread. Listeners must be `Send + Sync`, return quickly,
//! and never call back into the session from inside `on_event`.

pub mod adb;
pub mod audio;
pub mod control;
pub mod device;
pub mod error;
pub mod input;
pub mod jitter;
pub mod log;
pub mod preset;
pub mod reach;
pub mod resources;
pub mod server;
pub mod session;
pub mod tasks;
pub mod video;
pub mod watcher;
pub mod wifi;

mod helper;
mod process;
mod stoppable;
mod sys;
mod sha256;

pub use error::{Error, Result};

/// Version of this crate (= the workspace version, shown in the app).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
