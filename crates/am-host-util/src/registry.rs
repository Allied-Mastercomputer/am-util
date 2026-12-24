//! The registry of an application's projects on this machine: `projects.toml` in its state folder, keyed by project
//! id, so a moved project keeps its entry. Every change is made under an exclusive lock and written atomically.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::project::{read_id, ProjectError, ProjectId};
use crate::text::write_text;

/// One project as the registry knows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// Where the project was last seen.
    pub path: PathBuf,
    /// Its display name.
    pub name: String,
    /// When it was last opened (Unix seconds).
    #[serde(default)]
    pub opened: i64,
    /// Kept at the top of lists.
    #[serde(default)]
    pub pinned: bool,
    /// Hidden from lists.
    #[serde(default)]
    pub archived: bool,
    /// Its project layers may name programs to start.
    #[serde(default)]
    pub trusted: bool,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Projects {
    #[serde(default)]
    projects: BTreeMap<String, Entry>,
}

/// What `note` found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Seen {
    /// A project the registry did not know; added.
    New,
    /// Known at this path; its open time and name updated.
    Known,
    /// Known at another path that no longer holds it; the path updated.
    Moved {
        /// The old path.
        from: PathBuf,
    },
    /// The old path still holds the same id: this folder is a copy. Nothing written; give the copy a new id
    /// (`project::new_id`) and note it again.
    Copied {
        /// The project it was copied from.
        of: PathBuf,
    },
}

/// Why the registry cannot be read or written.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum RegistryError {
    /// The registry file does not parse.
    #[error("the project registry {} is broken: {error}; fix or delete it", .path.display())]
    Broken {
        /// The file.
        path: PathBuf,
        /// The parse error.
        error: String,
    },
    /// The registry cannot be written as TOML.
    #[error("cannot write the project registry: {0}")]
    Write(String),
    #[error(transparent)]
    Project(#[from] ProjectError),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// The canonical spelling of a folder, or the path as given when it cannot be resolved (the folder is gone).
fn canonical(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// An application's project registry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Registry {
    folder: PathBuf,
    state_dir: String,
}

impl Registry {
    /// The registry in the state folder `folder` (`AppDirs::state`) for projects whose own state folder is
    /// `state_dir`; nothing is read yet.
    #[must_use]
    pub fn open(folder: &Path, state_dir: &str) -> Self {
        Self { folder: folder.to_path_buf(), state_dir: state_dir.to_owned() }
    }

    /// The registry file.
    #[must_use]
    pub fn file(&self) -> PathBuf {
        self.folder.join("projects.toml")
    }

    fn read(&self) -> Result<Projects, RegistryError> {
        let file = self.file();
        match std::fs::read_to_string(&file) {
            Ok(text) => toml::from_str(&text).map_err(|e| RegistryError::Broken { path: file, error: e.to_string() }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Projects::default()),
            Err(e) => Err(e.into()),
        }
    }

    /// Runs `change` on the registry under the lock and writes the result.
    fn update<T>(&self, change: impl FnOnce(&mut Projects) -> Result<T, RegistryError>) -> Result<T, RegistryError> {
        std::fs::create_dir_all(&self.folder)?;
        let lock = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.folder.join("projects.lock"))?;
        lock.lock()?;
        let mut projects = self.read()?;
        let out = change(&mut projects)?;
        let text = toml::to_string(&projects).map_err(|e| RegistryError::Write(e.to_string()))?;
        write_text(&self.file(), &text)?;
        Ok(out)
    }

    /// Records that the project `id` at `path` named `name` was opened at `now`. The path is kept canonical (absolute,
    /// links, `.` and `..` resolved), so one folder is one spelling.
    pub fn note(&self, id: &ProjectId, path: &Path, name: &str, now: i64) -> Result<Seen, RegistryError> {
        let path = canonical(path);
        let known = self.read()?.projects.get(id.as_str()).cloned();
        // a relative path in an older file says nothing of where the project was: it would be read against this process
        let was = known.as_ref().filter(|entry| entry.path.is_absolute()).map(|entry| canonical(&entry.path));
        if let Some(of) = known.as_ref().and_then(|entry| self.copied_from(entry, id, &path)) {
            return Ok(Seen::Copied { of });
        }
        self.update(|p| {
            // a folder holds one id, so any other entry for it is of an earlier project there
            p.projects.retain(|key, e| key == id.as_str() || !e.path.is_absolute() || canonical(&e.path) != path);
            let fresh = Entry {
                path: path.clone(),
                name: name.to_owned(),
                opened: now,
                pinned: false,
                archived: false,
                trusted: false,
            };
            let entry = p.projects.entry(id.as_str().to_owned()).or_insert_with(|| fresh.clone());
            let seen = match &known {
                None => Seen::New,
                Some(_) if was.as_ref() == Some(&path) => Seen::Known,
                Some(old) => Seen::Moved { from: old.path.clone() },
            };
            entry.path = fresh.path;
            entry.name = fresh.name;
            entry.opened = now;
            Ok(seen)
        })
    }

    /// The folder `entry` was seen in, when `dir` (canonical) is a copy of it: another folder that still holds `id`. An
    /// entry whose folder lost the id has moved, and a relative path (an older registry) names no folder.
    fn copied_from(&self, entry: &Entry, id: &ProjectId, dir: &Path) -> Option<PathBuf> {
        let was = canonical(entry.path.is_absolute().then_some(entry.path.as_path())?);
        (was != dir && read_id(&was, &self.state_dir).ok().flatten().as_ref() == Some(id)).then_some(was)
    }

    /// The entry of the project in `dir`, by the id written there.
    fn entry_of(&self, dir: &Path) -> Option<(ProjectId, Entry)> {
        let id = read_id(dir, &self.state_dir).ok().flatten()?;
        let entry = self.get(&id).ok().flatten()?;
        Some((id, entry))
    }

    /// The project's folder when `dir` is a copy of a known project that is still at its own place; nothing is written.
    #[must_use]
    pub fn copy_of(&self, dir: &Path) -> Option<PathBuf> {
        let (id, entry) = self.entry_of(dir)?;
        self.copied_from(&entry, &id, &canonical(dir))
    }

    /// Whether the project in `dir` is trusted: its id is marked trusted here and the folder is not a copy of the one
    /// marked. False when it has no id, is not known, or the registry cannot be read.
    #[must_use]
    pub fn trusted(&self, dir: &Path) -> bool {
        self.entry_of(dir)
            .is_some_and(|(id, entry)| entry.trusted && self.copied_from(&entry, &id, &canonical(dir)).is_none())
    }

    fn set(&self, id: &ProjectId, field: impl FnOnce(&mut Entry)) -> Result<bool, RegistryError> {
        self.update(|p| {
            Ok(p.projects
                .get_mut(id.as_str())
                .map(|entry| {
                    field(entry);
                })
                .is_some())
        })
    }

    /// Marks the project trusted or not; false when the registry does not know it.
    pub fn trust(&self, id: &ProjectId, trusted: bool) -> Result<bool, RegistryError> {
        self.set(id, |e| e.trusted = trusted)
    }

    /// Pins or unpins the project.
    pub fn pin(&self, id: &ProjectId, pinned: bool) -> Result<bool, RegistryError> {
        self.set(id, |e| e.pinned = pinned)
    }

    /// Archives or restores the project.
    pub fn archive(&self, id: &ProjectId, archived: bool) -> Result<bool, RegistryError> {
        self.set(id, |e| e.archived = archived)
    }

    /// Drops the project from the registry (its folder is untouched).
    pub fn forget(&self, id: &ProjectId) -> Result<bool, RegistryError> {
        self.update(|p| Ok(p.projects.remove(id.as_str()).is_some()))
    }

    /// The project `id`, if known.
    pub fn get(&self, id: &ProjectId) -> Result<Option<Entry>, RegistryError> {
        Ok(self.read()?.projects.remove(id.as_str()))
    }

    /// Every known project: pinned first, then the most recently opened.
    pub fn list(&self) -> Result<Vec<(ProjectId, Entry)>, RegistryError> {
        let mut all: Vec<(ProjectId, Entry)> = self
            .read()?
            .projects
            .into_iter()
            .filter_map(|(id, entry)| ProjectId::parse(&id).map(|id| (id, entry)))
            .collect();
        all.sort_by(|(a_id, a), (b_id, b)| {
            b.pinned.cmp(&a.pinned).then(b.opened.cmp(&a.opened)).then_with(|| a_id.cmp(b_id))
        });
        Ok(all)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::{ensure_id, new_id};

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("am-host-util-registry-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn new_known_and_flags_persist() {
        let dir = scratch("basic");
        let reg = Registry::open(&dir.join("state"), ".app");
        let id = ensure_id(&dir.join("p"), ".app").unwrap();
        assert_eq!(reg.note(&id, &dir.join("p"), "P", 10).unwrap(), Seen::New);
        assert_eq!(reg.note(&id, &dir.join("p"), "P2", 20).unwrap(), Seen::Known);
        assert!(reg.trust(&id, true).unwrap());
        assert!(reg.pin(&id, true).unwrap());
        let entry = Registry::open(&dir.join("state"), ".app").get(&id).unwrap().unwrap();
        assert_eq!((entry.name.as_str(), entry.opened, entry.trusted, entry.pinned), ("P2", 20, true, true));
        let other = ProjectId::parse("0123456789abcdef0123456789abcdef").unwrap();
        assert!(!reg.trust(&other, true).unwrap());
        assert!(reg.forget(&id).unwrap());
        assert_eq!(reg.get(&id).unwrap(), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn moved_and_copied() {
        let dir = scratch("moved");
        let reg = Registry::open(&dir.join("state"), ".app");
        let id = ensure_id(&dir.join("a"), ".app").unwrap();
        reg.note(&id, &dir.join("a"), "A", 1).unwrap();
        // a copy: the old folder still holds the id
        std::fs::create_dir_all(dir.join("b/.app")).unwrap();
        std::fs::copy(dir.join("a/.app/id"), dir.join("b/.app/id")).unwrap();
        assert_eq!(reg.note(&id, &dir.join("b"), "B", 2).unwrap(), Seen::Copied { of: dir.join("a") });
        let copy = new_id(&dir.join("b"), ".app").unwrap();
        assert_eq!(reg.note(&copy, &dir.join("b"), "B", 2).unwrap(), Seen::New);
        // a move: the old folder is gone
        std::fs::rename(dir.join("a"), dir.join("c")).unwrap();
        assert_eq!(reg.note(&id, &dir.join("c"), "A", 3).unwrap(), Seen::Moved { from: dir.join("a") });
        assert_eq!(reg.get(&id).unwrap().unwrap().path, dir.join("c"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn trust_follows_a_move_and_not_a_copy() {
        let dir = scratch("trusted");
        let reg = Registry::open(&dir.join("state"), ".app");
        let id = ensure_id(&dir.join("a"), ".app").unwrap();
        assert!(!reg.trusted(&dir.join("a")), "not known yet");
        reg.note(&id, &dir.join("a"), "A", 1).unwrap();
        assert!(!reg.trusted(&dir.join("a")));
        reg.trust(&id, true).unwrap();
        assert!(reg.trusted(&dir.join("a")));
        assert!(!reg.trusted(&dir.join("none")));
        std::fs::create_dir_all(dir.join("b/.app")).unwrap();
        std::fs::copy(dir.join("a/.app/id"), dir.join("b/.app/id")).unwrap();
        assert!(!reg.trusted(&dir.join("b")), "a copy brings the id along, not the trust");
        assert_eq!(reg.copy_of(&dir.join("b")), Some(dir.join("a").canonicalize().unwrap()));
        assert_eq!(reg.copy_of(&dir.join("a")), None);
        std::fs::rename(dir.join("a"), dir.join("c")).unwrap();
        std::fs::remove_dir_all(dir.join("b")).unwrap();
        assert!(reg.trusted(&dir.join("c")));
        let copy = new_id(&dir.join("c"), ".app").unwrap();
        reg.note(&copy, &dir.join("c"), "C", 2).unwrap();
        assert!(!reg.trusted(&dir.join("c")), "a new id starts untrusted");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn one_folder_is_one_spelling() {
        let dir = scratch("spelling").canonicalize().unwrap();
        let reg = Registry::open(&dir.join("state"), ".app");
        let id = ensure_id(&dir.join("p"), ".app").unwrap();
        assert_eq!(reg.note(&id, &dir.join("p/../p/."), "P", 1).unwrap(), Seen::New);
        assert_eq!(reg.get(&id).unwrap().unwrap().path, dir.join("p"));
        assert_eq!(reg.note(&id, &dir.join("p"), "P", 2).unwrap(), Seen::Known);
        // an older file may hold a relative path: it is replaced, never read against this process's folder
        let text = std::fs::read_to_string(reg.file()).unwrap();
        std::fs::write(reg.file(), text.replace(&dir.join("p").display().to_string(), ".")).unwrap();
        assert_eq!(reg.note(&id, &dir.join("p"), "P", 3).unwrap(), Seen::Moved { from: PathBuf::from(".") });
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_folder_made_again_keeps_one_entry() {
        let dir = scratch("again");
        let reg = Registry::open(&dir.join("state"), ".app");
        let first = ensure_id(&dir.join("p"), ".app").unwrap();
        reg.note(&first, &dir.join("p"), "P", 1).unwrap();
        let second = new_id(&dir.join("p"), ".app").unwrap();
        assert_eq!(reg.note(&second, &dir.join("p"), "P", 2).unwrap(), Seen::New);
        assert_eq!(reg.list().unwrap().into_iter().map(|(id, _)| id).collect::<Vec<_>>(), [second]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn list_puts_pinned_then_recent_first() {
        let dir = scratch("list");
        let reg = Registry::open(&dir, ".app");
        let ids: Vec<ProjectId> = (0..3).map(|i| ensure_id(&dir.join(format!("p{i}")), ".app").unwrap()).collect();
        for (i, id) in ids.iter().enumerate() {
            reg.note(id, &dir.join(format!("p{i}")), &format!("p{i}"), i64::try_from(i).unwrap()).unwrap();
        }
        reg.pin(&ids[0], true).unwrap();
        let names: Vec<String> = reg.list().unwrap().into_iter().map(|(_, e)| e.name).collect();
        assert_eq!(names, ["p0", "p2", "p1"]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_broken_file_names_itself() {
        let dir = scratch("broken");
        std::fs::write(dir.join("projects.toml"), "projects = 3").unwrap();
        let err = Registry::open(&dir, ".app").list().unwrap_err();
        assert!(err.to_string().contains("projects.toml"), "{err}");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
