use super::catalog;
use crate::{display::Bounds, settings::Language};
use std::sync::LazyLock;
use windows::{
    Globalization,
    Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap},
    Media::Ocr::OcrEngine,
    Security::Cryptography::CryptographicBuffer,
    core::Result,
};

#[derive(Debug, PartialEq)]
pub(super) struct Row {
    pub index: usize,
    pub right: i32,
    pub y: i32,
}

pub(super) fn engine(lang: Language) -> Result<OcrEngine> {
    let language = Globalization::Language::CreateLanguage(&lang.text("ru", "en-US").into())?;
    OcrEngine::TryCreateFromLanguage(&language)
}

fn normalize(text: &str) -> String {
    text.to_lowercase()
        .replace('ё', "е")
        .replace(['х', '×'], "x")
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect::<String>()
        .replace("сгплав", "сплав")
}

fn identify(line: &str, language: Language) -> Option<usize> {
    static NAMES: LazyLock<Vec<[String; 2]>> = LazyLock::new(|| {
        catalog()
            .iter()
            .map(|r| [normalize(r.ru), normalize(r.en)])
            .collect()
    });
    let text = normalize(line).replace("1оx", "10x").replace("1ox", "10x");
    // OCR can merge rune glyphs with the start of the row. Only match the
    // complete reward name at the right edge, including its level if given.
    for (index, reward) in catalog().iter().enumerate() {
        let name = &NAMES[index][usize::from(language == Language::En)];
        let Some(prefix) = text.strip_suffix(name) else {
            continue;
        };
        let count = if let Some(prefix) = prefix.strip_suffix('x') {
            let digits = prefix
                .rsplit(|c: char| !c.is_ascii_digit())
                .next()
                .unwrap_or_default();
            // Windows English OCR can read a 10x stack as IOX. Limit the
            // substitution to the count, never the item name or its level.
            if matches!(prefix, "io" | "lo" | "i0" | "l0") {
                10
            } else if prefix.ends_with(['l', 'i']) {
                1
            } else if prefix.ends_with('з') {
                3
            } else {
                digits.parse().unwrap_or(0)
            }
        } else if prefix.is_empty() {
            1
        } else {
            continue;
        };
        if count == reward.count {
            return Some(index);
        }
    }
    None
}

fn parchment([b, g, r, _]: [u8; 4]) -> bool {
    r >= 148 && g >= 132 && b >= 95 && r >= g && g >= b && r - b <= 82
}

// The exchange and ground labels can match an entire stack name. Check the
// parchment behind that specific line and the horizontal divider below it.
// Runes can sit beside or above the text, even in a single visible recipe.
fn reward_strip(pixels: &[[u8; 4]], w: usize, h: usize, right: usize, y: usize) -> bool {
    let Some(left) = right.checked_sub(h / 3) else {
        return false;
    };
    let end = right - h / 16;
    let radius = (h / 140).max(1);
    if y < radius || y + radius >= h {
        return false;
    }
    let strip = |row: usize| &pixels[row * w + left..row * w + end];
    let mut light = 0;
    let mut green = 0;
    for row in y - radius..=y + radius {
        for &pixel in strip(row) {
            light += usize::from(parchment(pixel));
            green += pixel[1] as usize;
        }
    }
    let area = (end - left) * (2 * radius + 1);
    if light * 5 < area * 3 {
        return false;
    }
    let mean = green / area;
    (y + radius..(y + h / 30).min(h)).any(|row| {
        strip(row)
            .iter()
            .filter(|p| p[1] as usize + 24 < mean)
            .count()
            * 3
            >= (end - left) * 2
    })
}

// Find repeated right edges of the light parchment rows. This works with
// either panel alignment and avoids running OCR on ordinary gameplay.
fn panel(pixels: &[[u8; 4]], w: usize, h: usize) -> Option<[usize; 4]> {
    if w < 320 || h < 240 {
        return None;
    }
    let mut edges = vec![0u32; w];
    let mut spans = Vec::new();
    let step = (h / 540).max(1);
    for y in (0..h).step_by(step) {
        let mut start = 0;
        let mut end = 0;
        for x in (0..w).step_by(step) {
            if parchment(pixels[y * w + x]) {
                if x.saturating_sub(end) > h / 80 {
                    start = x
                }
                end = x;
            } else if x.saturating_sub(end) > h / 80 && end.saturating_sub(start) > h / 7 {
                spans.push((end, y));
                for hits in &mut edges[end.saturating_sub(step)..=(end + step).min(w - 1)] {
                    *hits += 1
                }
                start = x;
            }
        }
    }
    let (right, &hits) = edges.iter().enumerate().max_by_key(|(_, n)| **n)?;
    if hits < 6 {
        return None;
    }
    let mut ys = spans
        .iter()
        .filter(|(x, _)| x.abs_diff(right) <= step * 3)
        .map(|&(_, y)| y);
    let top = ys.next()?;
    let bottom = ys.next_back()?;
    if bottom - top < h / 55 {
        return None;
    }
    Some([
        right.saturating_sub(h / 2),
        top.saturating_sub(h / 35),
        (right + step * 2).min(w),
        (bottom + h / 35).min(h),
    ])
}

pub(super) fn scan(
    engine: &OcrEngine,
    language: Language,
    pixels: &[[u8; 4]],
    bounds: Bounds,
) -> Option<Vec<Row>> {
    let (w, h) = (bounds.width as usize, bounds.height as usize);
    let Some([left, top, right, bottom]) = panel(pixels, w, h) else {
        return Some(vec![]);
    };
    let scale = (2300 / h).clamp(1, 3);
    let width = (right - left) * scale;
    let height = (bottom - top) * scale;
    let mut gray = Vec::with_capacity(width * height);
    for y in top..bottom {
        let start = gray.len();
        for pixel in &pixels[y * w + left..y * w + right] {
            let light = pixel[1].saturating_sub(45).saturating_mul(2);
            gray.extend(std::iter::repeat_n(light, scale));
        }
        for _ in 1..scale {
            gray.extend_from_within(start..start + width)
        }
    }
    let buffer = CryptographicBuffer::CreateFromByteArray(&gray).ok()?;
    let bitmap = SoftwareBitmap::CreateCopyFromBuffer(
        &buffer,
        BitmapPixelFormat::Gray8,
        width as i32,
        height as i32,
    )
    .ok()?;
    let result = engine.RecognizeAsync(&bitmap).ok()?.join().ok()?;
    let mut rows = vec![];
    for line in result.Lines().ok()? {
        let words = line.Words().ok()?;
        let Some(last) = words.into_iter().last() else {
            continue;
        };
        let rect = last.BoundingRect().ok()?;
        let text = line.Text().ok()?.to_string_lossy();

        if rect.X + rect.Width < width as f32 * 0.87 {
            continue;
        }
        let y = top + ((rect.Y + rect.Height * 0.5) / scale as f32).round() as usize;
        if let Some(index) = identify(&text, language)
            && reward_strip(pixels, w, h, right, y)
        {
            rows.push(Row {
                index,
                right: right as i32,
                y: y as i32,
            });
        }
    }
    Some(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn matches_stack_and_level_in_both_languages() {
        let get = |s: &str, lang| identify(s, lang).map(|i| (catalog()[i].en, catalog()[i].count));
        assert_eq!(
            get("3x Exalted Orb", Language::En),
            Some(("Exalted Orb", 3))
        );
        assert_eq!(
            get("10х Божественная сфера", Language::Ru),
            Some(("Divine Orb", 10))
        );
        assert_eq!(
            get("1 ох Божественная сфера", Language::Ru),
            Some(("Divine Orb", 10))
        );
        assert_eq!(
            get("1х Небесный СГПЛав", Language::Ru),
            Some(("Celestial Alloy", 1))
        );
        assert_eq!(
            get("зх Сфера возвышения", Language::Ru),
            Some(("Exalted Orb", 3))
        );
        assert_eq!(
            get("IX Lesser Ward Rune", Language::En),
            Some(("Lesser Ward Rune", 1))
        );
        assert_eq!(
            get("1x Чародейский расплав (Уровень 19)", Language::Ru),
            Some(("Thaumaturgic Flux (Level 19)", 1))
        );
        for count in ["IOX", "lOx", "I0x", "l0x"] {
            assert_eq!(
                get(&format!("{count} Divine Orb"), Language::En),
                Some(("Divine Orb", 10))
            );
        }
        assert_eq!(get("IOX Mirror of Kalandra", Language::En), None);
        assert_eq!(get("IOX Unknown Orb", Language::En), None);
        assert_eq!(get("2x Perfect Exalted Orb", Language::En), None);
        assert_eq!(get("1x Unknown Orb", Language::En), None);
        assert_eq!(get("1x Thaumaturgic Flux (Level 21)", Language::En), None);
    }

    #[test]
    fn catalog_matches_each_localized_stack() {
        assert_eq!(catalog().len(), 324);
        for r in catalog() {
            for language in [Language::En, Language::Ru] {
                let text = format!("{}× {}", r.count, r.name(language));
                let found = &catalog()[identify(&text, language).unwrap()];
                assert_eq!((found.en, found.count), (r.en, r.count), "{text}");
            }
        }
    }

    #[test]
    fn exchange_and_ground_labels_need_their_own_reward_strip() {
        let (w, h) = (1280, 720);
        let mut pixels = vec![[25, 30, 40, 0]; w * h];
        let paper = [162, 182, 203, 0];
        for y in 150..176 {
            pixels[y * w + 160..y * w + 470].fill(paper);
        }
        let [_, _, right, _] = panel(&pixels, w, h).unwrap();
        assert!(reward_strip(&pixels, w, h, right, 163));
        // A bright exchange button elsewhere cannot validate a dark currency list.
        assert!(!reward_strip(&pixels, w, h, right, 215));
        // A light ground texture behind an item lacks the recipe divider.
        pixels[300 * w..400 * w].fill(paper);
        assert!(!reward_strip(&pixels, w, h, right, 345));
    }

    #[test]
    fn locates_a_light_reward_list_away_from_the_screen_center() {
        let (w, h) = (1280, 720);
        let mut pixels = vec![[25, 30, 40, 0]; w * h];
        assert_eq!(panel(&pixels, w, h), None);
        for y in 150..390 {
            if y % 30 < 25 {
                pixels[y * w + 180..y * w + 450].fill([162, 182, 203, 0]);
            }
        }
        let [left, top, right, bottom] = panel(&pixels, w, h).unwrap();
        assert!(right.abs_diff(450) < 6);
        assert!(left < 180 && top < 150 && bottom > 390);
    }
}
