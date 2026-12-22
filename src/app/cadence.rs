use super::{presentation::Mode, screen::Hidden};
use crate::platform;
use std::time::{Duration, Instant};
use windows_sys::Win32::{Foundation::HWND, Graphics::Gdi::HMONITOR};

/// Absolute Radar deadlines prevent accumulating work time on top of frame time.
#[derive(Default)]
pub(super) struct Cadence {
    next_monitor_check: Option<Instant>,
    monitor: Option<HMONITOR>,
    interval: Duration,
    deadline: Option<Instant>,
}

impl Cadence {
    pub fn wait(&mut self, start: Instant, mode: Mode, window: Option<HWND>) {
        if mode == Mode::Radar
            && let Some(window) = window
            && self.next_monitor_check.is_none_or(|due| start >= due)
        {
            self.next_monitor_check = Some(start + Duration::from_millis(350));
            let monitor = platform::radar_monitor(window);
            if self.monitor != Some(monitor) {
                self.monitor = Some(monitor);
                self.interval = platform::radar_frame_interval(monitor);
                self.deadline = None;
            }
        }
        let deadline = self.next(start, mode);
        std::thread::sleep(deadline.saturating_duration_since(Instant::now()));
    }

    fn next(&mut self, start: Instant, mode: Mode) -> Instant {
        if mode == Mode::Radar {
            let deadline = self
                .deadline
                .map(|d| d + self.interval)
                .filter(|&d| d > start)
                .unwrap_or(start + self.interval);
            self.deadline = Some(deadline);
            return deadline;
        }
        self.deadline = None;
        let idle = matches!(mode, Mode::Hidden(Hidden::NoGame | Hidden::Focus));
        start + Duration::from_millis(if idle { 80 } else { 16 })
    }
}

#[test]
fn deadlines_do_not_drift_or_catch_up_after_focus_loss() {
    let ms = Duration::from_millis;
    let now = Instant::now();
    let mut cadence = Cadence {
        interval: ms(12),
        ..Default::default()
    };
    assert_eq!(cadence.next(now, Mode::Radar), now + ms(12));
    assert_eq!(cadence.next(now + ms(14), Mode::Radar), now + ms(24));
    assert_eq!(cadence.next(now + ms(60), Mode::Radar), now + ms(72));
    assert_eq!(
        cadence.next(now + ms(72), Mode::Hidden(Hidden::Focus)),
        now + ms(152)
    );
    assert_eq!(cadence.next(now + ms(153), Mode::Radar), now + ms(165));
}
