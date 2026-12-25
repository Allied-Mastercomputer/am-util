//! Files several programs change: one change at a time, each made on the text the file has then.

use std::fs::File;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use sha2::{Digest as _, Sha256};

use crate::text::write_text;

/// The name of a text: the same text has the same one, in every program. A client that read a file sends it back with
/// its change, so that a change made in between is noticed.
#[must_use]
pub fn revision(text: &str) -> String {
    let head = Sha256::digest(text.as_bytes()).iter().take(8).fold(0_u64, |head, byte| head << 8 | u64::from(*byte));
    format!("{head:016x}")
}

/// Opens the lock file at `path` and waits until no one else holds it; it is held until the file is dropped.
pub(crate) fn hold(path: &Path) -> io::Result<File> {
    let file = File::options().create(true).truncate(false).write(true).open(path)?;
    file.lock()?;
    Ok(file)
}

/// Changes to files under one lock per file, which holds between threads and between processes that name the same lock
/// folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEdits {
    locks: PathBuf,
}

impl FileEdits {
    /// Changes whose lock files are kept in `locks`, a folder of the application (`AppDirs::state`), never beside the
    /// files themselves.
    #[must_use]
    pub fn new(locks: impl Into<PathBuf>) -> Self {
        Self { locks: locks.into() }
    }

    /// Runs `change` on the text of the file at `path` (empty when there is none yet) while no other change to it can run,
    /// and writes the text it gives, if any. A link is followed, so the file it names is replaced and the link stays.
    /// `change` must not change the same file through here again: it would wait for itself.
    ///
    /// # Errors
    /// The file or its lock cannot be read or written, or `change` refuses; nothing is written then.
    pub fn edit<T, E: From<io::Error>>(
        &self,
        path: &Path,
        change: impl FnOnce(&str) -> Result<(Option<String>, T), E>,
    ) -> Result<T, E> {
        let target = target(path);
        std::fs::create_dir_all(&self.locks)?;
        let _held = hold(&self.locks.join(format!("{}.lock", revision(&target.to_string_lossy()))))?;
        let text = match std::fs::read_to_string(&target) {
            Ok(text) => text,
            Err(e) if e.kind() == ErrorKind::NotFound => String::new(),
            Err(e) => return Err(e.into()),
        };
        let (new, out) = change(&text)?;
        if let Some(new) = new {
            write_text(&target, &new)?;
        }
        Ok(out)
    }
}

/// The one spelling of `path`: links followed, for a file that does not exist yet those of its folder.
fn target(path: &Path) -> PathBuf {
    if let Ok(file) = std::fs::canonicalize(path) {
        return file;
    }
    let folder = path.parent().map(|p| if p.as_os_str().is_empty() { Path::new(".") } else { p });
    match (folder.and_then(|f| std::fs::canonicalize(f).ok()), path.file_name()) {
        (Some(folder), Some(name)) => folder.join(name),
        _ => path.to_path_buf(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("am-host-util-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn no_change_is_lost_between_writers() {
        let dir = folder("writers");
        let file = dir.join("count");
        std::thread::scope(|scope| {
            for _ in 0..8 {
                // each writer has a lock of its own, as another process would
                scope.spawn(|| {
                    let edits = FileEdits::new(dir.join("locks"));
                    for _ in 0..20 {
                        edits
                            .edit(&file, |text| {
                                let count: u32 = text.parse().unwrap_or(0);
                                Ok::<_, io::Error>((Some((count + 1).to_string()), ()))
                            })
                            .unwrap();
                    }
                });
            }
        });
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "160");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_refused_change_leaves_the_file_and_a_link_stays_a_link() {
        let dir = folder("links");
        let edits = FileEdits::new(dir.join("locks"));
        let (real, link) = (dir.join("real.toml"), dir.join("link.toml"));
        std::fs::write(&real, "a").unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert!(edits.edit(&link, |_| Err::<(Option<String>, ()), _>(io::Error::other("no"))).is_err());
        assert_eq!(std::fs::read_to_string(&real).unwrap(), "a");
        let seen = edits.edit(&link, |text| Ok::<_, io::Error>((Some("b".into()), revision(text)))).unwrap();
        assert_eq!((seen, std::fs::read_to_string(&real).unwrap()), (revision("a"), "b".into()));
        assert!(std::fs::symlink_metadata(&link).unwrap().is_symlink());
        assert_eq!(target(&dir.join("sub/../new.toml")), dir.join("sub/../new.toml"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_text_has_one_name() {
        assert_eq!(revision("abc"), "ba7816bf8f01cfea");
        assert_ne!(revision(""), revision(" "));
    }
}
