//! YouTube channels: telling a channel link from a video link, and reading
//! a channel's uploads one page at a time for the picker in the window.

use crate::proc::RunError;
use crate::ytdlp::{self, count, seconds, text};
use crate::{AppState, settings, stats};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::Duration;
use tauri::{AppHandle, State, Url};

/// How many videos one page of the picker holds.
const CHANNEL_PAGE: u32 = 50;
/// The furthest back a page may start. yt-dlp walks a tab from its newest
/// video every time, so each page costs more than the one before it.
const MAX_START: u32 = 10_000;
/// How long YouTube gets to answer for one page.
const LISTING_LIMIT: Duration = Duration::from_secs(120);

const UNREADABLE: &str = "Could not read that channel's video list.";

/// The lists a channel sorts its uploads into.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChannelTab {
    Videos,
    Shorts,
    Live,
}

impl ChannelTab {
    /// The end of the tab's address, which is what yt-dlp is asked to list.
    fn path(self) -> &'static str {
        match self {
            ChannelTab::Videos => "videos",
            ChannelTab::Shorts => "shorts",
            ChannelTab::Live => "streams",
        }
    }
}

/// A channel, and the tab a link to it pointed at.
#[derive(Debug, PartialEq)]
pub struct ChannelLink {
    /// The channel's address without any tab: https://www.youtube.com/@name
    pub base: String,
    pub tab: ChannelTab,
}

/// "@name" as it stands in an address ("%40name" when the "@" was encoded).
fn is_handle(segment: &str) -> bool {
    segment
        .strip_prefix('@')
        .or_else(|| segment.strip_prefix("%40"))
        .is_some_and(|name| !name.is_empty())
}

/// Recognise a link to a YouTube channel. Links to videos, Shorts and
/// playlists, and links to anything that is not YouTube itself, are not.
pub fn parse_channel_url(url: &str) -> Option<ChannelLink> {
    let url = Url::parse(url).ok()?;
    let plain_youtube = matches!(url.scheme(), "http" | "https")
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
        && matches!(
            url.host_str(),
            Some("youtube.com" | "www.youtube.com" | "m.youtube.com" | "music.youtube.com")
        );
    if !plain_youtube {
        return None;
    }
    let mut segments = url.path_segments()?.filter(|s| !s.is_empty());
    let first = segments.next()?;
    // YouTube Music has the same channels, but only under their ids.
    if url.host_str() == Some("music.youtube.com") && first != "channel" {
        return None;
    }
    let identity = if is_handle(first) {
        first.to_string()
    } else if matches!(first, "channel" | "c" | "user") {
        format!("{first}/{}", segments.next()?)
    } else {
        return None;
    };
    let tab = match segments.next().map(str::to_ascii_lowercase).as_deref() {
        Some("shorts") => ChannelTab::Shorts,
        Some("streams") => ChannelTab::Live,
        // Not a tab: this address means "whatever the channel is streaming
        // right now", which is a video.
        Some("live") => return None,
        _ => ChannelTab::Videos,
    };
    // Built afresh, so nothing that trailed the pasted link (a query, a
    // fragment, extra slashes) can end up in front of the tab name later.
    // yt-dlp answers such an address with every tab at once.
    Some(ChannelLink { base: format!("https://www.youtube.com/{identity}"), tab })
}

/// First parts of an Instagram address that are corners of the site rather
/// than somebody's profile.
const INSTAGRAM_SECTIONS: [&str; 10] =
    ["p", "reel", "reels", "tv", "stories", "explore", "accounts", "share", "direct", "s"];

/// Is this a link to an Instagram profile (rather than to one post or reel)?
pub fn is_instagram_profile(url: &str) -> bool {
    let Ok(url) = Url::parse(url) else {
        return false;
    };
    if !matches!(url.host_str(), Some("instagram.com" | "www.instagram.com")) {
        return false;
    }
    let segments: Vec<String> = url
        .path_segments()
        .map(|parts| parts.filter(|s| !s.is_empty()).map(str::to_ascii_lowercase).collect())
        .unwrap_or_default();
    let is_person = |name: &String| !INSTAGRAM_SECTIONS.contains(&name.as_str());
    match segments.as_slice() {
        [name] => is_person(name),
        [name, list] => is_person(name) && matches!(list.as_str(), "reels" | "tagged"),
        _ => false,
    }
}

fn is_id_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
}

/// Shaped like a YouTube video id: 6 to 20 letters, digits, "_" or "-".
pub(crate) fn is_video_id(id: &str) -> bool {
    (6..=20).contains(&id.len()) && id.bytes().all(is_id_char)
}

/// Shaped like a channel id: "UC" and 22 more letters, digits, "_" or "-".
fn is_channel_id(id: &str) -> bool {
    id.strip_prefix("UC")
        .is_some_and(|rest| rest.len() == 22 && rest.bytes().all(is_id_char))
}

/// Recognise a channel from what yt-dlp returned for a link, for channel
/// addresses that cannot be told apart from other pages beforehand (such as
/// youtube.com/SomeName). An ordinary playlist is left alone: its id is its
/// own, not its channel's, and it lists videos rather than tabs.
pub fn channel_from_playlist(v: &Value) -> Option<ChannelLink> {
    if text(v, "extractor_key") != Some("YoutubeTab") {
        return None;
    }
    let channel_id = text(v, "channel_id").filter(|id| is_channel_id(id))?;
    let lists_tabs = v
        .get("entries")
        .and_then(Value::as_array)
        .is_some_and(|entries| entries.iter().any(|e| text(e, "_type") == Some("playlist")));
    if !lists_tabs && text(v, "id") != Some(channel_id) {
        return None;
    }
    Some(ChannelLink {
        base: format!("https://www.youtube.com/channel/{channel_id}"),
        tab: ChannelTab::Videos,
    })
}

/// One video in a channel's list, as the picker shows it.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelVideo {
    id: String,
    url: String,
    title: String,
    /// Seconds. Not known for Shorts, nor for anything live or not started.
    duration: Option<u64>,
    /// Rounded by YouTube; sometimes missing.
    views: Option<u64>,
    /// "3 weeks ago". Videos and live only.
    age: Option<String>,
    thumbnail: String,
    /// Why it cannot be downloaded yet; `None` when it can.
    blocked: Option<&'static str>,
    /// Only channel members can watch it.
    members_only: bool,
}

/// One page of a channel's tab.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelPage {
    /// The channel's name ("" when unknown).
    channel: String,
    entries: Vec<ChannelVideo>,
    /// Position to ask for next; `None` when there is nothing more.
    next_start: Option<u32>,
    /// The channel has no such tab at all.
    tab_missing: bool,
    /// How many entries a full page holds.
    page_size: u32,
}

/// How long ago a video was published, the way YouTube words it.
///
/// A listing only says "3 weeks ago" or "7 hours ago". yt-dlp turns that
/// into a date by counting back from the moment it reads the list: rounded
/// to a day for days and longer, to the hour for hours. Rounding the gap
/// the same way gives back the number YouTube meant.
fn age_label(timestamp: u64, read_at: u64) -> String {
    let gap = read_at.saturating_sub(timestamp);
    let ago = |n: u64, unit: &str| {
        if n == 1 { format!("1 {unit} ago") } else { format!("{n} {unit}s ago") }
    };
    // A date that was rounded to a day is always a midnight (UTC), so
    // anything else this recent has kept its hour. Without this, a video
    // from this morning would read "yesterday" by the evening. (An hour
    // that happens to fall on midnight cannot be told apart and reads as
    // a day; under half an hour reads "today".)
    if gap < 86_400 && timestamp % 86_400 != 0 {
        let hours = ((gap + 1_800) / 3_600).min(23);
        if hours > 0 {
            return ago(hours, "hour");
        }
    }
    let days = gap.saturating_add(43_200) / 86_400;
    match days {
        0 => "today".into(),
        1 => "yesterday".into(),
        2..=6 => ago(days, "day"),
        7..=29 => ago(days / 7, "week"),
        30..=364 => ago(((days as f64 / 30.44).round() as u64).clamp(1, 11), "month"),
        _ => ago(((days as f64 / 365.25).round() as u64).max(1), "year"),
    }
}

fn channel_video(entry: &Value, tab: ChannelTab, read_at: u64) -> Option<ChannelVideo> {
    // Both addresses below are built from the id once its shape has been
    // checked. No address supplied by the other side reaches the window.
    let id = text(entry, "id").filter(|id| is_video_id(id))?;
    let title = text(entry, "title").map(str::trim).filter(|t| !t.is_empty());
    Some(ChannelVideo {
        id: id.to_string(),
        url: match tab {
            ChannelTab::Shorts => format!("https://www.youtube.com/shorts/{id}"),
            ChannelTab::Videos | ChannelTab::Live => format!("https://www.youtube.com/watch?v={id}"),
        },
        title: title.unwrap_or("Untitled").to_string(),
        duration: seconds(entry, "duration"),
        views: count(entry, "view_count"),
        age: count(entry, "timestamp")
            .filter(|t| *t > 0)
            .map(|t| age_label(t, read_at)),
        thumbnail: format!("https://i.ytimg.com/vi/{id}/mqdefault.jpg"),
        blocked: match text(entry, "live_status") {
            Some("is_live") => Some("live now"),
            Some("is_upcoming") => Some("not started yet"),
            _ => None,
        },
        members_only: matches!(
            text(entry, "availability"),
            Some("subscriber_only" | "premium_only" | "needs_auth")
        ),
    })
}

/// Turn yt-dlp's answer for one tab into a page. `start` is the position
/// that was asked for, and `now` stands in for the time the list was read
/// when yt-dlp does not say.
fn parse_listing(v: &Value, tab: ChannelTab, start: u32, now: u64) -> Result<ChannelPage, String> {
    let entries = v.get("entries").and_then(Value::as_array).ok_or(UNREADABLE)?;
    // Lists inside the list: yt-dlp was sent to the channel's front page
    // and has returned every tab, not the one that was asked for.
    if entries.iter().any(|e| text(e, "_type") == Some("playlist")) {
        return Err(UNREADABLE.into());
    }
    let read_at = count(v, "epoch").filter(|t| *t > 0).unwrap_or(now);
    let name = |key| text(v, key).filter(|name| !name.is_empty());
    let page = CHANNEL_PAGE as usize;
    Ok(ChannelPage {
        channel: name("channel").or_else(|| name("uploader")).unwrap_or("").to_string(),
        entries: entries
            .iter()
            .take(page)
            .filter_map(|entry| channel_video(entry, tab, read_at))
            .collect(),
        // One entry more than a page was asked for; if it came, there is more.
        next_start: if entries.len() > page { start.checked_add(CHANNEL_PAGE) } else { None },
        tab_missing: false,
        page_size: CHANNEL_PAGE,
    })
}

/// What to make of a listing that yt-dlp gave up on. A channel without the
/// tab that was asked for is an answer, not a failure.
fn explain_listing_error(stderr: &str, start: u32) -> Result<ChannelPage, String> {
    if stderr.contains("does not have a") && stderr.contains(" tab") {
        return Ok(ChannelPage {
            channel: String::new(),
            entries: Vec::new(),
            next_start: None,
            tab_missing: true,
            page_size: CHANNEL_PAGE,
        });
    }
    if stderr.contains("Incomplete data received") {
        return Err("YouTube sent an incomplete list. Try again.".into());
    }
    // Past the first page the channel is known to exist, so there a 404
    // means something else and is passed on as it is.
    if start == 1 && stderr.contains("HTTP Error 404") {
        return Err("That channel wasn't found. Check the link.".into());
    }
    const OFFLINE: [&str; 4] =
        ["getaddrinfo failed", "Failed to resolve", "Network is unreachable", "No address associated"];
    if OFFLINE.iter().any(|sign| stderr.contains(sign)) {
        return Err("Couldn't reach YouTube. Check your internet connection.".into());
    }
    Err(ytdlp::clean_error(stderr))
}

/// Read one page of a channel's tab, newest first, from position `start`
/// (1 is the newest video).
#[tauri::command]
pub async fn list_channel(
    app: AppHandle,
    state: State<'_, AppState>,
    lookup: String,
    url: String,
    tab: ChannelTab,
    start: u32,
) -> Result<ChannelPage, String> {
    // Only the channel is taken from the link; the tab is the one asked for.
    let Some(link) = parse_channel_url(&url) else {
        return Err("That isn't a YouTube channel link".into());
    };
    if !(1..=MAX_START).contains(&start) {
        return Err("That is further back than Siphon can list.".into());
    }
    // Public lists need no login. Leaving the cookies out keeps a listing
    // from running under the user's account, and from failing because the
    // browser's cookies cannot be read.
    let mut settings = settings::load(&app, &state.paths);
    settings.cookies_browser = "off".into();

    let address = format!("{}/{}", link.base, tab.path());
    let cmd = async {
        let mut cmd = ytdlp::command(&state.paths, &settings, &address).await;
        cmd.args(["--flat-playlist", "-J", "--no-warnings"])
            .args(["--socket-timeout", ytdlp::LOOKUP_SOCKET_TIMEOUT])
            // A listing only carries "3 weeks ago"; this has yt-dlp pass that on as a rough date.
            .args(["--extractor-args", "youtubetab:approximate_date"])
            // Without this, a list that YouTube cut short looks like the end of the channel.
            .args(["--extractor-args", "youtube:raise_incomplete_data"])
            // One more than a page, to learn whether anything comes after it.
            .args(["--playlist-items", &format!("{start}:{}", start + CHANNEL_PAGE)])
            .arg("--")
            .arg(&address);
        cmd
    };

    // The picker may ask for all three tabs at once; YouTube is asked for
    // two at a time at most.
    let out = match state.lookups.run(&lookup, LISTING_LIMIT, Some(&state.listing_slots), cmd).await {
        Ok(out) => out,
        Err(RunError::Start(e)) => return Err(format!("Could not start yt-dlp: {e}")),
        Err(RunError::TimedOut) => return Err("YouTube did not answer in time".into()),
        Err(RunError::Stopped) => return Err("Stopped".into()),
    };
    if !out.status.success() {
        return explain_listing_error(&String::from_utf8_lossy(&out.stderr), start);
    }
    let v: Value = serde_json::from_slice(&out.stdout).map_err(|_| UNREADABLE.to_string())?;
    let (now, _) = stats::local_clock();
    parse_listing(&v, tab, start, now)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const NAME: &str = "https://www.youtube.com/@Name";
    const BLENDER_ID: &str = "UCSMOQeBJ2RAnuFungnQOxLg";

    fn fixture(json: &str) -> Value {
        serde_json::from_str(json).expect("the fixture is valid JSON")
    }

    fn videos() -> Value {
        fixture(include_str!("../tests/fixtures/channel_videos.json"))
    }

    fn videos_51() -> Value {
        fixture(include_str!("../tests/fixtures/channel_videos_51.json"))
    }

    fn shorts() -> Value {
        fixture(include_str!("../tests/fixtures/channel_shorts.json"))
    }

    fn live() -> Value {
        fixture(include_str!("../tests/fixtures/channel_live.json"))
    }

    fn members() -> Value {
        fixture(include_str!("../tests/fixtures/channel_members.json"))
    }

    fn last_page() -> Value {
        fixture(include_str!("../tests/fixtures/channel_last_page.json"))
    }

    fn past_end() -> Value {
        fixture(include_str!("../tests/fixtures/channel_past_end.json"))
    }

    fn bare_nested() -> Value {
        fixture(include_str!("../tests/fixtures/channel_bare_nested.json"))
    }

    fn link(url: &str) -> Option<(String, ChannelTab)> {
        parse_channel_url(url).map(|link| (link.base, link.tab))
    }

    fn found(base: &str, tab: ChannelTab) -> Option<(String, ChannelTab)> {
        Some((base.to_string(), tab))
    }

    #[test]
    fn a_handle_is_a_channel_with_or_without_leftovers() {
        let expected = found(NAME, ChannelTab::Videos);
        assert_eq!(link("https://www.youtube.com/@Name"), expected);
        assert_eq!(link("https://www.youtube.com/@Name/"), expected);
        assert_eq!(link("https://www.youtube.com/@Name?si=x"), expected);
        assert_eq!(link("https://www.youtube.com/@Name/videos"), expected);
        assert_eq!(link("https://www.youtube.com/@Name#about"), expected);
        assert_eq!(link("http://www.youtube.com/@Name"), expected);
    }

    #[test]
    fn the_segment_after_the_channel_decides_the_tab() {
        assert_eq!(link("https://www.youtube.com/@Name/shorts"), found(NAME, ChannelTab::Shorts));
        assert_eq!(link("https://www.youtube.com/@Name/streams"), found(NAME, ChannelTab::Live));
        assert_eq!(link("https://www.youtube.com/@Name/featured"), found(NAME, ChannelTab::Videos));
        assert_eq!(link("https://www.youtube.com/@Name/membership"), found(NAME, ChannelTab::Videos));
        assert_eq!(link("https://www.youtube.com/@Name/SHORTS/"), found(NAME, ChannelTab::Shorts));
        assert_eq!(link("https://www.youtube.com/@Name/shorts/more"), found(NAME, ChannelTab::Shorts));
    }

    #[test]
    fn the_live_address_is_a_video_not_a_tab() {
        assert_eq!(link("https://www.youtube.com/@Name/live"), None);
        assert_eq!(link("https://www.youtube.com/@Name/Live"), None);
        assert_eq!(link("https://www.youtube.com/channel/UCSMOQeBJ2RAnuFungnQOxLg/live"), None);
    }

    #[test]
    fn other_ways_to_name_a_channel() {
        assert_eq!(
            link("https://www.youtube.com/%40Name"),
            found("https://www.youtube.com/%40Name", ChannelTab::Videos)
        );
        assert_eq!(
            link("https://www.youtube.com/channel/UCSMOQeBJ2RAnuFungnQOxLg/videos?view=0"),
            found("https://www.youtube.com/channel/UCSMOQeBJ2RAnuFungnQOxLg", ChannelTab::Videos)
        );
        assert_eq!(
            link("https://www.youtube.com/c/TED"),
            found("https://www.youtube.com/c/TED", ChannelTab::Videos)
        );
        assert_eq!(
            link("https://www.youtube.com/user/X"),
            found("https://www.youtube.com/user/X", ChannelTab::Videos)
        );
        assert_eq!(
            link("https://www.youtube.com/user/X/shorts"),
            found("https://www.youtube.com/user/X", ChannelTab::Shorts)
        );
        assert_eq!(
            link("https://www.youtube.com/@first.last/streams"),
            found("https://www.youtube.com/@first.last", ChannelTab::Live)
        );
    }

    #[test]
    fn the_channel_is_copied_byte_for_byte() {
        // Neither decoded nor re-encoded, and the letter case is kept.
        assert_eq!(
            link("https://www.youtube.com/@%E3%83%86%E3%82%B9%E3%83%88/videos"),
            found("https://www.youtube.com/@%E3%83%86%E3%82%B9%E3%83%88", ChannelTab::Videos)
        );
        assert_eq!(
            link("https://www.youtube.com/@%e3%83%86st"),
            found("https://www.youtube.com/@%e3%83%86st", ChannelTab::Videos)
        );
        assert_eq!(
            link("https://www.youtube.com/@MiXeD_Case-1"),
            found("https://www.youtube.com/@MiXeD_Case-1", ChannelTab::Videos)
        );
        // Typed with the letters themselves, it comes out the way a browser sends it.
        assert_eq!(
            link("https://www.youtube.com/@テスト"),
            found("https://www.youtube.com/@%E3%83%86%E3%82%B9%E3%83%88", ChannelTab::Videos)
        );
    }

    #[test]
    fn the_host_must_be_youtube_itself() {
        let expected = found(NAME, ChannelTab::Videos);
        assert_eq!(link("https://youtube.com/@Name"), expected);
        assert_eq!(link("https://m.youtube.com/@Name"), expected);
        assert_eq!(link("HTTPS://WWW.YOUTUBE.COM/@Name"), expected);
        assert_eq!(link("https://www.youtube.com:443/@Name"), expected);

        assert_eq!(link("https://www.youtube.com:8080/@Name"), None);
        assert_eq!(link("http://www.youtube.com:443/@Name"), None);
        assert_eq!(link("https://www.youtube.com./@Name"), None);
        assert_eq!(link("https://music.youtube.com/@Name"), None);
        assert_eq!(link("https://music.youtube.com/playlist?list=OLAK5uy_x"), None);
        assert_eq!(
            link("https://music.youtube.com/channel/UCSMOQeBJ2RAnuFungnQOxLg"),
            found("https://www.youtube.com/channel/UCSMOQeBJ2RAnuFungnQOxLg", ChannelTab::Videos)
        );
        assert_eq!(link("https://www.youtube-nocookie.com/@Name"), None);
        assert_eq!(link("https://youtu.be/x"), None);
        assert_eq!(link("https://youtu.be/@Name"), None);
        assert_eq!(link("https://www.youtube.com.example.com/@Name"), None);
        assert_eq!(link("https://example.com/@Name"), None);
        assert_eq!(link("https://user@www.youtube.com/@Name"), None);
        assert_eq!(link("https://user:secret@www.youtube.com/@Name"), None);
        assert_eq!(link("ftp://www.youtube.com/@Name"), None);
    }

    #[test]
    fn videos_playlists_and_other_pages_are_not_channels() {
        for url in [
            "https://www.youtube.com/watch?v=aqz-KE-bpKQ",
            "https://www.youtube.com/shorts/ljj8nhLYt6A",
            "https://www.youtube.com/playlist?list=PLa1F2ddGya_-UvuAqHAksYnB0qL9yWDO6",
            "https://www.youtube.com/@",
            "https://www.youtube.com/@/videos",
            "https://www.youtube.com/%40",
            "https://www.youtube.com/SomeName",
            "https://www.youtube.com/SomeName/videos",
            "https://www.youtube.com/channel",
            "https://www.youtube.com/channel/",
            "https://www.youtube.com/c//",
            "https://www.youtube.com/",
            "https://www.youtube.com",
            "https://www.youtube.com/@Name/../watch?v=aqz-KE-bpKQ",
        ] {
            assert_eq!(link(url), None, "{url}");
        }
    }

    #[test]
    fn text_that_is_not_a_link_is_not_a_channel() {
        for junk in ["", " ", "not a link", "@Name", "www.youtube.com/@Name", "https://", "https://?", "\u{0}"] {
            assert_eq!(link(junk), None, "{junk:?}");
        }
    }

    #[test]
    fn the_base_never_has_a_query_a_fragment_or_a_trailing_slash() {
        for url in [
            "https://www.youtube.com/@Name/",
            "https://www.youtube.com/@Name//",
            "https://www.youtube.com/@Name?si=X/videos",
            "https://www.youtube.com/@Name/?si=abc#frag",
            "https://www.youtube.com/@Name//videos/",
            "https://www.youtube.com//@Name/shorts/?a=b",
            "https://www.youtube.com/@Name#x?y",
            "https://www.youtube.com/channel/UCSMOQeBJ2RAnuFungnQOxLg/?view=0#top",
            "https://www.youtube.com/c/TED/",
            "https://www.youtube.com/user/X//streams//",
            " https://www.youtube.com/@Name/ ",
            "https://www.youtube.com/@Na\tme/",
        ] {
            let base = parse_channel_url(url).unwrap_or_else(|| panic!("{url} is a channel")).base;
            assert!(base.starts_with("https://www.youtube.com/"), "{url} -> {base}");
            assert!(!base.contains(['?', '#', ' ', '\t']), "{url} -> {base}");
            assert!(!base.ends_with('/'), "{url} -> {base}");
        }
    }

    #[test]
    fn instagram_profiles_are_recognised() {
        assert!(is_instagram_profile("https://www.instagram.com/user/"));
        assert!(is_instagram_profile("https://www.instagram.com/user"));
        assert!(is_instagram_profile("https://instagram.com/user/?hl=en"));
        assert!(is_instagram_profile("https://www.instagram.com/user/reels/"));
        assert!(is_instagram_profile("https://www.instagram.com/user/tagged/"));
        assert!(is_instagram_profile("https://www.instagram.com/some.user_1/"));
    }

    #[test]
    fn instagram_posts_and_site_pages_are_not_profiles() {
        for url in [
            "https://www.instagram.com/p/Cexample123/",
            "https://www.instagram.com/reel/Cexample123/",
            "https://www.instagram.com/reels/Cexample123/",
            "https://www.instagram.com/user/p/Cexample123/",
            "https://www.instagram.com/user/reel/Cexample123/",
            "https://www.instagram.com/share/reel/Cexample123",
            "https://www.instagram.com/stories/user/1/",
            "https://www.instagram.com/tv/Cexample123/",
            "https://www.instagram.com/reels/",
            "https://www.instagram.com/explore/",
            "https://www.instagram.com/user/saved/",
            "https://www.instagram.com/",
            "https://www.youtube.com/user/",
            "https://example.com/user/",
            "https://help.instagram.com/user/",
            "not a link",
        ] {
            assert!(!is_instagram_profile(url), "{url}");
        }
    }

    #[test]
    fn a_channel_is_recognised_from_what_ytdlp_returned() {
        let expected = found(&format!("https://www.youtube.com/channel/{BLENDER_ID}"), ChannelTab::Videos);
        // The channel's front page: one list per tab.
        let nested = channel_from_playlist(&bare_nested()).map(|l| (l.base, l.tab));
        assert_eq!(nested, expected);
        // One tab, reached through an address that did not look like a channel.
        let tab = channel_from_playlist(&videos()).map(|l| (l.base, l.tab));
        assert_eq!(tab, expected);
    }

    #[test]
    fn playlists_are_not_taken_for_channels() {
        let ordinary = json!({
            "_type": "playlist",
            "id": "PLa1F2ddGya_-UvuAqHAksYnB0qL9yWDO6",
            "title": "Open Movies",
            "channel": "Blender",
            "channel_id": BLENDER_ID,
            "extractor_key": "YoutubeTab",
            "entries": [
                { "_type": "url", "id": "aqz-KE-bpKQ", "url": "https://www.youtube.com/watch?v=aqz-KE-bpKQ" }
            ]
        });
        assert_eq!(channel_from_playlist(&ordinary), None);

        let no_channel_id = json!({
            "_type": "playlist",
            "id": "RDaqz-KE-bpKQ",
            "extractor_key": "YoutubeTab",
            "entries": [{ "_type": "playlist", "id": "x" }]
        });
        assert_eq!(channel_from_playlist(&no_channel_id), None);

        let odd_channel_id = json!({
            "_type": "playlist",
            "id": "UCshort",
            "channel_id": "UCshort",
            "extractor_key": "YoutubeTab",
            "entries": []
        });
        assert_eq!(channel_from_playlist(&odd_channel_id), None);

        let instagram = fixture(include_str!("../tests/fixtures/playlist_instagram_post.json"));
        assert_eq!(channel_from_playlist(&instagram), None);
        assert_eq!(channel_from_playlist(&Value::Null), None);
    }

    #[test]
    fn a_page_of_videos() {
        let page = parse_listing(&videos(), ChannelTab::Videos, 1, 0).expect("readable");
        assert_eq!(page.channel, "Blender");
        assert_eq!(page.next_start, None);
        assert!(!page.tab_missing);
        assert_eq!(page.page_size, 50);
        assert_eq!(page.entries.len(), 3);

        let first = &page.entries[0];
        assert_eq!(first.id, "pvUy69I_Xuk");
        assert_eq!(first.url, "https://www.youtube.com/watch?v=pvUy69I_Xuk");
        assert_eq!(first.title, "What's New in Blender 5.3! Official Overview");
        assert_eq!(first.duration, Some(1681));
        assert_eq!(first.views, Some(343_000));
        assert_eq!(first.blocked, None);
        assert!(!first.members_only);

        assert_eq!(page.entries[2].views, None);
        let ages: Vec<Option<&str>> = page.entries.iter().map(|e| e.age.as_deref()).collect();
        assert_eq!(ages, [Some("3 weeks ago"), Some("1 month ago"), Some("2 months ago")]);
    }

    #[test]
    fn a_full_page_says_where_the_next_one_starts() {
        let raw = videos_51();
        assert_eq!(raw["entries"].as_array().map(Vec::len), Some(51));

        let page = parse_listing(&raw, ChannelTab::Videos, 1, 0).expect("readable");
        assert_eq!(page.entries.len(), 50);
        assert_eq!(page.next_start, Some(51));
        // The 51st entry only shows that there is more; it belongs to the next page.
        assert_eq!(page.entries.last().map(|e| e.id.as_str()), Some("7NndTBpol5c"));
        assert!(page.entries.iter().all(|e| e.id != "SX48my6_Xd4"));

        let later = parse_listing(&raw, ChannelTab::Videos, 101, 0).expect("readable");
        assert_eq!(later.entries.len(), 50);
        assert_eq!(later.next_start, Some(151));

        // A position that cannot be added to is the end, not a crash.
        let end = parse_listing(&raw, ChannelTab::Videos, u32::MAX, 0).expect("readable");
        assert_eq!(end.next_start, None);
    }

    #[test]
    fn a_page_of_shorts() {
        let page = parse_listing(&shorts(), ChannelTab::Shorts, 1, 0).expect("readable");
        assert_eq!(page.entries.len(), 3);
        assert_eq!(page.next_start, None);
        for entry in &page.entries {
            assert_eq!(entry.url, format!("https://www.youtube.com/shorts/{}", entry.id));
            assert_eq!(entry.duration, None);
            assert_eq!(entry.age, None);
            assert!(entry.views.is_some());
        }
    }

    #[test]
    fn live_and_upcoming_streams_are_blocked() {
        let page = parse_listing(&live(), ChannelTab::Live, 1, 0).expect("readable");
        assert_eq!(page.channel, "NASA");
        let blocked: Vec<Option<&str>> = page.entries.iter().map(|e| e.blocked).collect();
        assert_eq!(blocked, [Some("not started yet"), Some("live now"), None]);

        // A stream that has ended is a video like any other.
        let past = &page.entries[2];
        assert_eq!(past.url, "https://www.youtube.com/watch?v=OcSLIfTf4uY");
        assert_eq!(past.duration, Some(6678));
        assert_eq!(past.views, Some(75_000));
        assert_eq!(page.entries[0].duration, None);
        assert_eq!(page.entries[1].views, None);
    }

    #[test]
    fn members_only_videos_are_marked() {
        let page = parse_listing(&members(), ChannelTab::Videos, 1, 0).expect("readable");
        let marks: Vec<bool> = page.entries.iter().map(|e| e.members_only).collect();
        assert_eq!(marks, [true, false]);

        for availability in ["premium_only", "needs_auth"] {
            let v = json!({ "entries": [{ "id": "aqz-KE-bpKQ", "availability": availability }] });
            let page = parse_listing(&v, ChannelTab::Videos, 1, 0).expect("readable");
            assert!(page.entries[0].members_only, "{availability}");
        }
        for availability in [json!("public"), json!("unlisted"), json!(null), json!(1)] {
            let v = json!({ "entries": [{ "id": "aqz-KE-bpKQ", "availability": availability }] });
            let page = parse_listing(&v, ChannelTab::Videos, 1, 0).expect("readable");
            assert!(!page.entries[0].members_only, "{availability}");
        }
    }

    #[test]
    fn the_last_page_and_a_page_past_the_end() {
        let last = parse_listing(&last_page(), ChannelTab::Videos, 1201, 0).expect("readable");
        assert_eq!(last.entries.len(), 2);
        assert_eq!(last.next_start, None);
        assert!(last.entries.iter().all(|e| e.age.is_none()));

        let past = parse_listing(&past_end(), ChannelTab::Videos, 1251, 0).expect("readable");
        assert_eq!(past.channel, "Blender");
        assert!(past.entries.is_empty());
        assert_eq!(past.next_start, None);
        assert!(!past.tab_missing);
    }

    #[test]
    fn an_answer_that_is_not_one_tab_is_refused() {
        let nested = parse_listing(&bare_nested(), ChannelTab::Videos, 1, 0);
        assert_eq!(nested.unwrap_err(), UNREADABLE);
        for odd in [json!(null), json!([]), json!("text"), json!(5), json!({}), json!({ "entries": "none" })] {
            let result = parse_listing(&odd, ChannelTab::Videos, 1, 0);
            assert_eq!(result.unwrap_err(), UNREADABLE, "{odd}");
        }
    }

    #[test]
    fn entries_without_a_proper_id_are_left_out() {
        let v = json!({
            "channel": "",
            "uploader": "Somebody",
            "entries": [
                { "id": "short" },
                { "id": "has space!" },
                { "id": "aqz-KE-bpKQ\"><script>" },
                { "id": "aqz-KE-bpKQ/../../x" },
                { "id": "much_too_long_to_be_a_video_id" },
                { "id": 12345678 },
                { "id": null },
                { "title": "no id at all" },
                "not an object",
                null,
                { "id": "aqz-KE-bpKQ", "title": "  kept  " }
            ]
        });
        let page = parse_listing(&v, ChannelTab::Videos, 1, 0).expect("readable");
        assert_eq!(page.channel, "Somebody");
        assert_eq!(page.entries.len(), 1);
        assert_eq!(page.entries[0].id, "aqz-KE-bpKQ");
        assert_eq!(page.entries[0].title, "kept");
    }

    #[test]
    fn nothing_from_the_other_side_is_used_as_an_address() {
        let v = json!({
            "entries": [{
                "id": "aqz-KE-bpKQ",
                "title": " \n ",
                "url": "https://evil.example/watch",
                "webpage_url": "https://evil.example/page",
                "thumbnail": "https://evil.example/pixel.gif",
                "thumbnails": [{ "url": "https://evil.example/pixel.gif" }],
                "duration": -5,
                "view_count": "many",
                "timestamp": 0
            }]
        });
        let page = parse_listing(&v, ChannelTab::Videos, 1, 0).expect("readable");
        let entry = &page.entries[0];
        assert_eq!(entry.url, "https://www.youtube.com/watch?v=aqz-KE-bpKQ");
        assert_eq!(entry.thumbnail, "https://i.ytimg.com/vi/aqz-KE-bpKQ/mqdefault.jpg");
        assert_eq!(entry.title, "Untitled");
        assert_eq!((entry.duration, entry.views, entry.age.as_deref()), (None, None, None));
        assert!(!serde_json::to_string(&page).expect("serialisable").contains("evil"));
    }

    #[test]
    fn every_thumbnail_is_built_from_the_id() {
        let pages = [
            (videos(), ChannelTab::Videos),
            (videos_51(), ChannelTab::Videos),
            (shorts(), ChannelTab::Shorts),
            (live(), ChannelTab::Live),
            (members(), ChannelTab::Videos),
            (last_page(), ChannelTab::Videos),
        ];
        let mut seen = 0;
        for (raw, tab) in &pages {
            for entry in parse_listing(raw, *tab, 1, 0).expect("readable").entries {
                assert_eq!(entry.thumbnail, format!("https://i.ytimg.com/vi/{}/mqdefault.jpg", entry.id));
                seen += 1;
            }
        }
        assert_eq!(seen, 3 + 50 + 3 + 3 + 2 + 2);
    }

    #[test]
    fn the_age_is_counted_from_when_the_list_was_read() {
        let entry = |read: Value| {
            let mut v = json!({ "entries": [{ "id": "aqz-KE-bpKQ", "timestamp": 1_000_000_000 }] });
            v["epoch"] = read;
            let page = parse_listing(&v, ChannelTab::Videos, 1, 1_000_000_000 + 2 * 86_400);
            page.expect("readable").entries.remove(0).age
        };
        // yt-dlp's own clock when it gives one, ours when it does not.
        assert_eq!(entry(json!(1_000_000_000 + 5 * 86_400)).as_deref(), Some("5 days ago"));
        assert_eq!(entry(json!(null)).as_deref(), Some("2 days ago"));
        assert_eq!(entry(json!(0)).as_deref(), Some("2 days ago"));
        assert_eq!(entry(json!("soon")).as_deref(), Some("2 days ago"));
    }

    #[test]
    fn a_missing_tab_is_an_answer() {
        for stderr in [
            "ERROR: [youtube:tab] @jawed: This channel does not have a shorts tab",
            "ERROR: [youtube:tab] @jawed: This channel does not have a videos tab",
        ] {
            for start in [1, 51] {
                let page = explain_listing_error(stderr, start).expect("an empty page");
                assert!(page.tab_missing);
                assert!(page.entries.is_empty());
                assert_eq!(page.next_start, None);
                assert_eq!(page.channel, "");
                assert_eq!(page.page_size, 50);
            }
        }
    }

    #[test]
    fn listing_errors_are_put_plainly() {
        let not_found = "ERROR: [youtube:tab] @nobody: Unable to download API page: HTTP Error 404: Not Found (caused by <HTTPError 404: Not Found>)";
        assert_eq!(
            explain_listing_error(not_found, 1).unwrap_err(),
            "That channel wasn't found. Check the link."
        );
        // Further in, the channel is known to exist: yt-dlp's own words are passed on.
        assert_eq!(
            explain_listing_error(not_found, 51).unwrap_err(),
            "[youtube:tab] @nobody: Unable to download API page: HTTP Error 404: Not Found (caused by <HTTPError 404: Not Found>)"
        );

        let incomplete = "WARNING: [youtube:tab] Incomplete data received. Retrying (1/3)...\nERROR: [youtube:tab] @Name: Incomplete data received; please try again";
        assert_eq!(
            explain_listing_error(incomplete, 1).unwrap_err(),
            "YouTube sent an incomplete list. Try again."
        );

        let offline = "ERROR: [youtube:tab] @Name: Unable to download webpage: [Errno 11001] getaddrinfo failed (caused by TransportError('[Errno 11001] getaddrinfo failed'))";
        for start in [1, 51] {
            assert_eq!(
                explain_listing_error(offline, start).unwrap_err(),
                "Couldn't reach YouTube. Check your internet connection."
            );
        }
        for sign in ["Failed to resolve 'www.youtube.com'", "[Errno 101] Network is unreachable", "No address associated with hostname"] {
            assert_eq!(
                explain_listing_error(&format!("ERROR: {sign}"), 1).unwrap_err(),
                "Couldn't reach YouTube. Check your internet connection."
            );
        }

        let unknown = "WARNING: something minor\nERROR: [youtube:tab] @Name: Something new went wrong\n";
        assert_eq!(
            explain_listing_error(unknown, 1).unwrap_err(),
            "[youtube:tab] @Name: Something new went wrong"
        );
    }

    #[test]
    fn ages_match_the_fixture_dates() {
        let read_at = 1_796_332_180;
        assert_eq!(age_label(1_794_528_000, read_at), "3 weeks ago");
        assert_eq!(age_label(1_793_750_400, read_at), "1 month ago");
        assert_eq!(age_label(1_791_072_000, read_at), "2 months ago");
    }

    #[test]
    fn ages_do_not_depend_on_the_time_of_day() {
        // yt-dlp counts back from the moment it reads the list and rounds
        // to a UTC midnight. Whatever the hour, the label must come back.
        let midnight = 1_796_342_400; // 2026-12-04 00:00 UTC
        for seconds_into_day in [5 * 60, 6 * 3600, 13 * 3600 + 30 * 60, 23 * 3600 + 55 * 60] {
            let read_at: u64 = midnight + seconds_into_day;
            for (days, label) in [(21, "3 weeks ago"), (30, "1 month ago"), (61, "2 months ago")] {
                let exact = read_at - days * 86_400;
                let timestamp = (exact + 43_200) / 86_400 * 86_400;
                assert_eq!(timestamp % 86_400, 0);
                assert_eq!(age_label(timestamp, read_at), label, "{days} days, read at +{seconds_into_day}s");
            }
        }
    }

    /// Under a day old YouTube says "7 hours ago", and yt-dlp keeps the
    /// hour. Counted in days, a video from this morning read "yesterday"
    /// by the evening.
    #[test]
    fn ages_under_a_day_are_given_in_hours() {
        // A real pair: published 17:00, listed at 00:25 the next day (UTC).
        assert_eq!(age_label(1_796_317_200, 1_796_343_900), "7 hours ago");
        let page = parse_listing(&members(), ChannelTab::Videos, 1, 0).expect("readable");
        assert_eq!(page.entries[1].age.as_deref(), Some("7 hours ago"));

        let read_at: u64 = 1_796_343_900;
        let hours_ago = |hours: u64| {
            let on_the_hour = (read_at - hours * 3_600 + 1_800) / 3_600 * 3_600;
            assert_ne!(on_the_hour % 86_400, 0, "{hours} hours back is a midnight; pick another");
            age_label(on_the_hour, read_at)
        };
        assert_eq!(hours_ago(1), "1 hour ago");
        assert_eq!(hours_ago(13), "13 hours ago");
        assert_eq!(hours_ago(23), "23 hours ago");
        // Never "24 hours ago", even a second short of a whole day.
        assert_eq!(age_label(read_at - 86_399, read_at), "23 hours ago");
        // Minutes old: nothing to count yet.
        assert_eq!(age_label(read_at - 600, read_at), "today");
        // A date that sits on a midnight was rounded to a day and is counted in days.
        let midnight = 1_796_256_000; // 2026-12-03 00:00 UTC
        assert_eq!(age_label(midnight, midnight + 14 * 3_600), "yesterday");
        assert_eq!(age_label(midnight, midnight + 5 * 3_600), "today");
    }

    #[test]
    fn ages_by_number_of_days() {
        let read_at = 1_796_332_180;
        let days_ago = |days: u64| age_label(read_at - days * 86_400, read_at);
        assert_eq!(days_ago(0), "today");
        assert_eq!(days_ago(1), "yesterday");
        assert_eq!(days_ago(2), "2 days ago");
        assert_eq!(days_ago(6), "6 days ago");
        assert_eq!(days_ago(7), "1 week ago");
        assert_eq!(days_ago(13), "1 week ago");
        assert_eq!(days_ago(14), "2 weeks ago");
        assert_eq!(days_ago(29), "4 weeks ago");
        assert_eq!(days_ago(30), "1 month ago");
        assert_eq!(days_ago(364), "11 months ago");
        assert_eq!(days_ago(365), "1 year ago");
        assert_eq!(days_ago(800), "2 years ago");
    }

    #[test]
    fn odd_dates_do_not_break_the_age() {
        let read_at = 1_796_332_180;
        // A date in the future, by a little or by a lot.
        assert_eq!(age_label(read_at + 1, read_at), "today");
        assert_eq!(age_label(read_at + 86_400 * 400, read_at), "today");
        assert_eq!(age_label(u64::MAX, read_at), "today");
        // The extremes are only very old.
        assert_eq!(age_label(1, read_at), "57 years ago");
        assert!(age_label(0, u64::MAX).ends_with(" years ago"));
    }

    #[test]
    fn video_ids_are_checked_by_shape() {
        for id in ["aqz-KE-bpKQ", "x5kesu", "_GRRf6m91RM", "abcdefghijklmnopqrst"] {
            assert!(is_video_id(id), "{id}");
        }
        for id in ["", "short", "abcdefghijklmnopqrstu", "aqz KE-bpKQ", "aqz-KE-bpKQ?", "ünïcödé-id"] {
            assert!(!is_video_id(id), "{id}");
        }
    }

    #[test]
    fn a_page_goes_to_the_window_in_camel_case() {
        let page = parse_listing(&members(), ChannelTab::Videos, 1, 0).expect("readable");
        let wire = serde_json::to_value(&page).expect("serialisable");
        assert_eq!(
            wire["entries"][0],
            json!({
                "id": "faMlEnwYx6Y",
                "url": "https://www.youtube.com/watch?v=faMlEnwYx6Y",
                "title": "Extras - AMD Upgrade Luke",
                "duration": 2112,
                "views": null,
                "age": "3 days ago",
                "thumbnail": "https://i.ytimg.com/vi/faMlEnwYx6Y/mqdefault.jpg",
                "blocked": null,
                "membersOnly": true
            })
        );
        assert_eq!(wire["channel"], "Linus Tech Tips");
        assert_eq!(wire["nextStart"], Value::Null);
        assert_eq!(wire["tabMissing"], false);
        assert_eq!(wire["pageSize"], 50);
        assert_eq!(wire.as_object().map(|o| o.len()), Some(5));

        let more = parse_listing(&videos_51(), ChannelTab::Videos, 1, 0).expect("readable");
        assert_eq!(serde_json::to_value(&more).expect("serialisable")["nextStart"], 51);
    }

    #[test]
    fn tabs_are_named_as_the_window_names_them() {
        assert_eq!(serde_json::to_value(ChannelTab::Videos).ok(), Some(json!("videos")));
        assert_eq!(serde_json::to_value(ChannelTab::Shorts).ok(), Some(json!("shorts")));
        assert_eq!(serde_json::to_value(ChannelTab::Live).ok(), Some(json!("live")));
        assert_eq!(serde_json::from_value::<ChannelTab>(json!("live")).ok(), Some(ChannelTab::Live));
        assert!(serde_json::from_value::<ChannelTab>(json!("streams")).is_err());
        // What yt-dlp is asked for is a different matter.
        assert_eq!(ChannelTab::Live.path(), "streams");
    }
}
