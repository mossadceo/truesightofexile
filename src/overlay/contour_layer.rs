use super::*;
use std::sync::Arc;

const MARGIN: i32 = 160;
type Contour = Arc<[[Position; 2]]>;

pub(super) struct ContourLayer {
    window: HWND,
    surface: Option<Surface>,
    cached: Option<Cache>,
    position: Option<[i32; 2]>,
    region: Option<[i32; 4]>,
}

struct Cache {
    contour: Contour,
    size: (i32, i32),
    scale: f32,
    anchor: [f32; 2],
    content: RECT,
}

impl Overlay {
    pub(super) fn draw_split(
        &mut self,
        bounds: Bounds,
        frame: &Frame<'_>,
        contour: &Contour,
    ) -> io::Result<()> {
        let layer = match &mut self.contour_layer {
            Some(layer) => layer,
            empty => empty.insert(ContourLayer::new(self.window)?),
        };
        layer.draw(bounds, frame, contour)?;

        let size = (bounds.width, bounds.height);
        if self
            .surface
            .as_ref()
            .is_none_or(|surface| surface.size != size)
        {
            self.surface = Some(Surface::new(size.0, size.1)?);
        }
        let surface = self.surface.as_mut().unwrap();
        let content = surface.draw(
            Frame {
                contour: &[],
                ..*frame
            },
            [0, 0],
            true,
        );
        let destination = crop(bounds, content);
        upload(
            self.window,
            surface,
            destination,
            [content.left, content.top],
        )?;
        surface.presented_content = None;
        #[cfg(feature = "diagnostics")]
        {
            self.dynamic_bounds = Some((destination, [content.left, content.top]));
        }
        Ok(())
    }
}

impl ContourLayer {
    fn new(above: HWND) -> io::Result<Self> {
        let window = unsafe {
            CreateWindowExW(
                WS_EX_LAYERED
                    | WS_EX_TRANSPARENT
                    | WS_EX_NOACTIVATE
                    | WS_EX_TOOLWINDOW
                    | WS_EX_TOPMOST,
                wide("STATIC").as_ptr(),
                wide("Truuesight Radar Terrain").as_ptr(),
                WS_POPUP,
                0,
                0,
                1,
                1,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
            )
        };
        if window.is_null() {
            return Err(io::Error::last_os_error());
        }
        let layer = Self {
            window,
            surface: None,
            cached: None,
            position: None,
            region: None,
        };
        if unsafe {
            SetWindowPos(
                window,
                above,
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(layer)
    }

    pub(super) fn hide(&self) {
        unsafe {
            if IsWindowVisible(self.window) != 0 {
                ShowWindow(self.window, SW_HIDE);
            }
        }
    }

    fn draw(&mut self, bounds: Bounds, frame: &Frame<'_>, contour: &Contour) -> io::Result<()> {
        let size = (bounds.width + 2 * MARGIN, bounds.height + 2 * MARGIN);
        let anchor = project_position(
            frame.view,
            frame.player,
            Position {
                x: 0.,
                y: 0.,
                z: 0.,
            },
        );
        if !anchor.iter().all(|coordinate| coordinate.is_finite())
            || i64::from(size.0) * i64::from(size.1) > 16_777_216
        {
            return Err(io::Error::other("Contour surface exceeds cache limits"));
        }
        let reuse = self.cached.as_ref().and_then(|cache| {
            (Arc::ptr_eq(&cache.contour, contour)
                && cache.size == size
                && cache.scale == frame.view.scale)
                .then(|| translation(cache.anchor, anchor))
                .flatten()
        });
        let shift = if let Some(shift) = reuse {
            shift
        } else {
            if self
                .surface
                .as_ref()
                .is_none_or(|surface| surface.size != size)
            {
                self.surface = Some(Surface::new(size.0, size.1)?);
            }
            let surface = self.surface.as_mut().unwrap();
            let view = View {
                clip: [
                    -MARGIN,
                    -MARGIN,
                    bounds.width + MARGIN,
                    bounds.height + MARGIN,
                ],
                ..frame.view
            };
            surface.draw(
                Frame {
                    view,
                    points: &[],
                    routes: &[],
                    selected: None,
                    atlas: None,
                    ..*frame
                },
                [-MARGIN; 2],
                false,
            );
            self.cached = Some(Cache {
                contour: Arc::clone(contour),
                size,
                scale: frame.view.scale,
                anchor,
                content: surface.content_rect(),
            });
            [0, 0]
        };
        let cache = self.cached.as_ref().unwrap();
        let destination = crop(
            Bounds {
                x: bounds.x - MARGIN + shift[0],
                y: bounds.y - MARGIN + shift[1],
                ..bounds
            },
            cache.content,
        );
        let clip = if frame.settings.contour_in_clip {
            frame.view.clip
        } else {
            [0, 0, bounds.width, bounds.height]
        };
        let region = local_region(bounds, destination, clip);
        if region[0] >= region[2] || region[1] >= region[3] {
            self.hide();
            // The new bitmap has never been sent to the window.
            if reuse.is_none() {
                self.cached = None;
            }
            return Ok(());
        }
        if self.region != Some(region) {
            let local = unsafe { CreateRectRgn(region[0], region[1], region[2], region[3]) };
            if local.is_null() {
                return Err(io::Error::last_os_error());
            }
            if unsafe { SetWindowRgn(self.window, local, 1) } == 0 {
                let error = io::Error::last_os_error();
                unsafe { DeleteObject(local) };
                return Err(error);
            }
            self.region = Some(region);
        }
        let position = [destination.x, destination.y];
        if reuse.is_none() {
            upload(
                self.window,
                self.surface.as_ref().unwrap(),
                destination,
                [cache.content.left, cache.content.top],
            )?;
        } else {
            unsafe {
                if self.position != Some(position)
                    && SetWindowPos(
                        self.window,
                        ptr::null_mut(),
                        position[0],
                        position[1],
                        0,
                        0,
                        SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                    ) == 0
                {
                    return Err(io::Error::last_os_error());
                }
                if IsWindowVisible(self.window) == 0 {
                    ShowWindow(self.window, SW_SHOWNOACTIVATE);
                }
            }
        }
        self.position = Some(position);
        Ok(())
    }

    #[cfg(feature = "diagnostics")]
    pub(super) fn pixel(&self, x: i32, y: i32) -> [u8; 4] {
        let (Some([left, top]), Some(region), Some(cache), Some(surface)) =
            (self.position, self.region, &self.cached, &self.surface)
        else {
            return [0; 4];
        };
        let (x, y) = (x - left, y - top);
        if (region[0]..region[2]).contains(&x) && (region[1]..region[3]).contains(&y) {
            surface.pixel(x + cache.content.left, y + cache.content.top)
        } else {
            [0; 4]
        }
    }

    #[cfg(feature = "diagnostics")]
    pub(super) fn visible(&self) -> bool {
        unsafe { IsWindowVisible(self.window) != 0 }
    }
}

impl Drop for ContourLayer {
    fn drop(&mut self) {
        unsafe { DestroyWindow(self.window) };
    }
}

fn translation(anchor: [f32; 2], current: [f32; 2]) -> Option<[i32; 2]> {
    // Round the absolute displacement so subpixel movement cannot accumulate drift.
    let delta = [current[0] - anchor[0], current[1] - anchor[1]];
    delta
        .iter()
        .all(|offset| offset.abs() < (MARGIN - 2) as f32)
        .then(|| delta.map(|offset| offset.round() as i32))
}

fn crop(bounds: Bounds, rect: RECT) -> Bounds {
    Bounds {
        x: bounds.x + rect.left,
        y: bounds.y + rect.top,
        width: rect.right - rect.left,
        height: rect.bottom - rect.top,
    }
}

fn local_region(
    game: Bounds,
    destination: Bounds,
    [left, top, right, bottom]: [i32; 4],
) -> [i32; 4] {
    let (x, y) = (destination.x - game.x, destination.y - game.y);
    [
        (left.max(0) - x).clamp(0, destination.width),
        (top.max(0) - y).clamp(0, destination.height),
        (right.min(game.width) - x).clamp(0, destination.width),
        (bottom.min(game.height) - y).clamp(0, destination.height),
    ]
}

fn upload(window: HWND, surface: &Surface, bounds: Bounds, [x, y]: [i32; 2]) -> io::Result<()> {
    unsafe {
        if UpdateLayeredWindow(
            window,
            ptr::null_mut(),
            &POINT {
                x: bounds.x,
                y: bounds.y,
            },
            &SIZE {
                cx: bounds.width,
                cy: bounds.height,
            },
            surface.dc,
            &POINT { x, y },
            0,
            &BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            },
            ULW_ALPHA,
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        if IsWindowVisible(window) == 0 {
            ShowWindow(window, SW_SHOWNOACTIVATE);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contour_cache_reuses_small_motion_and_rebuilds_at_the_margin() {
        assert_eq!(translation([50., 70.], [52.6, 69.6]), Some([3, 0]));
        assert_eq!(translation([50., 70.], [50., 228.]), None);
    }

    #[test]
    fn contour_region_clips_a_moving_surface_to_the_game_and_map() {
        let game = Bounds {
            x: -1800,
            y: 200,
            width: 800,
            height: 600,
        };
        let layer = Bounds {
            x: -1840,
            y: 220,
            width: 900,
            height: 630,
        };
        assert_eq!(
            local_region(game, layer, [-5, 90, 900, 480]),
            [40, 70, 840, 460]
        );
    }

    #[test]
    fn large_map_moves_the_cached_bitmap_and_combined_map_hides_it() {
        let mut overlay = super::super::tests::message_window();
        unsafe {
            SetWindowLongPtrW(
                overlay.window,
                GWL_EXSTYLE,
                (WS_EX_LAYERED | WS_EX_TOPMOST) as isize,
            );
        }
        overlay.split_enabled = true;
        let bounds = Bounds {
            x: -12000,
            y: -12000,
            width: 320,
            height: 180,
        };
        let player = Position {
            x: 0.,
            y: 0.,
            z: 0.,
        };
        let contour = Arc::from([[player, Position { x: 20., ..player }]]);
        let settings = Settings {
            contour: true,
            ..Settings::default()
        };
        let mut frame = Frame {
            player,
            view: View {
                clip: [0, 0, 320, 180],
                center: [150., 90.],
                scale: 1.,
                large: true,
                icon_scale: 1.,
            },
            contour: &contour,
            points: &[],
            routes: &[],
            selected: None,
            atlas: None,
            settings: &settings,
            reached: &Default::default(),
            reached_sockets: &Default::default(),
        };
        overlay.draw(bounds, frame, &contour).unwrap();
        let layer = overlay.contour_layer.as_ref().unwrap();
        let position = layer.position.unwrap();
        let anchor = layer.cached.as_ref().unwrap().anchor;
        frame.view.center[0] += 5.;
        overlay.draw(bounds, frame, &contour).unwrap();
        let layer = overlay.contour_layer.as_ref().unwrap();
        assert_eq!(layer.cached.as_ref().unwrap().anchor, anchor);
        assert_eq!(layer.position, Some([position[0] + 5, position[1]]));
        #[cfg(feature = "diagnostics")]
        {
            let report = overlay.report_window(overlay.window, bounds);
            assert_eq!(report.overlay.unwrap()[90 * 320 + 155][3], 174);
        }
        frame.view.large = false;
        overlay.draw(bounds, frame, &contour).unwrap();
        assert_eq!(
            unsafe { IsWindowVisible(overlay.contour_layer.as_ref().unwrap().window) },
            0
        );
    }
}
