//! Running a download: start yt-dlp, translate its output into progress
//! events for the window, and allow it to be stopped.
//!
//! Each download works in its own hidden folder inside the download
//! folder, and only the finished file is moved out of it. That keeps
//! half-finished pieces out of sight, and means one download's temporary
//! files can never overwrite or delete a file from another.
//!
//! Stopping never deletes the partial file, so starting the same link
//! again continues where it left off. Only taking a download off the list
//! does (`discard_partials`).

// WORK_FOLDER is the hidden folder, inside the download folder, that holds work in progress.
use crate::leftovers::{self, WORK_FOLDER};
use crate::settings;
use crate::ytdlp::{self, MP4_AUDIO, MP4_VIDEO, WEBM_AUDIO, WEBM_VIDEO};
use crate::{AppState, proc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};

/// File name pattern: "Title [id] 1080p.ext", with the title capped so paths
/// stay valid. Including the resolution lets the same video be kept in two
/// qualities; audio-only downloads have no resolution and omit it.
const OUTPUT_TEMPLATE: &str = "%(title).150B [%(id)s]%(height& {}p|)s.%(ext)s";
/// Thumbnails are saved as "Title [id].jpg".
const THUMBNAIL_TEMPLATE: &str = "%(title).150B [%(id)s].%(ext)s";

const PROGRESS_TEMPLATE: &str = "download:PRG|%(progress.downloaded_bytes)s|%(progress.total_bytes)s|%(progress.total_bytes_estimate)s|%(progress.speed)s|%(progress.eta)s|%(info.vcodec)s|%(info.acodec)s";
const POSTPROCESS_TEMPLATE: &str = "postprocess:PP|%(progress.status)s|%(progress.postprocessor)s";
const DONE_TEMPLATE: &str = "after_move:DONE|%(filepath)s";
const THUMBNAIL_DONE_TEMPLATE: &str = "after_video:DONE|%(thumbnails.-1.filepath)s";

/// The window takes this as "try again shortly": a download that was just
/// stopped needs a moment to let go of its files.
const ALREADY_RUNNING: &str = "This download is already running";

/// Free space kept in reserve on top of the estimate.
const DISK_MARGIN: u64 = 500 * 1024 * 1024;

/// How often, and how far apart, deleting partial data is tried. A download
/// that was just stopped needs a moment to let go of its files.
const DISCARD_TRIES: u32 = 20;

/// The same for moving a finished file: a virus scanner likes to look at a
/// new file first.
const MOVE_TRIES: u32 = 20;
const MOVE_PAUSE: Duration = Duration::from_millis(500);
const DISCARD_PAUSE: Duration = Duration::from_millis(500);

struct Job {
    pid: u32,
    cancelled: bool,
    /// Its working folder, which no other download may use meanwhile.
    work: PathBuf,
}

/// Downloads that are currently running, by id.
#[derive(Default)]
pub struct Jobs(Mutex<HashMap<String, Job>>);

impl Jobs {
    /// Stop everything; used when the window closes.
    pub fn kill_all(&self) {
        let jobs = self.0.lock().unwrap();
        for job in jobs.values() {
            proc::kill_tree_blocking(job.pid);
        }
    }

    /// Put a download on the list, unless it or another one with the same
    /// working folder is there already.
    fn add(&self, id: String, job: Job) -> bool {
        let mut jobs = self.0.lock().unwrap();
        if jobs.contains_key(&id) || jobs.values().any(|other| other.work == job.work) {
            return false;
        }
        jobs.insert(id, job);
        true
    }

    pub fn is_empty(&self) -> bool {
        self.0.lock().unwrap().is_empty()
    }

    /// Put a working folder out of reach of any download by giving it
    /// another name. None when a download is using it.
    fn set_aside(&self, work: &Path) -> Option<PathBuf> {
        let jobs = self.0.lock().unwrap();
        if jobs.values().any(|job| job.work == work) {
            return None;
        }
        let aside = work.with_extension("gone");
        // Left over from a time it could not be deleted whole.
        let _ = std::fs::remove_dir_all(&aside);
        std::fs::rename(work, &aside).ok()?;
        Some(aside)
    }
}

#[derive(Clone, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
enum DownloadEvent {
    Progress {
        id: String,
        /// "video", "audio" or "download" (a single file with both).
        stage: &'static str,
        downloaded: Option<f64>,
        total: Option<f64>,
        speed: Option<f64>,
        eta: Option<f64>,
    },
    /// A step after downloading: "merging", "converting", "adding cover", "finishing".
    Stage { id: String, stage: &'static str },
    Finished {
        id: String,
        ok: bool,
        cancelled: bool,
        path: Option<String>,
        /// Size of the finished file.
        bytes: Option<u64>,
        error: Option<String>,
    },
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StartInfo {
    /// False when the size was unknown, so free space could not be verified.
    disk_checked: bool,
}

fn gb(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / 1024.0 / 1024.0 / 1024.0)
}

/// Refuse to start when the drive clearly cannot hold the download.
/// Merging needs the separate parts and the finished file side by side,
/// so the requirement is twice the estimated size plus a margin.
fn check_disk(dir: &PathBuf, approx_bytes: Option<u64>) -> Result<bool, String> {
    let Some(size) = approx_bytes else {
        return Ok(false);
    };
    let Ok(free) = fs4::available_space(dir) else {
        return Ok(false);
    };
    let needed = size.saturating_mul(2).saturating_add(DISK_MARGIN);
    if free < needed {
        return Err(format!(
            "Not enough disk space: about {} needed, {} free",
            gb(needed),
            gb(free)
        ));
    }
    Ok(true)
}

/// What kind of file a download produces.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Video,
    Audio,
    Thumbnail,
}

fn kind_of(quality: &str, format: &str) -> Result<Kind, String> {
    let kind = match quality {
        "thumbnail" => Kind::Thumbnail,
        "audio" => Kind::Audio,
        q if settings::is_valid_quality(q) && q != "mp3" => Kind::Video,
        _ => return Err("Unknown quality".into()),
    };
    let allowed: &[&str] = match kind {
        Kind::Video => &settings::VIDEO_FORMATS,
        Kind::Audio => &settings::AUDIO_FORMATS,
        Kind::Thumbnail => &["jpg"],
    };
    if allowed.contains(&format) {
        Ok(kind)
    } else {
        Err("That format doesn't go with that quality".into())
    }
}

/// Only the title is written into the file: no channel, date, description
/// or chapters.
fn metadata_args() -> Vec<String> {
    let mut args: Vec<String> = ["--embed-metadata", "--no-embed-chapters", "--no-embed-info-json"]
        .map(String::from)
        .to_vec();
    for field in [
        "date", "description", "synopsis", "purl", "comment", "artist", "album_artist", "genre",
    ] {
        args.push("--parse-metadata".into());
        args.push(format!(":(?P<meta_{field}>)"));
    }
    args
}

fn cover_args() -> Vec<String> {
    ["--embed-thumbnail", "--convert-thumbnails", "jpg"].map(String::from).to_vec()
}

/// The name of the working folder for one download. It is derived from what
/// is being downloaded, so resuming the same link finds its partial files again.
fn work_key(url: &str, quality: &str, format: &str, cover: bool) -> String {
    let digest = Sha256::digest(format!("{url}|{quality}|{format}|{cover}"));
    digest.iter().take(8).map(|b| format!("{b:02x}")).collect()
}

fn work_dir(dir: &Path, url: &str, quality: &str, format: &str, cover: bool) -> PathBuf {
    dir.join(WORK_FOLDER).join(work_key(url, quality, format, cover))
}

/// Create the working folder, hiding its parent from normal folder views.
fn prepare_work_dir(work: &Path) -> std::io::Result<()> {
    let parent_is_new = work.parent().is_some_and(|p| !p.exists());
    std::fs::create_dir_all(work)?;
    if let (true, Some(parent)) = (parent_is_new, work.parent()) {
        let _ = proc::hidden_blocking("attrib").arg("+h").arg(parent).status();
    }
    Ok(())
}

/// Move the finished file into the download folder. An existing file of
/// the same name is never replaced: the new one becomes "name (2).ext".
fn move_to_downloads(file: &Path, dir: &Path) -> std::io::Result<PathBuf> {
    let stem = file.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let ext = file.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    let mut dest = dir.join(format!("{stem}{ext}"));
    let mut n = 2;
    while dest.exists() {
        dest = dir.join(format!("{stem} ({n}){ext}"));
        n += 1;
    }
    std::fs::rename(file, &dest)?;
    Ok(dest)
}

/// Remove the working folders once they are empty.
fn tidy_work_dir(work: &Path) {
    if std::fs::remove_dir(work).is_ok() {
        if let Some(parent) = work.parent() {
            let _ = std::fs::remove_dir(parent);
        }
    }
}

/// The yt-dlp options that pick streams and the output format. Video is
/// never re-encoded: only streams that already fit the chosen format are
/// considered, and yt-dlp reports an error if there are none.
fn selection_args(kind: Kind, quality: &str, format: &str, cover: bool) -> Vec<String> {
    let s = |items: &[&str]| -> Vec<String> { items.iter().map(|i| i.to_string()).collect() };
    match kind {
        Kind::Thumbnail => s(&[
            "--skip-download",
            "--write-thumbnail",
            "--convert-thumbnails",
            "jpg",
            "-o",
            THUMBNAIL_TEMPLATE,
            "--print",
            THUMBNAIL_DONE_TEMPLATE,
        ]),
        Kind::Audio => {
            let mut args = match format {
                // Keeps the site's own AAC stream when there is one.
                "m4a" => s(&["-f", &format!("ba{MP4_AUDIO}/ba/b"), "-x", "--audio-format", "m4a"]),
                // Sites don't serve MP3, so audio is converted at the best variable quality.
                _ => s(&["-f", "ba/b", "-x", "--audio-format", "mp3", "--audio-quality", "0"]),
            };
            args.extend(metadata_args());
            args.extend(cover_args());
            args
        }
        Kind::Video => {
            // Best video + best audio, then a single file with both, then
            // (for silent videos) the picture alone.
            let selector = match format {
                "mp4" => format!(
                    "bv*{MP4_VIDEO}+ba{MP4_AUDIO}/b{MP4_VIDEO}{MP4_AUDIO}/b[ext=mp4]/bv{MP4_VIDEO}"
                ),
                "webm" => format!(
                    "bv*{WEBM_VIDEO}+ba{WEBM_AUDIO}/b{WEBM_VIDEO}{WEBM_AUDIO}/b[ext=webm]/bv{WEBM_VIDEO}"
                ),
                _ => "bv*+ba/b/bv".to_string(),
            };
            let mut args = s(&["-f", &selector, "--merge-output-format", format, "--remux-video", format]);
            if quality != "best" {
                // Prefer the largest resolution up to the chosen one; if the video
                // has nothing that small, take the closest available instead.
                args.extend(s(&["-S", &format!("res:{quality}")]));
            }
            args.extend(metadata_args());
            if cover {
                args.extend(cover_args());
            }
            args
        }
    }
}

#[tauri::command]
pub async fn start_download(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    url: String,
    quality: String,
    format: String,
    cover: bool,
    approx_bytes: Option<u64>,
) -> Result<StartInfo, String> {
    if !ytdlp::is_http_url(&url) {
        return Err("That doesn't look like a link".into());
    }
    let kind = kind_of(&quality, &format)?;
    if kind == Kind::Video && cover && format == "webm" {
        return Err("WebM can't hold a cover. Choose MP4 or MKV.".into());
    }
    if state.jobs.0.lock().unwrap().contains_key(&id) {
        return Err(ALREADY_RUNNING.into());
    }

    let (settings, dir) = settings::download_folder(&app, &state.paths)?;
    let disk_checked = check_disk(&dir, approx_bytes)?;
    let work = work_dir(&dir, &url, &quality, &format, cover);
    // Two copies of one download would write over each other's files.
    if state.jobs.0.lock().unwrap().values().any(|job| job.work == work) {
        return Err(ALREADY_RUNNING.into());
    }
    prepare_work_dir(&work).map_err(|e| format!("Could not use the download folder: {e}"))?;
    // So that uninstalling Siphon can clear this folder too.
    if let Some(parent) = work.parent() {
        leftovers::note_work_folder(&state.paths, parent);
    }

    let (address, item) = ytdlp::split_item(&url);
    let mut cmd = ytdlp::command(&state.paths, &settings, address).await;
    cmd.args(ytdlp::single_video_args(item))
        .args(["--windows-filenames", "--no-mtime"])
        .arg("-P")
        .arg(&work)
        .args(["-o", OUTPUT_TEMPLATE])
        // Resume partial files and ride out network drops.
        .args(["--continue", "--retries", "20", "--fragment-retries", "20"])
        .args(["--retry-sleep", "exp=1:30", "--retry-sleep", "fragment:exp=1:30"])
        .args(["--socket-timeout", "30", "--concurrent-fragments", "4"])
        // Machine-readable output for the progress bar.
        .args(["--print", DONE_TEMPLATE, "--no-quiet", "--progress", "--newline"])
        .args(["--progress-delta", "0.5"])
        .args(["--progress-template", PROGRESS_TEMPLATE])
        .args(["--progress-template", POSTPROCESS_TEMPLATE])
        .args(selection_args(kind, &quality, &format, cover))
        .arg("--")
        .arg(address)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let child = proc::spawn(&mut cmd).await.map_err(|e| format!("Could not start yt-dlp: {e}"))?;
    let pid = child.id().ok_or("yt-dlp exited immediately")?;
    let job = Job { pid, cancelled: false, work: work.clone() };
    // Starting took a moment, in which the same download may have been
    // stopped and started again: the first one to get here goes on.
    if !state.jobs.add(id.clone(), job) {
        proc::kill_tree(pid).await;
        return Err(ALREADY_RUNNING.into());
    }

    let job = RunningJob { id, kind, format, dir, work };
    tauri::async_runtime::spawn(run_job(app.clone(), job, child));
    Ok(StartInfo { disk_checked })
}

/// Read one line at a time, tolerating bytes that aren't valid UTF-8.
async fn next_line<R: AsyncRead + Unpin>(reader: &mut BufReader<R>, buf: &mut Vec<u8>) -> Option<String> {
    buf.clear();
    match reader.read_until(b'\n', buf).await {
        Ok(0) | Err(_) => None,
        Ok(_) => Some(String::from_utf8_lossy(buf).trim().to_string()),
    }
}

fn parse_progress(id: &str, fields: &[&str]) -> Option<DownloadEvent> {
    let n = |i: usize| fields.get(i).and_then(|s| s.parse::<f64>().ok());
    let vcodec = fields.get(5).copied().unwrap_or("NA");
    let acodec = fields.get(6).copied().unwrap_or("NA");
    let stage = if vcodec == "none" {
        "audio"
    } else if acodec == "none" {
        "video"
    } else {
        "download"
    };
    Some(DownloadEvent::Progress {
        id: id.to_string(),
        stage,
        downloaded: n(0),
        total: n(1).or(n(2)),
        speed: n(3),
        eta: n(4),
    })
}

fn parse_line(id: &str, line: &str, path: &mut Option<String>) -> Option<DownloadEvent> {
    if let Some(rest) = line.strip_prefix("PRG|") {
        let fields: Vec<&str> = rest.split('|').collect();
        return parse_progress(id, &fields);
    }
    if let Some(rest) = line.strip_prefix("PP|") {
        let mut parts = rest.split('|');
        if parts.next() == Some("started") {
            let stage = match parts.next() {
                Some("Merger") => "merging",
                Some("ExtractAudio") => "converting",
                Some("EmbedThumbnail") => "adding cover",
                Some("Metadata") => "finishing",
                _ => return None,
            };
            return Some(DownloadEvent::Stage { id: id.to_string(), stage });
        }
        return None;
    }
    if let Some(rest) = line.strip_prefix("DONE|") {
        // yt-dlp prints "NA" when it has no file to report.
        if rest != "NA" && !rest.is_empty() {
            *path = Some(rest.to_string());
        }
    }
    None
}

/// Turn yt-dlp's wording into something that says what to do next.
fn explain_error(error: Option<String>, kind: Kind, format: &str) -> String {
    let Some(error) = error else {
        return "The download stopped unexpectedly".into();
    };
    if error.contains("Requested format is not available") {
        return match kind {
            Kind::Video => format!(
                "Not available as {}. Paste the link again and choose another format.",
                format.to_uppercase()
            ),
            _ => "No audio at that link".into(),
        };
    }
    error
}

/// What `run_job` needs to know about the download it is watching.
struct RunningJob {
    id: String,
    kind: Kind,
    format: String,
    /// The user's download folder.
    dir: PathBuf,
    /// This download's working folder.
    work: PathBuf,
}

async fn run_job(app: AppHandle, job: RunningJob, mut child: tokio::process::Child) {
    let RunningJob { id, kind, format, dir, work } = job;
    let stdout = child.stdout.take().expect("stdout is piped");
    let stderr = child.stderr.take().expect("stderr is piped");

    // Remember the last error yt-dlp reports, to show if the download fails.
    let errors = tauri::async_runtime::spawn(async move {
        let mut reader = BufReader::new(stderr);
        let mut buf = Vec::new();
        let mut last: Option<String> = None;
        while let Some(line) = next_line(&mut reader, &mut buf).await {
            if let Some(msg) = line.strip_prefix("ERROR:") {
                last = Some(msg.trim().to_string());
            }
        }
        last
    });

    let mut path: Option<String> = None;
    let mut reader = BufReader::new(stdout);
    let mut buf = Vec::new();
    while let Some(line) = next_line(&mut reader, &mut buf).await {
        if let Some(event) = parse_line(&id, &line, &mut path) {
            let _ = app.emit("download", event);
        }
    }

    let success = child.wait().await.map(|s| s.success()).unwrap_or(false);
    let mut error = errors.await.ok().flatten();
    let state = app.state::<AppState>();
    let cancelled = state
        .jobs
        .0
        .lock()
        .unwrap()
        .remove(&id)
        .is_some_and(|job| job.cancelled);

    let mut ok = success && !cancelled;
    if ok && kind == Kind::Thumbnail && path.is_none() {
        ok = false;
        error = Some("This video has no thumbnail".into());
    }
    // Hand the finished file over to the download folder.
    let mut final_path: Option<PathBuf> = None;
    if ok {
        let mut moved = path.as_deref().map(|p| move_to_downloads(Path::new(p), &dir));
        for _ in 1..MOVE_TRIES {
            if !matches!(moved, Some(Err(_))) {
                break;
            }
            tokio::time::sleep(MOVE_PAUSE).await;
            moved = path.as_deref().map(|p| move_to_downloads(Path::new(p), &dir));
        }
        match moved {
            Some(Ok(moved)) => {
                final_path = Some(moved);
                tidy_work_dir(&work);
            }
            Some(Err(e)) => {
                ok = false;
                error = Some(format!("Finished, but could not move the file into the download folder: {e}"));
            }
            None => {
                ok = false;
                error = Some("yt-dlp finished without producing a file".into());
            }
        }
    }
    let bytes = final_path.as_ref().and_then(|p| std::fs::metadata(p).ok()).map(|m| m.len());
    let path = final_path.map(|p| p.to_string_lossy().into_owned());

    let _ = app.emit(
        "download",
        DownloadEvent::Finished {
            id,
            ok,
            cancelled,
            path,
            bytes,
            error: if ok || cancelled { None } else { Some(explain_error(error, kind, &format)) },
        },
    );
}

/// A download that has left the list, named by what its working folder is made from.
#[derive(Deserialize)]
pub struct Discarded {
    url: String,
    quality: String,
    format: String,
    cover: bool,
}

/// Delete what unfinished downloads that were taken off the list have on
/// disk. One that is running (again) keeps its files.
#[tauri::command]
pub async fn discard_partials(
    app: AppHandle,
    state: State<'_, AppState>,
    downloads: Vec<Discarded>,
) -> Result<(), String> {
    let dir = PathBuf::from(settings::load(&app, &state.paths).download_dir);
    if !dir.is_absolute() {
        return Ok(());
    }
    let folders = leftovers::work_folders(&state.paths, &dir);
    let mut left: Vec<PathBuf> = downloads
        .iter()
        .map(|d| work_key(&d.url, &d.quality, &d.format, d.cover))
        .flat_map(|key| folders.iter().map(move |folder| folder.join(&key)))
        .collect();
    for _ in 0..DISCARD_TRIES {
        left.retain(|work| work.is_dir() && !discard(&state.jobs, work));
        if left.is_empty() {
            break;
        }
        tokio::time::sleep(DISCARD_PAUSE).await;
    }
    Ok(())
}

/// Delete one working folder; false when it is still in use.
fn discard(jobs: &Jobs, work: &Path) -> bool {
    let Some(aside) = jobs.set_aside(work) else {
        return false;
    };
    let _ = std::fs::remove_dir_all(&aside);
    if let Some(parent) = work.parent() {
        // Goes only when it is empty.
        let _ = std::fs::remove_dir(parent);
    }
    true
}

/// Stop a running download. The partial file is kept for resuming.
#[tauri::command]
pub async fn cancel_download(state: State<'_, AppState>, id: String) -> Result<(), String> {
    let pid = {
        let mut jobs = state.jobs.0.lock().unwrap();
        jobs.get_mut(&id).map(|job| {
            job.cancelled = true;
            job.pid
        })
    };
    if let Some(pid) = pid {
        proc::kill_tree(pid).await;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_data_goes_unless_its_download_runs() {
        let dir = std::env::temp_dir().join(format!("siphon-discard-test-{}", std::process::id()));
        let url = "https://example.com/v";
        let work = work_dir(&dir, url, "720", "mp4", false);
        let other = work_dir(&dir, url, "1080", "mp4", false);
        for folder in [&work, &other] {
            std::fs::create_dir_all(folder).unwrap();
            std::fs::write(folder.join("Video.part"), "data").unwrap();
        }
        std::fs::write(dir.join("Finished.mp4"), "video").unwrap();

        let jobs = Jobs::default();
        assert!(jobs.add("a".into(), Job { pid: 0, cancelled: false, work: work.clone() }));
        assert!(!discard(&jobs, &work));
        assert!(work.join("Video.part").is_file());

        jobs.0.lock().unwrap().clear();
        assert!(discard(&jobs, &work));
        assert!(!work.exists());
        assert!(other.join("Video.part").is_file());

        assert!(discard(&jobs, &other));
        // The hidden folder is gone with its last download, the videos are not.
        assert!(!dir.join(WORK_FOLDER).exists());
        assert!(dir.join("Finished.mp4").is_file());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
