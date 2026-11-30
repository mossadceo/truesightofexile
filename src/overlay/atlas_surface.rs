use super::*;
use crate::atlas_revealer::{Frame, Glyph, Mark, Screen, settings::Rgba};

const MASK_WIDTH: i32 = 1024;
const MASK_HEIGHT: i32 = 128;

impl Surface {
    pub(super) fn draw_atlas(&self, frame: &Frame) -> io::Result<()> {
        let mut text_surface = self.atlas_text.borrow_mut();
        if text_surface.is_none() {
            *text_surface = Some(Box::new(Self::new(MASK_WIDTH, MASK_HEIGHT)?));
        }
        let text_surface = text_surface.as_ref().unwrap();
        let target = unsafe {
            std::slice::from_raw_parts_mut(self.pixels, (self.size.0 * self.size.1 * 4) as usize)
        };
        target.fill(0);
        let mut canvas = Canvas {
            pixels: target,
            size: self.size,
        };
        let mut current_font = 0;
        let mut font: HFONT = ptr::null_mut();
        let saved = unsafe { SaveDC(text_surface.dc) };
        unsafe {
            SetBkMode(text_surface.dc, TRANSPARENT as i32);
            SetTextColor(text_surface.dc, rgb(255, 255, 255));
        }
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
                Mark::Icon { at, radius, glyph } => canvas.icon(*at, *radius, *glyph),
                Mark::Label {
                    at,
                    text,
                    font: size,
                    foreground,
                    background,
                    border,
                } => {
                    if current_font != *size {
                        let next = unsafe {
                            CreateFontW(
                                -*size,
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
                        if !next.is_null() {
                            unsafe {
                                SelectObject(text_surface.dc, next);
                                if !font.is_null() {
                                    DeleteObject(font);
                                }
                            }
                            font = next;
                            current_font = *size;
                        }
                    }
                    canvas.label(text_surface, *at, text, *foreground, *background, *border);
                }
            }
        }
        unsafe {
            RestoreDC(text_surface.dc, saved);
            if !font.is_null() {
                DeleteObject(font);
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
        mask: &Surface,
        [cx, cy]: Screen,
        text: &str,
        foreground: Rgba,
        background: Option<Rgba>,
        border: Option<(Rgba, i32)>,
    ) {
        let text = wide(text);
        let count = (text.len() - 1).min(128) as i32;
        let mut size = SIZE { cx: 0, cy: 0 };
        unsafe { GetTextExtentPoint32W(mask.dc, text.as_ptr(), count, &mut size) };
        let w = size.cx.clamp(1, MASK_WIDTH);
        let h = size.cy.clamp(1, MASK_HEIGHT);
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
        let buffer = unsafe {
            std::slice::from_raw_parts_mut(mask.pixels, (MASK_WIDTH * MASK_HEIGHT * 4) as usize)
        };
        let stride = MASK_WIDTH as usize * 4;
        for row in buffer.chunks_exact_mut(stride).take(h as usize) {
            row[..w as usize * 4].fill(0);
        }
        unsafe {
            TextOutW(mask.dc, 0, 0, text.as_ptr(), count);
            GdiFlush();
        }
        let [r, g, b, a] = foreground;
        for row in 0..h {
            for col in 0..w {
                let opacity = buffer[row as usize * stride + col as usize * 4];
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
