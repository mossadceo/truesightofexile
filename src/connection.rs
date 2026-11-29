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
            self.game = attempt_attach(|| Game::attach(window), publish)
                .map(|game| (window, Arc::new(game)));
        }
    }
}

fn attempt_attach<T, E>(
    attach: impl FnOnce() -> Result<T, E>,
    mut publish: impl FnMut(ConnectionStatus),
) -> Option<T> {
    publish(ConnectionStatus::Connecting);
    let result = attach().ok();
    publish(if result.is_some() {
        ConnectionStatus::Connected
    } else {
        ConnectionStatus::Disconnected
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

        for (result, expected) in [(Ok(()), Connected), (Err(()), Disconnected)] {
            let updates = RefCell::new(Vec::new());
            assert_eq!(
                attempt_attach(
                    || {
                        assert_eq!(*updates.borrow(), [Connecting]);
                        result
                    },
                    |status| updates.borrow_mut().push(status),
                ),
                result.ok(),
            );
            assert_eq!(*updates.borrow(), [Connecting, expected]);
        }

        let mut connection = Connection::default();
        connection.update(false, Instant::now(), |status| {
            assert_eq!(status, Disconnected)
        });
    }
}
