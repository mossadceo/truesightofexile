mod market;
mod ocr;

use crate::{
    atlas_revealer::{Frame, Mark},
    overlay::{self, Bounds},
    settings::Language,
    settings_window::Editor,
};
use market::Market;
use serde::{Deserialize, Serialize};
use std::{
    sync::{Arc, LazyLock, mpsc},
    thread,
    time::{Duration, Instant},
};
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize};
use windows_sys::Win32::Foundation::HWND;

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
    league: Option<League>,
    status: Status,
    next_update: Option<Instant>,
    download: Option<(League, thread::JoinHandle<Option<Market>>)>,
    scanner: Option<Scanner>,
    frame: Option<(Bounds, Frame)>,
}

struct Scanner {
    // Dropping the sender also wakes a sleeping worker when focus is lost.
    _stop: mpsc::Sender<()>,
    window: usize,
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
    fn start(window: usize, language: Language, prices: Arc<Market>) -> Self {
        let (send, output) = mpsc::sync_channel(1);
        let (stop, closed) = mpsc::channel();
        thread::spawn(move || {
            let runtime = Runtime::new();
            let mut capture = overlay::Capture::default();
            let engine = runtime.as_ref().and_then(|_| ocr::engine(language).ok());
            let mut previous = None;
            let mut column = PriceColumn::default();
            while overlay::active(window as HWND) {
                let Some(bounds) = overlay::game_bounds(window as HWND) else {
                    break;
                };
                let result = engine.as_ref().and_then(|engine| {
                    let pixels = capture.read(window as HWND, bounds)?;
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

impl Checker {
    pub fn update(
        &mut self,
        settings: Settings,
        language: Language,
        game: Option<HWND>,
        editor: &Editor,
    ) -> Option<(Bounds, &Frame, bool)> {
        let mut changed = false;
        let wanted = settings.enabled.then_some(settings.league);
        if self.league != wanted {
            self.league = wanted;
            self.next_update = None;
            self.status = Status::default();
            self.scanner = None;
            self.frame = None;
            editor.set_expedition(self.status.clone());
        }
        if self
            .download
            .as_ref()
            .is_some_and(|(_, job)| job.is_finished())
        {
            let (league, job) = self.download.take().unwrap();
            let result = job.join().ok().flatten();
            if wanted == Some(league) {
                self.status.failed = result.is_none();
                let retry = result.as_ref().is_none_or(|m| m.partial);
                self.next_update =
                    Some(Instant::now() + Duration::from_secs(if retry { 300 } else { 3600 }));
                if let Some(prices) = result {
                    self.status.market = Arc::new(prices);
                    self.scanner = None;
                    self.frame = None;
                }
                editor.set_expedition(self.status.clone());
            }
        }
        let league = wanted?;
        if self.download.is_none() && self.next_update.is_none_or(|t| Instant::now() >= t) {
            self.download = Some((league, thread::spawn(move || market::fetch(league))));
        }
        let Some(window) = game.filter(|_| {
            settings.scan && !self.status.failed && self.status.market.updated.is_some()
        }) else {
            self.scanner = None;
            self.frame = None;
            return None;
        };
        let client = settings.client.unwrap_or(language);
        if self
            .scanner
            .as_ref()
            .is_none_or(|s| s.window != window as usize || s.language != client)
        {
            self.frame = None;
            self.scanner = Some(Scanner::start(
                window as usize,
                client,
                self.status.market.clone(),
            ));
        }
        loop {
            match self.scanner.as_ref()?.output.try_recv() {
                Ok((bounds, frame, error)) => {
                    changed = true;
                    if self.status.ocr_error != error {
                        self.status.ocr_error = error;
                        editor.set_expedition(self.status.clone());
                    }
                    self.frame = (!frame.marks.is_empty()).then_some((bounds, frame));
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.scanner = None;
                    self.frame = None;
                    break;
                }
            }
        }
        self.frame
            .as_ref()
            .filter(|(bounds, _)| overlay::game_bounds(window) == Some(*bounds))
            .map(|(bounds, frame)| (*bounds, frame, changed))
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
    overlay::set_dpi_awareness();
    let _runtime = Runtime::new().unwrap();
    let window = crate::memory::game_window().unwrap();
    let bounds = overlay::game_bounds(window).unwrap();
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
