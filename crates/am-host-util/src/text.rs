//! The atomic text write.

use std::io::Write as _;
use std::path::Path;

/// Writes `text` to `path` atomically: a temporary file in the same folder, flushed to disk, renamed over the target,
/// so a reader sees the old file or the new one and never a half-written one. Missing folders are created; a file
/// that already holds `text` is left alone; an existing file keeps its permissions.
pub fn write_text(path: &Path, text: &str) -> std::io::Result<()> {
    let existing = std::fs::read(path).ok();
    if existing.as_deref() == Some(text.as_bytes()) {
        return Ok(());
    }
    let dir = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    std::fs::create_dir_all(dir)?;
    let name = path.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    let mut n = 0_u32;
    let (temp, mut file) = loop {
        let temp = dir.join(format!(".{name}.{}-{n}.tmp", std::process::id()));
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&temp) {
            Ok(file) => break (temp, file),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && n < 1000 => n += 1,
            Err(e) => return Err(e),
        }
    };
    let result = (|| {
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        drop(file);
        if existing.is_some() {
            if let Ok(meta) = std::fs::metadata(path) {
                std::fs::set_permissions(&temp, meta.permissions())?;
            }
        }
        std::fs::rename(&temp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_replace_whole_files_and_leave_no_temporary_file() {
        let dir = std::env::temp_dir().join(format!("am-host-util-text-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("deep/page.md");
        write_text(&path, "first\n").unwrap();
        write_text(&path, "second\n").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "second\n");
        let before = std::fs::metadata(&path).unwrap().modified().unwrap();
        write_text(&path, "second\n").unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().modified().unwrap(), before);
        let names: Vec<_> = std::fs::read_dir(dir.join("deep")).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(names, ["page.md"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
