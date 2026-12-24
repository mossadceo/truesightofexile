use super::*;

use super::projection::{center, estimate_atlas_projection};
impl Cache {
    pub(super) fn paint_ritual(
        &self,
        rects: &BTreeMap<Grid, Rect>,
        bounds: Bounds,
        settings: &AtlasSettings,
        preview: Option<&BTreeMap<Grid, [Option<usize>; 2]>>,
        selection: &ritual::Selection,
        marks: &mut Vec<Mark>,
    ) {
        let selected = &selection.paths;
        if preview.is_none_or(BTreeMap::is_empty)
            && (selected.is_empty() || selection.planner.as_ref().is_none_or(|plan| !plan.ready))
        {
            return;
        }
        let scale = (settings.scale
            * (bounds.width as f32 / settings.base_size[0])
                .min(bounds.height as f32 / settings.base_size[1]))
        .clamp(0.5, 4.0);
        let font = width(20.0, scale);
        let start = [bounds.width / 2, bounds.height / 2];
        let min_ray = (bounds.width.min(bounds.height) as f32 * 0.7).powi(2);
        let mut required: BTreeSet<_> = selected.keys().flatten().copied().collect();
        required.extend(preview.into_iter().flat_map(|p| p.keys().copied()));
        let centers: BTreeMap<_, _> = self
            .snapshot
            .nodes
            .iter()
            .filter(|node| required.contains(&node.grid))
            .filter_map(|node| Some((node.grid, center(*rects.get(&node.grid)?)?)))
            .collect();
        for (grid, rewards) in preview.into_iter().flatten() {
            if let Some(&[x, y]) = centers.get(grid) {
                for (i, &reward) in rewards.iter().flatten().enumerate() {
                    marks.push(label(
                        [
                            x,
                            y - font - width(18.0, scale) - i as i32 * line_height(font),
                        ],
                        ritual::reward_name(reward).into(),
                        font,
                        [64, 255, 89, 255],
                        None,
                    ));
                }
            }
        }
        if let Some(plan) = &selection.planner {
            for chain in plan
                .paths
                .iter()
                .filter(|chain| selected.contains_key(&chain.grid))
            {
                let color = ritual::COLORS[selected[&chain.grid]];
                let Some(&at) = centers.get(&chain.grid[0]) else {
                    continue;
                };
                let thickness = width(2.5, scale).max(2);
                let distance = (at[0] - start[0]) as f32;
                let delta = (at[1] - start[1]) as f32;
                if distance * distance + delta * delta >= min_ray {
                    marks.push(Mark::Line {
                        from: start,
                        to: at,
                        color,
                        width: thickness,
                    });
                }
                for radius in [width(16.0, scale), width(20.0, scale)] {
                    marks.push(Mark::Dot {
                        at,
                        color: [0, 0, 0, 0],
                        radius,
                        outline: Some(color),
                    });
                }

                for (edge, rewards) in chain.grid.windows(2).zip(&chain.rewards) {
                    let Some(&to) = centers.get(&edge[1]) else {
                        continue;
                    };
                    if let Some(&from) = centers.get(&edge[0])
                        && segment_visible(from, to, bounds)
                    {
                        marks.push(Mark::Line {
                            from,
                            to,
                            color: OUTLINE,
                            width: thickness + 3,
                        });
                        marks.push(Mark::Line {
                            from,
                            to,
                            color,
                            width: thickness,
                        });
                    }
                    let text = rewards
                        .iter()
                        .flatten()
                        .map(|&reward| ritual::reward_name(reward))
                        .collect::<Vec<_>>()
                        .join(" + ");
                    if !text.is_empty() {
                        marks.push(Mark::Label {
                            at: [to[0], to[1] - line_height(font)],
                            text,
                            font,
                            foreground: [238, 238, 238, 255],
                            background: Some(OUTLINE),
                            border: None,
                        });
                    }
                }
            }
        }
    }

    pub(super) fn paint(
        &self,
        bounds: Bounds,
        settings: &AtlasSettings,
        lang: Language,
        rects: &BTreeMap<Grid, Rect>,
        prepared: &Prepared,
    ) -> Frame {
        #[cfg(feature = "diagnostics")]
        let _perf = crate::atlas_revealer::perf::scope("marks");
        let scale = (settings.scale
            * (bounds.width as f32 / settings.base_size[0])
                .min(bounds.height as f32 / settings.base_size[1]))
        .clamp(0.5, 4.0);
        let font = (20.0 * scale).round() as i32;
        let centers: BTreeMap<_, _> = rects
            .iter()
            .filter_map(|(&grid, &rect)| Some((grid, center(rect)?)))
            .collect();
        let graph_center = |grid| {
            let p = centers.get(&grid)?;
            Some([
                p[0] + (settings.graph_offset[0] * scale).round() as i32,
                p[1] + (settings.graph_offset[1] * scale).round() as i32,
            ])
        };
        let visible = |[x, y]: Screen| {
            x >= -64 && y >= -64 && x <= bounds.width + 64 && y <= bounds.height + 64
        };
        let mut frame = Frame::default();
        let mut paths = Vec::new();
        let mut dots = Vec::new();
        let mut labels = Vec::new();

        if settings.show_graph && !settings.only_selected_categories {
            for &[from, to] in self.snapshot.links() {
                if let (Some(from), Some(to)) = (graph_center(from), graph_center(to))
                    && segment_visible(from, to, bounds)
                {
                    frame.marks.push(Mark::Line {
                        from,
                        to,
                        color: settings.graph_color,
                        width: width(2.5, scale),
                    });
                }
            }
        }

        let border_color = |name: &str, default| {
            settings
                .groups
                .iter()
                .find(|group| group.name == name)
                .map_or(default, path_color)
        };

        let thickness = width(settings.path_thickness, scale).max(2);
        let mut chevrons = Vec::new();
        for (&[from, to], &color) in &prepared.segments {
            if let (Some(from), Some(to)) = (graph_center(from), graph_center(to))
                && route_segment_visible(from, to, bounds)
            {
                frame.marks.push(Mark::Line {
                    from,
                    to,
                    color: OUTLINE,
                    width: thickness + 3,
                });
                paths.push(Mark::Line {
                    from,
                    to,
                    color,
                    width: thickness,
                });
                if let Some([left, tip, right]) = route_chevron(from, to, thickness) {
                    chevrons.push(Mark::Line {
                        from: left,
                        to: tip,
                        color,
                        width: thickness,
                    });
                    chevrons.push(Mark::Line {
                        from: tip,
                        to: right,
                        color,
                        width: thickness,
                    });
                }
            }
        }
        paths.extend(chevrons);
        for (&grid, &(color, radius)) in &prepared.waypoints {
            if let Some(at) = graph_center(grid).filter(|&at| visible(at)) {
                dots.push(Mark::Waypoint {
                    at,
                    color,
                    radius: (thickness + radius).max(6),
                });
            }
        }
        for item in &prepared.maps {
            let node = &self.snapshot.nodes[item.index];
            let tags = &self.content[item.index].tags;
            let Some(&mid) = centers.get(&node.grid).filter(|&&p| visible(p)) else {
                continue;
            };
            let name = &item.name;

            if !show_map(
                settings,
                item.visible,
                item.selected,
                prepared.intermediate.contains(&node.grid),
            ) {
                continue;
            }
            let (foreground, background) =
                item.group.unwrap_or((settings.text, settings.background));
            let tint = |mut color: Rgba| {
                if node.state == State::Completed {
                    color[3] = (u16::from(color[3]) * 2 / 5) as u8;
                }
                color
            };
            let biome = settings
                .biomes
                .get(node.biome as usize)
                .filter(|biome| biome.show)
                .map(|biome| biome.color);
            let border = if item.vaal {
                Some([255, 214, 0, 255])
            } else if item.corruption {
                Some(border_color("Corrupted Nexus", [115, 0, 0, 255]))
            } else if item.ritual {
                Some(border_color("Ritual", [64, 0, 245, 255]))
            } else {
                biome
            };
            let at = [
                mid[0] + settings.nudge[0].round() as i32,
                mid[1] + settings.nudge[1].round() as i32,
            ];
            labels.push(Mark::Label {
                at,
                text: name.clone(),
                font,
                foreground,
                background: Some(tint(background)),
                border: border
                    .filter(|_| settings.show_border)
                    .map(|color| (tint(color), width(settings.border_thickness, scale))),
            });
            if settings.show_index {
                labels.push(label(
                    [at[0] - (name.chars().count() as i32 + 2) * font / 4, at[1]],
                    node.widget.index.to_string(),
                    font,
                    foreground,
                    Some(OUTLINE),
                ));
            }
            paint_content(
                &mut labels,
                node.badge_widgets.len(),
                tags,
                self.snapshot
                    .edges
                    .as_ref()
                    .map(|_| self.routes.links.get(&node.grid).map_or(0, Vec::len)),
                at,
                font,
                scale,
                foreground,
                settings,
                lang,
            );
        }

        if prepared.searching {
            self.guide_search(prepared, &centers, rects, bounds, &mut labels);
        }

        frame.marks.extend(paths);
        frame.marks.extend(dots);
        frame.marks.extend(labels);
        for (&[from, to], names) in &prepared.starts {
            if let (Some(from), Some(to)) = (graph_center(from), graph_center(to)) {
                let x = (from[0] + to[0]) / 2;
                let y = (from[1] + to[1]) / 2 - (names.len() as i32 - 1) * line_height(font) / 2;
                for (i, (text, color)) in names.iter().enumerate() {
                    let at = [x, y + i as i32 * line_height(font)];
                    if visible(at) {
                        frame
                            .marks
                            .push(label(at, text.clone(), font, *color, Some(OUTLINE)));
                    }
                }
            }
        }

        frame
    }

    pub(super) fn guide_search(
        &self,
        prepared: &Prepared,
        centers: &BTreeMap<Grid, Screen>,
        rects: &BTreeMap<Grid, Rect>,
        bounds: Bounds,
        marks: &mut Vec<Mark>,
    ) {
        let mut nearest = None;
        let mut count = 0;
        let mut distance = f64::INFINITY;
        let fit = estimate_atlas_projection(rects, bounds);
        for item in prepared.maps.iter().filter(|item| item.search_match) {
            let grid = self.snapshot.nodes[item.index].grid;
            let actual = centers.get(&grid).copied();
            if actual.is_some_and(|[x, y]| {
                (0..bounds.width).contains(&x) && (0..bounds.height).contains(&y)
            }) {
                return;
            }
            count += 1;
            let point = fit
                .map(|f| f.project(grid))
                .or_else(|| actual.map(|at| at.map(f64::from)));
            let d = point.map_or(f64::INFINITY, |[x, y]| {
                (x - f64::from(bounds.width) / 2.).hypot(y - f64::from(bounds.height) / 2.)
            });
            if nearest.is_none() || d < distance {
                distance = d;
                nearest = Some((grid, item, point));
            }
        }
        if let Some((grid, item, point)) = nearest {
            let name = if point.is_some() {
                format!("{} [{}, {}] · {count}", item.name, grid[0], grid[1])
            } else {
                format!("{} · {count}", item.name)
            };
            paint_search_guide(
                marks,
                point,
                bounds,
                (bounds.height / 56).clamp(16, 28),
                &name,
                grid,
            );
        }
    }
}

pub(super) fn segment_visible(a: Screen, b: Screen, bounds: Bounds) -> bool {
    a[0].min(b[0]) <= bounds.width + 64
        && a[0].max(b[0]) >= -64
        && a[1].min(b[1]) <= bounds.height + 64
        && a[1].max(b[1]) >= -64
}

pub(super) fn route_segment_visible(from: Screen, to: Screen, bounds: Bounds) -> bool {
    [from, to]
        .into_iter()
        .any(|[x, y]| (0..bounds.width).contains(&x) && (0..bounds.height).contains(&y))
}

pub(super) fn route_chevron(from: Screen, to: Screen, width: i32) -> Option<[Screen; 3]> {
    let [dx, dy] = [to[0] - from[0], to[1] - from[1]].map(|value| value as f32);
    let len = dx.hypot(dy);
    if len < (48 + width * 4) as f32 {
        return None;
    }
    let size = (width + 4).min(12) as f32;
    let [along_x, along_y] = [dx * size / len, dy * size / len];
    let [mid_x, mid_y] = [(from[0] + to[0]) / 2, (from[1] + to[1]) / 2];
    let left = [
        mid_x - (along_x + along_y).round() as i32,
        mid_y - (along_y - along_x).round() as i32,
    ];
    let right = [
        mid_x - (along_x - along_y).round() as i32,
        mid_y - (along_y + along_x).round() as i32,
    ];
    Some([left, [mid_x, mid_y], right])
}

pub(super) fn show_map(
    settings: &AtlasSettings,
    visible: bool,
    selected: bool,
    intermediate: bool,
) -> bool {
    if visible && selected {
        return true;
    }
    if intermediate && settings.hide_intermediate_maps {
        return false;
    }
    if settings.only_selected_categories {
        intermediate
    } else {
        visible
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_content(
    marks: &mut Vec<Mark>,
    badge_count: usize,
    tags: &[Tag],
    linked: Option<usize>,
    at: Screen,
    font: i32,
    scale: f32,
    foreground: Rgba,
    config: &AtlasSettings,
    lang: Language,
) {
    let mut seen = BTreeSet::new();
    let tags: Vec<_> = display_tags(tags, config.debug_content)
        .filter(|tag| config.debug_content || seen.insert(tag.name.as_str()))
        .collect();
    let mut y = at[1] + line_height(font);
    if config.show_badges {
        let badges: Vec<_> = tags
            .iter()
            .filter_map(|tag| {
                let style = config.content.get(&tag.id);
                if style.and_then(|style| style.show) == Some(false) {
                    return None;
                }
                let text = style
                    .and_then(|style| style.abbreviation.as_deref())
                    .filter(|text| !text.is_empty())
                    .unwrap_or(tag.abbreviation);
                (!text.is_empty()).then_some((text, style))
            })
            .collect();
        let spacing = font * 3 / 2;
        let x = at[0] - (badges.len() as i32 - 1) * spacing / 2;
        if !badges.is_empty() {
            for (i, (text, style)) in badges.into_iter().enumerate() {
                marks.push(label(
                    [x + i as i32 * spacing, y],
                    text.into(),
                    font,
                    style.and_then(|style| style.text).unwrap_or(foreground),
                    Some(
                        style
                            .and_then(|style| style.background)
                            .unwrap_or([34, 50, 66, 235]),
                    ),
                ));
            }
            y += line_height(font);
        }
    }
    if config.show_counts {
        let links = lang.text("Связи", "Links");
        let badges = lang.text("Бейджи", "Badges");
        let text = match linked {
            Some(count) => format!("{links}: {count}  {badges}: {badge_count}"),
            None => format!("{links}: ?  {badges}: {badge_count}"),
        };
        marks.push(label([at[0], y], text, font, foreground, None));
        y += line_height(font);
    }
    if !config.show_content {
        return;
    }
    if config.show_icons {
        let mut seen = BTreeSet::new();
        let icons: Vec<_> = tags
            .iter()
            .filter_map(|tag| tag.glyph.filter(|&glyph| seen.insert(glyph)))
            .collect();
        let size = width(config.icon_size, scale);
        let x = at[0] - (icons.len() as i32 - 1) * size / 2;
        for (index, glyph) in icons.into_iter().enumerate() {
            marks.push(Mark::Icon {
                at: [x + index as i32 * size, at[1] - (size + font) / 2 - 2],
                radius: (size * 2 / 5).max(3),
                glyph,
            });
        }
    }
    for tag in tags {
        let text = if tag.name.is_empty() {
            format!("0x{:08X}", tag.raw)
        } else if config.debug_content && tag.raw != 0 {
            format!("{} [0x{:08X}]", tag.name, tag.raw)
        } else {
            tag.name.clone()
        };
        marks.push(label([at[0], y], text, font, foreground, None));
        y += line_height(font);
    }
}

pub(super) fn paint_search_guide(
    marks: &mut Vec<Mark>,
    point: Option<[f64; 2]>,
    bounds: Bounds,
    font: i32,

    name: &str,
    grid: Grid,
) {
    let center = [bounds.width, bounds.height].map(|size| f64::from(size) / 2.0);
    let at = if let Some(point) = point {
        let delta: [f64; 2] = std::array::from_fn(|i| point[i] - center[i]);
        let length = delta[0].hypot(delta[1]);
        let padding = [f64::from(font * 6), f64::from(font * 4)];
        let ratio = (0..2)
            .filter(|&i| delta[i] != 0.0)
            .map(|i| (center[i] - padding[i]).max(1.0) / delta[i].abs())
            .fold(1.0, f64::min);
        let at: Screen = std::array::from_fn(|i| (center[i] + delta[i] * ratio).round() as i32);

        if length >= f64::from(font) {
            let [x, y] = delta.map(|v| v / length * f64::from(font));
            let tip = [at[0] + x.round() as i32, at[1] + y.round() as i32];
            for (color, width) in [(OUTLINE, 11), (GUIDE_COLOR, 6)] {
                for side in [-0.65, 0.65] {
                    marks.push(Mark::Line {
                        from: [
                            at[0] + (-y * side).round() as i32,
                            at[1] + (x * side).round() as i32,
                        ],
                        to: tip,
                        color,
                        width,
                    });
                }
            }
        } else {
            marks.push(Mark::Waypoint {
                at,
                radius: 12,
                color: GUIDE_COLOR,
            });
        }
        at
    } else {
        [bounds.width / 2, font * 7]
    };

    marks.push(Mark::Label {
        at: [at[0], (at[1] - font * 2).max(font)],
        text: if point.is_some() {
            name.to_owned()
        } else {
            format!("{name} [{}, {}]", grid[0], grid[1])
        },
        font,
        foreground: GUIDE_COLOR,
        background: Some(OUTLINE),
        border: Some((GUIDE_COLOR, 1)),
    });
}
fn width(value: f32, scale: f32) -> i32 {
    (value * scale).round().max(1.0) as i32
}

fn line_height(font: i32) -> i32 {
    font * 5 / 4 + 5
}

fn label(at: Screen, text: String, font: i32, foreground: Rgba, background: Option<Rgba>) -> Mark {
    Mark::Label {
        at,
        text,
        font,
        foreground,
        background,
        border: None,
    }
}
