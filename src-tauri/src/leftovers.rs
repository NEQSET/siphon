//! Seeing to it that nothing of Siphon stays on a PC after it is
//! uninstalled.
//!
//! Two things live outside Siphon's own folders, where the uninstaller
//! would not find them by itself:
//!
//!  - the hidden work folders with unfinished downloads, inside whatever
//!    download folders the user has used. They are written to a list that
//!    the uninstaller reads (windows/hooks.nsh);
//!  - a folder in the temporary directory that every update leaves behind.
//!    Those are removed the next time Siphon starts.

use crate::paths::AppPaths;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The name of the work folder inside a download folder. The uninstaller
/// removes a listed folder only when it carries exactly this name.
pub const WORK_FOLDER: &str = ".siphon-partial";

/// A folder left by an update is removed once it is this old. A younger one
/// may belong to an update that is installing at this moment.
const UPDATE_FOLDER_AGE: Duration = Duration::from_secs(10 * 60);

/// The list as the uninstaller reads it: UTF-16, one folder to a line.
fn encode(folders: &[String]) -> Vec<u8> {
    let text: String = folders.iter().map(|f| format!("{f}\r\n")).collect();
    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

fn decode(bytes: &[u8]) -> Vec<String> {
    let units: Vec<u16> = bytes.chunks_exact(2).map(|pair| u16::from_le_bytes([pair[0], pair[1]])).collect();
    String::from_utf16_lossy(&units)
        .lines()
        .map(|line| line.trim_start_matches('\u{feff}').trim().to_string())
        .filter(|line| !line.is_empty())
        .collect()
}

/// Whether a line of the list names a work folder at all. Anything else has
/// no business there; the uninstaller would pass it over, and it is dropped
/// the next time the list is written.
fn names_work_folder(entry: &str) -> bool {
    Path::new(entry)
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case(WORK_FOLDER))
}

/// The list with `folder` in it and without folders that are gone, or None
/// when the list on disk already says just that.
fn with_folder(list: Vec<String>, folder: &str, exists: impl Fn(&str) -> bool) -> Option<Vec<String>> {
    let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
    let mut next: Vec<String> = Vec::new();
    for entry in &list {
        let kept = names_work_folder(entry) && (same(entry, folder) || exists(entry));
        if kept && !next.iter().any(|n| same(n, entry)) {
            next.push(entry.clone());
        }
    }
    if !next.iter().any(|n| same(n, folder)) {
        next.push(folder.to_string());
    }
    (next != list).then_some(next)
}

/// Put a work folder on the uninstaller's list. Called for every download
/// that starts, so it must be cheap, and it must never get in a download's
/// way: whatever goes wrong here is passed over.
pub fn note_work_folder(paths: &AppPaths, work_folder: &Path) {
    if work_folder.file_name().and_then(|n| n.to_str()) != Some(WORK_FOLDER) || !work_folder.is_absolute() {
        return;
    }
    let Some(folder) = work_folder.to_str() else {
        return;
    };
    let file = paths.work_folders_file();
    let list = std::fs::read(&file).map(|bytes| decode(&bytes)).unwrap_or_default();
    if let Some(next) = with_folder(list, folder, |entry| Path::new(entry).is_dir()) {
        let _ = std::fs::create_dir_all(&paths.config);
        let _ = std::fs::write(&file, encode(&next));
    }
}

/// Every work folder there may be: the one in `current`, the download folder
/// in use, and those noted earlier in folders used before.
pub fn work_folders(paths: &AppPaths, current: &Path) -> Vec<PathBuf> {
    let list = std::fs::read(paths.work_folders_file()).map(|bytes| decode(&bytes)).unwrap_or_default();
    let mut folders = vec![current.join(WORK_FOLDER)];
    for entry in list.iter().filter(|entry| names_work_folder(entry)).map(PathBuf::from) {
        if entry.is_absolute() && !folders.contains(&entry) {
            folders.push(entry);
        }
    }
    folders
}

/// Is this the name the updater gives the folder it downloads an installer
/// into: "<Product>-<version>-updater-<random letters>"?
fn is_update_folder(name: &str, product: &str) -> bool {
    let Some(rest) = name.strip_prefix(product).and_then(|rest| rest.strip_prefix('-')) else {
        return false;
    };
    let Some((version, random)) = rest.rsplit_once("-updater-") else {
        return false;
    };
    version.starts_with(|c: char| c.is_ascii_digit())
        && !random.is_empty()
        && random.chars().all(|c| c.is_ascii_alphanumeric())
}

/// Remove what earlier updates of this app left in the temporary folder.
pub fn remove_old_update_folders(product: &str) {
    if product.is_empty() {
        return;
    }
    let Ok(entries) = std::fs::read_dir(std::env::temp_dir()) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        if !name.to_str().is_some_and(|name| is_update_folder(name, product)) {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let old = meta
            .modified()
            .ok()
            .and_then(|at| at.elapsed().ok())
            .is_some_and(|age| age > UPDATE_FOLDER_AGE);
        if meta.is_dir() && old {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(items: &[&str]) -> Vec<String> {
        items.iter().map(|i| i.to_string()).collect()
    }

    #[test]
    fn the_list_survives_writing_and_reading() {
        let folders = list(&[
            "C:\\Users\\someone\\Downloads\\.siphon-partial",
            "D:\\Vidéos — テスト\\.siphon-partial",
        ]);
        let bytes = encode(&folders);
        // UTF-16, two bytes to a letter, each line closed with CR LF and no mark in front.
        assert_eq!(&bytes[..4], &[b'C', 0, b':', 0]);
        assert_eq!(&bytes[bytes.len() - 4..], &[b'\r', 0, b'\n', 0]);
        assert_eq!(decode(&bytes), folders);
        assert_eq!(decode(&[]), Vec::<String>::new());
        // A mark in front, blank lines and a stray last byte are put up with.
        let mut marked = vec![0xff, 0xfe];
        marked.extend(encode(&list(&["", "E:\\.siphon-partial", "  "])));
        marked.push(b'x');
        assert_eq!(decode(&marked), list(&["E:\\.siphon-partial"]));
    }

    #[test]
    fn a_folder_is_listed_once_and_gone_folders_drop_out() {
        let a = "C:\\Downloads\\.siphon-partial";
        let b = "D:\\Videos\\.siphon-partial";
        let all_there = |_: &str| true;
        assert_eq!(with_folder(vec![], a, all_there), Some(list(&[a])));
        assert_eq!(with_folder(list(&[a]), a, all_there), None);
        assert_eq!(with_folder(list(&[a]), "c:\\downloads\\.SIPHON-partial", all_there), None);
        assert_eq!(with_folder(list(&[a]), b, all_there), Some(list(&[a, b])));
        // The old download folder was emptied and removed since.
        assert_eq!(with_folder(list(&[a, b]), b, |entry| entry != a), Some(list(&[b])));
        // The folder being noted stays, whether or not it is there yet.
        assert_eq!(with_folder(list(&[a]), a, |_| false), None);
        assert_eq!(with_folder(list(&[a, a, b]), b, all_there), Some(list(&[a, b])));
        // Lines that do not name a work folder are dropped, wherever they came from.
        let strays = list(&[a, "C:\\Downloads", "C:\\Windows", "D:\\Videos\\.siphon-partial\\abcd1234"]);
        assert_eq!(with_folder(strays, a, all_there), Some(list(&[a])));
    }

    #[test]
    fn only_this_apps_update_folders_are_recognised() {
        for name in ["Siphon-0.3.1-updater-e49okY", "Siphon-1.20.3-beta.1-updater-A1b2C3", "Siphon-0.3.0-updater-x"] {
            assert!(is_update_folder(name, "Siphon"), "{name}");
        }
        for name in [
            "SiphonTest-0.3.1-updater-e49okY",
            "Siphon-updater-e49okY",
            "Siphon-0.3.1-updater-",
            "Siphon-0.3.1-updater-e49 okY",
            "Siphon-0.3.1-updater-..",
            "Siphon-0.3.1",
            "Other-0.3.1-updater-e49okY",
            "siphon-0.3.1-updater-e49okY",
            "Siphon-latest-updater-e49okY",
            "",
        ] {
            assert!(!is_update_folder(name, "Siphon"), "{name}");
        }
        assert!(is_update_folder("SiphonTest-0.3.1-updater-e49okY", "SiphonTest"));
    }

    #[test]
    fn only_a_real_work_folder_is_noted() {
        let dir = std::env::temp_dir().join(format!("siphon-leftovers-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let paths = AppPaths {
            bin: dir.join("bin"),
            cache: dir.join("cache"),
            config: dir.join("config"),
        };
        // Not a work folder, and a relative one: neither is written down.
        note_work_folder(&paths, &dir.join("Downloads"));
        note_work_folder(&paths, Path::new(WORK_FOLDER));
        assert!(!paths.work_folders_file().exists());

        let work = dir.join("Downloads").join(WORK_FOLDER);
        std::fs::create_dir_all(&work).unwrap();
        note_work_folder(&paths, &work);
        note_work_folder(&paths, &work);
        let listed = decode(&std::fs::read(paths.work_folders_file()).unwrap());
        assert_eq!(listed, vec![work.to_str().unwrap().to_string()]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
