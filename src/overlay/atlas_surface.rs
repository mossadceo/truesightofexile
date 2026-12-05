use super::*;
use crate::atlas_revealer::{Frame, Glyph, Mark, Screen, settings::Rgba};

const MASK_WIDTH: i32 = 1024;
const MASK_HEIGHT: i32 = 128;

#[derive(Default)]
pub(super) struct AtlasText {
    mask: Option<Box<Surface>>,
    sizes: std::collections::HashMap<i32, std::collections::HashMap<String, TextMask>>,
    bytes: usize,
}

struct TextMask {
    width: i32,
    height: i32,
    coverage: Vec<u8>,
}

impl AtlasText {
    fn get(&mut self, size: i32, text: &str) -> io::Result<&TextMask> {
        if self
            .sizes
            .get(&size)
            .is_some_and(|texts| texts.contains_key(text))
        {
            return Ok(&self.sizes[&size][text]);
        }
        let mask = match &mut self.mask {
            Some(mask) => mask,
            empty => empty.insert(Box::new(Surface::new(MASK_WIDTH, MASK_HEIGHT)?)),
        };
        let raster = TextMask::render(mask, size, text);
        if self.bytes + raster.coverage.len() > 8 * 1024 * 1024
            || self.sizes.values().map(|texts| texts.len()).sum::<usize>() >= 1024
        {
            self.sizes.clear();
            self.bytes = 0;
        }
        self.bytes += raster.coverage.len();
        Ok(self
            .sizes
            .entry(size)
            .or_default()
            .entry(text.to_owned())
            .or_insert(raster))
    }
}

impl TextMask {
    fn render(mask: &Surface, size: i32, text: &str) -> Self {
        let text = wide(text);
        let count = (text.len() - 1).min(128) as i32;
        let saved = unsafe { SaveDC(mask.dc) };
        let font = unsafe {
            CreateFontW(
                -size,
                0,
                0,
                0,
                FW_NORMAL as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET as u32,
                0,
                0,
                ANTIALIASED_QUALITY as u32,
                0,
                wide("Geologica").as_ptr(),
            )
        };
        let mut extent = SIZE { cx: 0, cy: 0 };
        unsafe {
            if !font.is_null() && saved != 0 {
                SelectObject(mask.dc, font);
            }
            SetBkMode(mask.dc, TRANSPARENT as i32);
            SetTextColor(mask.dc, rgb(255, 255, 255));
            GetTextExtentPoint32W(mask.dc, text.as_ptr(), count, &mut extent);
        }
        let width = extent.cx.clamp(1, MASK_WIDTH);
        let height = extent.cy.clamp(1, MASK_HEIGHT);
        let buffer = unsafe {
            std::slice::from_raw_parts_mut(mask.pixels, (MASK_WIDTH * MASK_HEIGHT * 4) as usize)
        };
        let stride = MASK_WIDTH as usize * 4;
        for row in buffer.chunks_exact_mut(stride).take(height as usize) {
            row[..width as usize * 4].fill(0);
        }
        unsafe {
            TextOutW(mask.dc, 0, 0, text.as_ptr(), count);
            GdiFlush();
            if saved != 0 {
                RestoreDC(mask.dc, saved);
            }
            if !font.is_null() {
                DeleteObject(font);
            }
        }
        let coverage = buffer
            .chunks_exact(stride)
            .take(height as usize)
            .flat_map(|row| row[..width as usize * 4].iter().step_by(4).copied())
            .collect();
        Self {
            width,
            height,
            coverage,
        }
    }
}

impl Surface {
    pub(super) fn draw_atlas(&self, frame: &Frame) -> io::Result<()> {
        #[cfg(feature = "diagnostics")]
        let _perf = crate::atlas_revealer::perf::scope("raster");
        let mut text_cache = self.atlas_text.borrow_mut();
        let target = unsafe {
            std::slice::from_raw_parts_mut(self.pixels, (self.size.0 * self.size.1 * 4) as usize)
        };
        target.fill(0);
        let mut canvas = Canvas {
            pixels: target,
            size: self.size,
        };
        for mark in &frame.marks {
            match mark {
                Mark::Line {
                    from,
                    to,
                    color,
                    width,
                } => canvas.line(*from, *to, *color, *width),
                Mark::Dot {
                    at,
                    color,
                    radius,
                    outline,
                } => canvas.dot(*at, *color, *radius, *outline),
                Mark::Waypoint { at, radius, color } => canvas.waypoint(*at, *radius, *color),
                Mark::Icon { at, radius, glyph } => canvas.icon(*at, *radius, *glyph),
                Mark::Label {
                    at,
                    text,
                    font,
                    foreground,
                    background,
                    border,
                } => {
                    let mask = text_cache.get(*font, text)?;
                    canvas.label(mask, *at, *foreground, *background, *border);
                }
            }
        }
        Ok(())
    }
}

struct Canvas<'a> {
    pixels: &'a mut [u8],
    size: (i32, i32),
}

impl Canvas<'_> {
    fn icon(&mut self, at: Screen, radius: i32, glyph: Glyph) {
        use Glyph::*;
        let (color, shape): (Rgba, &[Screen]) = match glyph {
            Boss => (
                [255, 194, 111, 255],
                &[[-7, 0], [0, -8], [7, 0], [0, 8], [-7, 0], [7, 0]],
            ),
            Breach => (
                [239, 143, 255, 255],
                &[[-6, 6], [3, -7], [-1, 0], [6, -3], [0, 7]],
            ),
            Expedition => (
                [118, 217, 249, 255],
                &[
                    [-7, 2],
                    [-4, 6],
                    [4, 6],
                    [7, 2],
                    [0, 6],
                    [0, -7],
                    [-4, -4],
                    [4, -4],
                ],
            ),
            Mirror => (
                [181, 229, 255, 255],
                &[[0, -8], [5, 0], [0, 8], [-5, 0], [0, -8], [0, 8]],
            ),
            Ritual => (
                [239, 126, 162, 255],
                &[[-6, 3], [0, -7], [6, 3], [0, 7], [-6, 3], [6, 3]],
            ),
            Irradiated => (
                [251, 224, 122, 255],
                &[[0, -8], [0, 8], [0, 0], [-8, 0], [8, 0]],
            ),
            Abyss => ([134, 223, 125, 255], &[[-7, 3], [-1, -5], [0, 6], [6, -3]]),
            Vaal => (
                [252, 169, 104, 255],
                &[[-7, 5], [0, -8], [7, 5], [-7, 5], [0, 0], [7, 5]],
            ),
            Essence => (
                [129, 206, 255, 255],
                &[[0, -8], [-6, 0], [0, 8], [6, 0], [0, -8], [-2, 0], [0, 8]],
            ),
            Chest => (
                [250, 207, 131, 255],
                &[
                    [-7, -2],
                    [-3, -5],
                    [3, -5],
                    [7, -2],
                    [7, 5],
                    [-7, 5],
                    [-7, -2],
                    [7, -2],
                ],
            ),
            Spirit => (
                [158, 244, 220, 255],
                &[[-7, 3], [-3, 0], [0, -7], [4, -4], [6, 1], [2, 5], [-4, 6]],
            ),
            Shrine => (
                [255, 222, 140, 255],
                &[
                    [-6, 6],
                    [6, 6],
                    [2, 4],
                    [2, -5],
                    [0, -7],
                    [-2, -5],
                    [-2, 4],
                    [-6, 6],
                ],
            ),
            Hazard => ([254, 161, 119, 255], &[[-6, 6], [0, -6], [6, 6], [-6, 6]]),
            Route => (
                [232, 230, 248, 255],
                &[[-6, 0], [6, 0], [1, -5], [6, 0], [1, 5]],
            ),
            Biome => (
                [132, 201, 233, 255],
                &[[-7, 4], [-2, -4], [1, 1], [5, -3], [8, 4]],
            ),
            Forest => (
                [154, 228, 157, 255],
                &[[-6, 4], [0, -7], [6, 4], [0, 2], [0, 7]],
            ),
            Corruption => (
                [252, 113, 122, 255],
                &[[-6, -5], [0, 0], [6, 5], [0, 0], [-6, 5], [0, 0], [6, -5]],
            ),
            Ship => (
                [151, 236, 250, 255],
                &[
                    [-8, 3],
                    [-4, 7],
                    [5, 7],
                    [8, 3],
                    [-8, 3],
                    [1, 3],
                    [1, -8],
                    [-5, 0],
                    [1, 0],
                ],
            ),
        };
        self.dot(at, [16, 23, 35, 235], radius, Some(color));
        let project = |[x, y]: Screen| [at[0] + x * radius / 10, at[1] + y * radius / 10];
        for edge in shape.windows(2) {
            self.line(
                project(edge[0]),
                project(edge[1]),
                color,
                (radius / 5).max(1),
            );
        }
    }

    fn pixel(&mut self, x: i32, y: i32, color: Rgba) {
        if x >= 0 && x < self.size.0 && y >= 0 && y < self.size.1 {
            let index = (y as usize * self.size.0 as usize + x as usize) * 4;
            blend(&mut self.pixels[index..index + 4], color);
        }
    }

    fn rect(&mut self, [left, top]: Screen, [right, bottom]: Screen, color: Rgba) {
        for y in top.max(0)..bottom.min(self.size.1) {
            for x in left.max(0)..right.min(self.size.0) {
                self.pixel(x, y, color);
            }
        }
    }

    fn line(&mut self, from: Screen, to: Screen, color: Rgba, width: i32) {
        let delta = [to[0] - from[0], to[1] - from[1]];
        let major = usize::from(delta[1].abs() > delta[0].abs());
        let minor = 1 - major;
        if delta[major] == 0 {
            return;
        }
        let sizes = [self.size.0, self.size.1];
        let start = from[major].min(to[major]).max(0);
        let end = from[major].max(to[major]).min(sizes[major] - 1);
        let slope = delta[minor] as f32 / delta[major] as f32;
        let spread = width as f32 * slope.hypot(1.0) / 2.0;
        for a in start..=end {
            let b = from[minor] as f32 + (a - from[major]) as f32 * slope;
            let low = (b - spread).ceil() as i32;
            let high = ((b + spread).ceil() as i32 - 1).max(low);
            for cross in low.max(0)..=high.min(sizes[minor] - 1) {
                if major == 0 {
                    self.pixel(a, cross, color);
                } else {
                    self.pixel(cross, a, color);
                }
            }
        }
    }

    fn waypoint(&mut self, [x, y]: Screen, radius: i32, color: Rgba) {
        for dy in -radius..=radius {
            let span = radius - dy.abs();
            for dx in -span..=span {
                self.pixel(
                    x + dx,
                    y + dy,
                    if dx.abs() + dy.abs() >= radius - 1 {
                        [18, 18, 18, 255]
                    } else {
                        color
                    },
                );
            }
        }
    }

    fn dot(&mut self, [cx, cy]: Screen, color: Rgba, radius: i32, outline: Option<Rgba>) {
        let inside = (radius - 2).max(0).pow(2);
        for y in (cy - radius).max(0)..=(cy + radius).min(self.size.1 - 1) {
            for x in (cx - radius).max(0)..=(cx + radius).min(self.size.0 - 1) {
                let d = (x - cx).pow(2) + (y - cy).pow(2);
                if d <= radius * radius {
                    self.pixel(x, y, outline.filter(|_| d >= inside).unwrap_or(color));
                }
            }
        }
    }

    fn label(
        &mut self,
        mask: &TextMask,
        [cx, cy]: Screen,
        foreground: Rgba,
        background: Option<Rgba>,
        border: Option<(Rgba, i32)>,
    ) {
        let (w, h) = (mask.width, mask.height);
        let x = cx - w / 2;
        let y = cy - h / 2;
        if x >= self.size.0 || x + w + 6 < 0 || y >= self.size.1 || y + h + 6 < 0 {
            return;
        }
        let [left, top] = [x - 4, y - 2];
        let [right, bottom] = [x + w + 4, y + h + 2];
        if let Some((ink, t)) = border {
            self.rect([left - t, top - t], [right + t, top], ink);
            self.rect([left - t, bottom], [right + t, bottom + t], ink);
            self.rect([left - t, top], [left, bottom], ink);
            self.rect([right, top], [right + t, bottom], ink);
        }
        if let Some(ink) = background {
            self.rect([left, top], [right, bottom], ink);
        }
        let [r, g, b, a] = foreground;
        for row in 0..h {
            for col in 0..w {
                let opacity = mask.coverage[(row * w + col) as usize];
                if opacity != 0 {
                    self.pixel(
                        x + col,
                        y + row,
                        [r, g, b, (u16::from(a) * u16::from(opacity) / 255) as u8],
                    );
                }
            }
        }
    }
}
