mod market;
mod ocr;

use crate::{
    display::{Bounds, Frame, Mark},
    overlay, platform,
    platform::ClientWindow,
    settings::Language,
};
use market::Market;
use serde::{Deserialize, Serialize};
use std::{
    sync::{Arc, LazyLock, mpsc},
    thread,
    time::{Duration, Instant},
};
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum League {
    #[default]
    Current,
    Hc,
    Standard,
    Hardcore,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub enabled: bool,
    pub scan: bool,
    pub client: Option<Language>,
    pub league: League,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: false,
            scan: true,
            client: None,
            league: League::Current,
        }
    }
}

pub struct Reward {
    pub en: &'static str,
    pub ru: &'static str,
    pub count: u32,
    pub level: &'static str,
    pub runes_en: &'static str,
    pub runes_ru: &'static str,
}

impl Reward {
    pub fn name(&self, lang: Language) -> &'static str {
        lang.text(self.ru, self.en)
    }
}

pub fn catalog() -> &'static [Reward] {
    static REWARDS: LazyLock<Vec<Reward>> = LazyLock::new(|| {
        include_str!("../data/runeshapes.tsv")
            .lines()
            .map(|line| {
                let mut columns = line.split('\t');
                Reward {
                    en: columns.next().unwrap(),
                    ru: columns.next().unwrap(),
                    count: columns.next().unwrap().parse().unwrap(),
                    level: columns.next().unwrap(),
                    runes_en: columns.next().unwrap(),
                    runes_ru: columns.next().unwrap(),
                }
            })
            .collect()
    });
    &REWARDS
}

// Each worker uses WinRT only on the thread that initialized it.
struct Runtime;
impl Runtime {
    fn new() -> Option<Self> {
        unsafe { RoInitialize(RO_INIT_MULTITHREADED) }
            .ok()
            .map(|_| Self)
    }
}
impl Drop for Runtime {
    fn drop(&mut self) {
        unsafe { RoUninitialize() }
    }
}

#[derive(Clone, Default)]
pub struct Status {
    pub market: Arc<Market>,
    pub failed: bool,
    pub ocr_error: bool,
}

#[derive(Default)]
pub struct Checker {
    quotes: market::Quotes,
    scanner: Option<Scanner>,
    frame: Option<(Bounds, Frame)>,
}

struct Scanner {
    // Dropping the sender also wakes a sleeping worker when focus is lost.
    _stop: mpsc::Sender<()>,
    window: ClientWindow,
    language: Language,
    output: mpsc::Receiver<(Bounds, Frame, bool)>,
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

impl Scanner {
    fn start(window: ClientWindow, language: Language, prices: Arc<Market>) -> Self {
        let (send, output) = mpsc::sync_channel(1);
        let (stop, closed) = mpsc::channel();
        thread::spawn(move || {
            let runtime = Runtime::new();
            let mut capture = overlay::Capture::default();
            let engine = runtime.as_ref().and_then(|_| ocr::engine(language).ok());
            let mut previous = None;
            let mut column = PriceColumn::default();
            while window.focused() && matches!(closed.try_recv(), Err(mpsc::TryRecvError::Empty)) {
                let Some(bounds) = platform::game_bounds(window.handle()) else {
                    break;
                };
                let result = engine.as_ref().and_then(|engine| {
                    let pixels = capture.read(window.handle(), bounds)?;
                    ocr::scan(engine, language, pixels, bounds)
                });
                let failed = result.is_none();
                let mut rows = result.unwrap_or_default();
                column.align(bounds, &mut rows);
                if previous
                    .as_ref()
                    .is_none_or(|(b, r, f)| *b != bounds || *r != rows || *f != failed)
                {
                    let frame = labels(&rows, &prices, bounds);
                    if send.send((bounds, frame, failed)).is_err() {
                        break;
                    }
                    previous = Some((bounds, rows, failed));
                }
                let delay = Duration::from_millis(if failed { 1500 } else { 240 });
                if closed.recv_timeout(delay) != Err(mpsc::RecvTimeoutError::Timeout) {
                    break;
                }
            }
        });
        Self {
            _stop: stop,
            window,
            language,
            output,
        }
    }
}

pub struct Update<'a> {
    pub status: Option<Status>,
    pub prices: Option<Prices<'a>>,
}

pub struct Prices<'a> {
    pub bounds: Bounds,
    pub frame: &'a Frame,
    pub changed: bool,
}

impl Checker {
    pub fn update(
        &mut self,
        settings: Settings,
        language: Language,
        focused_game: Option<ClientWindow>,
        now: Instant,
    ) -> Update<'_> {
        let wanted = settings.enabled.then_some(settings.league);
        let quotes_changed = self.quotes.update(wanted, now);
        if quotes_changed {
            self.stop_scanning();
        }
        let previous_error = self.quotes.status.ocr_error;
        let window = focused_game.filter(|_| settings.scan && self.quotes.scannable());
        let client = settings.client.unwrap_or(language);
        let changed = self.scan(window, client);
        let status = (quotes_changed || self.quotes.status.ocr_error != previous_error)
            .then(|| self.quotes.status.clone());
        let prices = self
            .frame
            .as_ref()
            .filter(|(bounds, _)| {
                window.is_some_and(|target| {
                    target.focused() && platform::game_bounds(target.handle()) == Some(*bounds)
                })
            })
            .map(|(bounds, frame)| Prices {
                bounds: *bounds,
                frame,
                changed,
            });
        Update { status, prices }
    }

    fn stop_scanning(&mut self) {
        self.scanner = None;
        self.frame = None;
    }

    fn scan(&mut self, window: Option<ClientWindow>, client: Language) -> bool {
        let Some(window) = window else {
            self.stop_scanning();
            return false;
        };
        if self
            .scanner
            .as_ref()
            .is_none_or(|s| s.window != window || s.language != client)
        {
            self.stop_scanning();
            self.scanner = Some(Scanner::start(
                window,
                client,
                self.quotes.status.market.clone(),
            ));
        }
        let mut changed = false;
        while let Some(scanner) = &self.scanner {
            match scanner.output.try_recv() {
                Ok((bounds, frame, error)) => {
                    changed = true;
                    self.quotes.status.ocr_error = error;
                    self.frame = (!frame.marks.is_empty()).then_some((bounds, frame));
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.stop_scanning();
                    break;
                }
            }
        }
        changed
    }
}

fn labels(rows: &[ocr::Row], market: &Market, bounds: Bounds) -> Frame {
    let best = rows
        .iter()
        .filter_map(|row| market.total(&catalog()[row.index]))
        .reduce(f64::max);
    let mut frame = Frame::default();
    for row in rows {
        let reward = &catalog()[row.index];
        let value = market.total(reward);
        let font = (bounds.height / 60).clamp(14, 32);
        let x = (row.right + font * 4).min(bounds.width - font * 3);
        let highlight = value.is_some() && value == best;
        let color = match value {
            None => [172, 175, 182, 255],
            Some(_) if highlight => [255, 213, 110, 255],
            Some(_) => [173, 239, 214, 255],
        };
        frame.marks.push(Mark::Label {
            at: [x, row.y],
            text: market.label(reward),
            font,
            foreground: color,
            background: Some([17, 19, 24, 242]),
            border: highlight.then_some((color, 1)),
        });
    }
    frame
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
#[test]
#[ignore = "requires PoE2 with an English Runeshape list open and live prices"]
fn live_reward_panel() {
    platform::set_dpi_awareness();
    let _runtime = Runtime::new().unwrap();
    let window = crate::platform::game_window().unwrap();
    let bounds = platform::game_bounds(window).unwrap();
    let mut capture = overlay::Capture::default();
    let engine = ocr::engine(Language::En).unwrap();
    let pixels = capture.read(window, bounds).unwrap();
    let rows = ocr::scan(&engine, Language::En, pixels, bounds).unwrap();
    assert!(!rows.is_empty(), "No rewards recognized");
    let market = market::fetch(League::Current).unwrap();
    let frame = labels(&rows, &market, bounds);
    for (row, mark) in rows.iter().zip(&frame.marks) {
        println!("{} {mark:?}", catalog()[row.index].en);
    }
    overlay::check_reward_labels(bounds, &frame);
}
