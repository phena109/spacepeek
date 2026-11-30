//! Common Open / Save dialog selection, without Win32.
//!
//! The address bar is localised (`Address: C:\…`, `Adresse : D:\…`). The
//! folder is the first drive or UNC path in that text. The file name comes
//! from UI Automation on Windows; joining it to the folder, including a
//! hidden extension, is decided here.

use std::fs::read_dir;
use std::path::{Component, Path, PathBuf};

/// Directory entries examined when the shown name omits a hidden extension.
/// An exact `folder.join(name)` hit does not count toward this cap.
pub const DIALOG_DIR_SCAN_CAP: usize = 20_000;

/// Substring of an address-bar caption that is a filesystem folder.
///
/// The first `X:\` or `\\server\share` wins. Virtual places (`This PC`,
/// `Libraries`, `Quick access`, `Home`, an empty caption) return [`None`].
/// A colon that is only a label separator is not a path.
pub fn folder_from_address_text(text: &str) -> Option<PathBuf> {
    let start = address_path_start(text)?;
    let path = text[start..].trim();
    if path.is_empty() {
        None
    } else {
        Some(PathBuf::from(path))
    }
}

/// `folder` joined with the name shown in the file list.
///
/// An exact entry wins. Otherwise one directory entry whose stem matches
/// `name` (Unicode [`str::to_lowercase`]) is used, which is how Explorer
/// hides known extensions and always hides `.lnk` and `.url`. Zero matches,
/// more than one, or a scan that reaches the cap before the directory is
/// exhausted, is [`None`]. At most [`DIALOG_DIR_SCAN_CAP`] entries are
/// scanned.
pub fn resolve_dialog_item(folder: &Path, name: &str) -> Option<PathBuf> {
    resolve_dialog_item_limited(folder, name, DIALOG_DIR_SCAN_CAP)
}

/// [`resolve_dialog_item`] with an explicit scan cap. `scan_cap` of zero
/// skips the directory walk. The exact-name check still runs. A stem match
/// is returned only when the walk finishes at or under the cap.
pub fn resolve_dialog_item_limited(folder: &Path, name: &str, scan_cap: usize) -> Option<PathBuf> {
    if !dialog_item_name_ok(name) {
        return None;
    }
    let direct = folder.join(name);
    if direct.exists() {
        return Some(direct);
    }
    let target = name.to_lowercase();
    let entries = read_dir(folder).ok()?;
    let mut found = None;
    for (scanned, entry) in entries.enumerate() {
        if scanned >= scan_cap {
            // This entry sits past the cap, so a single stem hit already
            // seen is not proven unique.
            return None;
        }
        let Ok(entry) = entry else {
            continue;
        };
        let file_name = entry.file_name();
        let Some(stem) = Path::new(&file_name)
            .file_stem()
            .and_then(|stem| stem.to_str())
        else {
            continue;
        };
        if stem.to_lowercase() == target {
            if found.is_some() {
                return None;
            }
            found = Some(entry.path());
        }
    }
    found
}

fn dialog_item_name_ok(name: &str) -> bool {
    if name.is_empty() || name.contains(['\\', '/', ':']) {
        return false;
    }
    Path::new(name)
        .components()
        .all(|component| !matches!(component, Component::ParentDir))
}

fn address_path_start(text: &str) -> Option<usize> {
    for (byte, ch) in text.char_indices() {
        let rest = &text[byte..];
        if ch == '\\' && unc_at(rest) {
            return Some(byte);
        }
        if ch.is_ascii_alphabetic() && drive_at(rest) {
            return Some(byte);
        }
    }
    None
}

fn drive_at(text: &str) -> bool {
    let mut chars = text.chars();
    chars
        .next()
        .is_some_and(|letter| letter.is_ascii_alphabetic())
        && chars.next() == Some(':')
        && chars.next() == Some('\\')
}

/// `\\server\share` at the start of `text`. A trailing subpath is allowed.
fn unc_at(text: &str) -> bool {
    let Some(rest) = text.strip_prefix(r"\\") else {
        return false;
    };
    let Some((server, after)) = rest.split_once('\\') else {
        return false;
    };
    if server.is_empty() || server.contains('/') {
        return false;
    }
    matches!(
        after.split(['\\', '/']).next(),
        Some(share) if !share.is_empty()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_from_address_text_table() {
        let cases = [
            (
                r"Address: C:\Users\me\Documents",
                Some(r"C:\Users\me\Documents"),
            ),
            (r"Adresse : D:\x", Some(r"D:\x")),
            (r"Adres: C:\Users", Some(r"C:\Users")),
            ("地址: E:\\work", Some("E:\\work")),
            (r"C:\", Some(r"C:\")),
            (r"Address: C:\ ", Some(r"C:\")),
            (r"c:\temp", Some(r"c:\temp")),
            (r"Address: \\server\share", Some(r"\\server\share")),
            (
                r"Adresse : \\files\public\docs",
                Some(r"\\files\public\docs"),
            ),
            (r"\\server\share\", Some(r"\\server\share\")),
            (
                r"prefix \\server\share and C:\later",
                Some(r"\\server\share and C:\later"),
            ),
            ("Address: Libraries\\Documents", None),
            ("This PC", None),
            ("Quick access", None),
            ("Home", None),
            ("", None),
            ("   ", None),
            ("Address:", None),
            ("Adresse : Documents", None),
            ("Adresse : Bibliothèques", None),
            (r"Address: C:", None),
            (r"\\server", None),
            (r"\\server\", None),
            (r"\\\share", None),
        ];
        for (text, expected) in cases {
            let got = folder_from_address_text(text);
            assert_eq!(got.as_deref(), expected.map(Path::new), "{text:?}");
        }
    }

    #[test]
    fn resolve_exact_name_hidden_extension_and_misses() {
        let dir = tempfile::tempdir().unwrap();
        let notes = dir.path().join("notes.txt");
        std::fs::write(&notes, b"hi").unwrap();
        assert_eq!(
            resolve_dialog_item(dir.path(), "notes.txt").as_deref(),
            Some(notes.as_path())
        );

        let photo = dir.path().join("Photo.JPEG");
        std::fs::write(&photo, b"img").unwrap();
        assert_eq!(
            resolve_dialog_item(dir.path(), "photo").as_deref(),
            Some(photo.as_path())
        );

        let accented = dir.path().join("Étude.txt");
        std::fs::write(&accented, b"e").unwrap();
        assert_eq!(
            resolve_dialog_item(dir.path(), "étude").as_deref(),
            Some(accented.as_path())
        );

        assert!(resolve_dialog_item(dir.path(), "missing").is_none());
        assert!(resolve_dialog_item(dir.path(), "note").is_none());
    }

    #[test]
    fn resolve_ambiguous_hidden_extension_is_none() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.txt"), b"t").unwrap();
        std::fs::write(dir.path().join("a.jpg"), b"j").unwrap();
        assert!(resolve_dialog_item(dir.path(), "a").is_none());
    }

    #[test]
    fn resolve_exact_name_wins_over_another_stem() {
        let dir = tempfile::tempdir().unwrap();
        let exact = dir.path().join("notes");
        std::fs::write(&exact, b"e").unwrap();
        std::fs::write(dir.path().join("notes.txt"), b"t").unwrap();
        assert_eq!(
            resolve_dialog_item(dir.path(), "notes").as_deref(),
            Some(exact.as_path())
        );
    }

    #[test]
    fn resolve_rejects_empty_and_path_traversal_names() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("ok.txt"), b"o").unwrap();
        for name in [
            "",
            "..",
            r"..\x",
            "foo/bar",
            "foo\\bar",
            "a:b",
            "C:\\Windows",
            "foo/../../etc/passwd",
            "..\\..\\secret",
        ] {
            assert!(resolve_dialog_item(dir.path(), name).is_none(), "{name:?}");
        }
    }

    #[test]
    fn resolve_respects_injectable_scan_cap() {
        let dir = tempfile::tempdir().unwrap();
        let hidden = dir.path().join("notes.txt");
        std::fs::write(&hidden, b"n").unwrap();
        assert!(resolve_dialog_item_limited(dir.path(), "notes", 0).is_none());
        assert_eq!(
            resolve_dialog_item_limited(dir.path(), "notes", 1).as_deref(),
            Some(hidden.as_path())
        );

        let exact = dir.path().join("kept");
        std::fs::write(&exact, b"k").unwrap();
        assert_eq!(
            resolve_dialog_item_limited(dir.path(), "kept", 0).as_deref(),
            Some(exact.as_path())
        );
    }

    #[test]
    fn resolve_stem_match_requires_directory_exhausted_under_cap() {
        let capped = tempfile::tempdir().unwrap();
        let hidden = capped.path().join("notes.txt");
        std::fs::write(&hidden, b"n").unwrap();
        for index in 0..3 {
            std::fs::write(capped.path().join(format!("filler-{index}.dat")), b"x").unwrap();
        }
        // Four entries and a cap of two: the stem is not proven unique,
        // whichever order `read_dir` yields.
        assert!(resolve_dialog_item_limited(capped.path(), "notes", 2).is_none());

        let scanned = tempfile::tempdir().unwrap();
        let only = scanned.path().join("notes.txt");
        std::fs::write(&only, b"n").unwrap();
        std::fs::write(scanned.path().join("filler.dat"), b"x").unwrap();
        assert_eq!(
            resolve_dialog_item_limited(scanned.path(), "notes", 2).as_deref(),
            Some(only.as_path())
        );
    }
}
