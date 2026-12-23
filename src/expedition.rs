mod market;
mod ocr;
mod scanner;
use scanner::Scanner;

use crate::{
    display::{Bounds, Frame, Mark},
    platform::ClientWindow,
    settings::Language,
};
use market::Market;
use serde::{Deserialize, Serialize};
use std::{
    sync::{Arc, LazyLock},
    time::Instant,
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

#[derive(Clone, Copy, PartialEq, Eq)]
struct Source {
    window: ClientWindow,
    language: Language,
}

#[derive(Default)]
pub struct Checker {
    quotes: market::Quotes,
    source: Option<Source>,
    scanner: Option<Scanner>,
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
        window: Option<ClientWindow>,
        focused: bool,
        now: Instant,
    ) -> Update<'_> {
        let wanted = settings.enabled.then_some(settings.league);
        let previous_error = self.quotes.status.ocr_error;
        let quotes_changed = self.quotes.update(wanted, now);
        let source = window
            .filter(|_| settings.scan && self.quotes.scannable())
            .map(|window| Source {
                window,
                language: settings.client.unwrap_or(language),
            });
        self.select(source, focused, quotes_changed);
        if focused && let Some(source) = source {
            let scanner = self
                .scanner
                .get_or_insert_with(|| Scanner::start(source, self.quotes.status.market.clone()));
            if !scanner.poll(&mut self.quotes.status.ocr_error) {
                self.scanner = None;
            }
        }
        let status = (quotes_changed || self.quotes.status.ocr_error != previous_error)
            .then(|| self.quotes.status.clone());
        let prices = self
            .scanner
            .as_ref()
            .zip(source)
            .and_then(|(scanner, source)| scanner.prices(source, now));
        Update { status, prices }
    }

    fn select(&mut self, source: Option<Source>, focused: bool, quotes_changed: bool) {
        if self.source != source || quotes_changed {
            self.scanner = None;
            self.source = source;
            self.quotes.status.ocr_error = false;
        } else if !focused {
            // Keep the last language-pack error visible while settings have focus.
            self.scanner = None;
        }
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

#[cfg(test)]
#[test]
#[ignore = "requires PoE2 with an English Runeshape list open and live prices"]
fn live_reward_panel() {
    use crate::{overlay, platform};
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

#[test]
#[ignore = "requires Windows OCR language packs"]
fn native_reward_rows() {
    let _runtime = Runtime::new().unwrap();
    let mut available = 0;
    for lang in [Language::En, Language::Ru] {
        let Ok(engine) = ocr::engine(lang) else {
            eprintln!("Missing {lang:?} OCR");
            continue;
        };
        available += 1;
        let names = [
            "Mirror of Kalandra",
            "Divine Orb",
            "Chaos Orb",
            "Orb of Annulment",
        ];
        let labels: Vec<_> = names
            .iter()
            .map(|name| {
                let row = catalog().iter().find(|r| r.en == *name).unwrap();
                if row.count == 1 {
                    row.name(lang).to_owned()
                } else {
                    format!("{}x {}", row.count, row.name(lang))
                }
            })
            .collect();
        let (bounds, pixels) = crate::overlay::reward_rows(&labels);
        let rows = ocr::scan(&engine, lang, &pixels, bounds).unwrap();
        let recognized: Vec<_> = rows.iter().map(|row| catalog()[row.index].en).collect();
        eprintln!("{lang:?} {recognized:?}");
        assert_eq!(recognized, names);
        for row in rows {
            let i = (row.y - 198 + 24) / 48;
            assert_eq!(names[i as usize], catalog()[row.index].en);
            assert!((row.right - 780).abs() < 4);
        }
    }
    assert!(available > 0);
}
