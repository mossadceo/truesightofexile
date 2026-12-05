use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use windows_sys::Win32::Foundation::HWND;

use crate::{
    game::{Game, UnsupportedClient},
    memory, overlay,
};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ConnectionStatus {
    #[default]
    Disconnected,
    Connecting,
    Connected,
    Incompatible,
}

#[derive(Default)]
pub struct Connection {
    game: Option<(HWND, Arc<Game>)>,
    last_probe: Option<Instant>,
    blocked_client: Option<(HWND, u32)>,
}

impl Connection {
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
            self.blocked_client = None;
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
            if self.blocked_client == Some((window, pid)) {
                return;
            }
            self.blocked_client = None;
            match attempt_attach(|| Game::attach(pid), &mut publish) {
                Ok(game) => {
                    #[cfg(feature = "diagnostics")]
                    eprintln!("Connected to PoE2 (PID {pid})");
                    self.game = Some((window, Arc::new(game)));
                }
                Err(error) => {
                    #[cfg(feature = "diagnostics")]
                    {
                        eprintln!("PoE2 connection failed (PID {pid}): {error}");
                        crate::bug_reports::event(
                            "connection_error",
                            serde_json::json!(error.to_string()),
                        );
                    }
                    if error.is::<UnsupportedClient>() {
                        self.blocked_client = Some((window, pid));
                    }
                }
            }
        } else if self.blocked_client.take().is_some() {
            publish(ConnectionStatus::Disconnected);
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
        Err(error) if error.is::<UnsupportedClient>() => ConnectionStatus::Incompatible,
        Err(_) => ConnectionStatus::Disconnected,
    });
    result
}

#[cfg(test)]
mod tests {
    use super::*;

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
            (
                Err(UnsupportedClient("unapproved SHA-256".into()).into()),
                Incompatible,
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
