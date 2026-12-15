//! Maps sender-provided (untrusted) relative file paths onto the receiver's destination. Spec R12.

use std::fmt;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UnsafePath {
    Empty,
    Absolute,
    BadSegment(String),
}

impl fmt::Display for UnsafePath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => write!(f, "empty file path"),
            Self::Absolute => write!(f, "absolute file path"),
            Self::BadSegment(s) => write!(f, "unsafe path segment {s:?}"),
        }
    }
}

impl std::error::Error for UnsafePath {}

/// Joins `untrusted` (relative, `/` or `\` separated) onto `dest`, rejecting anything that could
/// escape `dest` or that Windows would misinterpret. The result always starts with `dest`.
pub fn safe_join(dest: &Path, untrusted: &str) -> Result<PathBuf, UnsafePath> {
    if untrusted.is_empty() {
        return Err(UnsafePath::Empty);
    }
    let b = untrusted.as_bytes();
    let drive = b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':';
    if matches!(b[0], b'/' | b'\\') || drive {
        return Err(UnsafePath::Absolute);
    }
    let mut out = dest.to_path_buf();
    for seg in untrusted.split(['/', '\\']) {
        if !segment_ok(seg) {
            return Err(UnsafePath::BadSegment(seg.to_owned()));
        }
        out.push(seg);
    }
    Ok(out)
}

fn segment_ok(seg: &str) -> bool {
    !seg.is_empty()
        && seg != "."
        && seg != ".."
        && !seg.ends_with(['.', ' '])
        && !seg.chars().any(|c| c.is_control() || r#"<>:"|?*"#.contains(c))
        && !is_reserved(seg)
}

/// Windows device names, also when followed by an extension (`NUL.tar.gz` is `NUL`).
fn is_reserved(seg: &str) -> bool {
    let stem = seg.split('.').next().unwrap_or(seg).trim_end().to_uppercase();
    if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$") {
        return true;
    }
    match stem.strip_prefix("COM").or_else(|| stem.strip_prefix("LPT")) {
        Some(n) => {
            let mut c = n.chars();
            matches!((c.next(), c.next()), (Some('0'..='9' | '¹' | '²' | '³'), None))
        }
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn join(p: &str) -> Result<PathBuf, UnsafePath> {
        safe_join(Path::new("/dest"), p)
    }

    #[test]
    fn accepts_normal_nested_paths() {
        assert_eq!(join("a.txt").unwrap(), Path::new("/dest/a.txt"));
        assert_eq!(join("dir/sub/b.bin").unwrap(), Path::new("/dest/dir/sub/b.bin"));
        assert_eq!(join("héllo wörld/🚀.mkv").unwrap(), Path::new("/dest/héllo wörld/🚀.mkv"));
        assert_eq!(join(".hidden").unwrap(), Path::new("/dest/.hidden"));
        assert_eq!(join("icon.png").unwrap(), Path::new("/dest/icon.png"));
    }

    #[test]
    fn backslash_is_a_separator() {
        assert_eq!(join(r"dir\b.txt").unwrap(), Path::new("/dest/dir/b.txt"));
        assert!(join(r"..\..\etc\passwd").is_err());
    }

    #[test]
    fn rejects_empty() {
        assert_eq!(join(""), Err(UnsafePath::Empty));
    }

    #[test]
    fn rejects_absolute_paths() {
        for p in ["/etc/passwd", r"\Windows\x", r"C:\Windows\x", "C:/x", "c:x", r"\\server\share\x", "//server/share"] {
            assert!(join(p).is_err(), "{p} must be rejected");
        }
    }

    #[test]
    fn rejects_traversal_and_dot_segments() {
        for p in ["..", "../x", "a/../../x", "a/..", "./a", "a/./b", "a//b", "a/"] {
            assert!(join(p).is_err(), "{p} must be rejected");
        }
    }

    #[test]
    fn rejects_windows_reserved_names() {
        for p in ["CON", "con", "nul.txt", "dir/AUX", "PRN.tar.gz", "COM1", "com9.log", "LPT1", "lpt9", "COM¹", "CONIN$", "CONOUT$"] {
            assert!(join(p).is_err(), "{p} must be rejected");
        }
        assert!(join("COM10").is_ok());
        assert!(join("CONSOLE").is_ok());
    }

    #[test]
    fn rejects_illegal_and_control_chars() {
        for p in ["a<b", "a>b", "a:b", "a\"b", "a|b", "a?b", "a*b", "a\0b", "a\nb", "a\u{1f}b", "file.txt:stream"] {
            assert!(join(p).is_err(), "{p:?} must be rejected");
        }
    }

    #[test]
    fn rejects_trailing_dot_or_space() {
        for p in ["a.", "a ", "dir./x", "dir /x", "..."] {
            assert!(join(p).is_err(), "{p:?} must be rejected");
        }
    }

    #[test]
    fn result_always_stays_inside_dest() {
        let dest = Path::new("/dest");
        for p in ["a", "a/b/c", r"x\y"] {
            assert!(safe_join(dest, p).unwrap().starts_with(dest));
        }
    }
}
