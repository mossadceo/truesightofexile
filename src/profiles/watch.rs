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
    errors: mpsc::Receiver<String>,
}

impl ProfileWatch {
    pub fn start(store: Store) -> Self {
        let reader = store.clone();
        let (requests, incoming) = mpsc::sync_channel(1);
        let (report, errors) = mpsc::channel();
        std::thread::spawn(move || {
            loop {
                let request = match incoming.recv_timeout(Duration::from_millis(500)) {
                    Ok(revision) => Reload::Requested(revision),
                    Err(mpsc::RecvTimeoutError::Timeout) => Reload::Automatic,
                    Err(mpsc::RecvTimeoutError::Disconnected) => return,
                };
                if let Err(error) = reader.reload(request) {
                    #[cfg(feature = "diagnostics")]
                    crate::bug_reports::event(
                        "settings_error",
                        serde_json::json!(error.to_string()),
                    );
                    if matches!(request, Reload::Requested(_))
                        && report.send(error.to_string()).is_err()
                    {
                        return;
                    }
                }
            }
        });
        Self {
            store,
            requests,
            errors,
        }
    }

    pub fn poll(&mut self, now: Instant, reload: bool) -> Update {
        let error = match self.errors.try_recv() {
            Ok(error) => Some(error),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => {
                *self = Self::start(self.store.clone());
                None
            }
        };
        if reload {
            // Coalesce repeated tray clicks while a disk read is in progress.
            let _ = self.requests.try_send(self.store.revision());
        }
        Update {
            active: self.store.poll_settings(now),
            error,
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
        if source == expected && !force {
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
