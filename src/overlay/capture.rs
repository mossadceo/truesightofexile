use super::*;
use crate::platform::game_bounds;
#[cfg(feature = "diagnostics")]
use crate::platform::visible_game_bounds;

#[cfg(feature = "diagnostics")]
impl Overlay {
    pub fn report_window(&self, game: HWND, bounds: Bounds) -> ReportWindow {
        let overlay = self.surface.as_ref().and_then(|surface| {
            let mut rect: RECT = unsafe { mem::zeroed() };
            if unsafe {
                IsWindowVisible(self.window) == 0 || GetWindowRect(self.window, &mut rect) == 0
            } {
                return None;
            }
            let actual = Bounds {
                x: rect.left,
                y: rect.top,
                width: rect.right - rect.left,
                height: rect.bottom - rect.top,
            };
            let (expected, [source_x, source_y]) = self.dynamic_bounds.unwrap_or((
                Bounds {
                    width: surface.size.0,
                    height: surface.size.1,
                    ..actual
                },
                [0, 0],
            ));
            if actual != expected
                || actual.x < bounds.x
                || actual.y < bounds.y
                || rect.right > bounds.x + bounds.width
                || rect.bottom > bounds.y + bounds.height
            {
                return None;
            }
            let (width, height) = report_size(bounds);
            let contour = self.contour_layer.as_ref().filter(|layer| layer.visible());
            let mut scaled = Vec::with_capacity(width as usize * height as usize);
            for y in 0..height {
                let sy = bounds.y + y * bounds.height / height;
                for x in 0..width {
                    let sx = bounds.x + x * bounds.width / width;
                    let mut above = if (actual.x..rect.right).contains(&sx)
                        && (actual.y..rect.bottom).contains(&sy)
                    {
                        surface.pixel(sx - actual.x + source_x, sy - actual.y + source_y)
                    } else {
                        [0; 4]
                    };
                    if let Some(contour) = contour {
                        let alpha = u16::from(above[3]);
                        for (out, terrain) in above.iter_mut().zip(contour.pixel(sx, sy)) {
                            *out = out.saturating_add(
                                ((u16::from(terrain) * (255 - alpha) + 127) / 255) as u8,
                            );
                        }
                    }
                    scaled.push(above);
                }
            }
            Some(scaled)
        });
        ReportWindow {
            hwnd: game as usize,
            pid: crate::platform::window_pid(game),
            bounds,
            overlay,
        }
    }
}

#[cfg(feature = "diagnostics")]
pub struct ReportWindow {
    pub(super) hwnd: usize,
    pub(super) pid: u32,
    pub(super) bounds: Bounds,
    pub(super) overlay: Option<Vec<[u8; 4]>>,
}

#[cfg(feature = "diagnostics")]
fn report_size(bounds: Bounds) -> (i32, i32) {
    let scale = (1366.0 / f64::from(bounds.width))
        .min(768.0 / f64::from(bounds.height))
        .min(1.0);
    let width = ((f64::from(bounds.width) * scale).round() as i32).max(1);
    let height = ((f64::from(bounds.height) * scale).round() as i32).max(1);
    (width, height)
}

#[cfg(feature = "diagnostics")]
impl ReportWindow {
    pub fn screenshot(self) -> io::Result<(u32, u32, Vec<u8>)> {
        let window = self.hwnd as HWND;
        let bounds = self.bounds;
        let is_same_client = || {
            crate::platform::window_pid(window) == self.pid
                && visible_game_bounds(window).is_some_and(|current| {
                    (current.width, current.height) == (bounds.width, bounds.height)
                })
        };
        if self.pid == 0 || !is_same_client() {
            return Err(io::Error::other(
                "game window closed or resized before capture",
            ));
        }
        if i64::from(bounds.width) * i64::from(bounds.height) > 33_554_432 {
            return Err(io::Error::other("game window is too large to capture"));
        }
        let client = Surface::new(bounds.width, bounds.height)?;
        let (width, height) = report_size(bounds);
        let surface = Surface::new(width, height)?;
        unsafe {
            if !client.capture_client(window) || !is_same_client() {
                return Err(io::Error::other("game client capture unavailable"));
            }
            SetStretchBltMode(surface.dc, HALFTONE);
            if StretchBlt(
                surface.dc,
                0,
                0,
                width,
                height,
                client.dc,
                0,
                0,
                bounds.width,
                bounds.height,
                SRCCOPY,
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
            GdiFlush();
        }
        let bgra = unsafe {
            std::slice::from_raw_parts(
                surface.pixels.cast::<[u8; 4]>(),
                width as usize * height as usize,
            )
        };
        if bgra.iter().all(|pixel| pixel[..3] == [0; 3]) {
            return Err(io::Error::other(
                "game client capture returned a blank image",
            ));
        }
        let mut pixels = Vec::with_capacity(bgra.len() * 3);
        for (index, &[b, g, r, _]) in bgra.iter().enumerate() {
            let [ob, og, or, alpha] = self
                .overlay
                .as_ref()
                .map_or([0; 4], |overlay| overlay[index]);
            let over = |base: u8, top: u8| {
                top.saturating_add(((u16::from(base) * u16::from(255 - alpha) + 127) / 255) as u8)
            };
            pixels.extend_from_slice(&[over(r, or), over(g, og), over(b, ob)]);
        }
        Ok((width as u32, height as u32, pixels))
    }
}

#[derive(Default)]
pub(crate) struct Capture(Option<Surface>);

impl Capture {
    pub fn read(&mut self, window: HWND, bounds: Bounds) -> Option<&[[u8; 4]]> {
        let (w, h) = (bounds.width, bounds.height);
        if i64::from(w) * i64::from(h) > 33_554_432 || game_bounds(window) != Some(bounds) {
            return None;
        }
        if self.0.as_ref().is_none_or(|s| s.size != (w, h)) {
            self.0 = Some(Surface::new(w, h).ok()?);
        }
        let surface = self.0.as_ref()?;
        if !surface.capture_client(window) || game_bounds(window) != Some(bounds) {
            return None;
        }
        unsafe {
            Some(std::slice::from_raw_parts(
                surface.pixels.cast(),
                (w * h) as usize,
            ))
        }
    }
}

impl Surface {
    // Ask the game to render its client directly. Screen copies can include
    // the radar's own route lines or miss the DirectX swap chain entirely.
    fn capture_client(&self, window: HWND) -> bool {
        use windows_sys::Win32::Storage::Xps::{PW_CLIENTONLY, PrintWindow};
        const PW_RENDERFULLCONTENT: u32 = 2;
        unsafe {
            PrintWindow(window, self.dc, PW_CLIENTONLY | PW_RENDERFULLCONTENT) != 0
                && GdiFlush() != 0
        }
    }
}
