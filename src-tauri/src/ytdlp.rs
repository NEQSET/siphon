//! Asking yt-dlp what a link contains and which qualities it offers in
//! each output format.

use crate::channel::{self, ChannelLink, ChannelTab};
use crate::net;
use crate::proc::RunError;
use crate::settings::{self, Settings, TIERS};
use crate::stats::{self, VideoStats};
use crate::{AppState, paths::AppPaths, proc};
use chrono::FixedOffset;
use serde::Serialize;
use serde_json::Value;
use std::time::Duration;
use tauri::{AppHandle, State};
use tokio::process::Command;

/// How long yt-dlp gets to read one video's link; anything beyond this is stuck.
const LOOKUP_LIMIT: Duration = Duration::from_secs(120);
/// A long playlist takes minutes.
const PLAYLIST_LIMIT: Duration = Duration::from_secs(300);
/// Seconds a site gets for each answer while a link is being read.
pub const LOOKUP_SOCKET_TIMEOUT: &str = "15";

// The stream filters below decide what fits each file format without
// re-encoding. `fits_container` further down applies the same rules when
// reading a link, so the window can say up front what is and isn't possible.

/// Video codecs that belong in an MP4 file.
pub const MP4_VIDEO: &str = "[vcodec~='^(avc|h264|hev|hvc|h265|av01)']";
/// Audio codecs that belong in an MP4 file.
pub const MP4_AUDIO: &str = "[acodec~='^(mp4a|aac)']";
/// Video codecs allowed in a WebM file.
pub const WEBM_VIDEO: &str = "[vcodec~='^(vp8|vp08|vp9|vp09|av01)']";
/// Audio codecs allowed in a WebM file.
pub const WEBM_AUDIO: &str = "[acodec~='^(opus|vorbis)']";

/// Is this a link to a single YouTube video? Any other link may turn out to
/// be a long playlist, which needs more time to read.
fn names_one_video(url: &str) -> bool {
    let Ok(url) = tauri::Url::parse(url) else {
        return false;
    };
    let first = url.path_segments().and_then(|mut parts| parts.next()).unwrap_or_default();
    match url.host_str() {
        Some("youtu.be") => !first.is_empty(),
        Some(host) if host == "youtube.com" || host.ends_with(".youtube.com") => match first {
            "watch" => url.query_pairs().any(|(name, value)| name == "v" && !value.is_empty()),
            "shorts" | "live" => true,
            _ => false,
        },
        _ => false,
    }
}

/// A yt-dlp command for `url`, with the options every call needs. The link
/// itself still has to be added at the end.
pub async fn command(paths: &AppPaths, settings: &Settings, url: &str) -> Command {
    let mut cmd = base(paths, settings);
    if net::ipv4_works(url).await {
        // See net.rs: without this, lookups can hang for minutes.
        cmd.arg("--force-ipv4");
    }
    cmd
}

fn base(paths: &AppPaths, settings: &Settings) -> Command {
    let mut cmd = proc::hidden(paths.ytdlp());
    // Make yt-dlp talk UTF-8 so titles in any language survive the pipe.
    cmd.env("PYTHONIOENCODING", "utf-8").env("PYTHONUTF8", "1");
    // yt-dlp and the Deno it starts keep their caches in Siphon's own folder,
    // so that uninstalling Siphon can remove them.
    cmd.env("DENO_DIR", paths.deno_cache());
    cmd.arg("--ignore-config")
        .arg("--cache-dir")
        .arg(paths.ytdlp_cache())
        .args(["--color", "never"])
        .args(["--encoding", "utf-8"])
        .arg("--js-runtimes")
        .arg(format!("deno:{}", paths.deno().display()))
        .arg("--ffmpeg-location")
        .arg(&paths.bin);
    if settings.cookies_browser != "off" {
        // yt-dlp reads the cookies straight from the browser; nothing is saved by this app.
        cmd.args(["--cookies-from-browser", &settings.cookies_browser]);
    }
    cmd
}

pub fn is_http_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    (lower.starts_with("http://") || lower.starts_with("https://")) && !url.contains(char::is_whitespace)
}

/// The most useful line of yt-dlp's error output.
pub fn clean_error(stderr: &str) -> String {
    let lines: Vec<&str> = stderr.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let line = lines
        .iter()
        .rev()
        .find(|l| l.starts_with("ERROR:"))
        .or(lines.last())
        .copied()
        .unwrap_or("yt-dlp failed without an error message");
    line.trim_start_matches("ERROR:").trim().to_string()
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QualityOption {
    /// What to pass back when downloading: "1080", "best", ...
    quality: String,
    label: String,
    /// Short technical note, e.g. "av1 · 60fps".
    detail: String,
    approx_bytes: Option<u64>,
}

/// The resolutions available in each video file format.
#[derive(Serialize)]
pub struct VideoOptions {
    mp4: Vec<QualityOption>,
    mkv: Vec<QualityOption>,
    webm: Vec<QualityOption>,
}

/// Estimated sizes for the audio formats; `None` when the length is unknown.
#[derive(Serialize)]
pub struct AudioSizes {
    mp3: Option<u64>,
    m4a: Option<u64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoInfo {
    url: String,
    title: String,
    uploader: Option<String>,
    duration: Option<f64>,
    video: VideoOptions,
    audio: AudioSizes,
    has_audio: bool,
    has_thumbnail: bool,
    /// The video's public numbers, for the stats file.
    stats: VideoStats,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaylistEntry {
    url: String,
    title: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaylistInfo {
    title: String,
    entries: Vec<PlaylistEntry>,
    /// Set only for an Instagram post with several videos: the numbers
    /// belong to the post, and each of its videos would only repeat them.
    stats: Option<VideoStats>,
}

/// A pasted link that is a YouTube channel rather than a video.
#[derive(Serialize)]
pub struct ChannelRef {
    /// The channel's address without any tab.
    url: String,
    /// The tab the pasted link pointed at.
    tab: ChannelTab,
}

impl From<ChannelLink> for ChannelRef {
    fn from(link: ChannelLink) -> Self {
        Self { url: link.base, tab: link.tab }
    }
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Analysis {
    Video(VideoInfo),
    Playlist(PlaylistInfo),
    Channel(ChannelRef),
}

fn num(v: &Value, key: &str) -> Option<f64> {
    v.get(key).and_then(Value::as_f64)
}

pub(crate) fn text<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str)
}

/// A float as a whole number, when it is one and is not too large to hold.
fn whole(f: f64) -> Option<u64> {
    // 2^64, the first value that no longer fits.
    const TOO_LARGE: f64 = 18_446_744_073_709_551_616.0;
    // The range also turns away NaN and infinity, so the conversion below
    // is exact.
    ((0.0..TOO_LARGE).contains(&f) && f.fract() == 0.0).then_some(f as u64)
}

/// A count such as views or likes, or a Unix time. Sites send these as
/// whole numbers, some as floats ("5.0"). Anything else (negative,
/// fractional, text, missing) counts as unknown rather than being guessed at.
pub(crate) fn count(v: &Value, key: &str) -> Option<u64> {
    let n = v.get(key)?;
    n.as_u64().or_else(|| whole(n.as_f64()?))
}

/// A length of time, rounded to whole seconds (some sites give "15.488").
pub(crate) fn seconds(v: &Value, key: &str) -> Option<u64> {
    let n = v.get(key)?;
    n.as_u64().or_else(|| {
        let f = n.as_f64()?;
        if f >= 0.0 { whole(f.round()) } else { None }
    })
}

pub fn tier_label(tier: u32) -> String {
    match tier {
        2160 => "4K".into(),
        4320 => "8K".into(),
        n => format!("{n}p"),
    }
}

#[derive(Clone, Copy, PartialEq)]
enum VideoCodec {
    H264,
    H265,
    Av1,
    Vp9,
    Vp8,
    Unknown,
}

#[derive(Clone, Copy, PartialEq)]
enum AudioCodec {
    Aac,
    Opus,
    Vorbis,
    Unknown,
}

#[derive(Clone, Copy)]
enum Container {
    Mp4,
    Mkv,
    Webm,
}

impl Container {
    fn ext(self) -> &'static str {
        match self {
            Container::Mp4 => "mp4",
            Container::Mkv => "mkv",
            Container::Webm => "webm",
        }
    }

    fn takes_video(self, codec: VideoCodec) -> bool {
        match self {
            Container::Mkv => true,
            Container::Mp4 => matches!(codec, VideoCodec::H264 | VideoCodec::H265 | VideoCodec::Av1),
            Container::Webm => matches!(codec, VideoCodec::Vp8 | VideoCodec::Vp9 | VideoCodec::Av1),
        }
    }

    fn takes_audio(self, codec: AudioCodec) -> bool {
        match self {
            Container::Mkv => true,
            Container::Mp4 => codec == AudioCodec::Aac,
            Container::Webm => matches!(codec, AudioCodec::Opus | AudioCodec::Vorbis),
        }
    }
}

fn video_codec(vcodec: &str) -> VideoCodec {
    let c = vcodec.to_ascii_lowercase();
    if c.starts_with("av01") {
        VideoCodec::Av1
    } else if c.starts_with("vp09") || c.starts_with("vp9") {
        VideoCodec::Vp9
    } else if c.starts_with("vp08") || c.starts_with("vp8") {
        VideoCodec::Vp8
    } else if c.starts_with("hev") || c.starts_with("hvc") || c.starts_with("h265") {
        VideoCodec::H265
    } else if c.starts_with("avc") || c.starts_with("h264") {
        VideoCodec::H264
    } else {
        VideoCodec::Unknown
    }
}

fn audio_codec(acodec: &str) -> AudioCodec {
    let c = acodec.to_ascii_lowercase();
    if c.starts_with("mp4a") || c.starts_with("aac") {
        AudioCodec::Aac
    } else if c.starts_with("opus") {
        AudioCodec::Opus
    } else if c.starts_with("vorbis") {
        AudioCodec::Vorbis
    } else {
        AudioCodec::Unknown
    }
}

impl VideoCodec {
    fn label(self) -> &'static str {
        match self {
            VideoCodec::H264 => "h264",
            VideoCodec::H265 => "h265",
            VideoCodec::Av1 => "av1",
            VideoCodec::Vp9 => "vp9",
            VideoCodec::Vp8 => "vp8",
            VideoCodec::Unknown => "",
        }
    }

    /// yt-dlp's preference when everything else is equal (newer codecs first).
    fn rank(self) -> u8 {
        match self {
            VideoCodec::Av1 => 5,
            VideoCodec::Vp9 => 4,
            VideoCodec::H265 => 3,
            VideoCodec::H264 => 2,
            VideoCodec::Vp8 => 1,
            VideoCodec::Unknown => 0,
        }
    }
}

/// One stream with a picture, as offered by the site.
struct VideoFormat {
    /// The smaller of width and height, which is how "1080p" is defined.
    res: Option<u32>,
    fps: f64,
    codec: VideoCodec,
    /// The sound that comes in the same stream, if any.
    audio: Option<AudioCodec>,
    ext: String,
    bitrate: f64,
    bytes: Option<f64>,
}

/// A sound-only stream.
struct AudioFormat {
    codec: AudioCodec,
    bitrate: f64,
    bytes: Option<f64>,
}

/// Everything a link offers, sorted into video and audio streams.
struct Streams {
    videos: Vec<VideoFormat>,
    audios: Vec<AudioFormat>,
}

/// Best guess at a stream's size: exact, then the site's estimate, then bitrate x duration.
fn format_bytes(f: &Value, duration: Option<f64>) -> Option<f64> {
    num(f, "filesize")
        .or_else(|| num(f, "filesize_approx"))
        .or_else(|| Some(num(f, "tbr")? * 125.0 * duration?))
}

fn read_streams(v: &Value, duration: Option<f64>) -> Streams {
    let mut streams = Streams { videos: Vec::new(), audios: Vec::new() };
    let Some(formats) = v.get("formats").and_then(Value::as_array) else {
        return streams;
    };
    for f in formats {
        let vcodec = text(f, "vcodec");
        let acodec = text(f, "acodec");
        if vcodec == Some("none") {
            // Sound only (or a storyboard, which has neither picture nor sound).
            if acodec.is_some_and(|a| a != "none") {
                streams.audios.push(AudioFormat {
                    codec: audio_codec(acodec.unwrap_or("")),
                    bitrate: num(f, "abr").or_else(|| num(f, "tbr")).unwrap_or(0.0),
                    bytes: format_bytes(f, duration),
                });
            }
            continue;
        }
        let res = match (num(f, "width"), num(f, "height")) {
            (Some(w), Some(h)) => Some(w.min(h) as u32),
            (None, Some(h)) => Some(h as u32),
            _ => None,
        };
        streams.videos.push(VideoFormat {
            res,
            fps: num(f, "fps").unwrap_or(0.0),
            codec: video_codec(vcodec.unwrap_or("")),
            audio: (acodec != Some("none")).then(|| audio_codec(acodec.unwrap_or(""))),
            ext: text(f, "ext").unwrap_or("").to_string(),
            bitrate: num(f, "tbr").unwrap_or(0.0),
            bytes: format_bytes(f, duration),
        });
    }
    streams
}

impl Streams {
    /// The best sound-only stream that fits the container.
    fn best_audio(&self, container: Container) -> Option<&AudioFormat> {
        self.audios
            .iter()
            .filter(|a| container.takes_audio(a.codec))
            .max_by(|a, b| a.bitrate.total_cmp(&b.bitrate))
    }

    /// Can this stream end up in the container without re-encoding?
    /// Mirrors the format filters used when downloading.
    fn fits_container(&self, f: &VideoFormat, container: Container) -> bool {
        match f.audio {
            // Picture only: needs a matching sound stream to merge with
            // (or the site has no sound at all).
            None => {
                container.takes_video(f.codec)
                    && (self.best_audio(container).is_some() || self.audios.is_empty())
            }
            // Picture and sound together: both must fit, or the file is
            // already in that container.
            Some(audio) => {
                (container.takes_video(f.codec) && container.takes_audio(audio))
                    || f.ext == container.ext()
            }
        }
    }

    fn total_bytes(&self, f: &VideoFormat, container: Container) -> Option<u64> {
        let video = f.bytes?;
        let audio = match f.audio {
            Some(_) => 0.0,
            None => self.best_audio(container).and_then(|a| a.bytes).unwrap_or(0.0),
        };
        Some((video + audio) as u64)
    }

    /// The resolutions this link offers in one container.
    fn options(&self, container: Container) -> Vec<QualityOption> {
        let usable: Vec<&VideoFormat> = self
            .videos
            .iter()
            .filter(|f| self.fits_container(f, container))
            .collect();
        let detail = |f: &VideoFormat| -> String {
            let mut parts: Vec<String> = Vec::new();
            if !f.codec.label().is_empty() {
                parts.push(f.codec.label().to_string());
            }
            if f.fps > 30.5 {
                parts.push(format!("{}fps", f.fps.round()));
            }
            parts.join(" · ")
        };
        // Mirrors how yt-dlp ranks streams: resolution, frame rate, codec, bitrate.
        let rank =
            |f: &&&VideoFormat| (f.res.unwrap_or(0), f.fps as u32, f.codec.rank(), f.bitrate as u64);

        let mut options = Vec::new();
        let mut lower = 0u32;
        for (i, tier) in TIERS.iter().copied().enumerate() {
            let is_top = i == TIERS.len() - 1;
            let best = usable
                .iter()
                .filter(|f| f.res.is_some_and(|r| r > lower && (r <= tier || is_top)))
                .max_by_key(rank);
            if let Some(f) = best {
                options.push(QualityOption {
                    quality: tier.to_string(),
                    label: tier_label(tier),
                    detail: detail(f),
                    approx_bytes: self.total_bytes(f, container),
                });
            }
            lower = tier;
        }

        // Sites that don't report resolutions still get one "best" choice.
        if options.is_empty() {
            if let Some(f) = usable.iter().max_by_key(rank) {
                options.push(QualityOption {
                    quality: "best".into(),
                    label: "best".into(),
                    detail: detail(f),
                    approx_bytes: self.total_bytes(f, container),
                });
            }
        }
        options
    }
}

fn video_info(v: &Value, fallback_url: &str, stats: VideoStats) -> VideoInfo {
    let duration = num(v, "duration");
    let streams = read_streams(v, duration);
    let has_formats = v.get("formats").and_then(Value::as_array).is_some_and(|f| !f.is_empty());

    let mut video = VideoOptions {
        mp4: streams.options(Container::Mp4),
        mkv: streams.options(Container::Mkv),
        webm: streams.options(Container::Webm),
    };
    // A bare media link with no stream list: yt-dlp will fetch it as it is.
    if !has_formats {
        let best = || QualityOption {
            quality: "best".into(),
            label: "best".into(),
            detail: String::new(),
            approx_bytes: None,
        };
        video.mkv.push(best());
        match text(v, "ext") {
            Some("mp4") => video.mp4.push(best()),
            Some("webm") => video.webm.push(best()),
            _ => {}
        }
    }

    let has_audio = !has_formats
        || !streams.audios.is_empty()
        || streams.videos.iter().any(|f| f.audio.is_some());
    let aac_bytes = streams.best_audio(Container::Mp4).and_then(|a| a.bytes);
    let has_thumbnail = text(v, "thumbnail").is_some()
        || v.get("thumbnails").and_then(Value::as_array).is_some_and(|t| !t.is_empty());

    VideoInfo {
        url: text(v, "webpage_url").unwrap_or(fallback_url).to_string(),
        title: text(v, "title").unwrap_or("Untitled").to_string(),
        uploader: text(v, "uploader").or_else(|| text(v, "channel")).map(str::to_string),
        duration,
        video,
        audio: AudioSizes {
            // MP3 at top variable quality averages roughly 245 kbit/s.
            mp3: duration.map(|d| (d * 245.0 * 125.0) as u64),
            // M4A keeps the site's own AAC stream when there is one.
            m4a: aac_bytes.map(|b| b as u64).or(duration.map(|d| (d * 128.0 * 125.0) as u64)),
        },
        has_audio,
        has_thumbnail,
        stats,
    }
}

/// Several videos in one post have no address of their own, only that of the
/// post. This ending, which is Siphon's and never leaves it, says which one
/// is meant.
const ITEM_MARK: &str = "#siphon-item=";

/// The link as the site knows it, and which of the post's videos is meant.
pub fn split_item(url: &str) -> (&str, Option<u32>) {
    match url.rsplit_once(ITEM_MARK) {
        Some((post, item)) => match item.parse() {
            Ok(item) if item > 0 => (post, Some(item)),
            _ => (url, None),
        },
        None => (url, None),
    }
}

/// The options that make yt-dlp take one video: the one the link is for, or
/// one out of a post with several.
pub fn single_video_args(item: Option<u32>) -> Vec<String> {
    match item {
        Some(item) => vec!["--yes-playlist".into(), "--playlist-items".into(), item.to_string()],
        None => vec!["--no-playlist".into()],
    }
}

/// How much of a YouTube mix is read. YouTube makes one up as it is played,
/// so it has no end worth waiting for.
const MIX_LENGTH: u32 = 100;

/// A mix has a list id that starts with "RD". The lists YouTube Music puts
/// together by hand start with "RDCLAK" and are ordinary playlists.
fn is_mix(url: &str) -> bool {
    let Ok(url) = tauri::Url::parse(url) else {
        return false;
    };
    url.host_str().is_some_and(|host| host == "youtu.be" || host == "youtube.com" || host.ends_with(".youtube.com"))
        && url.query_pairs().any(|(name, id)| name == "list" && id.starts_with("RD") && !id.starts_with("RDCLAK"))
}

fn playlist_info(v: &Value, url: &str, stats: Option<VideoStats>) -> PlaylistInfo {
    let post = text(v, "webpage_url").filter(|post| is_http_url(post)).unwrap_or(url);
    let entries: Vec<PlaylistEntry> = v
        .get("entries")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .enumerate()
                .filter_map(|(i, e)| {
                    // yt-dlp names the page of a video that it has yet to read.
                    // One it has read already is part of the post itself; the
                    // address it gives there is that of the bare file, which
                    // has no name and stops working after a while.
                    let is_page = matches!(text(e, "_type"), Some("url" | "url_transparent"));
                    let link = if !is_page && e.get("formats").is_some() {
                        let item = e.get("playlist_index").and_then(Value::as_u64).unwrap_or(i as u64 + 1);
                        format!("{post}{ITEM_MARK}{item}")
                    } else {
                        text(e, "url").or_else(|| text(e, "webpage_url"))?.to_string()
                    };
                    is_http_url(&link).then(|| PlaylistEntry {
                        url: link,
                        title: text(e, "title").map(str::to_string),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let mut title = text(v, "title").unwrap_or("Playlist").to_string();
    if is_mix(url) && entries.len() >= MIX_LENGTH as usize {
        title = format!("{title} (first {MIX_LENGTH})");
    }
    PlaylistInfo {
        title,
        entries,
        stats,
    }
}

/// Say what to do about a video that needs a signed-in viewer, instead of
/// passing on yt-dlp's wording. Every other error is left as it is.
fn explain_lookup_error(error: String) -> String {
    if error.contains("Sign in to confirm your age") {
        return "Age-restricted. In settings, set Browser cookies to a browser where you are signed in to YouTube.".into();
    }
    if error.contains("members-only") || error.contains("Join this channel") {
        return "Members only. If you are a member, turn on Browser cookies in settings.".into();
    }
    error
}

/// Look up a link. With `playlist` false, a link that points at one video
/// inside a playlist is treated as just that video. `lookup` is the id to
/// stop it by.
#[tauri::command]
pub async fn analyze(
    app: AppHandle,
    state: State<'_, AppState>,
    lookup: String,
    url: String,
    playlist: bool,
) -> Result<Analysis, String> {
    let url = url.trim().to_string();
    if !is_http_url(&url) {
        return Err("That doesn't look like a link".into());
    }
    // A channel is recognised by its address alone. Given to yt-dlp as it
    // is, it would be read from its newest upload to its oldest before
    // anything could be shown.
    if let Some(link) = channel::parse_channel_url(&url) {
        return Ok(Analysis::Channel(link.into()));
    }
    if channel::is_instagram_profile(&url) {
        return Err(
            "Instagram profiles can't be listed. Paste links of single posts or reels."
                .into(),
        );
    }
    let settings = settings::load(&app, &state.paths);
    let (address, item) = split_item(&url);
    let cmd = async {
        let mut cmd = command(&state.paths, &settings, address).await;
        cmd.args(["-J", "--flat-playlist", "--no-warnings"])
            .args(["--socket-timeout", LOOKUP_SOCKET_TIMEOUT]);
        if playlist {
            cmd.arg("--yes-playlist");
        } else {
            cmd.args(single_video_args(item));
        }
        if item.is_none() && is_mix(address) {
            cmd.args(["--playlist-items", &format!("1:{MIX_LENGTH}")]);
        }
        cmd.arg("--").arg(address);
        cmd
    };
    let limit = if !playlist && names_one_video(&url) { LOOKUP_LIMIT } else { PLAYLIST_LIMIT };
    let out = match state.lookups.run(&lookup, limit, None, cmd).await {
        Ok(out) => out,
        Err(RunError::Start(e)) => return Err(format!("Could not start yt-dlp: {e}")),
        Err(RunError::TimedOut) => return Err("That site did not answer in time".into()),
        Err(RunError::Stopped) => return Err("Stopped".into()),
    };
    if !out.status.success() {
        return Err(explain_lookup_error(clean_error(&String::from_utf8_lossy(&out.stderr))));
    }
    let v: Value = serde_json::from_slice(&out.stdout)
        .map_err(|_| "yt-dlp returned something unreadable for this link".to_string())?;
    let (now, offset) = stats::local_clock();
    if item.is_some() {
        return read_item(&v, &url, now, offset);
    }
    read_lookup(&v, &url, now, offset)
}

/// One video out of a post with several. It keeps the link that says which one it is.
fn read_item(v: &Value, url: &str, now: u64, offset: FixedOffset) -> Result<Analysis, String> {
    let video = match v.get("entries").and_then(Value::as_array) {
        Some(entries) => entries.iter().find(|e| e.is_object()).ok_or("That video is no longer in the post")?,
        // The post has only this one now.
        None => v,
    };
    let stats = stats::video_stats(video, split_item(url).0, now, offset);
    let mut info = video_info(video, url, stats);
    info.url = url.to_string();
    Ok(Analysis::Video(info))
}

/// Make sense of what yt-dlp reported for a link. `url` is the link as it
/// was pasted; `now` and `offset` are the PC's clock, for the stats.
fn read_lookup(v: &Value, url: &str, now: u64, offset: FixedOffset) -> Result<Analysis, String> {
    if text(v, "_type") == Some("playlist") {
        // A channel address in one of YouTube's older styles can only be
        // told from a playlist by what yt-dlp makes of it.
        if let Some(link) = channel::channel_from_playlist(v) {
            return Ok(Analysis::Channel(link.into()));
        }
        let stats = (text(v, "extractor_key") == Some("Instagram"))
            .then(|| stats::video_stats(v, url, now, offset));
        return Ok(Analysis::Playlist(playlist_info(v, url, stats)));
    }
    if v.get("is_live").and_then(Value::as_bool) == Some(true) {
        return Err("Still live. Try again once it has ended.".into());
    }
    let stats = stats::video_stats(v, url, now, offset);
    Ok(Analysis::Video(video_info(v, url, stats)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const BLENDER_CHANNEL: &str = "https://www.youtube.com/channel/UCSMOQeBJ2RAnuFungnQOxLg";

    fn fixture(json: &str) -> Value {
        serde_json::from_str(json).expect("the fixture is valid JSON")
    }

    /// What the window receives for a link, given what yt-dlp reported for it.
    fn wire(v: &Value, typed_url: &str) -> Value {
        let utc = FixedOffset::east_opt(0).expect("a valid offset");
        let analysis = read_lookup(v, typed_url, 0, utc).expect("a readable answer");
        serde_json::to_value(analysis).expect("serialisable")
    }

    #[test]
    fn counts_are_whole_and_not_negative() {
        let v = json!({
            "int": 5, "float": 5.0, "negative": -1, "fraction": 1.5, "text": "5", "null": null,
            "large": 6_152_705_783u64, "length": 15.488, "zero": 0, "minus_zero": -0.0,
            "negative_float": -3.0, "largest": u64::MAX, "beyond": 1e30, "flag": true, "list": [5]
        });
        assert_eq!(count(&v, "int"), Some(5));
        assert_eq!(count(&v, "float"), Some(5));
        assert_eq!(count(&v, "negative"), None);
        assert_eq!(count(&v, "fraction"), None);
        assert_eq!(count(&v, "text"), None);
        assert_eq!(count(&v, "null"), None);
        assert_eq!(count(&v, "missing"), None);
        assert_eq!(count(&v, "large"), Some(6_152_705_783));
        assert_eq!(count(&v, "length"), None);
        assert_eq!(count(&v, "zero"), Some(0));
        assert_eq!(count(&v, "minus_zero"), Some(0));
        assert_eq!(count(&v, "negative_float"), None);
        assert_eq!(count(&v, "largest"), Some(u64::MAX));
        assert_eq!(count(&v, "beyond"), None);
        assert_eq!(count(&v, "flag"), None);
        assert_eq!(count(&v, "list"), None);
        // Not an object at all.
        assert_eq!(count(&json!(5), "int"), None);
        assert_eq!(count(&Value::Null, "int"), None);
    }

    #[test]
    fn seconds_are_rounded() {
        let v = json!({
            "int": 5, "float": 5.0, "negative": -1, "fraction": 1.5, "text": "5", "null": null,
            "large": 6_152_705_783u64, "length": 15.488, "just_under": 0.4, "just_below_zero": -0.4,
            "beyond": 1e30
        });
        assert_eq!(seconds(&v, "int"), Some(5));
        assert_eq!(seconds(&v, "float"), Some(5));
        assert_eq!(seconds(&v, "negative"), None);
        assert_eq!(seconds(&v, "fraction"), Some(2));
        assert_eq!(seconds(&v, "text"), None);
        assert_eq!(seconds(&v, "null"), None);
        assert_eq!(seconds(&v, "missing"), None);
        assert_eq!(seconds(&v, "large"), Some(6_152_705_783));
        assert_eq!(seconds(&v, "length"), Some(15));
        assert_eq!(seconds(&v, "just_under"), Some(0));
        assert_eq!(seconds(&v, "just_below_zero"), None);
        assert_eq!(seconds(&v, "beyond"), None);
    }

    #[test]
    fn floats_that_are_not_numbers_of_things_are_turned_away() {
        assert_eq!(whole(f64::NAN), None);
        assert_eq!(whole(f64::INFINITY), None);
        assert_eq!(whole(f64::NEG_INFINITY), None);
        assert_eq!(whole(18_446_744_073_709_551_616.0), None);
        // The largest float that still fits.
        assert_eq!(whole(18_446_744_073_709_549_568.0), Some(18_446_744_073_709_549_568));
        assert_eq!(whole(0.5), None);
        assert_eq!(whole(7.0), Some(7));
    }

    #[test]
    fn only_a_single_video_gets_the_short_limit() {
        for one in [
            "https://www.youtube.com/watch?v=jNQXAC9IVRw",
            "https://www.youtube.com/watch?v=jNQXAC9IVRw&list=PLabc",
            "https://youtu.be/jNQXAC9IVRw",
            "https://m.youtube.com/shorts/EQ7NJJF8HV4",
        ] {
            assert!(names_one_video(one), "{one}");
        }
        for many in [
            "https://www.youtube.com/playlist?list=PLabc",
            "https://www.youtube.com/watch?list=PLabc",
            "https://soundcloud.com/someone/sets/a-set",
            "https://notyoutube.com/watch?v=jNQXAC9IVRw",
            "nonsense",
        ] {
            assert!(!names_one_video(many), "{many}");
        }
    }

    #[test]
    fn errors_that_need_a_signed_in_browser_say_so() {
        let age = "[youtube] dQw4w9WgXcQ: Sign in to confirm your age. This video may be inappropriate for some users. Use --cookies-from-browser or --cookies for the authentication.";
        assert_eq!(
            explain_lookup_error(age.into()),
            "Age-restricted. In settings, set Browser cookies to a browser where you are signed in to YouTube."
        );
        let members = "Members only. If you are a member, turn on Browser cookies in settings.";
        assert_eq!(
            explain_lookup_error("[youtube] faMlEnwYx6Y: Join this channel to get access to members-only content like this video, and other exclusive perks.".into()),
            members
        );
        assert_eq!(explain_lookup_error("[youtube] faMlEnwYx6Y: This is a members-only video".into()), members);
        assert_eq!(explain_lookup_error("[youtube] faMlEnwYx6Y: Join this channel to watch".into()), members);
    }

    #[test]
    fn other_lookup_errors_are_passed_on_as_they_are() {
        for error in [
            "[youtube] aqz-KE-bpKQ: Video unavailable. This video is private",
            // The window watches for these two to slow down, so they must arrive unchanged.
            "[youtube] aqz-KE-bpKQ: Sign in to confirm you’re not a bot. Use --cookies-from-browser or --cookies for the authentication.",
            "[youtube] aqz-KE-bpKQ: This content isn't available, try again later.",
            "Unable to download webpage: HTTP Error 429: Too Many Requests",
            "",
        ] {
            assert_eq!(explain_lookup_error(error.to_string()), error);
        }
    }

    #[test]
    fn a_channel_goes_to_the_window_as_its_address_and_tab() {
        let link = ChannelLink { base: "https://www.youtube.com/@Name".into(), tab: ChannelTab::Shorts };
        assert_eq!(
            serde_json::to_value(Analysis::Channel(link.into())).expect("serialisable"),
            json!({ "kind": "channel", "url": "https://www.youtube.com/@Name", "tab": "shorts" })
        );
    }

    #[test]
    fn a_video_carries_its_numbers() {
        let v = fixture(include_str!("../tests/fixtures/video_youtube.json"));
        let wire = wire(&v, "https://typed.example/");
        assert_eq!(wire["kind"], "video");
        assert_eq!(wire["stats"]["key"], "Youtube:aqz-KE-bpKQ");
        assert_eq!(wire["stats"]["views"], 23_642_161);
        assert_eq!(wire["stats"]["commentsRounded"], true);
        // Everything the window had before is still there.
        assert_eq!(wire["url"], "https://www.youtube.com/watch?v=aqz-KE-bpKQ");
        assert_eq!(wire["title"], "Big Buck Bunny 60fps 4K - Official Blender Foundation Short Film");
        assert_eq!(wire["uploader"], "Blender");
        assert_eq!(wire["duration"], 635.0);
        let mut keys: Vec<&str> = wire.as_object().expect("an object").keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            ["audio", "duration", "hasAudio", "hasThumbnail", "kind", "stats", "title", "uploader", "url", "video"]
        );
    }

    #[test]
    fn each_video_of_a_post_has_a_link_of_its_own() {
        let post = fixture(include_str!("../tests/fixtures/playlist_instagram_post.json"));
        let wire_post = wire(&post, "https://www.instagram.com/p/Bexamplepost/?igsh=abc");
        // Not the address of the bare file, which has no name and expires.
        let link = "https://www.instagram.com/p/Bexamplepost/#siphon-item=2";
        assert_eq!(wire_post["entries"][1]["url"], link);
        assert_eq!(split_item(link), ("https://www.instagram.com/p/Bexamplepost/", Some(2)));
        assert_eq!(single_video_args(Some(2)), ["--yes-playlist", "--playlist-items", "2"]);

        // What yt-dlp answers when it is asked for the second video only.
        let mut one = post.clone();
        let second = one["entries"][1].clone();
        one["entries"] = json!([second]);
        let utc = FixedOffset::east_opt(0).unwrap();
        let video = serde_json::to_value(read_item(&one, link, 0, utc).unwrap()).unwrap();
        assert_eq!(video["kind"], "video");
        assert_eq!(video["url"], link);
        one["entries"] = json!([]);
        assert!(read_item(&one, link, 0, utc).is_err());

        for plain in ["https://example.com/a", "https://example.com/a#siphon-item=0", "https://example.com/a#siphon-item=x"] {
            assert_eq!(split_item(plain), (plain, None));
        }
        assert_eq!(single_video_args(None), ["--no-playlist"]);
    }

    #[test]
    fn a_mix_is_told_from_a_playlist() {
        for mix in [
            "https://www.youtube.com/watch?v=aqz-KE-bpKQ&list=RDaqz-KE-bpKQ&start_radio=1",
            "https://youtu.be/aqz-KE-bpKQ?list=RDMM",
            "https://music.youtube.com/watch?v=aqz-KE-bpKQ&list=RDAMVMaqz-KE-bpKQ",
        ] {
            assert!(is_mix(mix), "{mix}");
        }
        for other in [
            "https://www.youtube.com/playlist?list=PLa1F2ddGya_-UvuAqHAksYnB0qL9yWDO6",
            "https://music.youtube.com/playlist?list=RDCLAK5uy_example",
            "https://www.youtube.com/watch?v=aqz-KE-bpKQ",
            "https://example.com/?list=RDabc",
            "not a link",
        ] {
            assert!(!is_mix(other), "{other}");
        }
    }

    #[test]
    fn a_playlist_has_numbers_only_when_it_is_one_instagram_post() {
        let post = fixture(include_str!("../tests/fixtures/playlist_instagram_post.json"));
        let wire_post = wire(&post, "https://www.instagram.com/p/Bexamplepost/?igsh=abc");
        assert_eq!(wire_post["kind"], "playlist");
        assert_eq!(wire_post["title"], "Post by example_account");
        assert_eq!(wire_post["entries"].as_array().map(Vec::len), Some(3));
        assert_eq!(wire_post["stats"]["key"], "Instagram:Bexamplepost");
        assert_eq!(wire_post["stats"]["likes"], 386_480);
        assert_eq!(wire_post["stats"]["url"], "https://www.instagram.com/p/Bexamplepost/");

        // An ordinary playlist has numbers of its own that mean something else.
        let ordinary = json!({
            "_type": "playlist",
            "id": "PLa1F2ddGya_-UvuAqHAksYnB0qL9yWDO6",
            "title": "Open Movies",
            "channel": "Blender",
            "channel_id": "UCSMOQeBJ2RAnuFungnQOxLg",
            "extractor_key": "YoutubeTab",
            "view_count": 123_456,
            "entries": [{
                "_type": "url",
                "id": "aqz-KE-bpKQ",
                "url": "https://www.youtube.com/watch?v=aqz-KE-bpKQ",
                "title": "Big Buck Bunny"
            }]
        });
        let wire_ordinary = wire(&ordinary, "https://www.youtube.com/playlist?list=PLa1F2ddGya_-UvuAqHAksYnB0qL9yWDO6");
        assert_eq!(
            wire_ordinary,
            json!({
                "kind": "playlist",
                "title": "Open Movies",
                "entries": [{ "url": "https://www.youtube.com/watch?v=aqz-KE-bpKQ", "title": "Big Buck Bunny" }],
                "stats": null
            })
        );
    }

    #[test]
    fn a_channel_that_ytdlp_listed_is_opened_as_a_channel() {
        let expected = json!({ "kind": "channel", "url": BLENDER_CHANNEL, "tab": "videos" });
        // Every tab at once: what a channel's front page gives.
        let nested = fixture(include_str!("../tests/fixtures/channel_bare_nested.json"));
        assert_eq!(wire(&nested, "https://www.youtube.com/BlenderFoundation"), expected);
        // One tab, reached through an address that did not look like a channel.
        let tab = fixture(include_str!("../tests/fixtures/channel_videos.json"));
        assert_eq!(wire(&tab, "https://www.youtube.com/BlenderFoundation"), expected);
    }

    #[test]
    fn a_stream_that_is_still_running_is_refused() {
        let utc = FixedOffset::east_opt(0).expect("a valid offset");
        let running = json!({ "_type": "video", "id": "ROboUHfPUrU", "title": "Live", "is_live": true });
        assert_eq!(
            read_lookup(&running, "https://www.youtube.com/watch?v=ROboUHfPUrU", 0, utc).err().as_deref(),
            Some("Still live. Try again once it has ended.")
        );
        let ended = json!({ "_type": "video", "id": "OcSLIfTf4uY", "title": "Ended", "is_live": false });
        assert!(read_lookup(&ended, "https://www.youtube.com/watch?v=OcSLIfTf4uY", 0, utc).is_ok());
    }
}
