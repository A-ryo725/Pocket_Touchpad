//! Writes the settings once they stop changing, so a dragged slider does not
//! hit the disk for every step.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::sync::Notify;
use tokio::task::spawn_blocking;
use tokio::time::timeout;

use crate::config::{LoadProblem, Settings, SettingsStore};

const SAVE_DELAY: Duration = Duration::from_millis(300);

pub struct Saver {
    /// `None` when there is no folder to keep settings in.
    store: Mutex<Option<SettingsStore>>,
    pending: Mutex<Option<Settings>>,
    changed: Notify,
    failure: Mutex<Option<String>>,
    load_problem: Option<LoadProblem>,
}

impl Saver {
    pub fn new(store: Option<SettingsStore>) -> Arc<Self> {
        let load_problem = store.as_ref().and_then(SettingsStore::load_problem);
        Arc::new(Self {
            store: Mutex::new(store),
            pending: Mutex::default(),
            changed: Notify::new(),
            failure: Mutex::default(),
            load_problem,
        })
    }

    /// Has what `latest` says written. It is asked with the pending value held,
    /// so that of two who schedule, an older reading cannot be left.
    pub fn schedule(&self, latest: impl FnOnce() -> Settings) {
        let mut pending = lock(&self.pending);
        *pending = Some(latest());
        drop(pending);
        self.changed.notify_one();
    }

    /// Writes what is pending now. True if the notices changed.
    pub fn flush(&self) -> bool {
        // Held across the write, so an older value cannot land after a newer one.
        let mut store = lock(&self.store);
        let Some(settings) = lock(&self.pending).take() else {
            return false;
        };
        let result = match store.as_mut() {
            Some(store) => store
                .save(&settings)
                .map_err(|error| format!("設定を保存できませんでした。({error})")),
            None => Err("設定の保存先がないため、変更は保存されません。".to_string()),
        };
        let failure = result.err();
        if failure.is_some() {
            // Kept for the next change or the exit, unless a newer one came in.
            lock(&self.pending).get_or_insert(settings);
        }
        let mut current = lock(&self.failure);
        let changed = *current != failure;
        *current = failure;
        changed
    }

    /// What to tell the user about the settings file.
    pub fn notices(&self) -> Vec<String> {
        let loading = self.load_problem.map(|problem| match problem {
            LoadProblem::Unreadable => {
                "設定ファイルを読み込めなかったため、初期値で起動しました。"
            }
            LoadProblem::Corrupt { backed_up: true } => {
                "設定ファイルが壊れていたため、初期値で起動しました。元のファイルは settings.json.bak に残しています。"
            }
            LoadProblem::Corrupt { backed_up: false } => {
                "設定ファイルが壊れていたため、初期値で起動しました。元のファイルはまだ置き換えていません。"
            }
        });
        loading
            .map(str::to_string)
            .into_iter()
            .chain(lock(&self.failure).clone())
            .collect()
    }

    /// Saves after each burst of changes; calls `on_notice` when the notices change.
    pub async fn run(self: Arc<Self>, on_notice: impl Fn() + Send) {
        loop {
            self.changed.notified().await;
            while timeout(SAVE_DELAY, self.changed.notified()).await.is_ok() {}
            let saver = self.clone();
            if spawn_blocking(move || saver.flush()).await.unwrap_or(false) {
                on_notice();
            }
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU32, Ordering};

    use tokio::time::sleep;

    use super::*;
    use crate::testing::TempDir;

    fn speed(pointer_speed: f32) -> Settings {
        Settings {
            pointer_speed,
            ..Settings::default()
        }
    }

    fn saved(path: &PathBuf) -> Option<f32> {
        path.exists()
            .then(|| SettingsStore::load(path).1.pointer_speed)
    }

    fn saver(dir: &TempDir) -> (Arc<Saver>, PathBuf) {
        let path = dir.0.join("settings.json");
        let (store, _) = SettingsStore::load(&path);
        (Saver::new(Some(store)), path)
    }

    async fn after(millis: u64) {
        sleep(Duration::from_millis(millis)).await;
    }

    #[tokio::test(start_paused = true)]
    async fn saves_once_300ms_after_the_last_change() {
        let dir = TempDir::new();
        let (saver, path) = saver(&dir);
        tokio::spawn(saver.clone().run(|| {}));

        saver.schedule(|| speed(2.0));
        after(200).await;
        assert_eq!(saved(&path), None);
        saver.schedule(|| speed(3.0));
        after(200).await;
        assert_eq!(saved(&path), None);
        after(150).await;
        assert_eq!(saved(&path), Some(3.0));

        saver.schedule(|| speed(4.0));
        after(350).await;
        assert_eq!(saved(&path), Some(4.0));
    }

    #[test]
    fn flush_writes_at_once_and_only_what_is_pending() {
        let dir = TempDir::new();
        let (saver, path) = saver(&dir);
        saver.flush();
        assert_eq!(saved(&path), None);
        saver.schedule(|| speed(2.0));
        saver.flush();
        assert_eq!(saved(&path), Some(2.0));
        fs::remove_file(&path).unwrap();
        saver.flush();
        assert_eq!(saved(&path), None);
    }

    #[test]
    fn a_failed_save_is_reported_and_tried_again() {
        let dir = TempDir::new();
        let (saver, path) = saver(&dir);
        // A directory in the way of the temporary file.
        let blocker = dir.0.join("settings.json.tmp");
        fs::create_dir_all(&blocker).unwrap();

        saver.schedule(|| speed(2.0));
        assert!(saver.flush());
        let notices = saver.notices();
        assert_eq!(notices.len(), 1);
        assert!(
            notices[0].starts_with("設定を保存できませんでした"),
            "{notices:?}"
        );

        fs::remove_dir(&blocker).unwrap();
        assert!(saver.flush());
        assert!(saver.notices().is_empty());
        assert_eq!(saved(&path), Some(2.0));
    }

    #[tokio::test(start_paused = true)]
    async fn a_failed_background_save_notifies() {
        let dir = TempDir::new();
        let (saver, _) = saver(&dir);
        fs::create_dir_all(dir.0.join("settings.json.tmp")).unwrap();
        let count = Arc::new(AtomicU32::new(0));
        let seen = count.clone();
        tokio::spawn(saver.clone().run(move || {
            seen.fetch_add(1, Ordering::SeqCst);
        }));

        saver.schedule(|| speed(2.0));
        after(350).await;
        assert_eq!(count.load(Ordering::SeqCst), 1);
        saver.schedule(|| speed(3.0));
        after(350).await;
        // The same trouble again is not news.
        assert_eq!(count.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn without_a_folder_saving_reports_it() {
        let saver = Saver::new(None);
        saver.schedule(|| speed(2.0));
        assert!(saver.flush());
        assert_eq!(saver.notices().len(), 1);
    }

    #[test]
    fn a_settings_file_that_failed_to_load_is_reported() {
        let dir = TempDir::new();
        let path = dir.0.join("settings.json");
        fs::write(&path, b"{oops").unwrap();
        let (saver, _) = saver(&dir);
        let notices = saver.notices();
        assert_eq!(notices.len(), 1);
        assert!(notices[0].contains("settings.json.bak"), "{notices:?}");
    }
}
