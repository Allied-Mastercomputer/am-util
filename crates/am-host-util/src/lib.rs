//! Host ports and helpers that know nothing of any application: the [`Clock`] and [`ProcessRunner`] ports with a
//! real and a test adapter each, [`Civil`] calendar time (UTC, or local through libc), the atomic [`write_text`],
//! [`closed_set!`] for enums of stored names, [`Layers`] for configuration merged from several TOML documents, and
//! [`written_files`], the files a shell command writes, read from its words without running it.
//! The real adapters are chosen by the composing layer; the core crates take the ports only.

#[allow(unsafe_code, reason = "libc localtime_r")]
mod civil;
mod clock;
mod closed;
mod layers;
mod process;
mod shell;
mod text;

pub use civil::{utc_day, Civil};
pub use clock::{Clock, FixedClock, SystemClock};
pub use closed::ParseNameError;
pub use layers::{Explained, Layers};
pub use process::{
    Cmd, FakeRunner, Finished, Output, Process, ProcessRunner, Spawned, StdoutReader, Streamed, SystemRunner,
};
pub use shell::written_files;
pub use text::write_text;

/// The serde crate as `closed_set!` reaches it, so a crate using the macro needs no serde dependency of its own.
#[doc(hidden)]
pub use serde as __serde;
