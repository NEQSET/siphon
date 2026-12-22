//! Where the app keeps its files. Everything lives in the user's profile,
//! never in the project folder.

//!
//! The copy in the ZIP file is the exception: it keeps everything in a
//! folder next to itself, so that trying Siphon leaves nothing behind.

use std::path::{Path, PathBuf};
use tauri::{AppHandle, Manager};

/// A file of this name next to the program makes it a portable copy. It is
/// in the ZIP file only (see .github/workflows/release.yml).
const PORTABLE_MARK: &str = "portable.txt";

/// The folder a portable copy in `program_folder` keeps its things in.
fn portable_folder(program_folder: &Path) -> Option<PathBuf> {
    if !program_folder.join(PORTABLE_MARK).is_file() {
        return None;
    }
    let data = program_folder.join("data");
    // Put somewhere it may not write, it works like any other copy.
    std::fs::create_dir_all(&data).ok()?;
    Some(data)
}

/// Whether the program was opened from inside its ZIP file. Windows then
/// unpacks it alone into a temporary folder named after the ZIP, without the
/// mark that makes it portable.
fn is_inside_zip(program: &Path, temp: &Path) -> bool {
    program.strip_prefix(temp).is_ok_and(|rest| {
        rest.parent().is_some_and(|folders| {
            folders.iter().any(|name| name.to_string_lossy().to_ascii_lowercase().contains(".zip"))
        })
    })
}

/// See `is_inside_zip`.
pub fn opened_from_zip() -> bool {
    portable_data().is_none()
        && std::env::current_exe().is_ok_and(|program| is_inside_zip(&program, &std::env::temp_dir()))
}

/// Where this copy keeps its things if it is a portable one.
pub fn portable_data() -> Option<PathBuf> {
    portable_folder(std::env::current_exe().ok()?.parent()?)
}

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
        if let Some(data) = portable_data() {
            return Ok(Self {
                bin: data.join("bin"),
                cache: data.join("cache"),
                config: data.join("settings"),
            });
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_opened_from_inside_the_zip_is_noticed() {
        let temp = Path::new("C:\\Users\\someone\\AppData\\Local\\Temp");
        for folder in ["Temp1_Siphon_0.4.0_x64-portable.zip\\Siphon", "1f2e_Siphon_0.4.0_x64-portable.zip.a1b\\Siphon"] {
            assert!(is_inside_zip(&temp.join(folder).join("Siphon.exe"), temp), "{folder}");
        }
        assert!(!is_inside_zip(&temp.join("Siphon\\Siphon.exe"), temp));
        assert!(!is_inside_zip(Path::new("C:\\Tools\\Siphon.zip\\Siphon.exe"), temp));
    }

    #[test]
    fn only_a_copy_with_the_mark_is_portable() {
        let folder = std::env::temp_dir().join(format!("siphon-portable-test-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        assert_eq!(portable_folder(&folder), None);
        assert!(!folder.join("data").exists());

        std::fs::write(folder.join(PORTABLE_MARK), "text").unwrap();
        assert_eq!(portable_folder(&folder), Some(folder.join("data")));
        assert!(folder.join("data").is_dir());
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
