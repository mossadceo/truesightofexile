//! The receiver owns the currently visible prices. Dropping it invalidates
//! the worker and any result already waiting in its one-item queue.
use super::{Market, Prices, Runtime, Source, labels, ocr};
use crate::{
    display::{Bounds, Frame},
    overlay, platform,
};
use std::{
    sync::{Arc, mpsc},
    thread,
    time::{Duration, Instant},
};

const SCAN_INTERVAL: Duration = Duration::from_millis(240);
const RETRY_DELAY: Duration = Duration::from_millis(1500);
// Leave room for several slow scans. A stalled worker cannot cover the map forever.
const MAX_AGE: Duration = RETRY_DELAY;

struct Sample {
    at: Instant,
    bounds: Bounds,
    frame: Arc<Frame>,
    error: bool,
}

impl Sample {
    fn prices(
        &self,
        now: Instant,
        changed: bool,
        current: impl FnOnce() -> Option<Bounds>,
    ) -> Option<Prices<'_>> {
        if self.error
            || self.frame.marks.is_empty()
            || now.saturating_duration_since(self.at) >= MAX_AGE
            || current() != Some(self.bounds)
        {
            return None;
        }
        Some(Prices {
            bounds: self.bounds,
            frame: &self.frame,
            changed,
        })
    }
}

pub(super) struct Scanner {
    _stop: mpsc::Sender<()>,
    output: mpsc::Receiver<Sample>,
    last: Option<Sample>,
    changed: bool,
}

impl Scanner {
    pub fn start(Source { window, language }: Source, prices: Arc<Market>) -> Self {
        let (send, output) = mpsc::sync_channel(1);
        let (stop, closed) = mpsc::channel();
        thread::spawn(move || {
            let runtime = Runtime::new();
            let mut capture = overlay::Capture::default();
            let engine = runtime.as_ref().and_then(|_| ocr::engine(language).ok());
            let mut previous: Option<(Bounds, Vec<ocr::Row>, Arc<Frame>)> = None;
            let mut column = PriceColumn::default();
            let active =
                || matches!(closed.try_recv(), Err(mpsc::TryRecvError::Empty)) && window.focused();
            while active() {
                let Some(bounds) = platform::game_bounds(window.handle()) else {
                    break;
                };
                let at = Instant::now();
                let result = engine.as_ref().and_then(|engine| {
                    let pixels = capture.read(window.handle(), bounds)?;
                    ocr::scan(engine, language, pixels, bounds)
                });
                if !active() {
                    break;
                }
                let error = result.is_none();
                let mut rows = result.unwrap_or_default();
                column.align(bounds, &mut rows);
                // The same marks can be confirmed repeatedly without recalculating prices.
                let frame = match &previous {
                    Some((b, r, frame)) if *b == bounds && *r == rows => Arc::clone(frame),
                    _ => Arc::new(labels(&rows, &prices, bounds)),
                };
                previous = Some((bounds, rows, Arc::clone(&frame)));
                if send
                    .send(Sample {
                        at,
                        bounds,
                        frame,
                        error,
                    })
                    .is_err()
                {
                    break;
                }
                let delay = if error { RETRY_DELAY } else { SCAN_INTERVAL };
                if closed.recv_timeout(delay) != Err(mpsc::RecvTimeoutError::Timeout) {
                    break;
                }
            }
        });
        Self {
            _stop: stop,
            output,
            last: None,
            changed: false,
        }
    }

    pub fn poll(&mut self, ocr_error: &mut bool) -> bool {
        self.changed = false;
        loop {
            match self.output.try_recv() {
                Ok(sample) => {
                    self.changed |= self
                        .last
                        .as_ref()
                        .is_none_or(|old| !Arc::ptr_eq(&old.frame, &sample.frame));
                    *ocr_error = sample.error;
                    self.last = Some(sample);
                }
                Err(mpsc::TryRecvError::Empty) => return true,
                Err(mpsc::TryRecvError::Disconnected) => return false,
            }
        }
    }

    pub fn prices(&self, source: Source, now: Instant) -> Option<Prices<'_>> {
        self.last.as_ref()?.prices(now, self.changed, || {
            if !source.window.focused() {
                return None;
            }
            platform::game_bounds(source.window.handle())
        })
    }
}

// The highlighted row can extend to the outer frame of the parchment.
// Keep the initial column through small edge changes and missed OCR frames.
#[derive(Default)]
struct PriceColumn(Option<(Bounds, i32)>);

impl PriceColumn {
    fn align(&mut self, bounds: Bounds, rows: &mut [ocr::Row]) {
        let Some(first) = rows.first() else { return };
        let right = match self.0 {
            Some((previous, x))
                if previous == bounds && (first.right - x).abs() <= bounds.height / 16 =>
            {
                x
            }
            _ => first.right,
        };
        self.0 = Some((bounds, right));
        for row in rows {
            row.right = right;
        }
    }
}

#[test]
fn hover_keeps_price_column_still_but_resize_and_panel_moves_reanchor_it() {
    let bounds = Bounds {
        x: 0,
        y: 0,
        width: 2560,
        height: 1440,
    };
    let mut column = PriceColumn::default();
    let mut rows = [ocr::Row {
        index: 0,
        right: 724,
        y: 228,
    }];
    column.align(bounds, &mut rows);
    let initial = labels(&rows, &Market::default(), bounds);
    for edge in [730, 780, 721, 724] {
        rows[0].right = edge;
        column.align(bounds, &mut rows);
        assert_eq!(labels(&rows, &Market::default(), bounds), initial);
    }
    rows[0].right = 1300;
    column.align(bounds, &mut rows);
    assert_eq!(rows[0].right, 1300);
    rows[0].right = 1280;
    column.align(
        Bounds {
            width: 2400,
            ..bounds
        },
        &mut rows,
    );
    assert_eq!(rows[0].right, 1280);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{expedition::Checker, platform::ClientWindow, settings::Language};

    const BOUNDS: Bounds = Bounds {
        x: 40,
        y: 20,
        width: 1920,
        height: 1080,
    };
    fn scanner() -> (Scanner, mpsc::SyncSender<Sample>, mpsc::Receiver<()>) {
        let (send, output) = mpsc::sync_channel(1);
        let (stop, closed) = mpsc::channel();
        (
            Scanner {
                _stop: stop,
                output,
                last: None,
                changed: false,
            },
            send,
            closed,
        )
    }
    fn sample(at: Instant) -> Sample {
        Sample {
            at,
            bounds: BOUNDS,
            frame: Arc::new(labels(
                &[ocr::Row {
                    right: 780,
                    y: 320,
                    index: 0,
                }],
                &Market::default(),
                BOUNDS,
            )),
            error: false,
        }
    }

    #[test]
    fn unchanged_prices_confirm_freshness_without_redrawing_and_expire_on_stall() {
        let now = Instant::now();
        let (mut scan, send, _) = scanner();
        let mut error = true;
        let first = sample(now);
        let next = Sample {
            frame: first.frame.clone(),
            at: now + SCAN_INTERVAL,
            ..sample(now)
        };
        send.send(first).unwrap();
        assert!(scan.poll(&mut error) && !error && scan.changed);
        send.send(next).unwrap();
        assert!(scan.poll(&mut error) && !error && !scan.changed);
        let current = scan.last.as_ref().unwrap();
        let marks = current
            .prices(now + MAX_AGE, scan.changed, || Some(BOUNDS))
            .unwrap();
        assert!(!marks.changed && !marks.frame.marks.is_empty());
        assert!(
            current
                .prices(now + MAX_AGE, false, || Some(Bounds { x: 41, ..BOUNDS }))
                .is_none()
        );
        assert!(
            current
                .prices(now + MAX_AGE + SCAN_INTERVAL, false, || unreachable!())
                .is_none()
        );
        send.send(Sample {
            error: true,
            ..sample(now)
        })
        .unwrap();
        assert!(scan.poll(&mut error) && error);
        assert!(
            scan.last
                .as_ref()
                .unwrap()
                .prices(now, true, || unreachable!())
                .is_none()
        );
        drop(send);
        assert!(!scan.poll(&mut error));
    }

    #[test]
    fn old_workers_cannot_publish_across_focus_target_language_or_quote_changes() {
        let source = Source {
            window: ClientWindow::fixture(1),
            language: Language::En,
        };
        for (next, focused, updated) in [
            (None, true, false),
            (Some(source), false, false),
            (Some(source), true, true),
            (
                Some(Source {
                    window: ClientWindow::fixture(2),
                    ..source
                }),
                true,
                false,
            ),
            (
                Some(Source {
                    language: Language::Ru,
                    ..source
                }),
                true,
                false,
            ),
        ] {
            let (mut scan, send, closed) = scanner();
            scan.last = Some(sample(Instant::now()));
            let mut checker = Checker {
                scanner: Some(scan),
                source: Some(source),
                ..Checker::default()
            };
            checker.quotes.status.ocr_error = true;
            checker.select(next, focused, updated);
            assert!(checker.scanner.is_none());
            assert!(send.send(sample(Instant::now())).is_err());
            assert_eq!(closed.try_recv(), Err(mpsc::TryRecvError::Disconnected));
            assert_eq!(checker.quotes.status.ocr_error, !focused);
        }
    }
}
