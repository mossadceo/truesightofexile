use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use windows_sys::Win32::Foundation::HWND;

use crate::{game::Game, memory, overlay};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ConnectionStatus {
    #[default]
    Disconnected,
    Connecting,
    Connected,
}

#[derive(Default)]
pub struct Connection {
    game: Option<(HWND, Arc<Game>)>,
    last_probe: Option<Instant>,
    retry: Option<(u32, Instant)>,
}

impl Connection {
    fn can_retry(&self, pid: u32, now: Instant) -> bool {
        self.retry
            .is_none_or(|(failed, due)| failed != pid || now >= due)
    }
    pub fn game(&self) -> Option<(HWND, &Arc<Game>)> {
        self.game.as_ref().map(|(window, game)| (*window, game))
    }

    pub fn update(
        &mut self,
        auto_connect: bool,
        now: Instant,
        mut publish: impl FnMut(ConnectionStatus),
    ) {
        if !auto_connect {
            self.game = None;
            self.last_probe = None;
            self.retry = None;
            publish(ConnectionStatus::Disconnected);
            return;
        }
        if self
            .game()
            .is_some_and(|(window, _)| overlay::exists(window))
        {
            return;
        }
        if self.game.take().is_some() {
            publish(ConnectionStatus::Disconnected);
        }
        if self
            .last_probe
            .is_some_and(|last| now.duration_since(last) < Duration::from_millis(800))
        {
            return;
        }
        self.last_probe = Some(now);
        if let Some(window) = memory::game_window() {
            let pid = memory::window_pid(window);
            if !self.can_retry(pid, now) {
                return;
            }
            match attempt_attach(|| Game::attach(pid), &mut publish) {
                Ok(game) => {
                    self.retry = None;
                    #[cfg(feature = "diagnostics")]
                    eprintln!("Connected to PoE2 (PID {pid})");
                    self.game = Some((window, Arc::new(game)));
                }
                Err(_error) => {
                    self.retry = Some((pid, Instant::now() + Duration::from_secs(10)));
                    #[cfg(feature = "diagnostics")]
                    {
                        eprintln!("PoE2 connection failed (PID {pid}): {_error}");
                        crate::bug_reports::event(
                            "connection_error",
                            serde_json::json!(_error.to_string()),
                        );
                    }
                }
            }
        }
    }
}

fn attempt_attach<T>(
    attach: impl FnOnce() -> Result<T, Box<dyn std::error::Error>>,
    mut publish: impl FnMut(ConnectionStatus),
) -> Result<T, Box<dyn std::error::Error>> {
    publish(ConnectionStatus::Connecting);
    let result = attach();
    publish(match &result {
        Ok(_) => ConnectionStatus::Connected,
        Err(_) => ConnectionStatus::Disconnected,
    });
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_client_backs_off_until_restart_or_timeout() {
        let now = Instant::now();
        let c = Connection {
            retry: Some((1, now + Duration::from_secs(10))),
            ..Default::default()
        };
        assert!(!c.can_retry(1, now));
        assert!(c.can_retry(2, now));
        assert!(c.can_retry(1, now + Duration::from_secs(10)));
    }
    #[test]
    fn connection_reports_real_attempt_outcomes() {
        use ConnectionStatus::*;
        use std::cell::RefCell;

        for (result, expected) in [
            (Ok(()), Connected),
            (
                Err(std::io::Error::other("process unavailable").into()),
                Disconnected,
            ),
        ] {
            let updates = RefCell::new(Vec::new());
            let connected = result.is_ok();
            assert_eq!(
                attempt_attach(
                    || {
                        assert_eq!(*updates.borrow(), [Connecting]);
                        result
                    },
                    |status| updates.borrow_mut().push(status),
                )
                .is_ok(),
                connected,
            );
            assert_eq!(*updates.borrow(), [Connecting, expected]);
        }

        let mut connection = Connection::default();
        connection.update(false, Instant::now(), |status| {
            assert_eq!(status, Disconnected)
        });
    }
}
