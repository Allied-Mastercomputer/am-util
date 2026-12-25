//! Host ports and helpers that know nothing of any application: the [`Clock`] and [`ProcessRunner`] ports with a
//! real and a test adapter each, [`Civil`] calendar time (UTC, or local through libc), the atomic [`write_text`],
//! [`closed_set!`] for enums of stored names, [`Layers`] for configuration merged from several TOML documents,
//! [`edit_keys`] for a change to one of them that keeps the rest as written, [`FileEdits`] for files several programs
//! change, and
//! [`written_files`], the files a shell command writes, read from its words without running it; and the project layout
//! every application shares: its per-user [`AppDirs`] (XDG), [`locate`] for its project by marker, the [`ProjectId`],
//! [`members`], the machine's [`Registry`] of projects, and [`untrusted_keys`] and [`gated_values`] for what
//! a project may set only when it is trusted.
//! The real adapters are chosen by the composing layer; the core crates take the ports only.

#[allow(unsafe_code, reason = "libc localtime_r")]
mod civil;
mod clock;
mod closed;
mod dirs;
mod edit;
mod file;
mod layers;
mod process;
mod project;
mod registry;
mod shell;
mod text;
mod trust;

pub use civil::{utc_day, Civil};
pub use clock::{Clock, FixedClock, SystemClock};
pub use closed::ParseNameError;
pub use dirs::{AppDirs, DirsError, Env};
pub use edit::{edit_keys, key_value, EditError, KeyChange};
pub use file::{revision, FileEdits};
pub use layers::{Explained, Layers};
pub use process::{
    Cmd, FakeRunner, Finished, Output, Process, ProcessRunner, Spawned, StdoutReader, Streamed, SystemRunner,
};
pub use project::{
    ensure_id, locate, member_of, members, new_id, read_id, Found, Located, Marker, ProjectError, ProjectId, Source,
    Start,
};
pub use registry::{Entry, Registry, RegistryError, Seen};
pub use shell::written_files;
pub use text::write_text;
pub use trust::{gated_values, untrusted_keys};

/// The serde crate as `closed_set!` reaches it, so a crate using the macro needs no serde dependency of its own.
#[doc(hidden)]
pub use serde as __serde;
