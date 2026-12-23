use std::{
    fs::File,
    io::{BufReader, Read},
    path::Path,
    sync::Arc,
};

pub(crate) static BUNDLED_ATLAS: &[u8] = include_bytes!("../data/radar-icons.png");

// Extra cell outside the original 14 × 77 sheet. A custom sheet can
// supply its own artwork at the same coordinates.
const SUPPLIES: [u8; 2] = [0, 77];

fn supplies_pixel(x: usize, y: usize) -> [u8; 4] {
    let x = x as i32 - 32;
    let y = y as i32;
    let u = x.abs();
    let ink = [26, 16, 24, 255];
    let gold = [255, 198, 66, 255];
    let steel = [239, 250, 255, 255];
    // Tapered shield with a gold rim and two enamel facets.
    let edge = (19 - u)
        .min((y - 10 - u / 4).min(55 - y - u * 3 / 4))
        .min(30 - u - y / 4);
    if edge >= 0 {
        return match edge {
            0..=2 => ink,
            3..=5 => gold,
            _ if u <= 2 || (y - 27).abs() <= 2 => steel,
            _ if x < 0 => [42, 150, 219, 255],
            _ => [20, 65, 136, 255],
        };
    }
    let along = if y < 32 { y - u } else { y + u - 64 };
    let across = ((y - 32).abs() - u).abs();
    if (5..=12).contains(&along) && across <= 11 {
        return if (7..=10).contains(&along) && across <= 9 {
            gold
        } else {
            ink
        };
    }
    if (-29..=31).contains(&along) && across <= 6.min(along + 29) {
        return if across > 3 || !(-25..=28).contains(&along) {
            ink
        } else if along > 12 {
            gold
        } else {
            steel
        };
    }
    [0; 4]
}

pub struct IconSheet {
    rgba: Vec<u8>,
    width: usize,
    height: usize,
}

impl IconSheet {
    /// Resolve a profile-local PNG first, then the application's default sheet.
    /// A missing custom PNG uses the renderer's plain marker fallback.
    pub fn load(config: &Path, name: &str) -> Option<Arc<Self>> {
        if name.is_empty() {
            return None;
        }
        let default = name == "radar-icons.png";
        let mut path = config.with_file_name(name);
        if default
            && !path.is_file()
            && let Ok(exe) = std::env::current_exe()
        {
            path = exe.with_file_name(name);
        }
        let decoded = match Self::read(&path) {
            Err(_) if default => Self::bundled(),
            result => result,
        };
        match decoded {
            Ok(sheet) => Some(Arc::new(sheet)),
            Err(_error) => {
                #[cfg(feature = "diagnostics")]
                eprintln!(
                    "Icon atlas {}: {_error}. Using map markers.",
                    path.display()
                );
                None
            }
        }
    }

    pub fn read(path: &Path) -> Result<Self, Box<dyn std::error::Error>> {
        Self::decode(BufReader::new(File::open(path)?))
    }

    pub fn bundled() -> Result<Self, Box<dyn std::error::Error>> {
        Self::decode(BUNDLED_ATLAS)
    }

    fn decode(input: impl Read) -> Result<Self, Box<dyn std::error::Error>> {
        let mut decoder = png::Decoder::new(input);
        decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
        let mut reader = decoder.read_info()?;
        let info = reader.info();
        if info.width == 0
            || info.height == 0
            || info.width > 16_384
            || info.height > 16_384
            || info.width % 64 != 0
            || info.height % 64 != 0
            || u64::from(info.width) * u64::from(info.height) > 16_777_216
        {
            return Err(
                "Icon atlas must be a PNG grid of 64×64 cells, up to 16 million pixels".into(),
            );
        }
        let mut input = vec![0; reader.output_buffer_size()];
        let info = reader.next_frame(&mut input)?;
        input.truncate(info.buffer_size());
        let data = input.as_slice();
        let rgba = match info.color_type {
            png::ColorType::Rgba => input,
            png::ColorType::Rgb => data
                .as_chunks::<3>()
                .0
                .iter()
                .flat_map(|p| [p[0], p[1], p[2], 255])
                .collect(),
            png::ColorType::Grayscale => data.iter().flat_map(|&v| [v, v, v, 255]).collect(),
            png::ColorType::GrayscaleAlpha => data
                .as_chunks::<2>()
                .0
                .iter()
                .flat_map(|p| [p[0], p[0], p[0], p[1]])
                .collect(),
            png::ColorType::Indexed => return Err("Unsupported icon atlas format".into()),
        };
        Ok(Self {
            rgba,
            width: info.width as usize,
            height: info.height as usize,
        })
    }

    pub fn contains(&self, [col, row]: [u8; 2]) -> bool {
        [col, row] == SUPPLIES || self.in_sheet([col, row])
    }

    fn in_sheet(&self, [col, row]: [u8; 2]) -> bool {
        (usize::from(col) + 1) * 64 <= self.width && (usize::from(row) + 1) * 64 <= self.height
    }

    pub fn cells(&self) -> impl Iterator<Item = [u8; 2]> {
        (0..self.height / 64)
            .flat_map(move |row| (0..self.width / 64).map(move |col| [col as u8, row as u8]))
            .chain((!self.in_sheet(SUPPLIES)).then_some(SUPPLIES))
    }

    pub fn sample(&self, [col, row]: [u8; 2], x: usize, y: usize) -> [u8; 4] {
        if [col, row] == SUPPLIES && !self.in_sheet(SUPPLIES) {
            return supplies_pixel(x, y);
        }
        let offset = ((usize::from(row) * 64 + y) * self.width + usize::from(col) * 64 + x) * 4;
        self.rgba[offset..offset + 4].try_into().unwrap()
    }
}

pub fn blend(pixel: &mut [u8], [red, green, blue, alpha]: [u8; 4]) {
    for (channel, source) in pixel.iter_mut().zip([blue, green, red, 255]) {
        *channel = ((u16::from(source) * u16::from(alpha)
            + u16::from(*channel) * u16::from(255 - alpha)
            + 127)
            / 255) as u8;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_atlas_covers_the_default_profile_sprites() {
        let atlas = IconSheet::bundled().unwrap();
        let settings = crate::settings::Settings::default();
        for (key, style) in settings.styles {
            if let Some(cell) = style.cell {
                assert!(atlas.contains(cell), "{key}: {cell:?}");
            }
        }
    }

    #[test]
    fn supplies_icon_is_visible_by_default() {
        let atlas = IconSheet::bundled().unwrap();
        let style = crate::settings::Settings::default().style("supplies_chest");
        assert!(style.show && style.path);
        assert_eq!(atlas.cells().filter(|&cell| cell == SUPPLIES).count(), 1);
        assert_eq!(style.cell, Some(SUPPLIES));
        assert_eq!(atlas.sample(SUPPLIES, 32, 28)[3], 255);
        assert_eq!(atlas.sample(SUPPLIES, 0, 0)[3], 0);
    }

    #[test]
    fn blends_into_premultiplied_bgra() {
        let mut pixel = [0; 4];
        blend(&mut pixel, [255, 10, 0, 128]);
        assert_eq!(pixel, [0, 5, 128, 128]);
        blend(&mut pixel, [0, 0, 255, 0]);
        assert_eq!(pixel, [0, 5, 128, 128]);
    }
}
