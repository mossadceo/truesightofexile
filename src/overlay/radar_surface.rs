use super::*;

impl Surface {
    pub(super) fn draw(&mut self, frame: Frame<'_>, [ox, oy]: [i32; 2], compact: bool) -> RECT {
        let [left, top, right, bottom] = frame.view.clip;
        let full = [ox, oy, ox + self.size.0, oy + self.size.1];
        let clip = [
            left.clamp(ox, full[2]),
            top.clamp(oy, full[3]),
            right.clamp(ox, full[2]),
            bottom.clamp(oy, full[3]),
        ];
        let poi_clip = if frame.view.large && !frame.settings.poi_in_clip {
            full
        } else {
            clip
        };
        let contour_clip = if frame.view.large && !frame.settings.contour_in_clip {
            full
        } else {
            clip
        };
        let bounds = RECT {
            left: 0,
            top: 0,
            right: self.size.0,
            bottom: self.size.1,
        };
        let project = |position| pixel_point(project_position(frame.view, frame.player, position));
        let mut sprites = Vec::new();
        unsafe {
            let fill = CreateSolidBrush(TRANSPARENT_PIXEL);
            FillRect(self.dc, &bounds, fill);
            DeleteObject(fill);
            let save = SaveDC(self.dc);
            // Keep projection, rounding and label collisions in game coordinates.
            SetViewportOrgEx(self.dc, -ox, -oy, ptr::null_mut());
            SetBkMode(self.dc, TRANSPARENT as i32);
            if !self.font.is_null() {
                SelectObject(self.dc, self.font);
            }

            let segments = &mut self.segments;
            segments.clear();
            let contour_layer = SaveDC(self.dc);
            let [left, top, right, bottom] = contour_clip;
            IntersectClipRect(self.dc, left, top, right, bottom);
            for &[start, end] in frame.contour.iter().filter(|_| frame.settings.contour) {
                let (a, b) = (project(start), project(end));
                if (a.x != b.x || a.y != b.y)
                    && a.x.max(b.x) >= left
                    && a.x.min(b.x) < right
                    && a.y.max(b.y) >= top
                    && a.y.min(b.y) < bottom
                {
                    segments.extend([a, b]);
                }
            }
            if !segments.is_empty() {
                let lengths = &mut self.lengths;
                lengths.resize(segments.len() / 2, 2);
                // The one-pixel pen avoids GDI widening every terrain segment.
                let pen = CreatePen(PS_SOLID, 1, CONTOUR_CORE);
                let old = SelectObject(self.dc, pen);
                PolyPolyline(
                    self.dc,
                    segments.as_ptr(),
                    lengths.as_ptr(),
                    lengths.len() as u32,
                );
                SelectObject(self.dc, old);
                DeleteObject(pen);
            }
            RestoreDC(self.dc, contour_layer);

            let [left, top, right, bottom] = poi_clip;
            IntersectClipRect(self.dc, left, top, right, bottom);
            for route in frame.routes.iter().filter(|route| route.path.len() > 1) {
                let path: Vec<_> = route.path.iter().copied().map(project).collect();
                let width = i32::from(frame.settings.routes.thickness.clamp(1, 10));
                let [r, g, b] = route.color;
                for (width, color) in [(width + 2, rgb(30, 23, 12)), (width, rgb(r, g, b))] {
                    let pen = CreatePen(PS_SOLID, width, color);
                    let old = SelectObject(self.dc, pen);
                    Polyline(self.dc, path.as_ptr(), path.len() as i32);
                    SelectObject(self.dc, old);
                    DeleteObject(pen);
                }
            }
            let mut labels = Vec::new();
            let selected = frame
                .points
                .iter()
                .filter(|point| frame.selected == Some(point.id));
            let others = frame
                .points
                .iter()
                .filter(|point| frame.selected != Some(point.id));
            for point in selected.chain(others) {
                if frame.settings.routes.hide_reached
                    && matches!(point.style.as_str(), "abyss_crack" | "abyss_pit")
                    && frame.reached.contains(&point.id)
                {
                    continue;
                }
                let style = frame.settings.style(&point.style);
                if !style.show || style.size == 0 || frame.view.icon_scale == 0.0 {
                    continue;
                }
                let projected = project_position(frame.view, frame.player, point.position);
                let location = pixel_point(projected);
                if location.x < left
                    || location.x >= right
                    || location.y < top
                    || location.y >= bottom
                {
                    continue;
                }
                let color = match point.kind {
                    Kind::Boss | Kind::BossArena => rgb(255, 125, 127),
                    Kind::Quest => rgb(255, 210, 116),
                    Kind::Exit => rgb(151, 232, 178),
                    Kind::Waypoint => rgb(132, 209, 255),
                    Kind::Checkpoint => rgb(192, 167, 255),
                    Kind::Other | Kind::Landmark => rgb(224, 234, 238),
                };
                let selected = frame.selected == Some(point.id);
                let sprite_side =
                    (f32::from(frame.settings.icon_size(style)) * frame.view.icon_scale * 1.5)
                        .round()
                        .clamp(3.0, 112.0) as i32;
                let icon_radius = if let Some(cell) = style.cell
                    && frame.atlas.is_some_and(|atlas| atlas.contains(cell))
                {
                    sprites.push((location, cell, sprite_side));
                    sprite_side / 2
                } else {
                    let radius = if frame.settings.uniform_icons {
                        sprite_side / 2
                    } else if selected {
                        5
                    } else {
                        3
                    };
                    self.dot(location, color, radius);
                    radius
                };
                let major =
                    point.kind != Kind::Other || matches!(point.style.as_str(), "other" | "breach");
                if selected || frame.view.large && major {
                    let label = wide(if point.style == "breach" {
                        if point.is_terrain_derived() {
                            frame.settings.language.text("Разлом?", "Breach?")
                        } else {
                            frame.settings.language.text("Разлом", "Breach")
                        }
                    } else {
                        &point.name
                    });
                    self.label(
                        [projected[0] + (icon_radius + 3) as f32, projected[1] - 7.0],
                        &label[..label.len() - 1],
                        color,
                        (poi_clip, false),
                        &mut labels,
                    );
                }
                if let Some(sockets) = point.sockets.filter(|&count| count > 0)
                    && (!frame.settings.routes.hide_sockets_near
                        || !frame.reached_sockets.contains(&point.id))
                {
                    let text = wide(&sockets.to_string());
                    let [x, y] = frame
                        .settings
                        .routes
                        .socket_offset
                        .map(|offset| offset.clamp(-2048, 2048));
                    self.label(
                        [
                            projected[0] + (icon_radius + 3 + x) as f32,
                            projected[1] + y as f32,
                        ],
                        &text[..text.len() - 1],
                        if sockets >= 5 {
                            rgb(255, 40, 40)
                        } else {
                            rgb(255, 255, 255)
                        },
                        (poi_clip, true),
                        &mut labels,
                    );
                }
            }
            RestoreDC(self.dc, save);
            GdiFlush();
            let pixels = std::slice::from_raw_parts_mut(
                self.pixels,
                self.size.0 as usize * self.size.1 as usize * 4,
            );
            let content = if compact {
                let mut content =
                    content_rect(pixels, self.size.0 as usize, self.size.1 as usize, true);
                for (at, _, side) in &sprites {
                    let x = at.x - side / 2;
                    let y = at.y - side / 2;
                    let sprite = RECT {
                        left: x.max(left) - ox,
                        top: y.max(top) - oy,
                        right: (x + side).min(right) - ox,
                        bottom: (y + side).min(bottom) - oy,
                    };
                    if sprite.left < sprite.right && sprite.top < sprite.bottom {
                        content = if content.right == 0 {
                            sprite
                        } else {
                            union_rect(content, sprite)
                        };
                    }
                }
                if content.right == 0 {
                    content.right = 1;
                    content.bottom = 1;
                }
                for row in content.top as usize..content.bottom as usize {
                    let start = (row * self.size.0 as usize + content.left as usize) * 4;
                    let bytes = (content.right - content.left) as usize * 4;
                    normalize_gdi_alpha(&mut pixels[start..start + bytes]);
                }
                content
            } else {
                normalize_gdi_alpha(pixels);
                bounds
            };
            if let Some(atlas) = frame.atlas {
                for (at, cell, side) in sprites.into_iter().rev() {
                    let x = at.x - side / 2;
                    let y = at.y - side / 2;
                    for row in y.max(top)..(y + side).min(bottom) {
                        for col in x.max(left)..(x + side).min(right) {
                            let source = atlas.sample(
                                cell,
                                ((col - x) * 64 / side) as usize,
                                ((row - y) * 64 / side) as usize,
                            );
                            if source[3] != 0 {
                                let index = ((row - oy) as usize * self.size.0 as usize
                                    + (col - ox) as usize)
                                    * 4;
                                blend(&mut pixels[index..index + 4], source);
                            }
                        }
                    }
                }
            }
            content
        }
    }

    fn dot(&self, at: POINT, color: u32, radius: i32) {
        unsafe {
            let brush = CreateSolidBrush(color);
            let pen = CreatePen(PS_SOLID, 1, rgb(16, 23, 26));
            let old_brush = SelectObject(self.dc, brush);
            let old_pen = SelectObject(self.dc, pen);
            Ellipse(
                self.dc,
                at.x - radius,
                at.y - radius,
                at.x + radius + 1,
                at.y + radius + 1,
            );
            SelectObject(self.dc, old_pen);
            SelectObject(self.dc, old_brush);
            DeleteObject(pen);
            DeleteObject(brush);
        }
    }

    pub(super) fn label(
        &self,
        [x, y]: [f32; 2],
        text: &[u16],
        color: u32,
        (clip, background): ([i32; 4], bool),
        occupied: &mut Vec<[f32; 4]>,
    ) {
        let mut size = SIZE { cx: 0, cy: 0 };
        unsafe { GetTextExtentPoint32W(self.dc, text.as_ptr(), text.len() as i32, &mut size) };
        let [left, top, right, bottom] = clip.map(|edge| edge as f32);
        let width = size.cx as f32;
        let x = if x + width >= right {
            (x - width - 16.0).max(left)
        } else {
            x
        };
        let label_right = x + width + 1.0;
        let label_bottom = y + size.cy as f32;
        // Ignore floating-point noise when two edges touch.
        const EDGE_EPSILON: f32 = 1.0 / 1024.0;
        if y < top
            || label_bottom > bottom
            || occupied.iter().any(|&[left, top, right, bottom]| {
                (label_right.min(right) - x.max(left)) > EDGE_EPSILON
                    && (label_bottom.min(bottom) - y.max(top)) > EDGE_EPSILON
            })
        {
            return;
        }
        occupied.push([x, y, label_right, label_bottom]);
        let POINT { x, y } = pixel_point([x, y]);
        unsafe {
            if background {
                let brush = CreateSolidBrush(rgb(18, 18, 18));
                let background = RECT {
                    left: x,
                    top: y,
                    right: x + size.cx + 2,
                    bottom: y + size.cy,
                };
                FillRect(self.dc, &background, brush);
                DeleteObject(brush);
            }
            SetTextColor(self.dc, rgb(14, 14, 14));
            for (dx, dy) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
                TextOutW(self.dc, x + dx, y + dy, text.as_ptr(), text.len() as i32);
            }
            SetTextColor(self.dc, color);
            TextOutW(self.dc, x, y, text.as_ptr(), text.len() as i32);
        }
    }
}
