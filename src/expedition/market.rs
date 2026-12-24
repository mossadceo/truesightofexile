use super::{League, Reward, Runtime};
use serde::Deserialize;
use std::{
    collections::HashMap,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};
use windows::{Foundation::Uri, Web::Http::HttpClient, core::HSTRING};

const TYPES: &[&str] = &[
    "Currency",
    "Runes",
    "Verisium",
    "Expedition",
    "UncutGems",
    "Ritual",
];

#[derive(Default)]
pub(super) struct Quotes {
    league: Option<League>,
    next: Option<Instant>,
    download: Option<Download>,
    pub status: super::Status,
}

// Only one request sequence may be in flight. Changing leagues permanently
// retires its result, even if the user reselects that league before it ends.
struct Download {
    league: League,
    active: Option<Arc<()>>,
    job: thread::JoinHandle<Option<Market>>,
}

impl Download {
    fn start(league: League) -> Self {
        let active = Arc::new(());
        let owner = Arc::downgrade(&active);
        let job = thread::spawn(move || fetch_while(league, || owner.strong_count() != 0));
        Self {
            league,
            active: Some(active),
            job,
        }
    }
}

impl Quotes {
    fn select(&mut self, league: Option<League>) -> bool {
        if self.league == league {
            return false;
        }
        if let Some(download) = &mut self.download {
            download.active = None;
        }
        self.league = league;
        self.next = None;
        self.status = super::Status::default();
        true
    }

    fn accept(&mut self, league: League, result: Option<Market>, now: Instant) -> bool {
        if self.league != Some(league) {
            return false;
        }
        let retry = result.as_ref().is_none_or(|m| m.partial);
        self.next = Some(now + Duration::from_secs(if retry { 300 } else { 3600 }));
        self.status.failed = result.is_none();
        if let Some(prices) = result {
            self.status.market = Arc::new(prices);
        }
        true
    }

    pub fn update(&mut self, wanted: Option<League>, now: Instant) -> bool {
        let mut changed = self.select(wanted);
        if self.download.as_ref().is_some_and(|d| d.job.is_finished()) {
            changed |= self.complete(now);
        }
        if let Some(league) = wanted
            && self.download.is_none()
            && self.next.is_none_or(|t| now >= t)
        {
            self.download = Some(Download::start(league));
        }
        changed
    }

    fn complete(&mut self, now: Instant) -> bool {
        let download = self.download.take().unwrap();
        let result = download.job.join().ok().flatten();
        download.active.is_some() && self.accept(download.league, result, now)
    }

    pub fn scannable(&self) -> bool {
        !self.status.failed && self.status.market.updated.is_some()
    }
}

#[derive(Default)]
pub struct Market {
    pub league: String,
    pub partial: bool,
    pub updated: Option<(u16, u16)>,
    // Store prices in Divine Orbs, regardless of the overview's primary currency.
    prices: HashMap<String, f64>,
    exalted: f64,
}

#[derive(Deserialize)]
struct Overview {
    core: Core,
    items: Vec<Item>,
    lines: Vec<Quote>,
}

#[derive(Deserialize)]
struct Core {
    primary: String,
    rates: HashMap<String, f64>,
}

#[derive(Deserialize)]
struct Item {
    id: String,
    name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Quote {
    id: String,
    primary_value: f64,
}

impl Core {
    fn rate(&self, id: &str) -> Option<f64> {
        if self.primary == id {
            Some(1.)
        } else {
            self.rates
                .get(id)
                .copied()
                .filter(|v| *v > 0. && v.is_finite())
        }
    }
}

impl Market {
    fn add(&mut self, data: Overview, currency: bool) -> Option<()> {
        let divine = data.core.rate("divine")?;
        if data.lines.is_empty() {
            return None;
        }
        let items: HashMap<_, _> = data.items.into_iter().map(|i| (i.id, i.name)).collect();
        for line in data.lines {
            let price = line.primary_value * divine;
            if let Some(name) = items.get(&line.id)
                && price.is_finite()
                && price > 0.
            {
                self.prices.insert(name.clone(), price);
            }
        }
        if currency {
            self.exalted = data.core.rate("exalted")? / divine;
            for (id, name) in [
                ("divine", "Divine Orb"),
                ("exalted", "Exalted Orb"),
                ("chaos", "Chaos Orb"),
            ] {
                if let Some(rate) = data.core.rate(id) {
                    self.prices.insert(name.into(), divine / rate);
                }
            }
        }
        Some(())
    }

    pub fn total(&self, reward: &Reward) -> Option<f64> {
        Some(self.prices.get(reward.en)? * f64::from(reward.count))
    }

    pub fn label(&self, reward: &Reward) -> String {
        let Some(value) = self.total(reward) else {
            return "—".into();
        };
        let (amount, unit) = if value >= 1. {
            (value, "div")
        } else {
            (value * self.exalted, "ex")
        };
        if amount < 0.01 {
            return "<0.01 ex".into();
        }
        let s = format!("{amount:.2}");
        format!("{} {unit}", s.trim_end_matches('0').trim_end_matches('.'))
    }
}

fn get<T: serde::de::DeserializeOwned>(client: &HttpClient, path: &str) -> Option<T> {
    let url = Uri::CreateUri(&HSTRING::from(format!(
        "https://poe.ninja/poe2/api/economy/{path}"
    )))
    .ok()?;
    let body = client.GetStringAsync(&url).ok()?.join().ok()?;
    serde_json::from_str(&body.to_string_lossy()).ok()
}

#[cfg(test)]
pub(super) fn fetch(league: League) -> Option<Market> {
    fetch_while(league, || true)
}

fn fetch_while(league: League, active: impl Fn() -> bool) -> Option<Market> {
    let _runtime = Runtime::new()?;
    let client = HttpClient::new().ok()?;
    client
        .DefaultRequestHeaders()
        .ok()?
        .TryAppendWithoutValidation(
            &"User-Agent".into(),
            &concat!(
                "TrueSightOfExile/",
                env!("CARGO_PKG_VERSION"),
                " (+https://github.com/mossadceo/truesightofexile)"
            )
            .into(),
        )
        .ok()?;
    #[derive(Deserialize)]
    struct Entry {
        id: String,
    }
    if !active() {
        return None;
    }
    let leagues: Vec<Entry> = get(&client, "leagues")?;
    let id = match league {
        League::Current => &leagues.first()?.id,
        League::Hc => &leagues.iter().find(|l| l.id.starts_with("HC "))?.id,
        League::Standard => "Standard",
        League::Hardcore => "Hardcore",
    };
    let mut market = Market {
        league: id.to_owned(),
        ..Default::default()
    };
    let encoded = Uri::EscapeComponent(&HSTRING::from(id)).ok()?;
    for kind in TYPES {
        if !active() {
            return None;
        }
        let path = format!("exchange/current/overview?league={encoded}&type={kind}");
        let currency = *kind == "Currency";
        if get(&client, &path)
            .and_then(|data| market.add(data, currency))
            .is_none()
        {
            if currency {
                return None;
            }
            market.partial = true;
        }
    }
    let mut time = unsafe { std::mem::zeroed() };
    unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut time) };
    market.updated = Some((time.wHour, time.wMinute));
    Some(market)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::expedition::catalog;

    #[test]
    fn league_changes_reject_old_prices_and_failures_keep_display_only_quotes() {
        let mut quotes = Quotes::default();
        let now = Instant::now();
        let prices = |partial| {
            Some(Market {
                updated: Some((12, 0)),
                partial,
                ..Market::default()
            })
        };
        quotes.select(Some(League::Current));
        quotes.select(Some(League::Hc));
        assert!(!quotes.accept(League::Current, prices(false), now));
        assert!(quotes.next.is_none() && !quotes.scannable());
        assert!(quotes.accept(League::Hc, prices(true), now));
        assert_eq!(quotes.next, Some(now + Duration::from_secs(300)));
        assert!(quotes.scannable());
        quotes.accept(League::Hc, prices(false), now);
        assert_eq!(quotes.next, Some(now + Duration::from_secs(3600)));
        quotes.accept(League::Hc, None, now);
        assert_eq!(quotes.next, Some(now + Duration::from_secs(300)));
        assert!(!quotes.scannable());
        assert_eq!(quotes.status.market.updated, Some((12, 0)));
        quotes.select(None);
        assert!(quotes.status.market.updated.is_none());
    }

    #[test]
    fn leaving_and_reselecting_a_league_rejects_the_original_download() {
        for next in [None, Some(League::Hc)] {
            let mut quotes = Quotes::default();
            quotes.select(Some(League::Current));
            let token = Arc::new(());
            let owner = Arc::downgrade(&token);
            let (send, recv) = std::sync::mpsc::channel();
            quotes.download = Some(Download {
                league: League::Current,
                active: Some(token),
                job: thread::spawn(move || {
                    recv.recv().unwrap();
                    Some(Market {
                        updated: Some((12, 0)),
                        ..Default::default()
                    })
                }),
            });
            quotes.select(next);
            quotes.select(Some(League::Current));
            assert!(owner.upgrade().is_none());
            send.send(()).unwrap();
            assert!(!quotes.complete(Instant::now()));
            assert!(!quotes.scannable());
            assert!(quotes.next.is_none());
        }
    }

    #[test]
    fn converts_primary_currency_and_prices_the_whole_stack() {
        let mut market = Market::default();
        market
            .add(
                serde_json::from_str(
                    r#"{
            "core":{"primary":"chaos","rates":{"divine":0.05,"exalted":10}},
            "items":[{"name":"Perfect Chaos Orb","id":"p"}],
            "lines":[{"id":"p","primaryValue":2.5}]
        }"#,
                )
                .unwrap(),
                true,
            )
            .unwrap();
        let label = |name, count| {
            market.label(
                catalog()
                    .iter()
                    .find(|r| r.en == name && r.count == count)
                    .unwrap(),
            )
        };
        assert_eq!(label("Perfect Chaos Orb", 3), "75 ex");
        assert_eq!(label("Divine Orb", 10), "10 div");
        assert_eq!(label("Exalted Orb", 3), "3 ex");
        assert_eq!(label("Skyfall", 1), "—");
    }

    #[test]
    fn highest_stack_is_highlighted_but_unpriced_rows_are_not() {
        use crate::{
            display::Bounds,
            display::Mark,
            expedition::{labels, ocr::Row},
        };
        let mut market = Market {
            exalted: 100.,
            ..Market::default()
        };
        market.prices.insert("Exalted Orb".into(), 0.01);
        let row = |name, count, y| Row {
            index: catalog()
                .iter()
                .position(|r| r.en == name && r.count == count)
                .unwrap(),
            right: 1200,
            y,
        };
        let rows = [
            row("Skyfall", 1, 100),
            row("Exalted Orb", 1, 160),
            row("Exalted Orb", 3, 220),
        ];
        let frame = labels(
            &rows,
            &market,
            Bounds {
                x: 0,
                y: 0,
                width: 1920,
                height: 1080,
            },
        );
        for (i, mark) in frame.marks.iter().enumerate() {
            let Mark::Label {
                at, text, border, ..
            } = mark
            else {
                panic!("expected price label")
            };
            assert_eq!(at[1], rows[i].y);
            assert_eq!(text, ["—", "1 ex", "3 ex"][i]);
            assert_eq!(border.is_some(), i == 2);
        }
        assert_eq!(frame.marks.len(), 3);
    }

    #[test]
    #[ignore = "queries the live poe.ninja economy API"]
    fn live_prices() {
        let market = fetch(League::Current).unwrap();
        let priced = catalog()
            .iter()
            .filter(|r| market.total(r).is_some())
            .count();
        println!(
            "{}: {priced} combinations priced, partial={}",
            market.league, market.partial
        );
        assert!(priced > 100);
    }
}
