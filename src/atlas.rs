use std::{
    fs::File,
    io::{BufReader, Read},
    path::Path,
};

pub(crate) static BUNDLED_ATLAS: &[u8] = include_bytes!("../data/radar-icons.png");

pub struct Atlas {
    rgba: Vec<u8>,
    width: usize,
    height: usize,
}

impl Atlas {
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
        (usize::from(col) + 1) * 64 <= self.width && (usize::from(row) + 1) * 64 <= self.height
    }

    pub fn dimensions(&self) -> (usize, usize) {
        (self.width / 64, self.height / 64)
    }

    pub fn sample(&self, [col, row]: [u8; 2], x: usize, y: usize) -> [u8; 4] {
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
        let atlas = Atlas::bundled().unwrap();
        let settings = crate::settings::Settings::default();
        for (key, style) in settings.styles {
            if let Some(cell) = style.cell {
                assert!(atlas.contains(cell), "{key}: {cell:?}");
            }
        }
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
