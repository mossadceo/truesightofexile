//! The active profile and its persistence lifecycle are independent of GPUI.
//! The runtime and editor consume the same immutable revision. The writer
//! owns that revision until completion, even if a newer one is published.
mod files;
#[cfg(test)]
mod tests;

use crate::{icons::IconSheet, settings::Settings};
pub(crate) use files::export_preset;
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

#[derive(Default)]
pub struct ProfileWatch {
    last: Option<Instant>,
    job: Option<std::thread::JoinHandle<()>>,
}

impl ProfileWatch {
    pub fn check(
        &mut self,
        store: &Store,
        now: Instant,
        force: bool,
    ) -> Result<(), Box<dyn std::error::Error>> {
        if force {
            self.last = Some(now);
            store.reload(true)?;
        } else if self
            .last
            .is_none_or(|last| now - last >= Duration::from_millis(500))
            && self.job.as_ref().is_none_or(|job| job.is_finished())
        {
            self.last = Some(now);
            let store = store.clone();
            self.job = Some(std::thread::spawn(move || {
                if let Err(_error) = store.reload(false) {
                    #[cfg(feature = "diagnostics")]
                    crate::bug_reports::event(
                        "settings_error",
                        serde_json::json!(_error.to_string()),
                    );
                }
            }));
        }
        Ok(())
    }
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
        state.stage(Arc::new(settings));
        Ok(state.active())
    }

    pub fn set_ritual_planner(&self, enabled: bool) {
        self.change_ritual(|settings| settings.atlas_revealer.ritual_planner = enabled);
    }

    pub fn set_ritual_filter(&self, filters: Vec<String>) {
        self.change_ritual(|settings| {
            settings.atlas_revealer.ritual_reward_filter = filters;
            settings.normalize_ritual_filter();
        });
    }

    fn change_ritual(&self, change: impl FnOnce(&mut Settings)) {
        let mut state = self.shared.lock().unwrap();
        if state.closing {
            return;
        }
        let mut settings = (*state.current).clone();
        change(&mut settings);
        state.reloaded.get_or_insert(Refresh::Ritual);
        state.stage(Arc::new(settings));
    }

    pub fn poll_settings(&self, now: Instant) -> Option<Active> {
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
        std::mem::take(&mut state.pending).then(|| state.active())
    }

    pub fn flush(&self) -> Option<String> {
        let job = {
            let mut state = self.shared.lock().unwrap();
            state.closing = true;
            state.save_job.take()
        };
        if let Some(Write { settings, job }) = job {
            let result = join_save(job);
            let mut state = self.shared.lock().unwrap();
            let _ = state.apply_save(&settings, result);
        }
        let (settings, expected, lang) = {
            let state = self.shared.lock().unwrap();
            if matches!(state.save, Save::Clean) {
                return None;
            }
            (
                state.current.clone(),
                state.source.clone(),
                state.current.language,
            )
        };
        let error = save(self.path(), &settings, expected.as_deref()).err()?;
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

    fn reload(&self, force: bool) -> Result<bool, Box<dyn std::error::Error>> {
        let state = self.shared.lock().unwrap();
        if state.save_job.is_some() {
            if force {
                return Err(state
                    .current
                    .language
                    .text(
                        "Дождитесь завершения сохранения и повторите загрузку.",
                        "Wait for the current save to finish, then reload again.",
                    )
                    .into());
            }
            return Ok(false);
        }
        if !matches!(state.save, Save::Clean) && !force {
            return Ok(false);
        }
        let revision = state.revision;
        let current = state.active();
        let expected = state.source.clone();
        drop(state);
        let source: Option<Arc<[u8]>> = Settings::profile_source(self.path())?.map(Into::into);
        if source == expected && !force {
            return Ok(false);
        }
        let settings = Settings::from_source(self.path(), source.as_deref())?;
        let icons = if force || current.settings.atlas != settings.atlas {
            IconSheet::load(self.path(), &settings.atlas)
        } else {
            current.icons
        };
        let mut state = self.shared.lock().unwrap();
        if state.revision != revision
            || state.source != expected
            || state.closing
            || state.save_job.is_some()
        {
            if force {
                return Err(state
                    .current
                    .language
                    .text(
                        "Настройки изменились. Повторите загрузку.",
                        "Settings changed. Retry reload.",
                    )
                    .into());
            }
            return Ok(false);
        }
        let lang = settings.language;
        state.profile_status = if !matches!(state.save, Save::Clean) {
            let path = recovery_copy(&state.current)?;
            format!(
                "{}: {}",
                lang.text("Копия несохранённых изменений", "Copy of unsaved changes"),
                path.display()
            )
        } else {
            lang.text("Настройки прочитаны", "Settings reloaded").into()
        };
        state.source = source;
        state.pending = true;

        state.save = Save::Clean;
        state.reloaded = Some(Refresh::Full);
        state.icons = icons;
        state.current = Arc::new(settings);
        state.revision += 1;
        Ok(true)
    }
}

fn join_save(job: std::thread::JoinHandle<io::Result<Vec<u8>>>) -> io::Result<Vec<u8>> {
    job.join()
        .map_err(|_| io::Error::other("Profile save worker stopped unexpectedly"))?
}
