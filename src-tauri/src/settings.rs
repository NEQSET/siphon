//! The user settings: download folder, default quality and format, cookies,
//! and what a stats file holds.

use crate::{AppState, paths::AppPaths, stats::Fields};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Manager, State};

/// Video heights offered in the app, smallest to largest (4320 = 8K).
pub const TIERS: [u32; 7] = [360, 480, 720, 1080, 1440, 2160, 4320];

/// Video file formats the user can choose; the first is the default.
pub const VIDEO_FORMATS: [&str; 3] = ["mp4", "mkv", "webm"];
/// Audio file formats the user can choose; the first is the default.
pub const AUDIO_FORMATS: [&str; 2] = ["mp3", "m4a"];

/// Browsers yt-dlp can read cookies from. "off" disables the feature.
pub const BROWSERS: [&str; 8] = [
    "off", "firefox", "chrome", "edge", "brave", "opera", "vivaldi", "chromium",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub download_dir: String,
    /// One of the TIERS as text ("1080"), or "mp3".
    pub default_quality: String,
    /// One of VIDEO_FORMATS; used for video downloads added in bulk.
    pub default_format: String,
    /// One of BROWSERS.
    pub cookies_browser: String,
    /// What a stats file holds: the names of the `stats::Field`s as their
    /// boxes were last left in the "save stats" question. Kept at every
    /// change of a box, also when no file is saved then. Never empty.
    #[serde(deserialize_with = "lenient_names")]
    pub stats_fields: Vec<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            download_dir: String::new(),
            default_quality: "1080".into(),
            default_format: "mp4".into(),
            cookies_browser: "off".into(),
            stats_fields: Fields::all().names(),
        }
    }
}

/// A list of names, read without complaint: whatever is not a list of
/// texts counts as an empty list. One odd value in the settings file must
/// not cost the user the rest of their settings.
fn lenient_names<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<String>, D::Error> {
    let value = Value::deserialize(deserializer)?;
    let names = value.as_array().map(|items| {
        items.iter().filter_map(|item| item.as_str().map(str::to_string)).collect()
    });
    Ok(names.unwrap_or_default())
}

/// The stats fields a settings file names, tidied: those this version
/// knows, once each, in the usual order. When none is left (the file is
/// from another version, or was changed by hand) everything is ticked.
fn known_stats_fields(names: &[String]) -> Vec<String> {
    let chosen = Fields::from_names(names);
    if chosen.is_empty() { Fields::all().names() } else { chosen.names() }
}

/// True for "mp3", "best", or one of the TIERS.
pub fn is_valid_quality(q: &str) -> bool {
    q == "mp3" || q == "best" || q.parse::<u32>().is_ok_and(|n| TIERS.contains(&n))
}

pub fn load(app: &AppHandle, paths: &AppPaths) -> Settings {
    let mut s: Settings = std::fs::read(paths.settings_file())
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();

    if s.download_dir.trim().is_empty() {
        // Ask Windows where this user's Downloads folder is.
        if let Ok(dir) = app.path().download_dir() {
            s.download_dir = dir.to_string_lossy().into_owned();
        }
    }
    if !is_valid_quality(&s.default_quality) || s.default_quality == "best" {
        s.default_quality = "1080".into();
    }
    if !VIDEO_FORMATS.contains(&s.default_format.as_str()) {
        s.default_format = "mp4".into();
    }
    if !BROWSERS.contains(&s.cookies_browser.as_str()) {
        s.cookies_browser = "off".into();
    }
    s.stats_fields = known_stats_fields(&s.stats_fields);
    s
}

/// The settings, together with the download folder they name, which is
/// created if it is not there yet. Everything that puts files into the
/// folder or shows it starts here, so an unusable folder is reported in
/// the same words everywhere.
pub fn download_folder(app: &AppHandle, paths: &AppPaths) -> Result<(Settings, PathBuf), String> {
    let settings = load(app, paths);
    // An empty path would quietly mean the folder the app was started from.
    if settings.download_dir.trim().is_empty() {
        return Err("Could not use the download folder: none is set. Choose one in settings.".into());
    }
    let dir = PathBuf::from(&settings.download_dir);
    std::fs::create_dir_all(&dir).map_err(|e| format!("Could not use the download folder: {e}"))?;
    Ok((settings, dir))
}

#[tauri::command]
pub fn get_settings(app: AppHandle, state: State<'_, AppState>) -> Settings {
    load(&app, &state.paths)
}

/// Settings as they may be saved: refused when a value is not one the app
/// offers, and with the stats choice tidied.
fn checked(mut settings: Settings) -> Result<Settings, String> {
    if !is_valid_quality(&settings.default_quality) {
        return Err("Unknown quality".into());
    }
    if !VIDEO_FORMATS.contains(&settings.default_format.as_str()) {
        return Err("Unknown format".into());
    }
    if !BROWSERS.contains(&settings.cookies_browser.as_str()) {
        return Err("Unknown browser".into());
    }
    let chosen = Fields::from_names(&settings.stats_fields);
    if chosen.is_empty() {
        return Err("Unknown stats choice".into());
    }
    settings.stats_fields = chosen.names();
    Ok(settings)
}

/// Put new contents in a file's place in one step: written beside it
/// first, then moved over it. The settings file is read by every lookup and
/// download, perhaps at the very moment it is saved, and a reader must find
/// the old settings or the new ones, never an empty or half-written file
/// (which would be taken for no settings at all).
fn replace_file(path: &Path, contents: &[u8]) -> std::io::Result<()> {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".new");
    let beside = path.with_file_name(name);
    let replaced = std::fs::write(&beside, contents).and_then(|()| std::fs::rename(&beside, path));
    if replaced.is_err() {
        // Whichever step failed, nothing half-made is left lying beside the file.
        let _ = std::fs::remove_file(&beside);
    }
    replaced
}

#[tauri::command]
pub fn save_settings(state: State<'_, AppState>, settings: Settings) -> Result<(), String> {
    let settings = checked(settings)?;
    std::fs::create_dir_all(&state.paths.config).map_err(|e| e.to_string())?;
    let json = serde_json::to_vec_pretty(&settings).map_err(|e| e.to_string())?;
    replace_file(&state.paths.settings_file(), &json).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn read(value: Value) -> Settings {
        serde_json::from_value(value).expect("settings that can be read")
    }

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|name| name.to_string()).collect()
    }

    #[test]
    fn a_settings_file_from_before_the_stats_choice_means_everything() {
        let old = read(json!({
            "downloadDir": "D:\\Videos",
            "defaultQuality": "720",
            "defaultFormat": "mkv",
            "cookiesBrowser": "off"
        }));
        assert_eq!(old.download_dir, "D:\\Videos");
        assert_eq!(old.stats_fields, Fields::all().names());
        assert_eq!(read(json!({})).stats_fields, Fields::all().names());
    }

    #[test]
    fn the_stats_choice_is_kept_in_camel_case() {
        let settings = Settings { stats_fields: names(&["title", "likes", "comments"]), ..Settings::default() };
        let wire = serde_json::to_value(&settings).expect("serialisable");
        assert_eq!(wire["statsFields"], json!(["title", "likes", "comments"]));
        assert_eq!(read(wire).stats_fields, names(&["title", "likes", "comments"]));
    }

    #[test]
    fn the_stats_choice_is_tidied_when_it_is_read() {
        // Unknown names go, a name counts once, and the order is the usual one.
        let odd = names(&["likes", "shares", "title", "likes", "TITLE", ""]);
        assert_eq!(known_stats_fields(&odd), names(&["title", "likes"]));
        // Nothing usable left: everything is ticked again.
        assert_eq!(known_stats_fields(&names(&["shares", "saves"])), Fields::all().names());
        assert_eq!(known_stats_fields(&[]), Fields::all().names());
        assert_eq!(known_stats_fields(&Fields::all().names()), Fields::all().names());
    }

    #[test]
    fn an_odd_stats_choice_does_not_cost_the_other_settings() {
        for odd in [json!("title"), json!(7), json!(null), json!({ "title": true }), json!([1, null, ["title"]])] {
            let settings = read(json!({ "downloadDir": "D:\\Videos", "defaultQuality": "720", "statsFields": odd }));
            assert_eq!(settings.download_dir, "D:\\Videos");
            assert_eq!(settings.default_quality, "720");
            assert_eq!(known_stats_fields(&settings.stats_fields), Fields::all().names());
        }
        // The texts in a mixed list still count.
        let mixed = read(json!({ "statsFields": ["views", 3, "link"] }));
        assert_eq!(known_stats_fields(&mixed.stats_fields), names(&["views", "link"]));
    }

    #[test]
    fn settings_are_checked_before_they_are_saved() {
        let with = |change: fn(&mut Settings)| {
            let mut settings = Settings::default();
            change(&mut settings);
            checked(settings)
        };
        assert!(with(|_| {}).is_ok());
        assert_eq!(with(|s| s.default_quality = "1081".into()).err().as_deref(), Some("Unknown quality"));
        assert_eq!(with(|s| s.default_format = "avi".into()).err().as_deref(), Some("Unknown format"));
        assert_eq!(with(|s| s.cookies_browser = "netscape".into()).err().as_deref(), Some("Unknown browser"));

        // A stats choice with nothing usable in it is not a choice.
        assert_eq!(with(|s| s.stats_fields.clear()).err().as_deref(), Some("Unknown stats choice"));
        assert_eq!(with(|s| s.stats_fields = vec!["shares".into()]).err().as_deref(), Some("Unknown stats choice"));
        // One that is usable is saved tidy, whatever order it came in.
        let saved = with(|s| s.stats_fields = vec!["likes".into(), "shares".into(), "title".into(), "likes".into()]);
        assert_eq!(saved.expect("a usable choice").stats_fields, names(&["title", "likes"]));
    }

    #[test]
    fn a_saved_file_takes_the_place_of_the_old_one_whole() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|since| since.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("siphon-test-{}-settings-{nanos}", std::process::id()));
        std::fs::create_dir(&dir).expect("a fresh folder");
        let file = dir.join("settings.json");

        // There need not be a file yet.
        replace_file(&file, b"first").expect("a first save");
        assert_eq!(std::fs::read(&file).expect("the file"), b"first");
        // A longer and a shorter one each replace it completely.
        replace_file(&file, b"a second, longer one").expect("a second save");
        assert_eq!(std::fs::read(&file).expect("the file"), b"a second, longer one");
        replace_file(&file, b"3").expect("a third save");
        assert_eq!(std::fs::read(&file).expect("the file"), b"3");
        // Nothing is left lying beside it.
        let left: Vec<_> = std::fs::read_dir(&dir).expect("the folder").filter_map(Result::ok).collect();
        assert_eq!(left.len(), 1);

        // Where the new file cannot even be written, the error comes back.
        let missing = dir.join("no such folder").join("settings.json");
        assert!(replace_file(&missing, b"x").is_err());

        // Where it can be written but not moved into place (a folder stands
        // there), the error comes back and the new file is taken away again.
        let taken = dir.join("taken");
        std::fs::create_dir(&taken).expect("a folder in the way");
        assert!(replace_file(&taken, b"x").is_err());
        assert!(taken.is_dir());
        assert!(!dir.join("taken.new").exists());

        std::fs::remove_dir_all(&dir).expect("the folder can be removed");
    }

    /// Windows refuses to move a file over one that is marked read-only.
    #[cfg(windows)]
    #[test]
    fn a_save_that_fails_leaves_the_old_settings_whole() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|since| since.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("siphon-test-{}-readonly-{nanos}", std::process::id()));
        std::fs::create_dir(&dir).expect("a fresh folder");
        let file = dir.join("settings.json");
        replace_file(&file, b"the old settings").expect("a first save");

        let mut permissions = std::fs::metadata(&file).expect("the file").permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(&file, permissions.clone()).expect("marked read-only");
        assert!(replace_file(&file, b"new ones").is_err());
        assert_eq!(std::fs::read(&file).expect("the file"), b"the old settings");
        let left: Vec<_> = std::fs::read_dir(&dir).expect("the folder").filter_map(Result::ok).collect();
        assert_eq!(left.len(), 1);

        // Writable again, the same save goes through.
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        std::fs::set_permissions(&file, permissions).expect("writable again");
        replace_file(&file, b"new ones").expect("a save that works");
        assert_eq!(std::fs::read(&file).expect("the file"), b"new ones");
        std::fs::remove_dir_all(&dir).expect("the folder can be removed");
    }
}
