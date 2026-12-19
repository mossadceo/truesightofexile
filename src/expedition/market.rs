use super::{League, Reward, Runtime};
use serde::Deserialize;
use std::collections::HashMap;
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

pub(super) fn fetch(league: League) -> Option<Market> {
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
            atlas_revealer::Mark,
            expedition::{labels, ocr::Row},
            overlay::Bounds,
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
