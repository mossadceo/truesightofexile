//! Window discovery and game-data attachment are independent capabilities.
//! Replacing the target drops its pending job, so no result can cross clients.
use crate::{game::Game, platform::ClientWindow};
use std::{
    sync::{Arc, mpsc},
    thread,
    time::{Duration, Instant},
};

const PROBE_INTERVAL: Duration = Duration::from_millis(800);
const RETRY_DELAY: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ConnectionStatus {
    #[default]
    Disconnected,
    Connecting,
    WindowOnly,
    Connected,
}

enum Access {
    Connecting(mpsc::Receiver<Result<Game, String>>),
    Connected(Arc<Game>),
    Failed { retry_at: Instant },
}

struct Client {
    window: ClientWindow,
    verified: bool,
    access: Access,
}

impl Client {
    fn start(window: ClientWindow) -> Self {
        Self {
            window,
            verified: window.known_executable(),
            access: Self::attach(window),
        }
    }

    fn attach(window: ClientWindow) -> Access {
        let (send, receive) = mpsc::channel();
        thread::spawn(move || {
            let result = Game::attach(window.pid()).map_err(|error| error.to_string());
            let _ = send.send(result);
        });
        Access::Connecting(receive)
    }

    fn poll(&mut self, now: Instant) {
        match &self.access {
            Access::Connecting(job) => match job.try_recv() {
                Ok(result) => self.accept(result, now),
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.accept(Err("Game attachment stopped".into()), now)
                }
                Err(mpsc::TryRecvError::Empty) => (),
            },
            Access::Failed { retry_at } if now >= *retry_at => {
                self.access = Self::attach(self.window);
            }
            _ => {}
        }
    }

    fn accept(&mut self, result: Result<Game, String>, now: Instant) {
        self.access = match result {
            Ok(game) => {
                self.verified = true;
                #[cfg(feature = "diagnostics")]
                eprintln!("Connected to PoE2 (PID {})", self.window.pid());
                Access::Connected(Arc::new(game))
            }
            Err(_error) => {
                #[cfg(feature = "diagnostics")]
                {
                    eprintln!(
                        "PoE2 connection failed (PID {}): {_error}",
                        self.window.pid()
                    );
                    crate::bug_reports::event("connection_error", serde_json::json!(_error));
                }
                Access::Failed {
                    retry_at: now + RETRY_DELAY,
                }
            }
        };
    }
}

#[derive(Default)]
pub struct Connection {
    client: Option<Client>,
    next_probe: Option<Instant>,
}

impl Connection {
    pub fn window(&self) -> Option<ClientWindow> {
        self.client
            .as_ref()
            .filter(|c| c.verified)
            .map(|c| c.window)
    }

    pub fn game(&self) -> Option<&Arc<Game>> {
        match &self.client.as_ref()?.access {
            Access::Connected(game) => Some(game),
            _ => None,
        }
    }

    pub fn status(&self) -> ConnectionStatus {
        match &self.client {
            Some(client) => match client.access {
                Access::Connecting(_) => ConnectionStatus::Connecting,
                Access::Connected(_) => ConnectionStatus::Connected,
                Access::Failed { .. } if client.verified => ConnectionStatus::WindowOnly,
                Access::Failed { .. } => ConnectionStatus::Disconnected,
            },
            None => ConnectionStatus::Disconnected,
        }
    }

    pub fn update(&mut self, enabled: bool, now: Instant) {
        if !enabled {
            *self = Self::default();
            return;
        }
        if let Some(client) = &mut self.client {
            if client.window.current() {
                client.poll(now);
                return;
            }
            self.client = None;
            self.next_probe = None;
        }
        if self.next_probe.is_none_or(|next| now >= next) {
            self.next_probe = Some(now + PROBE_INTERVAL);
            self.client = ClientWindow::find().map(Client::start);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn failed(window: ClientWindow, verified: bool, now: Instant) -> Connection {
        let mut client = Client {
            window,
            verified,
            access: Access::Failed { retry_at: now },
        };
        client.accept(Err("Unsupported client".into()), now);
        Connection {
            client: Some(client),
            next_probe: None,
        }
    }

    #[test]
    fn failed_client_backs_off_without_disabling_a_verified_window() {
        let now = Instant::now();
        let window = ClientWindow::fixture(1);
        let mut connection = failed(window, true, now);
        connection
            .client
            .as_mut()
            .unwrap()
            .poll(now + RETRY_DELAY - Duration::from_millis(1));
        assert_eq!(connection.status(), ConnectionStatus::WindowOnly);
        assert!(connection.game().is_none());
        assert_eq!(connection.window(), Some(window));
        connection.update(false, now);
        assert_eq!(connection.window(), None);
        assert_eq!(connection.status(), ConnectionStatus::Disconnected);
        assert!(connection.next_probe.is_none());
    }

    #[test]
    fn unverified_title_never_enables_capture_before_successful_attach() {
        let now = Instant::now();
        let window = ClientWindow::fixture(1);
        let mut connection = failed(window, false, now);
        assert_eq!(connection.window(), None);
        assert_eq!(connection.status(), ConnectionStatus::Disconnected);
        connection
            .client
            .as_mut()
            .unwrap()
            .accept(Ok(Game::steam_layout_fixture()), now);
        assert_eq!(connection.status(), ConnectionStatus::Connected);
        assert!(connection.game().is_some());
        assert_eq!(connection.window(), Some(window));
        connection.update(false, now);
        assert!(connection.game().is_none());
    }

    #[test]
    fn pending_attach_is_discarded_on_explicit_disconnect() {
        let now = Instant::now();
        let mut connection = failed(ClientWindow::fixture(1), true, now);
        let (send, receive) = mpsc::channel();
        connection.client.as_mut().unwrap().access = Access::Connecting(receive);
        assert_eq!(connection.status(), ConnectionStatus::Connecting);
        connection.update(false, now);
        assert!(send.send(Ok(Game::steam_layout_fixture())).is_err());
        assert!(connection.window().is_none() && connection.game().is_none());
    }
}
