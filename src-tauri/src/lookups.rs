//! Reading links: every yt-dlp that only looks something up runs through
//! here, so that it can be stopped when nobody waits for its answer any more.

use crate::proc::{self, RunError};
use std::collections::HashMap;
use std::future::Future;
use std::process::Output;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::process::Command;
use tokio::sync::{Notify, Semaphore};

#[derive(Default)]
struct Lookup {
    stop: Arc<Notify>,
    /// Known once yt-dlp has started.
    pid: Option<u32>,
}

/// Lookups that are under way, by the id the window gave them.
#[derive(Default)]
pub struct Lookups(Mutex<HashMap<String, Lookup>>);

/// Takes the lookup off the list however it ends.
struct Entry<'a> {
    lookups: &'a Lookups,
    id: &'a str,
}

impl Drop for Entry<'_> {
    fn drop(&mut self) {
        if let Ok(mut all) = self.lookups.0.lock() {
            all.remove(self.id);
        }
    }
}

impl Lookups {
    /// Run one lookup. The time spent waiting for a free place in `slots`
    /// does not count towards `limit`, but can be cut short like the rest.
    pub async fn run(
        &self,
        id: &str,
        limit: Duration,
        slots: Option<&Semaphore>,
        command: impl Future<Output = Command>,
    ) -> Result<Output, RunError> {
        let lookup = Lookup::default();
        let stop = lookup.stop.clone();
        if let Ok(mut all) = self.0.lock() {
            all.insert(id.to_string(), lookup);
        }
        let _entry = Entry { lookups: self, id };

        let prepared = async {
            // The semaphore is never closed; without a slot the lookup simply goes ahead.
            let slot = match slots {
                Some(slots) => slots.acquire().await.ok(),
                None => None,
            };
            (command.await, slot)
        };
        let Some((cmd, _slot)) = proc::unless_stopped(prepared, stop.notified()).await else {
            return Err(RunError::Stopped);
        };
        let started = |pid| {
            if let Ok(mut all) = self.0.lock() {
                if let Some(lookup) = all.get_mut(id) {
                    lookup.pid = Some(pid);
                }
            }
        };
        proc::output_until(cmd, limit, stop.notified(), started).await
    }

    fn stop(&self, id: &str) {
        if let Ok(all) = self.0.lock() {
            if let Some(lookup) = all.get(id) {
                // Remembered if the lookup is not listening at this very moment.
                lookup.stop.notify_one();
            }
        }
    }

    /// Stop everything; used when the window closes.
    pub fn kill_all(&self) {
        let Ok(all) = self.0.lock() else {
            return;
        };
        for pid in all.values().filter_map(|lookup| lookup.pid) {
            proc::kill_tree_blocking(pid);
        }
    }
}

/// Stop a lookup whose answer is no longer wanted.
#[tauri::command]
pub fn cancel_lookup(state: tauri::State<'_, crate::AppState>, id: String) {
    state.lookups.stop(&id);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    /// A command that would take half a minute.
    fn slow() -> Command {
        let mut cmd = proc::hidden("ping");
        cmd.args(["-n", "30", "127.0.0.1"]);
        cmd
    }

    fn stopped_after(lookups: Arc<Lookups>, slots: Option<Arc<Semaphore>>) -> (Result<Output, RunError>, Duration) {
        let stopper = lookups.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(400));
            stopper.stop("a");
        });
        let began = Instant::now();
        let result = tauri::async_runtime::block_on(async {
            lookups.run("a", Duration::from_secs(60), slots.as_deref(), async { slow() }).await
        });
        (result, began.elapsed())
    }

    #[test]
    fn a_running_lookup_ends_soon_after_it_is_stopped() {
        let lookups = Arc::new(Lookups::default());
        let (result, took) = stopped_after(lookups.clone(), None);
        assert!(matches!(result, Err(RunError::Stopped)));
        assert!(took < Duration::from_secs(15), "took {took:?}");
        assert!(lookups.0.lock().expect("the list").is_empty());
    }

    #[test]
    fn a_lookup_still_waiting_for_its_turn_can_be_stopped() {
        let lookups = Arc::new(Lookups::default());
        let (result, took) = stopped_after(lookups.clone(), Some(Arc::new(Semaphore::new(0))));
        assert!(matches!(result, Err(RunError::Stopped)));
        assert!(took < Duration::from_secs(10), "took {took:?}");
        assert!(lookups.0.lock().expect("the list").is_empty());
    }

    #[test]
    fn stopping_a_lookup_that_is_over_does_nothing() {
        Lookups::default().stop("gone");
    }
}
