//! The helper programs: first-run download of yt-dlp, ffmpeg and Deno,
//! and keeping all three up to date.
//!
//! Every file comes from the project's official GitHub release and is
//! checked against the SHA-256 checksum published next to it.

use crate::{AppState, net, paths::AppPaths, proc, ytdlp};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter, State};
use tokio::io::AsyncWriteExt;

const YTDLP_URL: &str = "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp.exe";
const YTDLP_SUMS: &str = "https://github.com/yt-dlp/yt-dlp/releases/latest/download/SHA2-256SUMS";

const FFMPEG_ZIP: &str = "ffmpeg-master-latest-win64-gpl.zip";
const FFMPEG_URL: &str = "https://github.com/yt-dlp/FFmpeg-Builds/releases/download/latest/ffmpeg-master-latest-win64-gpl.zip";
const FFMPEG_SUMS: &str =
    "https://github.com/yt-dlp/FFmpeg-Builds/releases/download/latest/checksums.sha256";

const DENO_ZIP: &str = "deno-x86_64-pc-windows-msvc.zip";
const DENO_URL: &str =
    "https://github.com/denoland/deno/releases/latest/download/deno-x86_64-pc-windows-msvc.zip";
const DENO_SUMS: &str = "https://github.com/denoland/deno/releases/latest/download/deno-x86_64-pc-windows-msvc.zip.sha256sum";
/// Redirects to the newest release, whose address ends in its version number.
const DENO_LATEST: &str = "https://github.com/denoland/deno/releases/latest";

/// ffmpeg's builds are republished every day with tiny changes, and each is
/// a large download. On launch it is only refreshed once it is this old;
/// the button in settings checks straight away.
const FFMPEG_MAX_AGE: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// A half-fetched tool is cleared away once it has lain untouched this
/// long. Anything newer may belong to a second copy of the app that is
/// setting itself up at this moment.
const LEFTOVER_AGE: Duration = Duration::from_secs(60 * 60);
/// How long a tool gets to say its version, and yt-dlp to update itself.
const VERSION_LIMIT: Duration = Duration::from_secs(30);
/// Nothing waits for the update, and yt-dlp gives up on a silent connection
/// by itself, so a slow line gets all the time it needs.
const UPDATE_LIMIT: Duration = Duration::from_secs(20 * 60);

/// The yt-dlp that is updating itself at this moment.
static UPDATING: Mutex<Option<u32>> = Mutex::new(None);

fn set_updating(pid: Option<u32>) {
    if let Ok(mut updating) = UPDATING.lock() {
        *updating = pid;
    }
}

/// Stop that update, for the uninstaller: a program that is running cannot
/// be deleted. Closing the window leaves it alone, so that it can finish.
pub fn stop_update() {
    let pid = UPDATING.lock().ok().and_then(|updating| *updating);
    if let Some(pid) = pid {
        proc::kill_tree_blocking(pid);
    }
}

/// Progress shown in the footer while tools are being set up.
#[derive(Clone, Serialize)]
struct SetupEvent {
    message: String,
    percent: Option<f64>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolsInfo {
    ytdlp: String,
    ffmpeg: String,
    deno: String,
    /// What the update check changed, or why it could not finish.
    notes: Vec<String>,
}

/// What we remember about the installed ffmpeg, which has no usable
/// version number of its own. Stored next to the programs.
#[derive(Default, Serialize, Deserialize)]
struct FfmpegRecord {
    sha256: String,
    installed_at: u64,
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn report(app: &AppHandle, message: impl Into<String>, percent: Option<f64>) {
    let _ = app.emit(
        "setup",
        SetupEvent {
            message: message.into(),
            percent,
        },
    );
}

fn http_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .user_agent("siphon-app")
        .connect_timeout(Duration::from_secs(20))
        // For each piece, not for the whole file: a slow download may take
        // its time, one that has gone silent may not.
        .read_timeout(Duration::from_secs(30))
        .build()
        .map_err(err)
}

/// Delete what an earlier run left in the tools folder when it was closed
/// in the middle of fetching a tool: files ending in ".download" or ".tmp".
/// Tidying up must never keep the app from starting, so anything that
/// cannot be read or removed is passed over.
fn remove_leftovers(bin: &Path) {
    // On the very first run the folder is not there yet.
    let Ok(entries) = std::fs::read_dir(bin) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !(name.ends_with(".download") || name.ends_with(".tmp")) {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let old = meta
            .modified()
            .ok()
            .and_then(|at| at.elapsed().ok())
            .is_some_and(|age| age > LEFTOVER_AGE);
        if meta.is_file() && old {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Download `url` to `dest`, returning the file's SHA-256 as lowercase hex.
async fn download(
    client: &reqwest::Client,
    app: &AppHandle,
    label: &str,
    url: &str,
    dest: &Path,
) -> Result<String, String> {
    let resp = client
        .get(url)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("Could not download {label}: {e}"))?;
    let total = resp.content_length();
    let mut stream = resp.bytes_stream();
    let mut file = tokio::fs::File::create(dest).await.map_err(err)?;
    let mut hasher = Sha256::new();
    let mut done: u64 = 0;
    let mut last = Instant::now();

    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| format!("Download of {label} was interrupted: {e}"))?;
        hasher.update(&chunk);
        file.write_all(&chunk).await.map_err(err)?;
        done += chunk.len() as u64;
        if last.elapsed() >= Duration::from_millis(150) {
            last = Instant::now();
            let percent = total.map(|t| done as f64 / t as f64 * 100.0);
            report(app, format!("downloading {label}"), percent);
        }
    }
    file.flush().await.map_err(err)?;
    Ok(hasher.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Find the SHA-256 for `file_name` in a published checksum file.
/// Handles "hash  name" lists as well as single-file checksum files
/// (including ones saved as UTF-16 by Windows tools).
fn find_hash(raw: &[u8], file_name: &str) -> Option<String> {
    let bytes: Vec<u8> = raw.iter().copied().filter(|b| *b != 0).collect();
    let text = String::from_utf8_lossy(&bytes);
    let hex_token = |line: &str| {
        line.split(|c: char| !c.is_ascii_hexdigit())
            .find(|t| t.len() == 64)
            .map(|t| t.to_ascii_lowercase())
    };
    let named: Vec<&str> = text.lines().filter(|l| l.contains(file_name)).collect();
    if let Some(hash) = named.iter().find_map(|l| hex_token(l)) {
        return Some(hash);
    }
    // A checksum file for a single download may not repeat the name on the hash line.
    let all: Vec<String> = text.lines().filter_map(hex_token).collect();
    if all.len() == 1 { all.into_iter().next() } else { None }
}

/// The checksum the publisher lists for a file.
async fn published_hash(
    client: &reqwest::Client,
    label: &str,
    sums_url: &str,
    sums_name: &str,
) -> Result<String, String> {
    let sums = client
        .get(sums_url)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("Could not fetch the checksum for {label}: {e}"))?
        .bytes()
        .await
        .map_err(err)?;
    find_hash(&sums, sums_name).ok_or_else(|| format!("No published checksum found for {label}"))
}

/// Download a file and make sure it matches its published checksum.
/// Returns that checksum.
async fn download_verified(
    client: &reqwest::Client,
    app: &AppHandle,
    label: &str,
    url: &str,
    sums_url: &str,
    sums_name: &str,
    dest: &Path,
) -> Result<String, String> {
    let verified = async {
        let actual = download(client, app, label, url, dest).await?;
        report(app, format!("verifying {label}"), None);
        let expected = published_hash(client, label, sums_url, sums_name).await?;
        if actual != expected {
            return Err(format!(
                "{label} failed its checksum check, so it was not installed. Try again."
            ));
        }
        Ok(actual)
    }
    .await;
    if verified.is_err() {
        // Whatever went wrong, a half-fetched or unchecked file is not left lying around.
        let _ = tokio::fs::remove_file(dest).await;
    }
    verified
}

/// Give a freshly unpacked program its name. Windows does not let a program
/// that is running be replaced, but does let it be renamed, so one that is
/// in use steps aside; `remove_leftovers` clears it away on a later start.
fn put_in_place(new: &Path, target: &Path) -> std::io::Result<()> {
    if std::fs::rename(new, target).is_ok() {
        return Ok(());
    }
    let mut aside = target.as_os_str().to_os_string();
    aside.push(format!(".old-{}.tmp", now()));
    let aside = PathBuf::from(aside);
    std::fs::rename(target, &aside)?;
    std::fs::rename(new, target).inspect_err(|_| {
        let _ = std::fs::rename(&aside, target);
    })
}

/// Pull the named programs out of a zip archive into `out_dir`,
/// replacing any older copies.
fn extract(zip_path: &Path, wanted: &[&str], out_dir: &Path) -> Result<(), String> {
    let file = std::fs::File::open(zip_path).map_err(err)?;
    let mut archive = zip::ZipArchive::new(file).map_err(err)?;
    let mut found = 0;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(err)?;
        let name = entry.name().rsplit('/').next().unwrap_or("").to_string();
        if entry.is_file() && wanted.contains(&name.as_str()) {
            let tmp = out_dir.join(format!("{name}.tmp"));
            let unpacked = std::fs::File::create(&tmp)
                // The file is closed again before it is renamed.
                .and_then(|mut out| std::io::copy(&mut entry, &mut out))
                .and_then(|_| put_in_place(&tmp, &out_dir.join(&name)));
            if let Err(e) = unpacked {
                let _ = std::fs::remove_file(&tmp);
                return Err(err(e));
            }
            found += 1;
        }
    }
    if found == wanted.len() {
        Ok(())
    } else {
        Err("The downloaded archive did not contain the expected files".into())
    }
}

/// Download, verify and unpack a zipped tool. Returns the zip's checksum.
async fn install_zip(
    client: &reqwest::Client,
    app: &AppHandle,
    paths: &AppPaths,
    label: &str,
    url: &str,
    sums_url: &str,
    zip_name: &str,
    wanted: &'static [&'static str],
) -> Result<String, String> {
    let zip_path = paths.bin.join(format!("{zip_name}.download"));
    let hash = download_verified(client, app, label, url, sums_url, zip_name, &zip_path).await?;
    report(app, format!("unpacking {label}"), None);
    let (zip, out) = (zip_path.clone(), paths.bin.clone());
    let result = tauri::async_runtime::spawn_blocking(move || extract(&zip, wanted, &out)).await;
    // The archive has served its purpose, however the unpacking went.
    let _ = tokio::fs::remove_file(&zip_path).await;
    result.map_err(err)?.map(|_| hash)
}

async fn install_deno(client: &reqwest::Client, app: &AppHandle, paths: &AppPaths) -> Result<(), String> {
    install_zip(client, app, paths, "deno", DENO_URL, DENO_SUMS, DENO_ZIP, &["deno.exe"])
        .await
        .map(|_| ())
}

async fn install_ffmpeg(client: &reqwest::Client, app: &AppHandle, paths: &AppPaths) -> Result<(), String> {
    let sha256 = install_zip(
        client,
        app,
        paths,
        "ffmpeg",
        FFMPEG_URL,
        FFMPEG_SUMS,
        FFMPEG_ZIP,
        &["ffmpeg.exe", "ffprobe.exe"],
    )
    .await?;
    let record = FfmpegRecord { sha256, installed_at: now() };
    let json = serde_json::to_vec(&record).map_err(err)?;
    tokio::fs::write(paths.bin.join("ffmpeg.json"), json).await.map_err(err)
}

/// First run: fetch whatever is not there yet.
async fn install_missing(app: &AppHandle, paths: &AppPaths) -> Result<(), String> {
    let need_ytdlp = !paths.ytdlp().exists();
    let need_ffmpeg = !paths.ffmpeg().exists() || !paths.ffprobe().exists();
    let need_deno = !paths.deno().exists();
    if !(need_ytdlp || need_ffmpeg || need_deno) {
        return Ok(());
    }

    tokio::fs::create_dir_all(&paths.bin).await.map_err(err)?;
    let client = http_client()?;
    if need_ytdlp {
        let tmp = paths.bin.join("yt-dlp.exe.download");
        download_verified(&client, app, "yt-dlp", YTDLP_URL, YTDLP_SUMS, "yt-dlp.exe", &tmp)
            .await?;
        if let Err(e) = tokio::fs::rename(&tmp, paths.ytdlp()).await {
            let _ = tokio::fs::remove_file(&tmp).await;
            return Err(err(e));
        }
    }
    if need_deno {
        install_deno(&client, app, paths).await?;
    }
    if need_ffmpeg {
        install_ffmpeg(&client, app, paths).await?;
    }
    Ok(())
}

/// First line of a program's version output.
async fn version_line(paths: &AppPaths, program: &Path, flag: &str) -> String {
    // Deno is told where its own folder is even for this, so that it never
    // makes one in the user's profile.
    let mut cmd = proc::hidden(program);
    cmd.env("DENO_DIR", paths.deno_cache()).arg(flag);
    match proc::output_with_timeout(cmd, VERSION_LIMIT).await {
        Ok(out) => String::from_utf8_lossy(&out.stdout).lines().next().unwrap_or("").trim().to_string(),
        Err(_) => String::new(),
    }
}

async fn ytdlp_version(paths: &AppPaths) -> String {
    version_line(paths, &paths.ytdlp(), "--version").await
}

/// "deno 2.5.4 (stable, ...)" -> "2.5.4"
async fn deno_version(paths: &AppPaths) -> String {
    let line = version_line(paths, &paths.deno(), "--version").await;
    line.split_whitespace().nth(1).unwrap_or("").to_string()
}

/// "ffmpeg version N-121700-gabc123-20261113 Copyright..." -> "2026-11-13 build".
/// Falls back to the raw version text for builds named differently.
async fn ffmpeg_version(paths: &AppPaths) -> String {
    let line = version_line(paths, &paths.ffmpeg(), "-version").await;
    let raw = line.split_whitespace().nth(2).unwrap_or("").to_string();
    match raw.rsplit('-').next() {
        Some(d) if d.len() == 8 && d.chars().all(|c| c.is_ascii_digit()) => {
            format!("{}-{}-{} build", &d[0..4], &d[4..6], &d[6..8])
        }
        _ => raw,
    }
}

/// yt-dlp updates itself.
async fn update_ytdlp(app: &AppHandle, paths: &AppPaths, notes: &mut Vec<String>) {
    report(app, "checking yt-dlp", None);
    let before = ytdlp_version(paths).await;
    let mut cmd = proc::hidden(paths.ytdlp());
    cmd.arg("--cache-dir").arg(paths.ytdlp_cache());
    if net::ipv4_works(YTDLP_URL).await {
        cmd.arg("--force-ipv4");
    }
    cmd.arg("-U");
    let outcome =
        proc::output_until(cmd, UPDATE_LIMIT, std::future::pending::<()>(), |pid| set_updating(Some(pid))).await;
    set_updating(None);
    let failure = match outcome {
        Ok(out) if out.status.success() => None,
        Ok(out) => Some(ytdlp::clean_error(&String::from_utf8_lossy(&out.stderr))),
        Err(proc::RunError::Start(e)) => Some(e.to_string()),
        Err(_) => Some("the update check timed out".into()),
    };
    let after = ytdlp_version(paths).await;
    if after != before && !after.is_empty() {
        notes.push(format!("yt-dlp updated to {after}"));
    } else if let Some(reason) = failure {
        notes.push(format!("yt-dlp: {reason}"));
    }
}

/// Deno: compare with the newest release and replace if different.
async fn update_deno(app: &AppHandle, paths: &AppPaths, notes: &mut Vec<String>) {
    report(app, "checking deno", None);
    let result: Result<Option<String>, String> = async {
        let client = http_client()?;
        let resp = client.get(DENO_LATEST).send().await.map_err(err)?;
        let latest = resp
            .url()
            .path_segments()
            .and_then(|mut s| s.next_back())
            .unwrap_or("")
            .trim_start_matches('v')
            .to_string();
        let looks_like_version = latest.split('.').count() >= 3
            && latest.chars().all(|c| c.is_ascii_digit() || c == '.');
        if !looks_like_version {
            return Err("could not read the latest version".into());
        }
        if latest == deno_version(paths).await {
            return Ok(None);
        }
        install_deno(&client, app, paths).await?;
        Ok(Some(latest))
    }
    .await;
    match result {
        Ok(Some(version)) => notes.push(format!("deno updated to {version}")),
        Ok(None) => {}
        Err(e) => notes.push(format!("deno: {e}")),
    }
}

/// ffmpeg: replace when the published build differs from the installed
/// one. Unless `force` is set, a recent install is left alone.
async fn update_ffmpeg(app: &AppHandle, paths: &AppPaths, force: bool, notes: &mut Vec<String>) {
    let record_path = paths.bin.join("ffmpeg.json");
    let mut record: FfmpegRecord = std::fs::read(&record_path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    if record.installed_at == 0 {
        // Installed before this record existed: go by the file's date.
        record.installed_at = std::fs::metadata(paths.ffmpeg())
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
    }
    let age = Duration::from_secs(now().saturating_sub(record.installed_at));
    if !force && age < FFMPEG_MAX_AGE {
        return;
    }

    report(app, "checking ffmpeg", None);
    let result: Result<bool, String> = async {
        let client = http_client()?;
        let published = published_hash(&client, "ffmpeg", FFMPEG_SUMS, FFMPEG_ZIP).await?;
        if published == record.sha256 {
            return Ok(false);
        }
        install_ffmpeg(&client, app, paths).await?;
        Ok(true)
    }
    .await;
    match result {
        Ok(true) => notes.push(format!("ffmpeg updated to {}", ffmpeg_version(paths).await)),
        Ok(false) => {}
        Err(e) => notes.push(format!("ffmpeg: {e}")),
    }
}

async fn update_all(app: &AppHandle, paths: &AppPaths, force: bool) -> Vec<String> {
    let mut notes = Vec::new();
    update_ytdlp(app, paths, &mut notes).await;
    update_deno(app, paths, &mut notes).await;
    update_ffmpeg(app, paths, force, &mut notes).await;
    notes
}

async fn tools_info(paths: &AppPaths, notes: Vec<String>) -> Result<ToolsInfo, String> {
    let ytdlp = ytdlp_version(paths).await;
    if ytdlp.is_empty() {
        return Err("yt-dlp could not be started".into());
    }
    Ok(ToolsInfo {
        ytdlp,
        ffmpeg: ffmpeg_version(paths).await,
        deno: deno_version(paths).await,
        notes,
    })
}

/// Whether all the tools are there. When they are, links can be read and
/// downloaded at once, while the check for newer versions still runs.
#[tauri::command]
pub fn tools_present(state: State<'_, AppState>) -> bool {
    let paths = &state.paths;
    [paths.ytdlp(), paths.deno(), paths.ffmpeg(), paths.ffprobe()].iter().all(|tool| tool.is_file())
}

/// Called once when the window opens: install anything missing, then
/// update the tools. A failed update is not fatal: the app carries on with
/// the versions it already has.
#[tauri::command]
pub async fn init_tools(app: AppHandle, state: State<'_, AppState>) -> Result<ToolsInfo, String> {
    // Only one setup may run at a time (the window can ask twice on reload).
    let _guard = state.setup_lock.lock().await;
    remove_leftovers(&state.paths.bin);
    install_missing(&app, &state.paths).await?;
    let notes = update_all(&app, &state.paths, false).await;
    tools_info(&state.paths, notes).await
}

/// The "check for updates" button in settings.
#[tauri::command]
pub async fn check_updates(app: AppHandle, state: State<'_, AppState>) -> Result<ToolsInfo, String> {
    if !state.jobs.is_empty() {
        return Err("Stop or finish the running downloads first".into());
    }
    let _guard = state.setup_lock.lock().await;
    let notes = update_all(&app, &state.paths, true).await;
    tools_info(&state.paths, notes).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_program_takes_the_place_of_one_that_is_running() {
        let dir = std::env::temp_dir().join(format!("siphon-test-{}-swap-{}", std::process::id(), now()));
        std::fs::create_dir(&dir).expect("a fresh folder");
        let (target, new) = (dir.join("tool.exe"), dir.join("tool.exe.tmp"));
        let ping = Path::new(&std::env::var("SystemRoot").expect("Windows")).join("System32").join("PING.EXE");
        std::fs::copy(ping, &target).expect("a program to run");
        let mut running = proc::hidden_blocking(&target).args(["-n", "30", "127.0.0.1"]).spawn().expect("it starts");
        std::fs::write(&new, b"the new one").expect("the new file");

        put_in_place(&new, &target).expect("replaced while running");
        assert_eq!(std::fs::read(&target).expect("the target"), b"the new one");
        assert!(!new.exists());

        let _ = running.kill();
        let _ = running.wait();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_old_leftovers_are_removed() {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("siphon-test-{}-tools-{nanos}", std::process::id()));
        std::fs::create_dir(&dir).expect("a fresh folder");

        let two_hours_ago = SystemTime::now() - Duration::from_secs(2 * 60 * 60);
        let make = |name: &str, old: bool| {
            let file = std::fs::File::create(dir.join(name)).expect("a file");
            if old {
                file.set_modified(two_hours_ago).expect("a date in the past");
            }
        };
        // Left behind by a run that was closed part-way.
        make("yt-dlp.exe.download", true);
        make("ffmpeg.exe.tmp", true);
        // Still being written, perhaps by a second copy of the app.
        make("deno-x86_64-pc-windows-msvc.zip.download", false);
        make("deno.exe.tmp", false);
        // Old, but not leftovers.
        make("yt-dlp.exe", true);
        make("ffmpeg.json", true);
        make("download", true);
        make("notes.tmp.txt", true);
        std::fs::create_dir(dir.join("folder.tmp")).expect("a folder");

        remove_leftovers(&dir);

        let mut names: Vec<String> = std::fs::read_dir(&dir)
            .expect("the folder can be read")
            .map(|entry| entry.expect("an entry").file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(
            names,
            [
                "deno-x86_64-pc-windows-msvc.zip.download",
                "deno.exe.tmp",
                "download",
                "ffmpeg.json",
                "folder.tmp",
                "notes.tmp.txt",
                "yt-dlp.exe",
            ]
        );

        // The folder does not exist before the first install.
        remove_leftovers(&dir.join("not-there"));
        std::fs::remove_dir_all(&dir).expect("the folder can be removed");
    }
}
