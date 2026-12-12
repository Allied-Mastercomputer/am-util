//! Finding an application's project: the marker file, the walk up from the current folder, the project's id and its
//! members.
//!
//! A project is a folder holding the marker (`<app>.toml`); its own state lives in `state_dir` (`.<app>/`) beside it.
//! The folder comes from a flag, else an environment variable, else the nearest marker above the current folder; the
//! walk stops after the home folder, so a marker above home is never taken. With none the caller runs in global mode.

use std::fmt::Write as _;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use crate::text::write_text;

/// How an application marks its projects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Marker<'a> {
    /// The project file (`<app>.toml`).
    pub file: &'a str,
    /// Older names still read as the project file, the first found winning after `file`.
    pub legacy: &'a [&'a str],
    /// The project's state folder beside the file (`.<app>`); a marker inside a folder of this name never counts.
    pub state_dir: &'a str,
}

/// Where the search starts.
#[derive(Debug, Clone, Copy)]
pub struct Start<'a> {
    /// The folder (or project file) a flag named.
    pub flag: Option<&'a Path>,
    /// The folder (or project file) an environment variable named.
    pub env: Option<&'a Path>,
    /// The current folder.
    pub cwd: &'a Path,
    /// The home folder: the walk checks it and stops.
    pub home: Option<&'a Path>,
}

impl<'a> Start<'a> {
    /// A search from `cwd` with no flag, variable or home folder.
    #[must_use]
    pub fn at(cwd: &'a Path) -> Self {
        Self { flag: None, env: None, cwd, home: None }
    }
}

/// What named the project.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// The flag.
    Flag,
    /// The environment variable.
    Env,
    /// The walk up from the current folder.
    Walk,
}

/// A project found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// The project folder (canonical when it can be resolved).
    pub root: PathBuf,
    /// Its project file.
    pub file: PathBuf,
    /// The file has a legacy name.
    pub legacy: bool,
    /// What named it.
    pub source: Source,
}

/// The outcome of a search.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Located {
    /// Inside a project.
    Project(Found),
    /// No project: global mode.
    Global,
}

/// Why a project cannot be read.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ProjectError {
    /// A flag or variable named a folder that holds no project file.
    #[error("{} is not a project: no {marker} there", .path.display())]
    NotProject {
        /// The folder named.
        path: PathBuf,
        /// The project file looked for.
        marker: String,
    },
    /// The id file holds no id.
    #[error("{} holds no project id (32 hex digits); delete it to have a new one written", .0.display())]
    BadId(PathBuf),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// The project file in `dir` and whether its name is a legacy one.
fn marker_in(dir: &Path, marker: &Marker<'_>) -> Option<(PathBuf, bool)> {
    if dir.file_name().is_some_and(|n| n == marker.state_dir) {
        return None;
    }
    std::iter::once((marker.file, false))
        .chain(marker.legacy.iter().map(|name| (*name, true)))
        .map(|(name, legacy)| (dir.join(name), legacy))
        .find(|(file, _)| file.is_file())
}

fn canonical(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

/// The project for `start`: the flag, else the variable (each must hold a project file), else the nearest project file
/// walking up from the current folder to the home folder or the filesystem root.
pub fn locate(marker: &Marker<'_>, start: Start<'_>) -> Result<Located, ProjectError> {
    for (given, source) in [(start.flag, Source::Flag), (start.env, Source::Env)] {
        let Some(path) = given else { continue };
        let named = if path.is_file() {
            let dir = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
            marker_in(dir, marker).filter(|(file, _)| file.file_name() == path.file_name())
        } else {
            marker_in(path, marker)
        };
        let Some((file, legacy)) = named else {
            return Err(ProjectError::NotProject { path: path.to_path_buf(), marker: marker.file.to_owned() });
        };
        let root = canonical(file.parent().unwrap_or(Path::new(".")));
        return Ok(Located::Project(Found { root, file: canonical(&file), legacy, source }));
    }
    let home = start.home.map(canonical);
    for dir in canonical(start.cwd).ancestors() {
        if let Some((file, legacy)) = marker_in(dir, marker) {
            return Ok(Located::Project(Found { root: dir.to_path_buf(), file, legacy, source: Source::Walk }));
        }
        if home.as_deref() == Some(dir) {
            break;
        }
    }
    Ok(Located::Global)
}

/// A project's id: 32 lowercase hex digits, written once into `<root>/<state_dir>/id`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ProjectId(String);

impl ProjectId {
    /// A new random id (from `/dev/urandom`).
    pub fn generate() -> std::io::Result<Self> {
        let mut bytes = [0_u8; 16];
        std::fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
        Ok(Self(bytes.iter().fold(String::with_capacity(32), |mut hex, b| {
            let _ = write!(hex, "{b:02x}");
            hex
        })))
    }

    /// `text` as an id, when it is 32 hex digits.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        (text.len() == 32 && text.bytes().all(|b| b.is_ascii_hexdigit())).then(|| Self(text.to_ascii_lowercase()))
    }

    /// The id's text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for ProjectId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

fn id_file(root: &Path, state_dir: &str) -> PathBuf {
    root.join(state_dir).join("id")
}

/// The project's id, if one is written.
pub fn read_id(root: &Path, state_dir: &str) -> Result<Option<ProjectId>, ProjectError> {
    let file = id_file(root, state_dir);
    match std::fs::read_to_string(&file) {
        Ok(text) => ProjectId::parse(&text).map(Some).ok_or(ProjectError::BadId(file)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// The project's id, written first when there is none.
pub fn ensure_id(root: &Path, state_dir: &str) -> Result<ProjectId, ProjectError> {
    if let Some(id) = read_id(root, state_dir)? {
        return Ok(id);
    }
    new_id(root, state_dir)
}

/// A new id written over the old one (a copied project becomes its own).
pub fn new_id(root: &Path, state_dir: &str) -> Result<ProjectId, ProjectError> {
    let id = ProjectId::generate()?;
    write_text(&id_file(root, state_dir), &format!("{id}\n"))?;
    Ok(id)
}

/// Whether `name` matches `pattern`, where `*` stands for any run of characters.
fn matches(pattern: &str, name: &str) -> bool {
    let mut parts = pattern.split('*');
    let first = parts.next().unwrap_or_default();
    let Some(mut rest) = name.strip_prefix(first) else { return false };
    let parts: Vec<&str> = parts.collect();
    let Some((last, middle)) = parts.split_last() else { return rest.is_empty() };
    for part in middle {
        match rest.find(part) {
            Some(at) => rest = &rest[at + part.len()..],
            None => return false,
        }
    }
    rest.len() >= last.len() && rest.ends_with(last)
}

/// The member folders `patterns` name under `root` (`/`-separated, `*` within one folder name, hidden folders never
/// matched by `*`), sorted; with no pattern the project is its own single member.
pub fn members(root: &Path, patterns: &[String]) -> std::io::Result<Vec<PathBuf>> {
    if patterns.is_empty() {
        return Ok(vec![root.to_path_buf()]);
    }
    let mut found = Vec::new();
    for pattern in patterns {
        let mut level = vec![root.to_path_buf()];
        for part in pattern.split('/').filter(|p| !p.is_empty() && *p != ".") {
            let mut next = Vec::new();
            for dir in &level {
                if part.contains('*') {
                    for entry in std::fs::read_dir(dir)? {
                        let entry = entry?;
                        let name = entry.file_name().to_string_lossy().into_owned();
                        if !name.starts_with('.') && entry.file_type()?.is_dir() && matches(part, &name) {
                            next.push(entry.path());
                        }
                    }
                } else if dir.join(part).is_dir() {
                    next.push(dir.join(part));
                }
            }
            level = next;
        }
        found.extend(level);
    }
    found.sort();
    found.dedup();
    Ok(found)
}

/// The member that holds `cwd` (the deepest when members nest), if any.
#[must_use]
pub fn member_of<'m>(members: &'m [PathBuf], cwd: &Path) -> Option<&'m PathBuf> {
    members.iter().filter(|m| cwd.starts_with(m)).max_by_key(|m| m.components().count())
}

#[cfg(test)]
mod tests {
    use super::*;

    const MARK: Marker<'static> = Marker { file: "app.toml", legacy: &["old.toml"], state_dir: ".app" };

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("am-host-util-project-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir.canonicalize().unwrap()
    }

    fn touch(path: &Path) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "").unwrap();
    }

    fn found(located: Located) -> Found {
        match located {
            Located::Project(found) => found,
            Located::Global => panic!("no project found"),
        }
    }

    #[test]
    fn the_nearest_marker_above_the_folder_wins() {
        let root = scratch("walk");
        touch(&root.join("p/app.toml"));
        touch(&root.join("p/inner/app.toml"));
        std::fs::create_dir_all(root.join("p/inner/deep")).unwrap();
        let f = found(locate(&MARK, Start::at(&root.join("p/inner/deep"))).unwrap());
        assert_eq!((f.root, f.source, f.legacy), (root.join("p/inner"), Source::Walk, false));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_walk_stops_at_home() {
        let root = scratch("home");
        touch(&root.join("app.toml"));
        std::fs::create_dir_all(root.join("home/work")).unwrap();
        let (home, work) = (root.join("home"), root.join("home/work"));
        let start = Start { home: Some(&home), ..Start::at(&work) };
        assert_eq!(locate(&MARK, start).unwrap(), Located::Global);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_legacy_name_is_found_and_flagged_and_a_state_folder_never_counts() {
        let root = scratch("legacy");
        touch(&root.join("p/old.toml"));
        touch(&root.join("p/book/.app/old.toml"));
        let f = found(locate(&MARK, Start::at(&root.join("p/book/.app"))).unwrap());
        assert_eq!((f.root, f.legacy), (root.join("p"), true));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn flag_and_env_win_and_must_hold_a_project() {
        let root = scratch("flag");
        touch(&root.join("a/app.toml"));
        touch(&root.join("b/app.toml"));
        std::fs::create_dir_all(root.join("c")).unwrap();
        let cwd = root.join("a");
        let by_env = locate(&MARK, Start { env: Some(&root.join("b")), ..Start::at(&cwd) }).unwrap();
        assert_eq!(found(by_env).source, Source::Env);
        let file = root.join("b/app.toml");
        let by_flag = found(locate(&MARK, Start { flag: Some(&file), env: Some(&cwd), ..Start::at(&cwd) }).unwrap());
        assert_eq!((by_flag.root, by_flag.source), (root.join("b"), Source::Flag));
        let err = locate(&MARK, Start { flag: Some(&root.join("c")), ..Start::at(&cwd) }).unwrap_err();
        assert!(err.to_string().contains("no app.toml"), "{err}");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn an_id_is_written_once_and_read_back() {
        let root = scratch("id");
        assert_eq!(read_id(&root, ".app").unwrap(), None);
        let id = ensure_id(&root, ".app").unwrap();
        assert_eq!(id.as_str().len(), 32);
        assert_eq!(ensure_id(&root, ".app").unwrap(), id);
        assert_ne!(new_id(&root, ".app").unwrap(), id);
        std::fs::write(root.join(".app/id"), "nope").unwrap();
        assert!(matches!(read_id(&root, ".app"), Err(ProjectError::BadId(_))));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn members_by_pattern() {
        let root = scratch("members");
        for dir in ["books/a", "books/b", "books/.hidden", "notes", "lone"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        touch(&root.join("books/file"));
        assert_eq!(members(&root, &[]).unwrap(), std::slice::from_ref(&root));
        let got = members(&root, &["books/*".into(), "lone".into(), "missing".into()]).unwrap();
        assert_eq!(got, [root.join("books/a"), root.join("books/b"), root.join("lone")]);
        assert_eq!(member_of(&got, &root.join("books/b/ch1")), Some(&root.join("books/b")));
        assert_eq!(member_of(&got, &root.join("notes")), None);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn star_matching() {
        assert!(matches("*", "abc"));
        assert!(matches("a*c", "abbc"));
        assert!(matches("*-book", "my-book"));
        assert!(!matches("a*c", "abd"));
        assert!(matches("plain", "plain"));
        assert!(!matches("plain", "plainer"));
    }
}
