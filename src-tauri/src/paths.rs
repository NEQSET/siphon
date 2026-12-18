//! Where the app keeps its files. Everything lives in the user's profile,
//! never in the project folder.

use std::path::PathBuf;
use tauri::{AppHandle, Manager};

#[derive(Clone)]
pub struct AppPaths {
    /// Downloaded helper programs (yt-dlp, ffmpeg, deno): %LOCALAPPDATA%\<App>\bin
    pub bin: PathBuf,
    /// What the helper programs keep between runs: %LOCALAPPDATA%\<App>\cache.
    /// Left to themselves they write into shared folders of the user's
    /// profile, which an uninstall could not clear without touching other
    /// programs' data.
    pub cache: PathBuf,
    /// Settings and the saved download list: %APPDATA%\<App>
    pub config: PathBuf,
}

impl AppPaths {
    pub fn resolve(app: &AppHandle) -> Result<Self, String> {
        let name = app
            .config()
            .product_name
            .clone()
            .unwrap_or_else(|| "Siphon".into());
        let local = app.path().local_data_dir().map_err(|e| e.to_string())?;
        let config = app.path().config_dir().map_err(|e| e.to_string())?;
        Ok(Self {
            bin: local.join(&name).join("bin"),
            cache: local.join(&name).join("cache"),
            config: config.join(&name),
        })
    }

    pub fn ytdlp(&self) -> PathBuf {
        self.bin.join("yt-dlp.exe")
    }

    pub fn ffmpeg(&self) -> PathBuf {
        self.bin.join("ffmpeg.exe")
    }

    pub fn ffprobe(&self) -> PathBuf {
        self.bin.join("ffprobe.exe")
    }

    pub fn deno(&self) -> PathBuf {
        self.bin.join("deno.exe")
    }

    pub fn ytdlp_cache(&self) -> PathBuf {
        self.cache.join("yt-dlp")
    }

    /// Deno's own folder (DENO_DIR).
    pub fn deno_cache(&self) -> PathBuf {
        self.cache.join("deno")
    }

    /// The folders holding unfinished downloads, one to a line, for the
    /// uninstaller to clear (see download.rs and windows/hooks.nsh).
    pub fn work_folders_file(&self) -> PathBuf {
        self.config.join("work-folders.txt")
    }

    pub fn settings_file(&self) -> PathBuf {
        self.config.join("settings.json")
    }

    pub fn queue_file(&self) -> PathBuf {
        self.config.join("queue.json")
    }

    /// The finished downloads of a list that was not done yet when the app
    /// closed. Kept apart from the queue, which an older Siphon also reads.
    pub fn finished_file(&self) -> PathBuf {
        self.config.join("finished.json")
    }
}
