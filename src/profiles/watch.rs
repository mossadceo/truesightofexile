//! One reader per open profile. The last sender belongs to the runtime.
//! Dropping it wakes the reader, even during the idle polling interval.
use super::{Active, IconSheet, Refresh, Save, Settings, Store, recovery_copy};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

#[derive(Clone, Copy)]
pub(super) enum Reload {
    Automatic,
    Requested(u64),
}

pub struct Update {
    pub active: Option<Active>,
    pub error: Option<String>,
}

pub struct ProfileWatch {
    store: Store,
    requests: mpsc::SyncSender<u64>,
    completed: mpsc::Receiver<Result<(), String>>,
    reloading: bool,
}

impl ProfileWatch {
    pub fn start(store: Store) -> Self {
        let reader = store.clone();
        let (requests, incoming) = mpsc::sync_channel(1);
        let (report, completed) = mpsc::channel();
        std::thread::spawn(move || {
            loop {
                let request = match incoming.recv_timeout(Duration::from_millis(500)) {
                    Ok(revision) => Reload::Requested(revision),
                    Err(mpsc::RecvTimeoutError::Timeout) => Reload::Automatic,
                    Err(mpsc::RecvTimeoutError::Disconnected) => return,
                };
                let result = reader.reload(request);
                #[cfg(feature = "diagnostics")]
                if let Err(error) = &result {
                    crate::bug_reports::event(
                        "settings_error",
                        serde_json::json!(error.to_string()),
                    );
                }
                if matches!(request, Reload::Requested(_))
                    && report
                        .send(result.map(|_| ()).map_err(|e| e.to_string()))
                        .is_err()
                {
                    return;
                }
            }
        });
        Self {
            store,
            requests,
            completed,
            reloading: false,
        }
    }

    pub fn poll(&mut self, now: Instant, reload: bool) -> Update {
        let error = match self.completed.try_recv() {
            Ok(result) => {
                self.reloading = false;
                result.err()
            }
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => {
                *self = Self::start(self.store.clone());
                None
            }
        };
        if reload && !self.reloading {
            self.reloading = self.requests.try_send(self.store.revision()).is_ok();
        }
        // A tray command takes precedence over an autosave due on this tick.
        // Keep publishing edits while the reader checks its revision off-thread.
        let active = if self.reloading {
            self.store.shared.lock().unwrap().take_pending()
        } else {
            self.store.poll_settings(now)
        };
        Update { active, error }
    }
}

impl Drop for ProfileWatch {
    fn drop(&mut self) {
        // Finish a requested reload before shutdown flushes the active profile.
        if self.reloading {
            let _ = self.completed.recv();
        }
    }
}

impl Store {
    pub(super) fn reload(&self, request: Reload) -> Result<bool, Box<dyn std::error::Error>> {
        let state = self.shared.lock().unwrap();
        let force = matches!(request, Reload::Requested(_));
        if state.closing {
            return Ok(false);
        }
        let superseded = state.current.language.text(
            "Настройки изменились. Повторите загрузку.",
            "Settings changed. Retry reload.",
        );
        if let Reload::Requested(revision) = request
            && revision != state.revision
        {
            return Err(superseded.into());
        }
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
        let dirty = !matches!(state.save, Save::Clean);
        let current = state.active();
        let expected = state.source.clone();
        drop(state);
        let source: Option<Arc<[u8]>> = Settings::profile_source(self.path())?.map(Into::into);
        // An editor can remove the file briefly during replacement. Applying
        // factory defaults here would silently enable connection again.
        if !force && (source.is_none() || source == expected) {
            return Ok(false);
        }
        let settings = Settings::from_source(self.path(), source.as_deref())?;
        let icons = if force || current.settings.atlas != settings.atlas {
            IconSheet::load(self.path(), &settings.atlas)
        } else {
            current.icons
        };
        // Serialize the recovery copy outside the shared lock. Recheck the
        // revision before publishing, even if a newer edit arrived during I/O.
        let recovery = dirty
            .then(|| recovery_copy(&current.settings))
            .transpose()?;
        let mut state = self.shared.lock().unwrap();
        if state.revision != revision
            || state.source != expected
            || state.closing
            || state.save_job.is_some()
        {
            if force {
                if let Some(path) = recovery {
                    let label = state
                        .current
                        .language
                        .text("Копия несохранённых изменений", "Copy of unsaved changes");
                    return Err(format!("{superseded}\n{label}: {}", path.display()).into());
                }
                return Err(superseded.into());
            }
            return Ok(false);
        }
        let lang = settings.language;
        state.profile_status = if let Some(path) = recovery {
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
