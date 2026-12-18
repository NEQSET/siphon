//! A video's public numbers (views, likes, comments) and the stats files
//! made from them.
//!
//! The numbers are read once, when a link is looked up just before it is
//! downloaded. They travel with the download through the window and come
//! back here to be written out, as a text file, a CSV file for Excel, or
//! both. By then they have been through the window and perhaps a saved
//! file, so nothing about them is taken on trust when the files are made.
//!
//! What a file holds is the user's choice: each `Field` can be left out.

use crate::channel::is_video_id;
use crate::ytdlp::{count, text};
use crate::{AppState, settings};
use chrono::{FixedOffset, TimeZone};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fmt::Write as _;
use std::fs::OpenOptions;
use std::io::{ErrorKind, Write as _};
use std::path::{Path, PathBuf};
use tauri::{AppHandle, State, Url};

/// The most rows one stats file may hold.
const MAX_ROWS: usize = 5_000;
/// How many names ("... (2)", "... (3)") are tried before giving up.
const MAX_NAME_TRIES: u32 = 100;
/// Longest title made from an Instagram caption, in characters.
const CAPTION_TITLE_CHARS: usize = 80;

/// Excel holds 32,767 characters in one cell, and counts an emoji as two.
/// Cells are kept under this many, counted the way Excel counts.
const CELL_UNITS: usize = 32_000;
/// Ends a cell that had to be cut to fit.
const CUT_MARK: &str = " […]";

const DAY: &str = "%Y-%m-%d";
const MINUTE: &str = "%Y-%m-%d %H:%M";
/// No colons: they cannot be part of a file name.
const FILE_STAMP: &str = "%Y-%m-%d %H-%M-%S";

/// Width of the label column in the text file.
const LABEL_WIDTH: usize = 15;
/// Length of the line drawn between two videos in the text file.
const RULE_WIDTH: usize = 60;

/// A video's public numbers, as read just before it was downloaded.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoStats {
    /// Identifies the video: "<site>:<id>", or the link when the site gives no proper id.
    key: String,
    title: String,
    url: String,
    /// "YouTube", "YouTube Short", "Instagram", "X", ... ("" when unknown).
    #[serde(default)]
    site: String,
    #[serde(default)]
    channel: Option<String>,
    /// "2026-11-17"
    #[serde(default)]
    uploaded: Option<String>,
    #[serde(default)]
    views: Option<u64>,
    #[serde(default)]
    likes: Option<u64>,
    #[serde(default)]
    comments: Option<u64>,
    /// YouTube only gives a rounded comment count from 1,000 up.
    #[serde(default)]
    comments_rounded: bool,
    #[serde(default)]
    description: Option<String>,
    /// When the numbers were read (Unix seconds); 0 when unknown.
    #[serde(default)]
    fetched_at: u64,
}

/// The time now (Unix seconds), and how far this PC's clock is from UTC.
pub fn local_clock() -> (u64, FixedOffset) {
    let now = chrono::Local::now();
    (u64::try_from(now.timestamp()).unwrap_or(0), *now.offset())
}

/// A moment written the way a clock set to `offset` shows it. `None` for a
/// time too far off for the calendar, which can only come from bad data.
fn local_time(unix: u64, offset: FixedOffset, format: &str) -> Option<String> {
    let moment = offset.timestamp_opt(i64::try_from(unix).ok()?, 0).single()?;
    let mut out = String::new();
    // `write!` reports a failure where `to_string()` would stop the app.
    write!(out, "{}", moment.format(format)).ok()?;
    Some(out)
}

/// Every character that programs on Windows show as the start of a new line.
fn is_line_break(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{000B}' | '\u{000C}' | '\u{0085}' | '\u{2028}' | '\u{2029}')
}

/// The first line of a caption with anything on it, at a title's length.
fn caption_title(caption: &str) -> Option<String> {
    let line = caption.split(is_line_break).map(str::trim).find(|line| !line.is_empty())?;
    if line.chars().count() <= CAPTION_TITLE_CHARS {
        return Some(line.to_string());
    }
    let start: String = line.chars().take(CAPTION_TITLE_CHARS).collect();
    Some(format!("{}…", start.trim_end()))
}

/// "20141110" as "2014-11-10".
fn dashed_date(date: &str) -> Option<String> {
    if date.len() != 8 || !date.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut out = String::with_capacity(10);
    for (i, digit) in date.chars().enumerate() {
        if i == 4 || i == 6 {
            out.push('-');
        }
        out.push(digit);
    }
    Some(out)
}

/// Query keys that only record who shared a link, or how.
const TRACKING_KEYS: [&str; 5] = ["igsh", "igshid", "si", "fbclid", "mibextid"];
/// Sites where nothing after the "?" is part of a post's address.
const NO_QUERY_HOSTS: [&str; 3] = ["instagram.com", "x.com", "twitter.com"];

fn is_tracking(pair: &str) -> bool {
    let key = pair.split('=').next().unwrap_or(pair);
    TRACKING_KEYS.contains(&key) || key.starts_with("utm_")
}

/// A link without the parts that share buttons add to follow people
/// around. The stats file is made to be passed on, and these would tell
/// its reader which account or app the link was copied from.
pub fn clean_link(url: &str) -> String {
    let Ok(mut parsed) = Url::parse(url) else {
        return url.to_string();
    };
    let Some(query) = parsed.query().map(str::to_string) else {
        return url.to_string();
    };
    let host = parsed.host_str().unwrap_or("");
    let host = host.strip_prefix("www.").unwrap_or(host);
    let kept: Vec<&str> = if NO_QUERY_HOSTS.contains(&host) {
        Vec::new()
    } else {
        query.split('&').filter(|pair| !is_tracking(pair)).collect()
    };
    // Nothing to remove: hand the link back exactly as it was typed.
    if kept.len() == query.split('&').count() {
        return url.to_string();
    }
    let rest = kept.join("&");
    parsed.set_query(if kept.is_empty() { None } else { Some(&rest) });
    parsed.into()
}

/// Pick a video's public numbers out of what yt-dlp reported for it.
///
/// Only the handful of keys named below are read. In particular the
/// "comments" list, which holds what other people wrote, is never touched.
/// `typed_url` is the link as it was pasted, `now` stands in for the time
/// of reading when yt-dlp gives none, and `offset` is the PC's distance
/// from UTC, which decides the day a video counts as uploaded on.
pub fn video_stats(v: &Value, typed_url: &str, now: u64, offset: FixedOffset) -> VideoStats {
    // "Generic" is yt-dlp's name for a bare file link on a site it does not know.
    let extractor = text(v, "extractor_key").filter(|key| !key.is_empty() && *key != "Generic");
    let id = text(v, "id").unwrap_or("");
    let is_short = extractor == Some("Youtube") && text(v, "media_type") == Some("short");
    let site = match extractor {
        Some("Youtube") if is_short => "YouTube Short",
        Some("Youtube") => "YouTube",
        Some("Instagram") => "Instagram",
        Some("Twitter") => "X",
        Some(other) => other,
        None => "",
    };
    let url = if is_short && is_video_id(id) {
        // yt-dlp reports every YouTube video as "watch?v=". This is the
        // address a Short is known by.
        format!("https://www.youtube.com/shorts/{id}")
    } else {
        clean_link(text(v, "webpage_url").filter(|url| !url.is_empty()).unwrap_or(typed_url))
    };
    let key = match extractor {
        Some(extractor) if !id.is_empty() => format!("{extractor}:{id}"),
        // Without a proper id the link has to do: two different file
        // links must not be taken for the same video.
        _ => url.clone(),
    };
    let description = text(v, "description").filter(|d| !d.is_empty());
    // yt-dlp calls every reel "Video by <user>", which would make all the
    // rows from one account look alike. The caption tells them apart.
    let from_caption = if extractor == Some("Instagram") { description.and_then(caption_title) } else { None };
    let title = from_caption.unwrap_or_else(|| {
        let title = text(v, "title").map(str::trim).filter(|t| !t.is_empty());
        title.unwrap_or("Untitled").to_string()
    });
    let name = |key| text(v, key).filter(|name| !name.is_empty());
    // The exact moment says which day it was here. The bare date that
    // yt-dlp also gives is the day in UTC, and only a fallback.
    let uploaded = count(v, "timestamp")
        .filter(|t| *t > 0)
        .and_then(|t| local_time(t, offset, DAY))
        .or_else(|| dashed_date(text(v, "upload_date")?));
    let comments = count(v, "comment_count");
    VideoStats {
        key,
        title,
        url,
        site: site.to_string(),
        channel: name("channel").or_else(|| name("uploader")).map(str::to_string),
        uploaded,
        views: count(v, "view_count"),
        likes: count(v, "like_count"),
        comments,
        comments_rounded: extractor == Some("Youtube") && comments.is_some_and(|n| n >= 1000),
        description: description.map(str::to_string),
        fetched_at: count(v, "epoch").filter(|t| *t > 0).unwrap_or(now),
    }
}

/// The kinds of stats file.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StatsFormat {
    Txt,
    Csv,
}

impl StatsFormat {
    fn extension(self) -> &'static str {
        match self {
            StatsFormat::Txt => "txt",
            StatsFormat::Csv => "csv",
        }
    }
}

/// One thing a stats file can say about a video. The user ticks the ones
/// they want, and a file holds those and nothing else.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Title,
    Views,
    Likes,
    Comments,
    Description,
    Link,
    Uploaded,
    Channel,
    Site,
    Files,
    /// When the numbers were read.
    AsOf,
}

impl Field {
    /// Every field, in the order the window offers them.
    pub const ALL: [Field; 11] = [
        Field::Title,
        Field::Views,
        Field::Likes,
        Field::Comments,
        Field::Description,
        Field::Link,
        Field::Uploaded,
        Field::Channel,
        Field::Site,
        Field::Files,
        Field::AsOf,
    ];

    /// What the window and the settings file call it.
    pub fn name(self) -> &'static str {
        match self {
            Field::Title => "title",
            Field::Views => "views",
            Field::Likes => "likes",
            Field::Comments => "comments",
            Field::Description => "description",
            Field::Link => "link",
            Field::Uploaded => "uploaded",
            Field::Channel => "channel",
            Field::Site => "site",
            Field::Files => "files",
            Field::AsOf => "asOf",
        }
    }
}

/// The fields the user ticked.
#[derive(Debug, Clone, PartialEq)]
pub struct Fields(Vec<Field>);

impl Fields {
    pub fn all() -> Self {
        Self(Field::ALL.to_vec())
    }

    /// The fields named in `names`. The names have been through the window
    /// and the settings file: one this version does not know is left out,
    /// and so is a second mention of the same field.
    pub fn from_names<S: AsRef<str>>(names: &[S]) -> Self {
        let named = |field: &Field| names.iter().any(|name| name.as_ref() == field.name());
        Self(Field::ALL.iter().copied().filter(named).collect())
    }

    pub fn names(&self) -> Vec<String> {
        self.0.iter().map(|field| field.name().to_string()).collect()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn has(&self, field: Field) -> bool {
        self.0.contains(&field)
    }

    /// Whether any of the numbers that change from day to day is wanted.
    fn has_numbers(&self) -> bool {
        self.has(Field::Views) || self.has(Field::Likes) || self.has(Field::Comments)
    }
}

/// One line of a stats file: a video and the files downloaded from it.
#[derive(Debug, Deserialize)]
pub struct StatsRow {
    #[serde(flatten)]
    stats: VideoStats,
    #[serde(default)]
    files: Vec<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedStats {
    folder: String,
    /// Full paths of the files that were written.
    files: Vec<String>,
    /// Rows that could not be written.
    skipped: usize,
}

/// Text for a place that holds a single line: every run of line breaks and
/// control characters becomes one space. A title must not be able to start
/// a line of its own, where it could pass for another field.
fn one_line(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_run = false;
    for c in text.chars() {
        if c.is_control() || is_line_break(c) {
            if !in_run {
                out.push(' ');
            }
            in_run = true;
        } else {
            out.push(c);
            in_run = false;
        }
    }
    out.trim().to_string()
}

/// A description with ordinary line breaks only: every kind of break
/// becomes a line feed, and other control characters (tabs aside) go.
/// Empty lines at the start and the end are dropped.
fn tidy_description(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\r' && chars.peek() == Some(&'\n') {
            // The line feed that follows stands for the pair.
            continue;
        }
        if is_line_break(c) {
            out.push('\n');
        } else if c == '\t' || !c.is_control() {
            out.push(c);
        }
    }
    let lines: Vec<&str> = out.split('\n').collect();
    let has_text = |line: &&str| !line.trim().is_empty();
    match (lines.iter().position(has_text), lines.iter().rposition(has_text)) {
        (Some(first), Some(last)) => lines.get(first..=last).unwrap_or_default().join("\n"),
        _ => String::new(),
    }
}

/// A row with its text made safe to write. Both kinds of file are made from
/// this, so neither can get text the other was protected from. An empty
/// text means there is nothing to show.
struct Tidy {
    title: String,
    views: Option<u64>,
    likes: Option<u64>,
    comments: Option<u64>,
    /// The comment count is YouTube's rounded one.
    rounded: bool,
    uploaded: String,
    channel: String,
    site: String,
    link: String,
    /// File names only. A full path would put the names of the user's
    /// folders into a file that is made to be passed on.
    files: Vec<String>,
    /// When the numbers were read, to the minute.
    as_of: String,
    description: String,
}

impl Tidy {
    fn new(row: &StatsRow, offset: FixedOffset) -> Self {
        let stats = &row.stats;
        let line = |value: &Option<String>| value.as_deref().map(one_line).unwrap_or_default();
        let title = one_line(&stats.title);
        let as_of = if stats.fetched_at > 0 { local_time(stats.fetched_at, offset, MINUTE) } else { None };
        Self {
            title: if title.is_empty() { "Untitled".into() } else { title },
            views: stats.views,
            likes: stats.likes,
            comments: stats.comments,
            rounded: stats.comments_rounded && stats.comments.is_some(),
            uploaded: line(&stats.uploaded),
            channel: line(&stats.channel),
            site: one_line(&stats.site),
            // Cleaned here as well: a row made for a download that has no
            // numbers carries the link exactly as it was pasted.
            link: one_line(&clean_link(&stats.url)),
            files: row
                .files
                .iter()
                .map(|file| one_line(file.rsplit(['\\', '/']).next().unwrap_or(file)))
                .filter(|name| !name.is_empty())
                .collect(),
            as_of: as_of.unwrap_or_default(),
            description: stats.description.as_deref().map(tidy_description).unwrap_or_default(),
        }
    }
}

/// 23642161 as "23,642,161".
pub fn group_thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// What the time a link was read is called, in both kinds of file. Next to
/// views, likes or comments it says how old those numbers are. A file
/// without any of them has no numbers to speak of, so there it is the rest
/// (the title, the description) that is "as of" that time.
fn as_of_label(fields: &Fields) -> &'static str {
    if fields.has_numbers() { "Numbers as of" } else { "Details as of" }
}

/// One line of the text file: a label, padded so the values line up.
fn labelled(label: &str, value: &str) -> String {
    format!("   {label:<LABEL_WIDTH$}{value}")
}

/// The stats as a text file to read in Notepad, holding the chosen fields.
pub fn render_text(rows: &[StatsRow], fields: &Fields, saved_at: u64, offset: FixedOffset) -> String {
    let rows: Vec<Tidy> = rows.iter().map(|row| Tidy::new(row, offset)).collect();
    let videos = if rows.len() == 1 { "1 video".to_string() } else { format!("{} videos", rows.len()) };
    let mut lines: Vec<String> = vec![
        "Siphon stats".into(),
        match local_time(saved_at, offset, MINUTE) {
            Some(time) => format!("Saved {time} · {videos}"),
            None => videos,
        },
    ];
    // The notes on the numbers belong in a file that has numbers in it.
    if fields.has_numbers() {
        lines.push("Numbers are as they were when Siphon read each link, just before downloading.".into());
        if fields.has(Field::AsOf) {
            lines.push("The exact time is on each video's \"Numbers as of\" line.".into());
        }
    }
    if fields.has(Field::Comments) && rows.iter().any(|row| row.rounded) {
        lines.push("\"about\" means YouTube only gives a rounded comment count from 1,000 up.".into());
    }

    let number = |n: Option<u64>| n.map(group_thousands).unwrap_or_else(|| "not available".into());
    for (i, row) in rows.iter().enumerate() {
        lines.push(String::new());
        lines.push("-".repeat(RULE_WIDTH));
        lines.push(if fields.has(Field::Title) {
            format!("{}. {}", i + 1, row.title)
        } else {
            format!("Video {}", i + 1)
        });
        if fields.has(Field::Views) {
            lines.push(labelled("Views", &number(row.views)));
        }
        if fields.has(Field::Likes) {
            lines.push(labelled("Likes", &number(row.likes)));
        }
        if fields.has(Field::Comments) {
            let comments = number(row.comments);
            lines.push(labelled("Comments", &if row.rounded { format!("about {comments}") } else { comments }));
        }
        for (field, label, value) in [
            (Field::Uploaded, "Uploaded", &row.uploaded),
            (Field::Channel, "Channel", &row.channel),
            (Field::Site, "Site", &row.site),
            (Field::Link, "Link", &row.link),
        ] {
            if fields.has(field) && !value.is_empty() {
                lines.push(labelled(label, value));
            }
        }
        if fields.has(Field::Files) {
            let mut files = row.files.iter();
            if let Some(first) = files.next() {
                lines.push(labelled(if row.files.len() == 1 { "File" } else { "Files" }, first));
                // Further names go under the first one.
                lines.extend(files.map(|name| labelled("", name)));
            }
        }
        if fields.has(Field::AsOf) && !row.as_of.is_empty() {
            lines.push(labelled(as_of_label(fields), &row.as_of));
        }
        if fields.has(Field::Description) && !row.description.is_empty() {
            lines.push(String::new());
            lines.push("   Description".into());
            // Every line is set in from the edge, so nothing in a
            // description can pass for a field or for the next video.
            lines.extend(row.description.split('\n').map(|line| {
                if line.trim().is_empty() { String::new() } else { format!("     {line}") }
            }));
        }
    }
    // Notepad and other Windows programs expect CRLF.
    let mut text = lines.join("\r\n");
    text.push_str("\r\n");
    text
}

/// One CSV field: in quotes, with the quotes inside it doubled.
///
/// Excel does not take a cell as it is written. One that starts with "=",
/// "+", "-" or "@" (in their full-width forms too) is run as a formula, and
/// titles and captions are written by strangers. One that looks like a
/// number or a date is changed as well: "00123" becomes 123, "1/2" becomes
/// a date, and a real date shows as "########" until its column is widened.
///
/// So any text that does not begin with a letter gets a TAB put in front of
/// it, inside the quotes. Excel then keeps the cell as plain text, exactly
/// as written. This is the guard OWASP gives against formulas, and opening
/// such files in Excel showed that it stops the other changes too. Ordinary
/// titles begin with a letter and are left untouched.
///
/// It has a price: the TAB stays in the cell, so it comes along when the
/// cell is copied, or when the file is read by a program other than Excel.
/// Text that begins with a letter and still reads as a date ("March 5") is
/// knowingly left to Excel.
pub fn csv_field(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 3);
    out.push('"');
    if text.chars().next().is_some_and(|first| !first.is_alphabetic()) {
        out.push('\t');
    }
    for c in text.chars() {
        if c == '"' {
            out.push('"');
        }
        out.push(c);
    }
    out.push('"');
    out
}

fn utf16_units(text: &str) -> usize {
    text.chars().map(char::len_utf16).sum()
}

/// A description on one line. A CSV file cannot say how tall a row should
/// be, and a cell with line breaks makes Excel draw rows half a screen high.
fn description_line(description: &str) -> String {
    let lines: Vec<&str> = description.split('\n').map(str::trim).filter(|l| !l.is_empty()).collect();
    lines.join(" | ")
}

/// Text short enough for one Excel cell, cut at a whole character and
/// marked when something had to go. What does not fit into a cell can
/// spill over into the cells after it, where it would stand without the
/// guard that `csv_field` gives.
fn fit_cell(text: &str) -> String {
    // One unit is kept back for the TAB that `csv_field` may put in front.
    if utf16_units(text) < CELL_UNITS - 1 {
        return text.to_string();
    }
    let room = CELL_UNITS - 2 - utf16_units(CUT_MARK);
    let mut kept = String::new();
    let mut used = 0;
    // Whole characters only: half an emoji would be unreadable.
    for c in text.chars() {
        used += c.len_utf16();
        if used > room {
            break;
        }
        kept.push(c);
    }
    format!("{}{CUT_MARK}", kept.trim_end())
}

/// A number as a CSV cell; an empty cell when it is not known.
fn number_cell(n: Option<u64>) -> String {
    format!("\"{}\"", n.map(|n| n.to_string()).unwrap_or_default())
}

/// Text as a CSV cell. Only a description is ever long in practice, but
/// every text here has been through the window, so each cell is held to
/// the limit.
fn text_cell(text: &str) -> String {
    csv_field(&fit_cell(text))
}

/// One column of the CSV file: its heading, the field it belongs to, and
/// how its cell is made from a row.
struct Column {
    heading: &'static str,
    field: Field,
    cell: fn(&Tidy) -> String,
}

/// The columns of the CSV file, in the order they are written. The comment
/// count and the note on its rounding are two columns of one field: they
/// come and go together. The heading of the read time is the one for a
/// file with numbers in it; `as_of_label` has the other.
const COLUMNS: [Column; 12] = [
    Column { heading: "Title", field: Field::Title, cell: |row| text_cell(&row.title) },
    Column { heading: "Views", field: Field::Views, cell: |row| number_cell(row.views) },
    Column { heading: "Likes", field: Field::Likes, cell: |row| number_cell(row.likes) },
    Column { heading: "Comments", field: Field::Comments, cell: |row| number_cell(row.comments) },
    Column {
        heading: "Comments note",
        field: Field::Comments,
        cell: |row| text_cell(if row.rounded { "rounded by YouTube" } else { "" }),
    },
    Column { heading: "Uploaded", field: Field::Uploaded, cell: |row| text_cell(&row.uploaded) },
    Column { heading: "Channel", field: Field::Channel, cell: |row| text_cell(&row.channel) },
    Column { heading: "Site", field: Field::Site, cell: |row| text_cell(&row.site) },
    Column { heading: "Link", field: Field::Link, cell: |row| text_cell(&row.link) },
    Column { heading: "Files", field: Field::Files, cell: |row| text_cell(&row.files.join(" | ")) },
    Column { heading: "Numbers as of", field: Field::AsOf, cell: |row| text_cell(&row.as_of) },
    Column {
        heading: "Description",
        field: Field::Description,
        cell: |row| text_cell(&description_line(&row.description)),
    },
];

/// The stats as a CSV file made for Excel, with the columns of the chosen fields.
pub fn render_csv(rows: &[StatsRow], fields: &Fields, offset: FixedOffset) -> String {
    let columns: Vec<&Column> = COLUMNS.iter().filter(|column| fields.has(column.field)).collect();
    // Excel reads a CSV file as UTF-8 only when it starts with this mark.
    // Without it, every letter outside plain English comes out garbled.
    let mut out = String::from("\u{FEFF}");
    let headings: Vec<&str> = columns
        .iter()
        .map(|column| if column.field == Field::AsOf { as_of_label(fields) } else { column.heading })
        .collect();
    out.push_str(&headings.join(","));
    out.push_str("\r\n");
    for row in rows.iter().map(|row| Tidy::new(row, offset)) {
        let cells: Vec<String> = columns.iter().map(|column| (column.cell)(&row)).collect();
        out.push_str(&cells.join(","));
        out.push_str("\r\n");
    }
    out
}

/// The rows as the window sent them, each one checked on its own. A row
/// that does not fit is left out and counted, so that one damaged entry
/// does not cost the user the whole file.
fn read_rows(rows: Vec<Value>) -> (Vec<StatsRow>, usize) {
    let sent = rows.len();
    let kept: Vec<StatsRow> = rows
        .into_iter()
        .take(MAX_ROWS)
        .filter_map(|row| serde_json::from_value(row).ok())
        .collect();
    let skipped = sent - kept.len();
    (kept, skipped)
}

/// "Siphon stats 2026-12-04 15-30-05": what a stats file is called, without its ending.
fn file_stem(now: u64, offset: FixedOffset) -> String {
    match local_time(now, offset, FILE_STAMP) {
        Some(stamp) => format!("Siphon stats {stamp}"),
        None => "Siphon stats".into(),
    }
}

/// Write a file that must not be there yet. Nothing is ever overwritten,
/// and a file that could not be written in full is not left behind.
fn write_new(path: &Path, text: &str) -> std::io::Result<()> {
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
    let written = file.write_all(text.as_bytes());
    if written.is_err() {
        drop(file);
        let _ = std::fs::remove_file(path);
    }
    written
}

/// Write the files, each given as (ending, text), next to each other under
/// one name. When that name is taken for any of them, all of them move on
/// to "name (2)", "name (3)" and so on, so a text file and its CSV file
/// always belong together visibly.
fn write_together(dir: &Path, stem: &str, outputs: &[(&str, String)]) -> Result<Vec<PathBuf>, String> {
    'names: for n in 1..=MAX_NAME_TRIES {
        let stem = if n == 1 { stem.to_string() } else { format!("{stem} ({n})") };
        let mut written: Vec<PathBuf> = Vec::new();
        for (ending, text) in outputs {
            let name = format!("{stem}.{ending}");
            let path = dir.join(&name);
            match write_new(&path, text) {
                Ok(()) => written.push(path),
                Err(e) if e.kind() == ErrorKind::AlreadyExists => {
                    // Give this name up for all of them, including the
                    // ones it worked for.
                    for earlier in &written {
                        let _ = std::fs::remove_file(earlier);
                    }
                    continue 'names;
                }
                Err(e) => {
                    return Err(match written.first().and_then(|first| first.file_name()) {
                        Some(first) => {
                            format!("Saved {}, but could not save {name}: {e}", first.to_string_lossy())
                        }
                        None => e.to_string(),
                    });
                }
            }
        }
        return Ok(written);
    }
    Err("The download folder already holds too many stats files with this name".into())
}

/// The fields a stats file was asked to hold, or why no file can be made.
fn wanted_fields(names: &[String]) -> Result<Fields, String> {
    let fields = Fields::from_names(names);
    if fields.is_empty() {
        return Err("Tick at least one thing for the file to hold.".into());
    }
    Ok(fields)
}

/// Write the stats of the given videos into the download folder, in each
/// of the given formats. `fields` names what the files should hold.
#[tauri::command(async)]
pub fn save_stats(
    app: AppHandle,
    state: State<'_, AppState>,
    rows: Vec<Value>,
    formats: Vec<StatsFormat>,
    fields: Vec<String>,
) -> Result<SavedStats, String> {
    let mut wanted: Vec<StatsFormat> = Vec::new();
    for format in formats {
        if !wanted.contains(&format) {
            wanted.push(format);
        }
    }
    if wanted.is_empty() {
        return Err("Choose text file, CSV or both.".into());
    }
    let fields = wanted_fields(&fields)?;
    let (rows, skipped) = read_rows(rows);
    if rows.is_empty() {
        return Err("There is nothing to save.".into());
    }
    let (_, dir) = settings::download_folder(&app, &state.paths)?;

    let (now, offset) = local_clock();
    // Everything is put together in memory before the first file is
    // made, so that only the disk can still get in the way.
    let outputs: Vec<(&str, String)> = wanted
        .iter()
        .map(|format| {
            let text = match format {
                StatsFormat::Txt => render_text(&rows, &fields, now, offset),
                StatsFormat::Csv => render_csv(&rows, &fields, offset),
            };
            (format.extension(), text)
        })
        .collect();
    let files = write_together(&dir, &file_stem(now, offset), &outputs)?;
    Ok(SavedStats {
        folder: dir.to_string_lossy().into_owned(),
        files: files.iter().map(|file| file.to_string_lossy().into_owned()).collect(),
        skipped,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const YOUTUBE: &str = include_str!("../tests/fixtures/video_youtube.json");
    const SHORT: &str = include_str!("../tests/fixtures/video_youtube_short.json");
    const INSTAGRAM: &str = include_str!("../tests/fixtures/video_instagram.json");
    const DAILYMOTION: &str = include_str!("../tests/fixtures/video_dailymotion.json");
    const X: &str = include_str!("../tests/fixtures/video_x.json");
    const INSTAGRAM_POST: &str = include_str!("../tests/fixtures/playlist_instagram_post.json");

    /// 2026-12-04 00:00 UTC.
    const DEC_4: u64 = 1_796_342_400;
    /// 2026-12-04 15:30 where the clock is five and a half hours ahead of UTC.
    const SAVED_AT: u64 = DEC_4 + 10 * 3600;
    /// 15:12 on the same day, by the same clock.
    const READ_AT: u64 = DEC_4 + 9 * 3600 + 42 * 60;

    /// The first line of a CSV file that holds everything, as it has been
    /// since before there was a choice.
    const ALL_HEADINGS: &str =
        "Title,Views,Likes,Comments,Comments note,Uploaded,Channel,Site,Link,Files,Numbers as of,Description";

    fn utc() -> FixedOffset {
        FixedOffset::east_opt(0).expect("a valid offset")
    }

    /// Indian Standard Time.
    fn ist() -> FixedOffset {
        FixedOffset::east_opt(5 * 3600 + 30 * 60).expect("a valid offset")
    }

    fn fixture(json: &str) -> Value {
        serde_json::from_str(json).expect("the fixture is valid JSON")
    }

    /// The stats of a fixture, read with a typed link that must not be used
    /// when yt-dlp reports the address itself.
    fn stats_of(json: &str) -> VideoStats {
        video_stats(&fixture(json), "https://typed.example/link", 7, ist())
    }

    /// The row the window makes for a download it has no numbers for.
    fn bare(title: &str, url: &str) -> StatsRow {
        StatsRow {
            stats: VideoStats {
                key: format!("job:{url}"),
                title: title.to_string(),
                url: url.to_string(),
                site: String::new(),
                channel: None,
                uploaded: None,
                views: None,
                likes: None,
                comments: None,
                comments_rounded: false,
                description: None,
                fetched_at: 0,
            },
            files: Vec::new(),
        }
    }

    /// Big Buck Bunny as it stands in the sample of the stats file.
    fn bunny() -> StatsRow {
        let mut stats = stats_of(YOUTUBE);
        stats.fetched_at = READ_AT;
        StatsRow { stats, files: vec!["Big Buck Bunny … [aqz-KE-bpKQ] 1080p.mp4".to_string()] }
    }

    fn text_of(rows: &[StatsRow]) -> String {
        render_text(rows, &Fields::all(), SAVED_AT, ist())
    }

    /// The lines of a text file, having checked that it uses CRLF throughout.
    fn text_lines(text: &str) -> Vec<&str> {
        let body = text.strip_suffix("\r\n").expect("the file ends with a line break");
        assert!(!body.replace("\r\n", "").contains(['\r', '\n']), "a bare line break in {text:?}");
        body.split("\r\n").collect()
    }

    /// Split a CSV file into records and cells the way a spreadsheet does.
    fn parse_csv(text: &str) -> Vec<Vec<String>> {
        let mut records = Vec::new();
        let mut record = Vec::new();
        let mut cell = String::new();
        let mut quoted = false;
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '"' if quoted && chars.peek() == Some(&'"') => {
                    chars.next();
                    cell.push('"');
                }
                '"' => quoted = !quoted,
                ',' if !quoted => record.push(std::mem::take(&mut cell)),
                '\r' if !quoted && chars.peek() == Some(&'\n') => {
                    chars.next();
                    record.push(std::mem::take(&mut cell));
                    records.push(std::mem::take(&mut record));
                }
                c => cell.push(c),
            }
        }
        assert!(!quoted, "a quote was left open");
        assert!(cell.is_empty() && record.is_empty(), "the file does not end with a line break");
        records
    }

    /// The cells of the rows of a CSV file made from `rows`, without the header.
    fn csv_cells(rows: &[StatsRow]) -> Vec<Vec<String>> {
        let csv = render_csv(rows, &Fields::all(), ist());
        let mut records = parse_csv(csv.strip_prefix('\u{FEFF}').expect("a byte order mark"));
        assert_eq!(records.remove(0).join(","), ALL_HEADINGS);
        assert!(records.iter().all(|record| record.len() == 12));
        records
    }

    /// A folder of this test's own, somewhere it is safe to write.
    fn fresh_folder(name: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|since| since.as_nanos())
            .unwrap_or(0);
        let unique = format!("siphon-test-{}-{name}-{nanos}", std::process::id());
        let dir = std::env::temp_dir().join(unique);
        std::fs::create_dir(&dir).expect("a fresh folder");
        dir
    }

    fn names_in(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .expect("the folder can be read")
            .map(|entry| entry.expect("an entry").file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    // ----- reading the numbers -----

    #[test]
    fn a_youtube_video() {
        let stats = stats_of(YOUTUBE);
        assert_eq!(stats.key, "Youtube:aqz-KE-bpKQ");
        assert_eq!(stats.title, "Big Buck Bunny 60fps 4K - Official Blender Foundation Short Film");
        assert_eq!(stats.url, "https://www.youtube.com/watch?v=aqz-KE-bpKQ");
        assert_eq!(stats.site, "YouTube");
        assert_eq!(stats.channel.as_deref(), Some("Blender"));
        assert_eq!(stats.views, Some(23_642_161));
        assert_eq!(stats.likes, Some(110_645));
        assert_eq!(stats.comments, Some(5200));
        assert!(stats.comments_rounded);
        assert_eq!(stats.fetched_at, 1_796_332_031);
        let description = stats.description.expect("a description");
        assert!(description.starts_with("UHD High Frame rate version"));
        assert!(description.contains("\n\nLearn more"));
    }

    #[test]
    fn the_upload_day_is_the_day_on_this_pc() {
        // Uploaded at 14:05 UTC on 10 November 2014.
        let v = fixture(YOUTUBE);
        let day = |offset: FixedOffset| video_stats(&v, "", 0, offset).uploaded;
        assert_eq!(day(utc()).as_deref(), Some("2014-11-10"));
        assert_eq!(day(ist()).as_deref(), Some("2014-11-10"));
        // Ten hours ahead it was already the next day, and far enough behind it was still the 9th.
        assert_eq!(day(FixedOffset::east_opt(10 * 3600).expect("valid")).as_deref(), Some("2014-11-11"));
        assert_eq!(day(FixedOffset::west_opt(15 * 3600).expect("valid")).as_deref(), Some("2014-11-09"));
    }

    #[test]
    fn the_upload_day_falls_back_to_the_date_ytdlp_gives() {
        let day = |v: Value| video_stats(&v, "https://example.com/v", 0, ist()).uploaded;
        assert_eq!(day(json!({ "upload_date": "20170501" })).as_deref(), Some("2017-05-01"));
        assert_eq!(day(json!({ "timestamp": null, "upload_date": "20170501" })).as_deref(), Some("2017-05-01"));
        assert_eq!(day(json!({ "timestamp": -5, "upload_date": "19650101" })).as_deref(), Some("1965-01-01"));
        // A moment the calendar cannot hold is passed over, not crashed on.
        assert_eq!(day(json!({ "timestamp": u64::MAX, "upload_date": "20170501" })).as_deref(), Some("2017-05-01"));
        assert_eq!(day(json!({ "timestamp": i64::MAX })), None);
        assert_eq!(day(json!({ "upload_date": "201" })), None);
        assert_eq!(day(json!({ "upload_date": "2017-05-01" })), None);
        assert_eq!(day(json!({ "upload_date": "２０１７０５０１" })), None);
        assert_eq!(day(json!({ "upload_date": "2017050é" })), None);
        assert_eq!(day(json!({ "upload_date": 20170501 })), None);
        assert_eq!(day(json!({})), None);
    }

    #[test]
    fn a_youtube_short() {
        let stats = stats_of(SHORT);
        assert_eq!(stats.site, "YouTube Short");
        assert_eq!(stats.url, "https://www.youtube.com/shorts/ljj8nhLYt6A");
        // The same video is the same video, whichever address it was pasted as.
        assert_eq!(stats.key, "Youtube:ljj8nhLYt6A");
        assert_eq!(stats.comments, Some(52));
        assert!(!stats.comments_rounded);
        assert_eq!(stats.views, Some(14_826));
        assert_eq!(stats.uploaded.as_deref(), Some("2026-11-17"));
    }

    #[test]
    fn a_short_with_an_odd_id_keeps_the_address_ytdlp_gave() {
        let v = json!({
            "extractor_key": "Youtube",
            "media_type": "short",
            "id": "not/an id",
            "webpage_url": "https://www.youtube.com/watch?v=whatever&si=abc"
        });
        let stats = video_stats(&v, "https://typed.example/", 0, utc());
        assert_eq!(stats.site, "YouTube Short");
        assert_eq!(stats.url, "https://www.youtube.com/watch?v=whatever");
    }

    #[test]
    fn an_instagram_reel() {
        let stats = stats_of(INSTAGRAM);
        assert_eq!(stats.site, "Instagram");
        assert_eq!(stats.key, "Instagram:Cexample123");
        // Not "Video by example_account", which every reel of the account would share.
        assert_eq!(stats.title, "“First line” of a caption 🙂");
        assert_eq!(stats.url, "https://www.instagram.com/reel/Cexample123/");
        assert_eq!(stats.channel.as_deref(), Some("example_account"));
        assert_eq!(stats.views, None);
        assert_eq!(stats.likes, Some(971_210));
        assert_eq!(stats.comments, Some(15_679));
        // Only YouTube rounds.
        assert!(!stats.comments_rounded);
        assert_eq!(stats.uploaded.as_deref(), Some("2022-08-26"));
        assert_eq!(
            stats.description.as_deref(),
            Some("\n“First line” of a caption 🙂\n\n@someone look at this #example")
        );
    }

    #[test]
    fn an_instagram_reel_without_a_caption_keeps_its_title() {
        for caption in [json!(null), json!(""), json!(" \n\t\r\n "), json!(5)] {
            let v = json!({ "extractor_key": "Instagram", "id": "C1", "title": "Video by someone", "description": caption });
            assert_eq!(video_stats(&v, "", 0, utc()).title, "Video by someone", "{caption}");
        }
    }

    #[test]
    fn a_dailymotion_video() {
        let stats = stats_of(DAILYMOTION);
        assert_eq!(stats.site, "Dailymotion");
        assert_eq!(stats.key, "Dailymotion:x5kesuj");
        assert_eq!(stats.title, "Office Christmas Party Review –  Jason Bateman, Olivia Munn, T.J. Miller");
        assert_eq!(stats.channel.as_deref(), Some("Deadline"));
        assert_eq!(stats.views, Some(208));
        // Nobody liked it, which is not the same as not knowing.
        assert_eq!(stats.likes, Some(0));
        assert_eq!(stats.comments, None);
        assert!(!stats.comments_rounded);
        assert_eq!(stats.url, "https://www.dailymotion.com/video/x5kesuj");
    }

    #[test]
    fn a_post_on_x() {
        let stats = stats_of(X);
        assert_eq!(stats.site, "X");
        assert_eq!(stats.key, "Twitter:1790000000000000001");
        assert_eq!(stats.url, "https://x.com/example/status/1790000000000000000");
        assert_eq!(stats.title, "Example Account - an example post");
        assert_eq!(stats.channel.as_deref(), Some("Example Account"));
        assert_eq!(stats.views, Some(34_497_181));
        assert_eq!(stats.comments, Some(825));
    }

    #[test]
    fn an_instagram_post_with_several_videos_has_the_posts_numbers() {
        let stats = stats_of(INSTAGRAM_POST);
        assert_eq!(stats.key, "Instagram:Bexamplepost");
        assert_eq!(stats.likes, Some(386_480));
        assert_eq!(stats.comments, Some(11_309));
        assert_eq!(stats.title, "Caption of a post with three videos");
        assert_eq!(stats.url, "https://www.instagram.com/p/Bexamplepost/");
        assert_eq!(stats.site, "Instagram");
        assert_eq!(stats.fetched_at, 1_796_332_260);
    }

    #[test]
    fn a_bare_file_link_is_known_by_its_address() {
        let v = json!({
            "extractor_key": "Generic",
            "id": "clip",
            "title": "clip",
            "webpage_url": "https://files.example/a/clip.mp4?utm_source=mail&token=1"
        });
        let stats = video_stats(&v, "https://typed.example/", 1_796_332_031, utc());
        assert_eq!(stats.site, "");
        assert_eq!(stats.url, "https://files.example/a/clip.mp4?token=1");
        assert_eq!(stats.key, stats.url);
        assert_eq!(stats.fetched_at, 1_796_332_031);

        // Two files that happen to share a name are two videos.
        let other = json!({ "extractor_key": "Generic", "id": "clip", "webpage_url": "https://files.example/b/clip.mp4" });
        assert_ne!(video_stats(&other, "", 0, utc()).key, stats.key);

        // With nothing to go by at all, the typed link stands in.
        let empty = video_stats(&json!({}), "https://typed.example/v?si=x&a=1", 9, utc());
        assert_eq!(empty.key, "https://typed.example/v?a=1");
        assert_eq!(empty.url, "https://typed.example/v?a=1");
        assert_eq!((empty.site.as_str(), empty.title.as_str()), ("", "Untitled"));
        assert_eq!(empty.fetched_at, 9);

        // A site that is known, with no id.
        let no_id = json!({ "extractor_key": "Vimeo", "id": "", "webpage_url": "https://vimeo.com/1" });
        let stats = video_stats(&no_id, "", 0, utc());
        assert_eq!((stats.site.as_str(), stats.key.as_str()), ("Vimeo", "https://vimeo.com/1"));
    }

    #[test]
    fn titles_of_any_script_survive() {
        let title = |v: Value| video_stats(&v, "", 0, utc()).title;
        assert_eq!(title(json!({ "title": "🎬🍿🎉" })), "🎬🍿🎉");
        assert_eq!(title(json!({ "title": "  スペース  " })), "スペース");
        assert_eq!(title(json!({ "title": "" })), "Untitled");
        assert_eq!(title(json!({ "title": "   " })), "Untitled");
        assert_eq!(title(json!({ "title": 7 })), "Untitled");
        // Other sites keep their title whatever the description says.
        assert_eq!(title(json!({ "extractor_key": "Youtube", "title": "T", "description": "D" })), "T");
    }

    #[test]
    fn a_long_caption_is_cut_on_a_character_boundary() {
        let title = |caption: &str| {
            let v = json!({ "extractor_key": "Instagram", "id": "C1", "title": "Video by x", "description": caption });
            video_stats(&v, "", 0, utc()).title
        };
        // Two bytes each, and four: a cut by bytes would land inside a letter.
        let long = "é".repeat(200);
        assert_eq!(title(&long), format!("{}…", "é".repeat(80)));
        let emoji = "🙂".repeat(200);
        assert_eq!(title(&emoji), format!("{}…", "🙂".repeat(80)));
        // Exactly as long as allowed is left alone.
        let exact = "x".repeat(80);
        assert_eq!(title(&exact), exact);
        assert_eq!(title(&"x".repeat(81)), format!("{}…", "x".repeat(80)));
        // No space is left hanging in front of the dots.
        let spaced = format!("{} {}", "a".repeat(79), "b".repeat(50));
        assert_eq!(title(&spaced), format!("{}…", "a".repeat(79)));
        // Only the first line that has anything on it is used.
        assert_eq!(title("\r\n \u{2028}second line\u{2029}third"), "second line");
        assert_eq!(title("one\rtwo"), "one");
    }

    #[test]
    fn other_peoples_comments_are_never_read() {
        let v = json!({
            "extractor_key": "Instagram",
            "id": "C1",
            "title": "Video by someone",
            "comments": [
                { "author": "a_private_person", "text": "PRIVATE WORDS", "like_count": 99 },
                { "author": "another_person", "text": "more private words" }
            ],
            "formats": [{ "url": "https://media.example/signed?token=SECRET" }],
            "http_headers": { "Cookie": "SECRET" }
        });
        let stats = video_stats(&v, "https://www.instagram.com/reel/C1/", 0, utc());
        assert_eq!(stats.comments, None);
        assert_eq!(stats.likes, None);
        let wire = serde_json::to_string(&stats).expect("serialisable");
        for private in ["a_private_person", "PRIVATE WORDS", "another_person", "SECRET", "media.example"] {
            assert!(!wire.contains(private), "{private} got into {wire}");
        }
    }

    #[test]
    fn counts_that_are_not_counts_are_unknown() {
        let v = json!({
            "extractor_key": "Youtube",
            "id": "aqz-KE-bpKQ",
            "view_count": 6_152_705_783u64,
            "like_count": 12.0,
            "comment_count": "1500",
            "epoch": 1.5
        });
        let stats = video_stats(&v, "", 42, utc());
        assert_eq!(stats.views, Some(6_152_705_783));
        assert_eq!(stats.likes, Some(12));
        assert_eq!(stats.comments, None);
        assert!(!stats.comments_rounded);
        assert_eq!(stats.fetched_at, 42);

        let rounded = |n: u64| {
            let v = json!({ "extractor_key": "Youtube", "id": "aqz-KE-bpKQ", "comment_count": n });
            video_stats(&v, "", 0, utc()).comments_rounded
        };
        assert!(!rounded(999));
        assert!(rounded(1000));
    }

    #[test]
    fn stats_go_to_the_window_in_camel_case() {
        let wire = serde_json::to_value(stats_of(YOUTUBE)).expect("serialisable");
        let mut keys: Vec<&str> = wire.as_object().expect("an object").keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            [
                "channel", "comments", "commentsRounded", "description", "fetchedAt", "key", "likes",
                "site", "title", "uploaded", "url", "views"
            ]
        );
        assert_eq!(wire["commentsRounded"], true);
        assert_eq!(wire["fetchedAt"], 1_796_332_031);
        assert_eq!(wire["uploaded"], "2014-11-10");
        // What is not known is null, not left out.
        let wire = serde_json::to_value(stats_of(INSTAGRAM)).expect("serialisable");
        assert_eq!(wire["views"], Value::Null);
    }

    // ----- links -----

    #[test]
    fn share_tracking_is_removed_from_links() {
        assert_eq!(
            clean_link("https://www.instagram.com/reel/Cexample123/?igsh=abc123"),
            "https://www.instagram.com/reel/Cexample123/"
        );
        assert_eq!(
            clean_link("https://instagram.com/p/Bexamplepost/?img_index=2&igshid=x"),
            "https://instagram.com/p/Bexamplepost/"
        );
        assert_eq!(
            clean_link("https://x.com/example/status/1790000000000000000?s=20&t=abc"),
            "https://x.com/example/status/1790000000000000000"
        );
        assert_eq!(
            clean_link("https://twitter.com/example/status/1790000000000000000?s=20"),
            "https://twitter.com/example/status/1790000000000000000"
        );
        assert_eq!(
            clean_link("https://www.facebook.com/watch/?v=123&mibextid=abc"),
            "https://www.facebook.com/watch/?v=123"
        );
        assert_eq!(
            clean_link("https://www.youtube.com/watch?v=aqz-KE-bpKQ&si=abc&t=42"),
            "https://www.youtube.com/watch?v=aqz-KE-bpKQ&t=42"
        );
        assert_eq!(clean_link("https://youtu.be/aqz-KE-bpKQ?si=abc"), "https://youtu.be/aqz-KE-bpKQ");
        assert_eq!(
            clean_link("https://example.com/v?utm_source=a&id=7&utm_medium=b&fbclid=c#t=5"),
            "https://example.com/v?id=7#t=5"
        );
    }

    #[test]
    fn links_with_nothing_to_remove_come_back_untouched() {
        for url in [
            "https://www.youtube.com/watch?v=aqz-KE-bpKQ",
            "https://www.youtube.com/watch?v=aqz-KE-bpKQ&t=42",
            "https://www.instagram.com/reel/Cexample123/",
            "https://x.com/example/status/1790000000000000000#frag",
            // Not tidied up in passing either.
            "HTTPS://Example.COM/Video?ID=1&simple=2&Si=3",
            "https://example.com/a b?q=é",
            "https://example.com/v?site=1&sig=2&utmost=3",
            "https://example.com/v?",
            "not a link",
            "",
            "https://",
        ] {
            assert_eq!(clean_link(url), url);
        }
    }

    // ----- the CSV file -----

    #[test]
    fn csv_fields_are_quoted() {
        assert_eq!(csv_field("plain"), "\"plain\"");
        assert_eq!(csv_field("one, two"), "\"one, two\"");
        assert_eq!(csv_field("say \"hi\""), "\"say \"\"hi\"\"\"");
        assert_eq!(csv_field("line one\r\nline two"), "\"line one\r\nline two\"");
        assert_eq!(csv_field(""), "\"\"");
        assert_eq!(csv_field("a=b"), "\"a=b\"");
        // Text that begins with a letter, in any script, is written as it is.
        assert_eq!(csv_field("हिन्दी शीर्षक"), "\"हिन्दी शीर्षक\"");
        assert_eq!(csv_field("日本語のタイトル"), "\"日本語のタイトル\"");
        assert_eq!(csv_field("rounded by YouTube"), "\"rounded by YouTube\"");
    }

    /// Opened in Excel without the TAB, "00123" came out as 123, "1/2" and
    /// "March 5" as dates, and real dates as "########". With the TAB each
    /// stayed plain text.
    #[test]
    fn csv_fields_that_excel_would_change_get_a_tab_in_front() {
        for text in ["00123", "1/2", "4:44", "50%", "1989", "2026-11-17", "2026-12-04 15:12", "6152705783"] {
            assert_eq!(csv_field(text), format!("\"\t{text}\""), "{text:?}");
        }
        // Anything else that does not begin with a letter is treated alike.
        assert_eq!(csv_field("\""), "\"\t\"\"\"");
        assert_eq!(csv_field("🙂 fine"), "\"\t🙂 fine\"");
        assert_eq!(csv_field(" =1+1"), "\"\t =1+1\"");
        assert_eq!(csv_field("#shorts"), "\"\t#shorts\"");
    }

    #[test]
    fn csv_fields_that_excel_would_run_get_a_tab_in_front() {
        for start in ["=", "+", "-", "@", "＝", "＋", "－", "＠", "\t", "\r", "\n"] {
            let text = format!("{start}1+1");
            assert_eq!(csv_field(&text), format!("\"\t{text}\""), "{start:?}");
        }
        assert_eq!(csv_field("=cmd|' /C calc'!A0"), "\"\t=cmd|' /C calc'!A0\"");
        assert_eq!(csv_field("@SUM(1+1)"), "\"\t@SUM(1+1)\"");
        assert_eq!(csv_field("-"), "\"\t-\"");
        assert_eq!(csv_field("=HYPERLINK(\"http://x\",\"y\")"), "\"\t=HYPERLINK(\"\"http://x\"\",\"\"y\"\")\"");
        assert_eq!(csv_field("\t=1"), "\"\t\t=1\"");
    }

    #[test]
    fn the_csv_file_is_made_for_excel() {
        let csv = render_csv(&[bunny(), bare("Second", "https://example.com/2")], &Fields::all(), ist());
        assert_eq!(csv.as_bytes().get(..3), Some(&[0xEF, 0xBB, 0xBF][..]));
        let body = csv.strip_prefix('\u{FEFF}').expect("a byte order mark");
        let lines: Vec<&str> = body.split("\r\n").collect();
        assert_eq!(lines.len(), 4, "a header, two rows and the end of the file");
        assert_eq!(
            lines[0],
            "Title,Views,Likes,Comments,Comments note,Uploaded,Channel,Site,Link,Files,Numbers as of,Description"
        );
        assert_eq!(
            lines[1],
            concat!(
                "\"Big Buck Bunny 60fps 4K - Official Blender Foundation Short Film\",",
                "\"23642161\",\"110645\",\"5200\",\"rounded by YouTube\",\"\t2014-11-10\",\"Blender\",\"YouTube\",",
                "\"https://www.youtube.com/watch?v=aqz-KE-bpKQ\",",
                "\"Big Buck Bunny … [aqz-KE-bpKQ] 1080p.mp4\",\"\t2026-12-04 15:12\",",
                "\"UHD High Frame rate version of the iconic short film by Blender, Big Buck Bunny. ",
                "More info:  https://studio.blender.org/projects/big-buck-bunny/ | ",
                "Learn more about this UHD high frame-rate version at: http://bbb3d.renderfarming.net\""
            )
        );
        assert_eq!(lines[2], "\"Second\",\"\",\"\",\"\",\"\",\"\",\"\",\"\",\"https://example.com/2\",\"\",\"\",\"\"");
        assert_eq!(lines[3], "");
        // CRLF and nothing else, anywhere.
        assert!(!body.replace("\r\n", "").contains(['\r', '\n']));
    }

    #[test]
    fn csv_numbers_and_notes() {
        let mut exact = bunny();
        exact.stats.comments = Some(52);
        exact.stats.comments_rounded = false;
        let mut claims_rounding_without_a_number = bare("No number", "https://example.com/n");
        claims_rounding_without_a_number.stats.comments_rounded = true;
        let mut zero = bare("Zero", "https://example.com/z");
        zero.stats.views = Some(0);
        zero.stats.likes = Some(u64::MAX);

        let cells = csv_cells(&[bunny(), exact, claims_rounding_without_a_number, zero]);
        let numbers = |row: usize| cells[row][1..5].to_vec();
        assert_eq!(numbers(0), ["23642161", "110645", "5200", "rounded by YouTube"]);
        assert_eq!(numbers(1), ["23642161", "110645", "52", ""]);
        assert_eq!(numbers(2), ["", "", "", ""]);
        assert_eq!(numbers(3), ["0", "18446744073709551615", "", ""]);
    }

    #[test]
    fn csv_files_are_joined_and_stripped_of_their_folders() {
        let mut row = bunny();
        row.files = vec![
            "C:\\Users\\someone\\Downloads\\first [id] 1080p.mp4".to_string(),
            "/home/someone/second.mp3".to_string(),
            "D:\\mixed/separators\\third.jpg".to_string(),
            "C:\\ends\\with\\a\\separator\\".to_string(),
            String::new(),
        ];
        let csv = render_csv(std::slice::from_ref(&row), &Fields::all(), ist());
        assert!(!csv.contains("someone") && !csv.contains("Users") && !csv.contains("separators"));
        let cells = csv_cells(&[row]);
        assert_eq!(cells[0][9], "first [id] 1080p.mp4 | second.mp3 | third.jpg");
    }

    #[test]
    fn a_csv_description_is_one_line() {
        let mut row = bunny();
        let eighteen: Vec<String> = (1..=18).map(|n| format!("line {n}")).collect();
        row.stats.description = Some(eighteen.join("\n"));
        let cells = csv_cells(&[row]);
        assert_eq!(cells[0][11], eighteen.join(" | "));
        assert_eq!(cells[0][11].matches(" | ").count(), 17);

        // However the lines are broken, and however many breaks in a row.
        let mut row = bunny();
        row.stats.description = Some("\n\none\r\n\r\n\r\ntwo\rthree\u{2028}four\u{0085}\u{000B}five  \n   \n\tsix\n\n".to_string());
        let cells = csv_cells(&[row]);
        assert_eq!(cells[0][11], "one | two | three | four | five | six");
    }

    #[test]
    fn a_long_csv_description_is_cut_to_fit_a_cell() {
        let units = |cell: &str| cell.encode_utf16().count();

        let mut row = bunny();
        row.stats.description = Some("a".repeat(40_000));
        let cells = csv_cells(&[row]);
        let cell = &cells[0][11];
        assert!(units(cell) < 32_000, "{} units", units(cell));
        assert!(units(cell) > 31_900, "cut far too early: {} units", units(cell));
        assert!(cell.ends_with(" […]"));
        assert!(cell.strip_suffix(" […]").expect("the mark").chars().all(|c| c == 'a'));

        // An emoji counts double in Excel, and must not be cut in half.
        let mut row = bunny();
        row.stats.description = Some("🙂".repeat(30_000));
        let cells = csv_cells(&[row]);
        let cell = &cells[0][11];
        assert!(units(cell) < 32_000, "{} units", units(cell));
        assert!(units(cell) > 31_900, "cut far too early: {} units", units(cell));
        assert!(cell.ends_with(" […]"));
        // It does not begin with a letter, so it carries the TAB as well.
        let cut = cell.strip_prefix('\t').expect("the TAB").strip_suffix(" […]").expect("the mark");
        assert!(cut.chars().all(|c| c == '🙂'));

        // Even when the cut text starts like a formula and gets its TAB.
        let mut row = bunny();
        row.stats.description = Some(format!("={}", "🙂".repeat(30_000)));
        let cells = csv_cells(&[row]);
        assert!(cells[0][11].starts_with("\t="));
        assert!(units(&cells[0][11]) < 32_000);

        // One that fits is left whole.
        let mut row = bunny();
        row.stats.description = Some("b".repeat(31_000));
        assert_eq!(csv_cells(&[row])[0][11], "b".repeat(31_000));
    }

    #[test]
    fn no_csv_cell_is_longer_than_excel_can_hold() {
        let units = |cell: &str| cell.encode_utf16().count();
        // A formula lying in wait past the point where Excel's cell ends.
        let long = format!("{}=cmd|' /C calc'!A0", "x".repeat(40_000));
        let mut row = bunny();
        row.stats.title = long.clone();
        row.stats.uploaded = Some(long.clone());
        row.stats.channel = Some(long.clone());
        row.stats.site = long.clone();
        row.stats.url = long;
        row.files = vec!["y".repeat(20_000), "z".repeat(20_000)];
        let cells = csv_cells(&[row]);
        for column in [0, 5, 6, 7, 8, 9] {
            let cell = &cells[0][column];
            assert!(units(cell) < 32_000, "column {column}: {} units", units(cell));
            assert!(units(cell) > 31_900, "column {column} was cut far too early");
            assert!(cell.ends_with(" […]"), "column {column}");
            assert!(!cell.contains('='), "column {column}");
        }
        // The cells that had room are as they always are.
        assert_eq!(cells[0][1..5], ["23642161", "110645", "5200", "rounded by YouTube"]);
        assert_eq!(cells[0][10], "\t2026-12-04 15:12");
    }

    #[test]
    fn no_csv_cell_can_start_a_formula() {
        let hostile = [
            "=cmd|' /C calc'!A0",
            "+1+1",
            "-2+3",
            "@SUM(1+1)",
            "＝1+1",
            "＋1",
            "－1",
            "＠x",
            "\t=1+1",
            "\r=1+1",
            "\n=1+1",
            "\r\n=1+1",
            "\u{0}=1+1",
            "\u{2028}=1+1",
            "   =1+1",
            "\",=1+1,\"",
            "x\",\"=1+1",
            "x\r\n=1+1,\"",
            "-",
        ];
        let rows: Vec<StatsRow> = hostile
            .iter()
            .map(|text| StatsRow {
                stats: VideoStats {
                    key: text.to_string(),
                    title: text.to_string(),
                    url: text.to_string(),
                    site: text.to_string(),
                    channel: Some(text.to_string()),
                    uploaded: Some(text.to_string()),
                    views: Some(1),
                    likes: None,
                    comments: Some(2000),
                    comments_rounded: true,
                    description: Some(format!("{text}\n{text}")),
                    fetched_at: READ_AT,
                },
                files: vec![text.to_string(), format!("C:\\folder\\{text}")],
            })
            .collect();

        let csv = render_csv(&rows, &Fields::all(), ist());
        let body = csv.strip_prefix('\u{FEFF}').expect("a byte order mark");
        assert!(!body.replace("\r\n", "").contains(['\r', '\n']), "a line break inside a cell");

        let records = csv_cells(&rows);
        assert_eq!(records.len(), hostile.len(), "no row was split in two");
        let mut guarded = 0;
        for (row, record) in records.iter().enumerate() {
            for (column, cell) in record.iter().enumerate() {
                let unguarded = cell.strip_prefix('\t').unwrap_or(cell);
                guarded += usize::from(unguarded.len() != cell.len());
                assert!(
                    !cell.starts_with(['=', '+', '-', '@', '＝', '＋', '－', '＠', '\r', '\n']),
                    "row {row}, column {column} starts a formula: {cell:?}"
                );
                // The guard is a single TAB put in front, never part of the text itself.
                assert!(!unguarded.starts_with('\t'), "row {row}, column {column}: {cell:?}");
            }
        }
        assert!(guarded > 50, "only {guarded} cells were guarded");

        // Every field is in quotes, so the first character of a cell is
        // the one right after its opening quote and nothing else.
        for line in body.split("\r\n").skip(1).filter(|line| !line.is_empty()) {
            let mut chars = line.chars().peekable();
            let mut fields = 0;
            loop {
                assert_eq!(chars.next(), Some('"'), "a field without its opening quote in {line:?}");
                loop {
                    match chars.next() {
                        Some('"') if chars.peek() == Some(&'"') => {
                            chars.next();
                        }
                        Some('"') => break,
                        Some(_) => {}
                        None => panic!("a field without its closing quote in {line:?}"),
                    }
                }
                fields += 1;
                match chars.next() {
                    Some(',') => {}
                    None => break,
                    Some(other) => panic!("{other:?} after a closing quote in {line:?}"),
                }
            }
            assert_eq!(fields, 12, "{line:?}");
        }
    }

    // ----- the text file -----

    #[test]
    fn the_text_file_matches_the_sample() {
        let mut rows = vec![bunny()];
        let later = ["Second video", "Third video", "Fourth video", "Fifth video", "Sixth video", "Seventh video"];
        for (i, title) in later.iter().enumerate() {
            rows.push(bare(title, &format!("https://example.com/{}", i + 2)));
        }

        let mut expected = vec![
            "Siphon stats".to_string(),
            "Saved 2026-12-04 15:30 · 7 videos".to_string(),
            "Numbers are as they were when Siphon read each link, just before downloading.".to_string(),
            "The exact time is on each video's \"Numbers as of\" line.".to_string(),
            "\"about\" means YouTube only gives a rounded comment count from 1,000 up.".to_string(),
            "".to_string(),
            "------------------------------------------------------------".to_string(),
            "1. Big Buck Bunny 60fps 4K - Official Blender Foundation Short Film".to_string(),
            "   Views          23,642,161".to_string(),
            "   Likes          110,645".to_string(),
            "   Comments       about 5,200".to_string(),
            "   Uploaded       2014-11-10".to_string(),
            "   Channel        Blender".to_string(),
            "   Site           YouTube".to_string(),
            "   Link           https://www.youtube.com/watch?v=aqz-KE-bpKQ".to_string(),
            "   File           Big Buck Bunny … [aqz-KE-bpKQ] 1080p.mp4".to_string(),
            "   Numbers as of  2026-12-04 15:12".to_string(),
            "".to_string(),
            "   Description".to_string(),
            "     UHD High Frame rate version of the iconic short film by Blender, Big Buck Bunny. More info:  https://studio.blender.org/projects/big-buck-bunny/".to_string(),
            "".to_string(),
            "     Learn more about this UHD high frame-rate version at: http://bbb3d.renderfarming.net".to_string(),
        ];
        for (i, title) in later.iter().enumerate() {
            expected.extend([
                "".to_string(),
                "------------------------------------------------------------".to_string(),
                format!("{}. {title}", i + 2),
                "   Views          not available".to_string(),
                "   Likes          not available".to_string(),
                "   Comments       not available".to_string(),
                format!("   Link           https://example.com/{}", i + 2),
            ]);
        }
        let expected = expected.join("\r\n") + "\r\n";

        let text = text_of(&rows);
        assert_eq!(text, expected);
        // Plain UTF-8: no byte order mark, and the dot in line two as two bytes.
        assert!(text.as_bytes().starts_with(b"Siphon stats\r\nSaved 2026-12-04 15:30 \xC2\xB7 7 videos\r\n"));
    }

    #[test]
    fn missing_numbers_are_said_to_be_missing() {
        let mut row = bunny();
        row.stats.views = None;
        row.stats.likes = None;
        row.stats.comments = None;
        // Rounded or not, there is nothing to say "about".
        row.stats.comments_rounded = true;
        let text = text_of(&[row]);
        let lines = text_lines(&text);
        assert!(lines.contains(&"   Views          not available"));
        assert!(lines.contains(&"   Likes          not available"));
        assert!(lines.contains(&"   Comments       not available"));
        assert!(!text.contains("\"about\" means"));

        let mut row = bunny();
        row.stats.views = Some(0);
        row.stats.comments = Some(999);
        row.stats.comments_rounded = false;
        let text = text_of(&[row]);
        let lines = text_lines(&text);
        assert!(lines.contains(&"   Views          0"));
        assert!(lines.contains(&"   Comments       999"));
    }

    /// A download carried over from an older saved list has no numbers,
    /// and its row is built from the link as it was pasted.
    #[test]
    fn a_pasted_link_loses_its_tracking_part_in_both_files() {
        let row = bare("A reel", "https://www.instagram.com/reel/Cxyz/?igsh=abc123");
        let text = text_of(std::slice::from_ref(&row));
        assert!(text.contains("   Link           https://www.instagram.com/reel/Cxyz/\r\n"), "{text}");
        assert!(!text.contains("igsh"));
        let cells = csv_cells(&[row]);
        assert_eq!(cells[0][8], "https://www.instagram.com/reel/Cxyz/");
    }

    #[test]
    fn lines_with_nothing_to_say_are_left_out() {
        let mut row = bare("Only a title", "https://example.com/only");
        row.files = vec!["only.mp4".to_string()];
        let text = text_of(&[row]);
        assert_eq!(
            text_lines(&text),
            [
                "Siphon stats",
                "Saved 2026-12-04 15:30 · 1 video",
                "Numbers are as they were when Siphon read each link, just before downloading.",
                "The exact time is on each video's \"Numbers as of\" line.",
                "",
                "------------------------------------------------------------",
                "1. Only a title",
                "   Views          not available",
                "   Likes          not available",
                "   Comments       not available",
                "   Link           https://example.com/only",
                "   File           only.mp4",
            ]
        );

        // Empty and blank count as missing too.
        let mut row = bare("", "");
        row.stats.channel = Some("  ".to_string());
        row.stats.uploaded = Some(String::new());
        row.stats.site = "\n".to_string();
        row.stats.description = Some(" \n\n ".to_string());
        row.files = vec![String::new(), "C:\\folder\\".to_string()];
        let text = text_of(&[row]);
        assert_eq!(
            text_lines(&text)[5..],
            [
                "------------------------------------------------------------",
                "1. Untitled",
                "   Views          not available",
                "   Likes          not available",
                "   Comments       not available",
            ]
        );
    }

    #[test]
    fn several_files_are_listed_under_each_other() {
        let mut row = bunny();
        row.files = vec![
            "C:\\Users\\someone\\Downloads\\Big Buck Bunny [aqz-KE-bpKQ] 1080p.mp4".to_string(),
            "C:/Users/someone/Downloads/Big Buck Bunny [aqz-KE-bpKQ].mp3".to_string(),
            "Big Buck Bunny [aqz-KE-bpKQ].jpg".to_string(),
        ];
        let text = text_of(&[row]);
        let lines = text_lines(&text);
        let at = lines.iter().position(|line| line.starts_with("   Files")).expect("a Files line");
        assert_eq!(
            lines[at..at + 4],
            [
                "   Files          Big Buck Bunny [aqz-KE-bpKQ] 1080p.mp4",
                "                  Big Buck Bunny [aqz-KE-bpKQ].mp3",
                "                  Big Buck Bunny [aqz-KE-bpKQ].jpg",
                "   Numbers as of  2026-12-04 15:12",
            ]
        );
        // The folders they are in are nobody else's business.
        assert!(!text.contains("someone"));
        assert!(!text.contains("Downloads"));
    }

    #[test]
    fn a_title_cannot_start_a_line_of_its_own() {
        let mut row = bunny();
        row.stats.title = "A real title\r\n   Link           https://look-alike.example\u{2028}2. Another video\u{0}".to_string();
        row.stats.channel = Some("Some\tone\u{0085}else".to_string());
        row.stats.site = "\u{1b}[31mYouTube".to_string();
        row.stats.url = "https://example.com/\nsecond line".to_string();
        row.stats.uploaded = Some("2014-11-10\n   Views          1".to_string());
        row.files = vec!["a\nb.mp4".to_string()];
        let text = text_of(&[row]);
        let lines = text_lines(&text);
        // Line 7: the comment count is a rounded one, so the top of the file is a line longer.
        assert_eq!(lines[7], "1. A real title    Link           https://look-alike.example 2. Another video");
        assert!(lines.contains(&"   Channel        Some one else"));
        assert!(lines.contains(&"   Site           [31mYouTube"));
        assert!(lines.contains(&"   Link           https://example.com/ second line"));
        assert!(lines.contains(&"   Uploaded       2014-11-10    Views          1"));
        assert!(lines.contains(&"   File           a b.mp4"));
        // One Link line and one numbered heading, as for any other video.
        assert_eq!(lines.iter().filter(|line| line.starts_with("   Link ")).count(), 1);
        assert_eq!(lines.iter().filter(|line| line.starts_with("   Views ")).count(), 1);
        assert_eq!(lines.iter().filter(|line| line.starts_with("2. ")).count(), 0);
    }

    #[test]
    fn a_description_keeps_its_lines_and_stays_indented() {
        let mut row = bunny();
        row.stats.description = Some(
            "\n\nfirst\rsecond\u{2028}third\u{0}still third\r\n\r\nfifth\u{000B}sixth\u{000C}seventh\u{0085}eighth\u{2029}\tninth\u{7}\n2. A forged video\n   Views          1\n\n \n".to_string(),
        );
        let text = text_of(&[row]);
        let lines = text_lines(&text);
        let at = lines.iter().position(|line| *line == "   Description").expect("a description");
        assert_eq!(lines[at - 1], "");
        assert_eq!(
            lines[at + 1..],
            [
                "     first",
                "     second",
                "     thirdstill third",
                "",
                "     fifth",
                "     sixth",
                "     seventh",
                "     eighth",
                "     \tninth",
                "     2. A forged video",
                "        Views          1",
            ]
        );
        assert!(!text.contains(['\u{0}', '\u{7}', '\u{2028}', '\u{2029}', '\u{0085}', '\u{000B}', '\u{000C}']));
    }

    #[test]
    fn a_time_that_makes_no_sense_is_left_out() {
        for fetched_at in [0, u64::MAX, i64::MAX as u64, u64::MAX / 2, 1 << 62] {
            let mut row = bunny();
            row.stats.fetched_at = fetched_at;
            let text = text_of(std::slice::from_ref(&row));
            assert!(!text.contains("   Numbers as of"), "{fetched_at}");
            let cells = csv_cells(&[row]);
            assert_eq!(cells[0][10], "", "{fetched_at}");
        }
        // The time of saving gets the same care.
        let text = render_text(&[bunny()], &Fields::all(), u64::MAX, ist());
        assert_eq!(text_lines(&text)[1], "1 video");
        assert_eq!(file_stem(u64::MAX, ist()), "Siphon stats");
    }

    /// A panic closes the whole app, so the very first and last moments
    /// the calendar can hold are tried on clocks set as far from UTC as
    /// clocks go. Whatever comes out, something must come out.
    #[test]
    fn times_at_the_edge_of_the_calendar_do_not_stop_the_app() {
        let last = u64::try_from(chrono::DateTime::<chrono::Utc>::MAX_UTC.timestamp()).expect("after 1970");
        let far_east = FixedOffset::east_opt(86_399).expect("a valid offset");
        let far_west = FixedOffset::west_opt(86_399).expect("a valid offset");
        let times = [1, 86_399, 253_402_300_799, 253_402_300_800, last - 86_400, last - 1, last, last + 1, last + 86_400];
        for unix in times {
            for offset in [utc(), ist(), far_east, far_west] {
                for format in [DAY, MINUTE, FILE_STAMP] {
                    let _ = local_time(unix, offset, format);
                }
                let _ = file_stem(unix, offset);
                let _ = video_stats(&json!({ "timestamp": unix, "epoch": unix }), "", unix, offset);
                let mut row = bunny();
                row.stats.fetched_at = unix;
                assert!(render_text(std::slice::from_ref(&row), &Fields::all(), unix, offset).starts_with("Siphon stats\r\n"));
                assert!(render_csv(&[row], &Fields::all(), offset).ends_with("\"\r\n"));
            }
        }
        // Just after 1970 began, it was still 1969 west of Greenwich.
        assert_eq!(local_time(1, utc(), DAY).as_deref(), Some("1970-01-01"));
        assert_eq!(local_time(1, far_west, DAY).as_deref(), Some("1969-12-31"));
        assert_eq!(local_time(last + 1, utc(), DAY), None);
    }

    #[test]
    fn the_note_on_rounding_appears_only_when_a_count_is_rounded() {
        let note = "\"about\" means YouTube only gives a rounded comment count from 1,000 up.";
        let mut exact = bunny();
        exact.stats.comments = Some(52);
        exact.stats.comments_rounded = false;

        let text = text_of(std::slice::from_ref(&exact));
        assert!(!text.contains(note));
        assert!(text_lines(&text).contains(&"   Comments       52"));
        assert_eq!(text_lines(&text)[4], "");

        let text = text_of(&[exact, bunny()]);
        assert_eq!(text_lines(&text)[4], note);
        assert!(text_lines(&text).contains(&"   Comments       about 5,200"));
    }

    #[test]
    fn one_video_is_not_called_videos() {
        assert_eq!(text_lines(&text_of(&[bunny()]))[1], "Saved 2026-12-04 15:30 · 1 video");
        assert_eq!(text_lines(&text_of(&[bunny(), bunny()]))[1], "Saved 2026-12-04 15:30 · 2 videos");
        // Elsewhere the same moment is another time of day.
        assert_eq!(text_lines(&render_text(&[bunny()], &Fields::all(), SAVED_AT, utc()))[1], "Saved 2026-12-04 10:00 · 1 video");
    }

    #[test]
    fn thousands_are_grouped() {
        assert_eq!(group_thousands(0), "0");
        assert_eq!(group_thousands(999), "999");
        assert_eq!(group_thousands(1000), "1,000");
        assert_eq!(group_thousands(23_642_161), "23,642,161");
        assert_eq!(group_thousands(100_000), "100,000");
        assert_eq!(group_thousands(u64::MAX), "18,446,744,073,709,551,615");
    }

    // ----- taking rows from the window -----

    #[test]
    fn rows_come_back_from_the_window_as_they_went_out() {
        let mut wire = serde_json::to_value(stats_of(YOUTUBE)).expect("serialisable");
        wire["files"] = json!(["C:\\Downloads\\bunny.mp4"]);
        // Something a later version of the window might add.
        wire["somethingNew"] = json!({ "a": 1 });
        let (rows, skipped) = read_rows(vec![wire]);
        assert_eq!(skipped, 0);
        let row = &rows[0];
        assert_eq!(row.files, ["C:\\Downloads\\bunny.mp4"]);
        assert_eq!(row.stats.key, "Youtube:aqz-KE-bpKQ");
        assert_eq!(row.stats.views, Some(23_642_161));
        assert_eq!(row.stats.comments, Some(5200));
        assert!(row.stats.comments_rounded);
        assert_eq!(row.stats.uploaded.as_deref(), Some("2014-11-10"));
        assert_eq!(row.stats.fetched_at, 1_796_332_031);
    }

    #[test]
    fn a_row_needs_only_a_key_a_title_and_a_link() {
        // What the window makes for a download without numbers.
        let job = json!({
            "key": "job:https://example.com/v",
            "title": "A video",
            "url": "https://example.com/v",
            "site": "",
            "channel": null,
            "uploaded": null,
            "views": null,
            "likes": null,
            "comments": null,
            "commentsRounded": false,
            "description": null,
            "fetchedAt": 0,
            "files": ["a.mp4"]
        });
        let least = json!({ "key": "k", "title": "t", "url": "u" });
        let (rows, skipped) = read_rows(vec![job, least]);
        assert_eq!((rows.len(), skipped), (2, 0));
        assert_eq!(rows[0].files, ["a.mp4"]);
        assert!(rows[1].files.is_empty());
        assert_eq!(rows[1].stats.fetched_at, 0);
        assert_eq!(rows[1].stats.views, None);
    }

    #[test]
    fn rows_that_do_not_fit_are_skipped_and_counted() {
        let good = json!({ "key": "k", "title": "kept", "url": "u" });
        let rows = vec![
            json!(null),
            json!("a row"),
            json!([]),
            json!({}),
            json!({ "key": "k", "title": "t" }),
            json!({ "key": "k", "title": 5, "url": "u" }),
            json!({ "key": "k", "title": "t", "url": "u", "views": "many" }),
            json!({ "key": "k", "title": "t", "url": "u", "views": -1 }),
            json!({ "key": "k", "title": "t", "url": "u", "likes": 1.5 }),
            json!({ "key": "k", "title": "t", "url": "u", "fetchedAt": "now" }),
            json!({ "key": "k", "title": "t", "url": "u", "commentsRounded": "yes" }),
            json!({ "key": "k", "title": "t", "url": "u", "files": "a.mp4" }),
            json!({ "key": "k", "title": "t", "url": "u", "files": [1, 2] }),
            good,
        ];
        let sent = rows.len();
        let (rows, skipped) = read_rows(rows);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].stats.title, "kept");
        assert_eq!(skipped, sent - 1);

        let (rows, skipped) = read_rows(Vec::new());
        assert_eq!((rows.len(), skipped), (0, 0));
    }

    #[test]
    fn a_file_holds_five_thousand_rows_at_most() {
        let row = json!({ "key": "k", "title": "t", "url": "u" });
        let (rows, skipped) = read_rows(vec![row.clone(); 5_000]);
        assert_eq!((rows.len(), skipped), (5_000, 0));
        let (rows, skipped) = read_rows(vec![row; 5_003]);
        assert_eq!((rows.len(), skipped), (5_000, 3));
    }

    #[test]
    fn formats_are_named_as_the_window_names_them() {
        assert_eq!(serde_json::from_value::<Vec<StatsFormat>>(json!(["txt", "csv"])).ok(), Some(vec![StatsFormat::Txt, StatsFormat::Csv]));
        assert!(serde_json::from_value::<StatsFormat>(json!("pdf")).is_err());
        assert!(serde_json::from_value::<StatsFormat>(json!("TXT")).is_err());
        assert_eq!(StatsFormat::Txt.extension(), "txt");
        assert_eq!(StatsFormat::Csv.extension(), "csv");
    }

    #[test]
    fn what_was_saved_goes_to_the_window_in_camel_case() {
        let saved = SavedStats { folder: "C:\\Downloads".into(), files: vec!["C:\\Downloads\\a.txt".into()], skipped: 2 };
        assert_eq!(
            serde_json::to_value(saved).expect("serialisable"),
            json!({ "folder": "C:\\Downloads", "files": ["C:\\Downloads\\a.txt"], "skipped": 2 })
        );
    }

    // ----- writing the files -----

    #[test]
    fn the_file_name_says_when_it_was_saved() {
        assert_eq!(file_stem(SAVED_AT + 5, ist()), "Siphon stats 2026-12-04 15-30-05");
        assert_eq!(file_stem(SAVED_AT + 5, utc()), "Siphon stats 2026-12-04 10-00-05");
    }

    #[test]
    fn a_pair_of_files_shares_one_name() {
        let dir = fresh_folder("pair");
        let outputs = [("txt", "text".to_string()), ("csv", "cells".to_string())];
        let files = write_together(&dir, "Siphon stats 2026-12-04 15-30-05", &outputs).expect("written");
        assert_eq!(
            files,
            [dir.join("Siphon stats 2026-12-04 15-30-05.txt"), dir.join("Siphon stats 2026-12-04 15-30-05.csv")]
        );
        assert_eq!(std::fs::read_to_string(&files[0]).expect("readable"), "text");
        assert_eq!(std::fs::read_to_string(&files[1]).expect("readable"), "cells");
        std::fs::remove_dir_all(&dir).expect("the folder can be removed");
    }

    #[test]
    fn a_name_that_is_taken_moves_both_files_on() {
        let dir = fresh_folder("taken");
        let stem = "Siphon stats 2026-12-04 15-30-05";
        // Only the second of the pair is in the way.
        std::fs::write(dir.join(format!("{stem}.csv")), "an earlier file").expect("written");
        let outputs = [("txt", "text".to_string()), ("csv", "cells".to_string())];

        let files = write_together(&dir, stem, &outputs).expect("written");
        assert_eq!(files, [dir.join(format!("{stem} (2).txt")), dir.join(format!("{stem} (2).csv"))]);
        // The text file that had already been made under the first name is gone again,
        // and the earlier file is as it was.
        assert_eq!(names_in(&dir), [format!("{stem} (2).csv"), format!("{stem} (2).txt"), format!("{stem}.csv")]);
        assert_eq!(std::fs::read_to_string(dir.join(format!("{stem}.csv"))).expect("readable"), "an earlier file");

        // And again: now "(2)" is taken as well.
        let files = write_together(&dir, stem, &outputs).expect("written");
        assert_eq!(files, [dir.join(format!("{stem} (3).txt")), dir.join(format!("{stem} (3).csv"))]);
        assert_eq!(std::fs::read_to_string(&files[1]).expect("readable"), "cells");
        assert_eq!(names_in(&dir).len(), 5);

        // A single file follows the same rule.
        let files = write_together(&dir, stem, &outputs[..1]).expect("written");
        assert_eq!(files, [dir.join(format!("{stem}.txt"))]);
        std::fs::remove_dir_all(&dir).expect("the folder can be removed");
    }

    #[test]
    fn a_failure_says_which_file_was_saved() {
        let dir = fresh_folder("failure");
        // A name no system accepts, so that this file cannot be made.
        let outputs = [("txt", "text".to_string()), ("c\0sv", "cells".to_string())];
        let error = write_together(&dir, "Siphon stats", &outputs).expect_err("the second file cannot be made");
        assert!(error.starts_with("Saved Siphon stats.txt, but could not save Siphon stats.c\0sv: "), "{error}");
        assert_eq!(names_in(&dir), ["Siphon stats.txt"]);

        // When the first one fails there is nothing to report as saved, and nothing is left.
        let outputs = [("t\0xt", "text".to_string()), ("csv", "cells".to_string())];
        let error = write_together(&dir, "Other", &outputs).expect_err("the first file cannot be made");
        assert!(!error.contains("Saved"), "{error}");
        assert_eq!(names_in(&dir), ["Siphon stats.txt"]);

        // A folder that is not there.
        let error = write_together(&dir.join("missing"), "Siphon stats", &outputs[1..]).expect_err("no folder");
        assert!(!error.is_empty());
        std::fs::remove_dir_all(&dir).expect("the folder can be removed");
    }

    #[test]
    fn nothing_is_ever_overwritten() {
        let dir = fresh_folder("overwrite");
        let path = dir.join("kept.txt");
        std::fs::write(&path, "the original").expect("written");
        let error = write_new(&path, "a replacement").expect_err("the file is there already");
        assert_eq!(error.kind(), ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read_to_string(&path).expect("readable"), "the original");
        std::fs::remove_dir_all(&dir).expect("the folder can be removed");
    }

    // ----- choosing what a file holds -----

    fn chosen(names: &[&str]) -> Fields {
        Fields::from_names(names)
    }

    /// The lines a text file has for its first video, after the line drawn above it.
    fn first_video(row: &StatsRow, names: &[&str]) -> Vec<String> {
        let text = render_text(std::slice::from_ref(row), &chosen(names), SAVED_AT, ist());
        let lines = text_lines(&text);
        let rule = lines.iter().position(|line| line.starts_with("---")).expect("a line above the video");
        lines.iter().skip(rule + 1).map(|line| line.to_string()).collect()
    }

    /// The lines a text file starts with, up to the first video.
    fn opening(row: &StatsRow, names: &[&str]) -> Vec<String> {
        let text = render_text(std::slice::from_ref(row), &chosen(names), SAVED_AT, ist());
        let lines = text_lines(&text);
        let rule = lines.iter().position(|line| line.starts_with("---")).expect("a line above the video");
        lines.iter().take(rule).map(|line| line.to_string()).collect()
    }

    #[test]
    fn fields_are_known_by_the_names_the_window_uses() {
        let names: Vec<&str> = Field::ALL.iter().map(|field| field.name()).collect();
        assert_eq!(
            names,
            ["title", "views", "likes", "comments", "description", "link", "uploaded", "channel", "site", "files", "asOf"]
        );
        assert_eq!(Fields::all().names(), names);
        assert_eq!(Fields::from_names(&names), Fields::all());
    }

    /// The tick boxes are listed in the window's code. A name the two sides
    /// spelled differently would be a box that does nothing.
    #[test]
    fn the_window_offers_the_same_fields_in_the_same_order() {
        let window = include_str!("../../src/stats.ts");
        let offered: Vec<&str> =
            window.split("{ field: \"").skip(1).filter_map(|rest| rest.split('"').next()).collect();
        let names: Vec<&str> = Field::ALL.iter().map(|field| field.name()).collect();
        assert_eq!(offered, names);
    }

    #[test]
    fn a_choice_keeps_known_names_once_and_in_order() {
        let fields = chosen(&["comments", "shares", "title", "comments", "Likes", " likes", "likes"]);
        assert_eq!(fields.names(), ["title", "likes", "comments"]);
        assert!(chosen(&[]).is_empty());
        assert!(chosen(&["shares", "saves", ""]).is_empty());
        assert!(!Fields::all().is_empty());
    }

    /// The choice this was built for: the title, the likes and the comment count.
    #[test]
    fn a_text_file_holds_only_what_was_chosen() {
        let rows = [bunny(), bare("Second video", "https://example.com/2")];
        let text = render_text(&rows, &chosen(&["title", "likes", "comments"]), SAVED_AT, ist());
        assert_eq!(
            text_lines(&text),
            [
                "Siphon stats",
                "Saved 2026-12-04 15:30 · 2 videos",
                "Numbers are as they were when Siphon read each link, just before downloading.",
                "\"about\" means YouTube only gives a rounded comment count from 1,000 up.",
                "",
                "------------------------------------------------------------",
                "1. Big Buck Bunny 60fps 4K - Official Blender Foundation Short Film",
                "   Likes          110,645",
                "   Comments       about 5,200",
                "",
                "------------------------------------------------------------",
                "2. Second video",
                "   Likes          not available",
                "   Comments       not available",
            ]
        );
    }

    #[test]
    fn each_field_brings_its_own_lines_to_the_text_file() {
        let mut row = bunny();
        row.files.push("Big Buck Bunny.mp3".to_string());
        let title = "1. Big Buck Bunny 60fps 4K - Official Blender Foundation Short Film";
        assert_eq!(first_video(&row, &["title"]), [title]);
        // Without the title, a video is known by its place in the list.
        assert_eq!(first_video(&row, &["views"]), ["Video 1", "   Views          23,642,161"]);
        assert_eq!(first_video(&row, &["likes"]), ["Video 1", "   Likes          110,645"]);
        assert_eq!(first_video(&row, &["comments"]), ["Video 1", "   Comments       about 5,200"]);
        assert_eq!(first_video(&row, &["uploaded"]), ["Video 1", "   Uploaded       2014-11-10"]);
        assert_eq!(first_video(&row, &["channel"]), ["Video 1", "   Channel        Blender"]);
        assert_eq!(first_video(&row, &["site"]), ["Video 1", "   Site           YouTube"]);
        assert_eq!(
            first_video(&row, &["link"]),
            ["Video 1", "   Link           https://www.youtube.com/watch?v=aqz-KE-bpKQ"]
        );
        assert_eq!(
            first_video(&row, &["files"]),
            [
                "Video 1",
                "   Files          Big Buck Bunny … [aqz-KE-bpKQ] 1080p.mp4",
                "                  Big Buck Bunny.mp3",
            ]
        );
        // The time the link was read speaks of numbers only next to numbers.
        assert_eq!(first_video(&row, &["asOf"]), ["Video 1", "   Details as of  2026-12-04 15:12"]);
        assert_eq!(
            first_video(&row, &["title", "uploaded", "asOf"]),
            [title, "   Uploaded       2014-11-10", "   Details as of  2026-12-04 15:12"]
        );
        assert_eq!(
            first_video(&row, &["likes", "asOf"]),
            ["Video 1", "   Likes          110,645", "   Numbers as of  2026-12-04 15:12"]
        );
        let description = first_video(&row, &["description"]);
        assert_eq!(description.len(), 6, "{description:?}");
        assert_eq!(description.iter().take(3).collect::<Vec<_>>(), ["Video 1", "", "   Description"]);
        assert!(description.iter().skip(3).all(|line| line.is_empty() || line.starts_with("     ")));

        // Together they stand in the order of the file, whatever order they were named in.
        assert_eq!(
            first_video(&row, &["link", "channel", "title", "views"]),
            [
                title,
                "   Views          23,642,161",
                "   Channel        Blender",
                "   Link           https://www.youtube.com/watch?v=aqz-KE-bpKQ",
            ]
        );
    }

    #[test]
    fn the_notes_at_the_top_follow_what_the_file_holds() {
        let row = bunny();
        let saved = "Saved 2026-12-04 15:30 · 1 video";
        let as_read = "Numbers are as they were when Siphon read each link, just before downloading.";
        let exact = "The exact time is on each video's \"Numbers as of\" line.";
        let about = "\"about\" means YouTube only gives a rounded comment count from 1,000 up.";

        // Nothing that changes from day to day: nothing to explain.
        assert_eq!(opening(&row, &["title", "description", "link"]), ["Siphon stats", saved, ""]);
        assert_eq!(opening(&row, &["title", "asOf"]), ["Siphon stats", saved, ""]);
        // A number, without and with the time it was read.
        assert_eq!(opening(&row, &["views"]), ["Siphon stats", saved, as_read, ""]);
        assert_eq!(opening(&row, &["likes", "asOf"]), ["Siphon stats", saved, as_read, exact, ""]);
        // The note on rounding goes with the comment count alone.
        assert_eq!(opening(&row, &["comments"]), ["Siphon stats", saved, as_read, about, ""]);
        assert_eq!(opening(&row, &["views", "likes"]), ["Siphon stats", saved, as_read, ""]);
        assert_eq!(
            opening(&row, &Field::ALL.map(Field::name)),
            ["Siphon stats", saved, as_read, exact, about, ""]
        );
    }

    #[test]
    fn a_csv_file_has_the_columns_that_were_chosen() {
        let rows = [bunny(), bare("Second", "https://example.com/2")];
        let csv = render_csv(&rows, &chosen(&["comments", "title", "likes"]), ist());
        let records = parse_csv(csv.strip_prefix('\u{FEFF}').expect("a byte order mark"));
        assert_eq!(
            records,
            [
                vec!["Title", "Likes", "Comments", "Comments note"],
                vec![
                    "Big Buck Bunny 60fps 4K - Official Blender Foundation Short Film",
                    "110645",
                    "5200",
                    "rounded by YouTube"
                ],
                vec!["Second", "", "", ""],
            ]
        );
    }

    #[test]
    fn every_csv_column_belongs_to_one_field() {
        let expected = [
            ("title", "Title"),
            ("views", "Views"),
            ("likes", "Likes"),
            ("comments", "Comments,Comments note"),
            ("description", "Description"),
            ("link", "Link"),
            ("uploaded", "Uploaded"),
            ("channel", "Channel"),
            ("site", "Site"),
            ("files", "Files"),
            // On its own there are no numbers for the time to belong to.
            ("asOf", "Details as of"),
        ];
        assert_eq!(expected.len(), Field::ALL.len());
        let mut headings_seen = 0;
        for (name, headings) in expected {
            let csv = render_csv(&[bunny()], &chosen(&[name]), ist());
            let records = parse_csv(csv.strip_prefix('\u{FEFF}').expect("a byte order mark"));
            let wanted: Vec<&str> = headings.split(',').collect();
            assert_eq!(records.first().expect("a first line"), &wanted, "{name}");
            assert_eq!(records.len(), 2, "{name}");
            assert!(records.iter().all(|record| record.len() == wanted.len()), "{name}");
            // The video's own cell is not empty: the field was really written.
            assert!(records.get(1).and_then(|cells| cells.first()).is_some_and(|cell| !cell.is_empty()), "{name}");
            headings_seen += wanted.len();
        }
        assert_eq!(headings_seen, COLUMNS.len());

        // Everything together is the file as it was before there was a choice.
        let csv = render_csv(&[bunny()], &Fields::all(), ist());
        assert!(csv.starts_with(&format!("\u{FEFF}{ALL_HEADINGS}\r\n")));

        // Next to any number, the time is the time of the numbers.
        for number in ["views", "likes", "comments"] {
            let csv = render_csv(&[bunny()], &chosen(&[number, "asOf"]), ist());
            let first = csv.split("\r\n").next().expect("a first line");
            assert!(first.ends_with(",Numbers as of"), "{number}: {first}");
        }
        let csv = render_csv(&[bunny()], &chosen(&["title", "uploaded", "asOf"]), ist());
        assert!(csv.starts_with("\u{FEFF}Title,Uploaded,Details as of\r\n"));
    }

    #[test]
    fn a_file_with_nothing_in_it_is_refused() {
        let names = |list: &[&str]| -> Vec<String> { list.iter().map(|name| name.to_string()).collect() };
        let refused = Err("Tick at least one thing for the file to hold.".to_string());
        assert_eq!(wanted_fields(&[]), refused);
        assert_eq!(wanted_fields(&names(&["shares", "saves", ""])), refused);
        assert_eq!(wanted_fields(&names(&["shares", "likes"])), Ok(chosen(&["likes"])));
        assert_eq!(wanted_fields(&Fields::all().names()), Ok(Fields::all()));
    }

    #[test]
    fn a_chosen_column_is_guarded_like_any_other() {
        let row = bare("=HYPERLINK(\"http://x\")", "https://example.com/x");
        let csv = render_csv(&[row], &chosen(&["title"]), ist());
        assert_eq!(csv, "\u{FEFF}Title\r\n\"\t=HYPERLINK(\"\"http://x\"\")\"\r\n");
    }

    // ----- the fixtures themselves -----

    /// The fixtures are cut down from real answers. This keeps anything
    /// that points at a person or a session from being added to them later.
    #[test]
    fn fixtures_hold_nothing_private() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("fixtures");
        let mut checked = 0;
        for entry in std::fs::read_dir(&dir).expect("the fixtures folder") {
            let path = entry.expect("an entry").path();
            let content = std::fs::read_to_string(&path).expect("a fixture is text");
            for private in ["ip=", "/ip/", "googlevideo", "fbcdn", "cookies", "http_headers", "\"comments\""] {
                assert!(!content.contains(private), "{} contains {private}", path.display());
            }
            checked += 1;
        }
        assert!(checked >= 14, "only {checked} fixtures were found");
    }
}
