//! The active profile and its persistence lifecycle are independent of GPUI.
//! The runtime and editor consume the same immutable revision. The writer
//! owns that revision until completion, even if a newer one is published.
mod files;
mod watch;
pub use watch::ProfileWatch;
#[cfg(test)]
mod tests;

use crate::{icons::IconSheet, settings::Settings};
pub(crate) use files::{export_preset, hiveblood_path, save_hiveblood};
use files::{recovery_copy, save};
use std::{
    io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    thread::JoinHandle,
    time::{Duration, Instant},
};

#[derive(Clone)]
pub struct Store {
    path: Arc<PathBuf>,
    shared: Arc<Mutex<State>>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Refresh {
    Full,
    Ritual,
}

/// A single publication keeps the icon sheet paired with the right settings.
pub struct Active {
    pub settings: Arc<Settings>,
    pub icons: Option<Arc<IconSheet>>,
}

#[derive(Debug)]
pub enum EditError {
    Invalid(String),
    Superseded,
}

struct State {
    icons: Option<Arc<IconSheet>>,
    current: Arc<Settings>,
    source: Option<Arc<[u8]>>,
    revision: u64,
    profile_status: String,
    pending: bool,
    reloaded: Option<Refresh>,
    save: Save,
    save_job: Option<Write>,
    closing: bool,
}

enum Save {
    Clean,
    After(Instant),
    Conflict,
}

struct Write {
    settings: Arc<Settings>,
    job: JoinHandle<io::Result<Vec<u8>>>,
}

impl State {
    fn active(&self) -> Active {
        Active {
            settings: self.current.clone(),
            icons: self.icons.clone(),
        }
    }

    fn take_pending(&mut self) -> Option<Active> {
        std::mem::take(&mut self.pending).then(|| self.active())
    }

    fn stage(&mut self, settings: Arc<Settings>) {
        // Keep the conflict and its recovery instructions through further edits.
        if !matches!(self.save, Save::Conflict) {
            self.profile_status = settings
                .language
                .text("Изменения применены", "Changes applied")
                .into();
            self.save = Save::After(Instant::now() + Duration::from_millis(180));
        }
        self.pending = true;
        self.current = settings;
        self.revision += 1;
    }

    fn apply_save(
        &mut self,
        settings: &Arc<Settings>,
        result: io::Result<Vec<u8>>,
    ) -> io::Result<()> {
        self.source = Some(result?.into());
        if Arc::ptr_eq(&self.current, settings) {
            self.save = Save::Clean;
        }
        Ok(())
    }

    fn complete(&mut self, Write { settings, job }: Write) {
        let lang = self.current.language;
        let message = match self.apply_save(&settings, join_save(job)) {
            Ok(()) if !matches!(self.save, Save::Clean) => return,
            Ok(()) => lang.text("Изменения сохранены", "Changes saved").into(),
            Err(error) => {
                if error.kind() == io::ErrorKind::AlreadyExists {
                    self.save = Save::Conflict;
                }
                format!("{}: {error}", lang.text("Ошибка сохранения", "Save failed"))
            }
        };
        if self.profile_status != message {
            self.profile_status = message;
            self.revision += 1;
        }
    }
}

impl Store {
    pub fn open(path: PathBuf) -> Result<Self, Box<dyn std::error::Error>> {
        let source = Settings::profile_source(&path)?;
        let settings = Settings::from_source(&path, source.as_deref())?;
        let icons = IconSheet::load(&path, &settings.atlas);
        Ok(Self::new(path, settings, source, icons))
    }

    fn new(
        path: PathBuf,
        settings: Settings,
        source: Option<Vec<u8>>,
        icons: Option<Arc<IconSheet>>,
    ) -> Self {
        let lang = settings.language;
        Self {
            path: Arc::new(path),
            shared: Arc::new(Mutex::new(State {
                icons,
                current: Arc::new(settings),
                source: source.map(Into::into),
                revision: 0,
                profile_status: lang
                    .text("Автосохранение включено", "Autosave enabled")
                    .into(),
                pending: false,
                reloaded: None,
                save: Save::Clean,
                save_job: None,
                closing: false,
            })),
        }
    }

    pub fn active(&self) -> Active {
        self.shared.lock().unwrap().active()
    }

    pub fn current(&self) -> Arc<Settings> {
        self.shared.lock().unwrap().current.clone()
    }

    pub fn status(&self) -> String {
        self.shared.lock().unwrap().profile_status.clone()
    }

    pub fn revision(&self) -> u64 {
        self.shared.lock().unwrap().revision
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn take_reload(&self) -> Option<(Active, Refresh)> {
        let mut state = self.shared.lock().unwrap();
        let refresh = state.reloaded.take()?;
        Some((state.active(), refresh))
    }

    /// Validate the complete edit and publish only against the revision that
    /// the editor actually displayed, including after any icon file I/O.
    pub fn publish(&self, base: &Arc<Settings>, settings: Settings) -> Result<Active, EditError> {
        self.publish_edit(base, settings, None)
    }

    fn publish_edit(
        &self,
        base: &Arc<Settings>,
        settings: Settings,
        refresh: Option<Refresh>,
    ) -> Result<Active, EditError> {
        settings
            .validate()
            .map_err(|error| EditError::Invalid(error.to_string()))?;
        let icons =
            (settings.atlas != base.atlas).then(|| IconSheet::load(&self.path, &settings.atlas));
        let mut state = self.shared.lock().unwrap();
        if state.closing || !Arc::ptr_eq(base, &state.current) {
            return Err(EditError::Superseded);
        }
        if let Some(icons) = icons {
            state.icons = icons;
        }
        // A whole-profile reload takes precedence over a popup edit.
        state.reloaded = state.reloaded.or(refresh);
        state.stage(Arc::new(settings));
        Ok(state.active())
    }

    pub fn set_ritual_planner(
        &self,
        base: &Arc<Settings>,
        enabled: bool,
    ) -> Result<Active, EditError> {
        let mut settings = (**base).clone();
        settings.atlas_revealer.ritual_planner = enabled;
        self.publish_edit(base, settings, Some(Refresh::Ritual))
    }

    pub fn set_ritual_filter(
        &self,
        base: &Arc<Settings>,
        filters: Vec<String>,
    ) -> Result<Active, EditError> {
        let mut settings = (**base).clone();
        settings.atlas_revealer.ritual_reward_filter = filters;
        settings.normalize_ritual_filter();
        self.publish_edit(base, settings, Some(Refresh::Ritual))
    }

    fn poll_settings(&self, now: Instant) -> Option<Active> {
        let mut state = self.shared.lock().unwrap();
        if state
            .save_job
            .as_ref()
            .is_some_and(|write| write.job.is_finished())
        {
            let finished = state.save_job.take().unwrap();
            state.complete(finished);
        }
        if state.save_job.is_none()
            && matches!(state.save, Save::After(time) if now >= time)
            && !state.closing
        {
            state.save = Save::After(now + Duration::from_secs(1));
            let settings = state.current.clone();
            let snapshot = settings.clone();
            let path = self.path.clone();
            let expected = state.source.clone();
            let job = std::thread::spawn(move || save(&path, &snapshot, expected.as_deref()));
            state.save_job = Some(Write { settings, job });
        }
        state.take_pending()
    }

    pub fn flush(&self) -> Option<String> {
        // A panic while polling a save can poison this mutex. At shutdown the
        // latest immutable revision is still available for recovery.
        let lock = || {
            self.shared
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
        };
        let job = {
            let mut state = lock();
            state.closing = true;
            state.save_job.take()
        };
        if let Some(Write { settings, job }) = job {
            let result = join_save(job);
            let mut state = lock();
            let _ = state.apply_save(&settings, result);
        }
        let (settings, expected, lang) = {
            let state = lock();
            if matches!(state.save, Save::Clean) {
                return None;
            }
            (
                state.current.clone(),
                state.source.clone(),
                state.current.language,
            )
        };
        let error = match save(self.path(), &settings, expected.as_deref()) {
            Ok(bytes) => {
                let _ = lock().apply_save(&settings, Ok(bytes));
                return None;
            }
            Err(error) => error,
        };
        let failed = lang.text("Ошибка сохранения", "Save failed");
        Some(match recovery_copy(&settings) {
            Ok(path) => format!(
                "{failed}: {error}\n{}: {}",
                lang.text("Копия изменений", "Recovery copy"),
                path.display()
            ),
            Err(recovery) => {
                format!(
                    "{failed}: {error}\n{}: {recovery}",
                    lang.text(
                        "Не удалось сохранить копию",
                        "Could not save a recovery copy"
                    )
                )
            }
        })
    }
}

fn join_save(job: std::thread::JoinHandle<io::Result<Vec<u8>>>) -> io::Result<Vec<u8>> {
    job.join()
        .map_err(|_| io::Error::other("Profile save worker stopped unexpectedly"))?
}
