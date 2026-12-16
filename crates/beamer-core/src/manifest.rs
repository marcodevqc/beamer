//! What gets shared besides file data: folder structure and what was skipped (spec R12, R13).
//!
//! Sender: `gather` walks the chosen paths into `/`-separated names. Receiver: `validate` refuses
//! any list that could escape the destination or collide on a case-insensitive disk.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};

use crate::safe_path::safe_join;

/// Collection entry holding the manifest. NUL cannot appear in a file name on any OS,
/// so no real file can collide with it, and `safe_join` rejects it.
pub const MANIFEST_NAME: &str = "\0beamer-manifest";

/// A text share travels inside the manifest, so the receiver reads it with the offer. Longer: send a file.
pub const MAX_TEXT_BYTES: usize = 1 << 20;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    /// Every shared folder, so empty ones are recreated.
    pub dirs: Vec<String>,
    pub skipped: Vec<Skipped>,
    /// A text message instead of files (croc/wormhole `--text`). Untrusted, like every sender string.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Skipped {
    pub path: String,
    pub reason: String,
}

#[derive(Debug, Default)]
pub struct Gathered {
    /// (name sent to the receiver, file on this disk)
    pub files: Vec<(String, PathBuf)>,
    pub manifest: Manifest,
}

/// `exclude`: names left out silently, case-insensitive, matched against every file and folder name;
/// `*.log` matches by suffix. Excluded items aren't listed to the receiver: they're the sender's choice.
pub fn gather(paths: &[PathBuf], exclude: &[String]) -> Result<Gathered> {
    let mut out = Gathered::default();
    let mut top = HashSet::new();
    for path in paths {
        let path = std::path::absolute(path)?;
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .with_context(|| format!("can't share {}: no usable name", path.display()))?
            .to_owned();
        ensure!(top.insert(name.to_lowercase()), "two of the chosen items are named {name}");
        visit(&path, name, exclude, &mut out);
    }
    ensure!(!out.files.is_empty() || !out.manifest.dirs.is_empty(), "nothing to share: every item was skipped");
    Ok(out)
}

fn excluded(name: &str, exclude: &[String]) -> bool {
    let leaf = name.rsplit('/').next().unwrap_or(name).to_lowercase();
    exclude.iter().map(|p| p.trim().to_lowercase()).filter(|p| !p.is_empty()).any(|p| match p.strip_prefix('*') {
        Some(suffix) => leaf.ends_with(suffix),
        None => leaf == p,
    })
}

fn visit(path: &Path, name: String, exclude: &[String], out: &mut Gathered) {
    if excluded(&name, exclude) {
        return;
    }
    let skip = |out: &mut Gathered, reason: String| out.manifest.skipped.push(Skipped { path: name.clone(), reason });
    // Checked per segment as we descend, so this only tests the newest one.
    if safe_join(Path::new("x"), &name).is_err() {
        return skip(out, "name can't be saved on Windows".into());
    }
    let md = match std::fs::symlink_metadata(path) {
        Ok(md) => md,
        Err(e) => return skip(out, format!("can't read: {e}")),
    };
    if md.is_symlink() {
        return skip(out, "symbolic link".into());
    }
    if md.is_file() {
        return out.files.push((name, path.to_owned()));
    }
    if !md.is_dir() {
        return skip(out, "not a regular file".into());
    }
    let mut entries = match std::fs::read_dir(path) {
        Ok(rd) => rd.flatten().collect::<Vec<_>>(),
        Err(e) => return skip(out, format!("can't read: {e}")),
    };
    entries.sort_by_key(|e| e.file_name());
    out.manifest.dirs.push(name.clone());
    for entry in entries {
        match entry.file_name().into_string() {
            Ok(child) => visit(&entry.path(), format!("{name}/{child}"), exclude, out),
            Err(raw) => out.manifest.skipped.push(Skipped {
                path: format!("{name}/{}", raw.to_string_lossy()),
                reason: "name is not valid UTF-8".into(),
            }),
        }
    }
}

/// Refuses lists that are unsafe or would collide once written (`A.txt` vs `a.txt`, file `a` vs folder `a/`).
pub fn validate(files: &[&str], dirs: &[String]) -> Result<()> {
    // The receiver's scratch store lives at <dest>/.beamer-partial: a sender name there could
    // overwrite or (with Replace) delete the store's own files. Case-insensitive filesystems too.
    let scratch = |name: &str| name.split(['/', '\\']).next().is_some_and(|s| s.eq_ignore_ascii_case(crate::transfer::PARTIAL_DIR));
    if let Some(name) = files.iter().copied().chain(dirs.iter().map(String::as_str)).find(|n| scratch(n)) {
        bail!("{name:?} is inside Beamer's own scratch folder");
    }
    let probe = Path::new("x");
    let mut file_keys = HashSet::new();
    let mut dir_keys = HashSet::new();
    for dir in dirs {
        safe_join(probe, dir).with_context(|| format!("unsafe folder name {dir:?}"))?;
        dir_keys.insert(dir.to_lowercase());
    }
    for file in files {
        safe_join(probe, file).with_context(|| format!("unsafe file name {file:?}"))?;
        let key = file.to_lowercase();
        let mut parent = key.as_str();
        while let Some((p, _)) = parent.rsplit_once(['/', '\\']) {
            dir_keys.insert(p.to_owned());
            parent = p;
        }
        ensure!(file_keys.insert(key), "two files would be written to {file:?}");
    }
    if let Some(clash) = file_keys.intersection(&dir_keys).next() {
        bail!("{clash:?} is both a file and a folder");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_catches_collisions_and_escapes() {
        let dirs = vec!["photos".to_string()];
        assert!(validate(&["photos/a.jpg", "photos/b.jpg"], &dirs).is_ok());
        assert!(validate(&["A.txt", "a.txt"], &[]).is_err(), "case-insensitive duplicate");
        assert!(validate(&["a", "A/b"], &[]).is_err(), "file vs implied folder");
        assert!(validate(&["photos"], &dirs).is_err(), "file vs listed folder");
        assert!(validate(&["../evil"], &[]).is_err());
        assert!(validate(&[], &["a/../../x".into()]).is_err());
        assert!(validate(&[MANIFEST_NAME], &[]).is_err(), "manifest name is never a file");
        assert!(validate(&[".beamer-partial/blobs.db"], &[]).is_err(), "never into the scratch store");
        assert!(validate(&[".Beamer-Partial"], &[]).is_err(), "case-insensitive");
        assert!(validate(&[], &[".beamer-partial".into()]).is_err());
        assert!(validate(&["docs/.beamer-partial"], &[]).is_ok(), "only at the top");
    }

    #[cfg(unix)]
    #[test]
    fn gather_walks_folders_and_skips_links() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("trip");
        std::fs::create_dir_all(root.join("empty")).unwrap();
        std::fs::create_dir_all(root.join("day1")).unwrap();
        std::fs::write(root.join("day1/a.jpg"), b"a").unwrap();
        std::fs::write(root.join("notes.txt"), b"n").unwrap();
        std::fs::write(root.join("bad:name.txt"), b"x").unwrap();
        std::os::unix::fs::symlink("/etc/passwd", root.join("link")).unwrap();

        let g = gather(std::slice::from_ref(&root), &[]).unwrap();
        let names: Vec<_> = g.files.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["trip/day1/a.jpg", "trip/notes.txt"]);
        assert_eq!(g.manifest.dirs, ["trip", "trip/day1", "trip/empty"]);
        let skipped: Vec<_> = g.manifest.skipped.iter().map(|s| (s.path.as_str(), s.reason.as_str())).collect();
        assert_eq!(
            skipped,
            [("trip/bad:name.txt", "name can't be saved on Windows"), ("trip/link", "symbolic link")]
        );

        // --exclude: whole names and *suffix, any depth, case-insensitive, not reported as skipped.
        let g = gather(std::slice::from_ref(&root), &["DAY1".into(), "*.TXT".into(), " ".into()]).unwrap();
        assert!(g.files.is_empty(), "{:?}", g.files);
        assert_eq!(g.manifest.dirs, ["trip", "trip/empty"]);
        assert_eq!(g.manifest.skipped.len(), 1, "only the symlink: {:?}", g.manifest.skipped);
        assert!(gather(&[root], &["trip".into()]).is_err(), "excluding everything leaves nothing to share");
    }
}
