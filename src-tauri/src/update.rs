//! A new version of Siphon itself: looking for one on the project's
//! releases page, and installing it when the user says so.
//!
//! The release files are built and signed on GitHub. The app only installs
//! a file whose signature fits the public key in tauri.conf.json, and only
//! the version that signature was made for.

use crate::AppState;
use serde::Serialize;
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_updater::{Error, Update, UpdaterExt};

/// How long the releases page gets to answer the question "is there a newer version?".
const CHECK_TIMEOUT: Duration = Duration::from_secs(20);

/// How long fetching the installer may take. It is a few megabytes, so this
/// only ends a download that has stalled.
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(15 * 60);

/// Debug builds only: an address to ask instead of the releases page, so
/// that an update can be rehearsed against a server on this computer.
const TEST_ENDPOINT_VAR: &str = "SIPHON_UPDATE_URL";

/// The newer version found by the last check, kept until it is installed.
#[derive(Default)]
pub struct PendingUpdate(Mutex<Option<Update>>);

/// What the window is told about a newer version.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppUpdate {
    version: String,
    current_version: String,
    /// The release notes as written on GitHub; None when there are none.
    notes: Option<String>,
}

/// Progress of an update, shown in the footer.
#[derive(Clone, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
enum UpdateEvent {
    Progress { downloaded: u64, total: Option<u64> },
    Installing,
}

/// Release notes with nothing in them count as no notes.
fn notes_of(body: Option<&str>) -> Option<String> {
    let text = body?.trim();
    (!text.is_empty()).then(|| text.to_string())
}

/// An updater error in words a user can act on.
fn explain(e: Error) -> String {
    match e {
        // The releases page has no version yet, or GitHub answered with an error page.
        Error::ReleaseNotFound => "no published version was found".into(),
        Error::Reqwest(e) if e.is_timeout() => "GitHub did not answer in time".into(),
        Error::Reqwest(e) if e.is_connect() => "no connection to GitHub".into(),
        Error::Network(_) | Error::Reqwest(_) => "GitHub could not be reached".into(),
        Error::Minisign(_) | Error::SignedVersionMismatch { .. } | Error::MissingSignedVersion => {
            "the downloaded update is not signed by Siphon's releases, so it was not installed".into()
        }
        other => other.to_string(),
    }
}

fn test_endpoint() -> Option<tauri::Url> {
    if !cfg!(debug_assertions) {
        return None;
    }
    std::env::var(TEST_ENDPOINT_VAR).ok()?.parse().ok()
}

#[tauri::command]
pub fn app_version(app: AppHandle) -> String {
    app.package_info().version.to_string()
}

/// Ask the releases page whether a newer Siphon exists. Nothing is
/// downloaded or installed here.
#[tauri::command]
pub async fn check_app_update(
    app: AppHandle,
    pending: State<'_, PendingUpdate>,
) -> Result<Option<AppUpdate>, String> {
    let mut builder = app.updater_builder().timeout(CHECK_TIMEOUT);
    if let Some(url) = test_endpoint() {
        builder = builder.endpoints(vec![url]).map_err(explain)?;
    }
    // Installing ends the app on the spot, without the window's closing
    // event, so helper programs still running are stopped here.
    let handle = app.clone();
    let updater = builder
        .on_before_exit(move || {
            let state = handle.state::<AppState>();
            state.jobs.kill_all();
            state.lookups.kill_all();
        })
        .build()
        .map_err(explain)?;

    let found = updater.check().await.map_err(explain)?;
    let answer = found.as_ref().map(|update| AppUpdate {
        version: update.version.clone(),
        current_version: update.current_version.clone(),
        notes: notes_of(update.body.as_deref()),
    });
    *pending.0.lock().unwrap() = found;
    Ok(answer)
}

/// Fetch the version found by the last check, verify its signature and
/// install it. On Windows the app ends as soon as the installer starts; the
/// installer opens the new version when it is done.
#[tauri::command]
pub async fn install_app_update(
    app: AppHandle,
    state: State<'_, AppState>,
    pending: State<'_, PendingUpdate>,
) -> Result<(), String> {
    if crate::paths::portable_data().is_some() {
        // The installer would put a second Siphon next to this one.
        return Err("This copy is replaced by hand. Get the new ZIP from the releases page.".into());
    }
    // The window keeps the button off while downloads run; this is the
    // same rule for anything that gets past the window.
    if !state.jobs.is_empty() {
        return Err("A download is still running. Let it finish or stop it, then update.".into());
    }
    let Some(mut update) = pending.0.lock().unwrap().take() else {
        return Err("There is no update waiting. Check for updates first.".into());
    };
    update.timeout = Some(DOWNLOAD_TIMEOUT);

    let mut downloaded: u64 = 0;
    let mut last_percent: Option<u64> = None;
    let progress = app.clone();
    let installing = app.clone();
    let result = update
        .download_and_install(
            move |chunk, total| {
                downloaded += chunk as u64;
                // One event for each whole percent is plenty for a line of text.
                let percent = total.filter(|t| *t > 0).map(|t| downloaded * 100 / t);
                if percent.is_none() || percent != last_percent {
                    last_percent = percent;
                    let _ = progress.emit("app-update", UpdateEvent::Progress { downloaded, total });
                }
            },
            move || {
                let _ = installing.emit("app-update", UpdateEvent::Installing);
            },
        )
        .await;

    match result {
        // Only reached where installing does not end the app by itself.
        Ok(()) => app.restart(),
        Err(e) => {
            // The same version can be tried again without asking GitHub first.
            *pending.0.lock().unwrap() = Some(update);
            Err(explain(e))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_release_notes_are_no_notes() {
        assert_eq!(notes_of(None), None);
        assert_eq!(notes_of(Some("")), None);
        assert_eq!(notes_of(Some("  \r\n ")), None);
        assert_eq!(notes_of(Some("\n- Faster lists\n")), Some("- Faster lists".into()));
    }

    #[test]
    fn errors_are_put_in_plain_words() {
        assert_eq!(explain(Error::ReleaseNotFound), "no published version was found");
        assert_eq!(explain(Error::Network("boom".into())), "GitHub could not be reached");
        let unsigned = explain(Error::MissingSignedVersion);
        assert!(unsigned.contains("not signed"), "{unsigned}");
        let wrong = explain(Error::SignedVersionMismatch {
            signed: "0.3.0".into(),
            announced: "9.9.9".into(),
        });
        assert!(wrong.contains("was not installed"), "{wrong}");
    }

    #[test]
    fn the_window_gets_the_names_it_expects() {
        let update = AppUpdate {
            version: "0.3.1".into(),
            current_version: "0.3.0".into(),
            notes: None,
        };
        assert_eq!(
            serde_json::to_value(&update).unwrap(),
            serde_json::json!({ "version": "0.3.1", "currentVersion": "0.3.0", "notes": null })
        );
        assert_eq!(
            serde_json::to_value(UpdateEvent::Progress { downloaded: 5, total: Some(10) }).unwrap(),
            serde_json::json!({ "type": "progress", "downloaded": 5, "total": 10 })
        );
        assert_eq!(
            serde_json::to_value(UpdateEvent::Installing).unwrap(),
            serde_json::json!({ "type": "installing" })
        );
    }
}
