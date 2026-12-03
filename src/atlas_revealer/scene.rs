use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::{Duration, Instant},
};

use windows_sys::Win32::{Foundation::POINT, UI::WindowsAndMessaging::GetCursorPos};

use crate::{
    game::{Game, Session},
    overlay::Bounds,
    settings::Language,
    settings_window::Editor,
};

use super::{
    Frame, Glyph, Mark, Screen,
    content::{Tag, display_tags, tags},
    metadata::{is_arbiter, stock_name},
    reader::{Grid, Panel, Projection, Rect, Snapshot, State},
    ritual::{self, Live, Planner},
    routes::{Routes, matches_group, matches_search, path_color, query},
    settings::{AtlasSettings, Group, Rgba},
};

const OUTLINE: Rgba = [18, 18, 18, 255];
const ENTRY: Rgba = [51, 255, 51, 255];

#[derive(Default)]
pub struct Scene {
    cache: Option<Cache>,
    ritual: Option<Live>,
    planner: Option<Arc<Planner>>,
    last_ritual: Option<Instant>,
    preview: Option<(Grid, BTreeMap<Grid, [Option<usize>; 2]>)>,
    picture: Option<Picture>,
}

pub enum FrameUpdate {
    Draw(Frame),
    Unchanged,
}

#[derive(PartialEq)]
struct Picture {
    snapshot: Instant,
    bounds: Bounds,
    anchors: [Option<Rect>; 2],
    cursor: Option<Screen>,
}

struct Cache {
    session: Session,
    panel: Panel,
    read_at: Instant,
    snapshot: Snapshot,
    routes: Routes,
    content: Vec<Vec<Tag>>,
}

impl Scene {
    pub fn clear(&mut self) {
        self.cache = None;
        self.invalidate_picture();
        self.reset_ritual();
    }

    pub fn invalidate_picture(&mut self) {
        self.picture = None;
    }

    pub fn frame(
        &mut self,
        game: &Game,
        session: Session,
        bounds: Bounds,
        settings: &AtlasSettings,
        lang: Language,
        now: Instant,
        editor: &Editor,
    ) -> Option<FrameUpdate> {
        if !settings.enabled {
            self.clear();
            return None;
        }
        let Some(panel) = Panel::find(game, session) else {
            self.clear();
            return None;
        };
        if !settings.controller_mode && Panel::right_panel_visible(game, session) {
            editor.set_ritual(None);
            self.reset_ritual();
            self.invalidate_picture();
            return Some(FrameUpdate::Draw(Frame::default()));
        }
        if self
            .cache
            .as_ref()
            .is_none_or(|cache| cache.panel.address != panel.address || cache.session != session)
        {
            self.reset_ritual();
            editor.set_ritual(None);
        }
        if self.cache.as_ref().is_none_or(|cache| {
            cache.panel != panel
                || cache.session != session
                || now.duration_since(cache.read_at) >= Duration::from_millis(275)
        }) {
            self.cache = Snapshot::read(game, panel).map(|snapshot| {
                let routes = Routes::build(&snapshot);
                let content = snapshot.nodes.iter().map(tags).collect();
                Cache {
                    session,
                    panel,
                    read_at: now,
                    snapshot,
                    routes,
                    content,
                }
            });
        }
        let cache = self.cache.as_ref()?;
        let cursor = cursor(bounds);
        let ritual_active =
            (settings.predict_ritual || settings.ritual_planner) && panel.ritual(game);
        let projection = Projection::new(game, panel, bounds);
        let picture = Picture {
            snapshot: cache.read_at,
            bounds,
            anchors: [0, cache.snapshot.nodes.len() / 2].map(|index| {
                cache
                    .snapshot
                    .nodes
                    .get(index)
                    .and_then(|node| projection.as_ref()?.rect(game, node.widget))
            }),
            cursor: if settings.show_leylines && !cache.snapshot.ships.is_empty() {
                cursor
            } else {
                None
            },
        };
        if !ritual_active && self.last_ritual.is_none() && self.picture.as_ref() == Some(&picture) {
            return Some(FrameUpdate::Unchanged);
        }
        self.picture = Some(picture);
        let mut frame = cache.paint(game, bounds, cursor, settings, lang, projection.as_ref());
        if ritual_active {
            if self
                .last_ritual
                .is_none_or(|last| now.duration_since(last) >= Duration::from_millis(150))
            {
                self.last_ritual = Some(now);
                let updated = Live::read(game, panel, &cache.snapshot.nodes);
                if updated != self.ritual {
                    self.ritual = updated;
                    self.preview = None;
                    self.planner = None;
                }
            }
            if settings.ritual_planner && self.planner.is_none() {
                self.planner = Some(Arc::new(
                    self.ritual
                        .as_ref()
                        .map_or_else(Planner::default, |live| live.plan(&cache.snapshot.nodes)),
                ));
            } else if !settings.ritual_planner {
                self.planner = None;
            }
            editor.set_ritual(self.planner.clone());
            if let Some(live) = &self.ritual {
                let hover = cursor
                    .filter(|_| settings.predict_ritual)
                    .and_then(|cursor| {
                        cache
                            .snapshot
                            .nodes
                            .iter()
                            .filter(|node| node.state == State::Accessible)
                            .find(|node| {
                                node.widget
                                    .rect(game, bounds)
                                    .is_some_and(|rect| contains(rect, cursor))
                            })
                            .map(|node| node.grid)
                    });
                if let Some(start) = hover {
                    if self.preview.as_ref().is_none_or(|(grid, _)| *grid != start) {
                        self.preview = Some((start, live.preview(start)));
                    }
                } else {
                    self.preview = None;
                }
                cache.paint_ritual(
                    game,
                    bounds,
                    settings,
                    self.preview.as_ref().map(|(_, preview)| preview),
                    self.planner.as_deref(),
                    &editor.ritual().1,
                    &mut frame.marks,
                );
            }
        } else {
            self.reset_ritual();
            editor.set_ritual(None);
        }
        game.is_current(session).then_some(FrameUpdate::Draw(frame))
    }

    fn reset_ritual(&mut self) {
        self.ritual = None;
        self.planner = None;
        self.last_ritual = None;
        self.preview = None;
    }
}

impl Cache {
    #[allow(clippy::too_many_arguments)]
    fn paint_ritual(
        &self,
        game: &Game,
        bounds: Bounds,
        settings: &AtlasSettings,
        preview: Option<&BTreeMap<Grid, [Option<usize>; 2]>>,
        plan: Option<&Planner>,
        selected: &BTreeMap<Vec<Grid>, usize>,
        marks: &mut Vec<Mark>,
    ) {
        if preview.is_none_or(BTreeMap::is_empty) && selected.is_empty() {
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
            .filter_map(|node| Some((node.grid, center(node.widget.rect(game, bounds)?)?)))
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
        if let Some(plan) = plan {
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
                let mut from = at;
                for (grid, rewards) in chain.grid.iter().skip(1).zip(&chain.rewards) {
                    let Some(&to) = centers.get(grid) else {
                        continue;
                    };
                    marks.push(Mark::Line {
                        from,
                        to,
                        color,
                        width: thickness,
                    });
                    from = to;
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

    fn paint(
        &self,
        game: &Game,
        bounds: Bounds,
        cursor: Option<Screen>,
        settings: &AtlasSettings,
        lang: Language,
        projection: Option<&Projection>,
    ) -> Frame {
        let scale = (settings.scale
            * (bounds.width as f32 / settings.base_size[0])
                .min(bounds.height as f32 / settings.base_size[1]))
        .clamp(0.5, 4.0);
        let font = (20.0 * scale).round() as i32;
        let centers: BTreeMap<_, _> = self
            .snapshot
            .nodes
            .iter()
            .filter_map(|node| {
                let rect = if let Some(projection) = projection {
                    projection.rect(game, node.widget)
                } else {
                    node.widget.rect(game, bounds)
                }?;
                Some((node.grid, center(rect)?))
            })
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
        let mut maps = Vec::new();
        let mut intermediate = BTreeSet::new();
        let mut starts: BTreeMap<[Grid; 2], Vec<(String, Rgba)>> = BTreeMap::new();
        if settings.show_graph && !settings.only_selected_categories {
            for &[from, to] in &self.snapshot.edges {
                if let (Some(from), Some(to)) = (graph_center(from), graph_center(to))
                    && (visible(from) || visible(to))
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
        self.paint_ships(
            game,
            bounds,
            cursor,
            &centers,
            &graph_center,
            settings,
            scale,
            &mut frame.marks,
            &mut labels,
        );
        let query = query(&settings.search);
        let border_color = |name: &str, default| {
            settings
                .groups
                .iter()
                .find(|group| group.name == name)
                .map_or(default, path_color)
        };
        for (node, tags) in self.snapshot.nodes.iter().zip(&self.content) {
            let linked = self.routes.links.get(&node.grid).map_or(0, Vec::len);
            if node.name.is_empty() && linked == 0 {
                continue;
            }
            let unknown;
            let name = if node.name.is_empty() {
                unknown = format!(
                    "{} [{}]",
                    lang.text("Неизвестная карта", "Unknown Map"),
                    node.widget.index
                );
                &unknown
            } else {
                &node.name
            };
            let mut search_content: Vec<_> = display_tags(tags, false)
                .map(|tag| tag.name.clone())
                .collect();
            search_content.extend(node.content_labels.iter().cloned());
            let stock = stock_name(&node.id).unwrap_or(name);
            let found = matches_search(&query, name, &search_content)
                || (stock != name && matches_search(&query, stock, &[]));
            let has = |term: &str| {
                search_content
                    .iter()
                    .any(|tag| tag.to_ascii_lowercase().contains(term))
            };
            let nexus = has("corruption") && has("powerful map boss") && !is_arbiter(&node.id);
            let matches = |group: &Group| {
                matches_group(
                    group,
                    node,
                    &[name, stock],
                    !query.is_empty(),
                    nexus,
                    has("grand mirror"),
                )
            };
            let selected_group = found
                .then(|| first_category(settings, true, matches))
                .flatten();
            let route = selected_group.filter(|_| node.state != State::Completed);
            let visible_map = found
                && !(settings.hide_completed && node.state == State::Completed)
                && !(settings.hide_locked && node.state == State::Locked && route.is_none());
            if let Some(group) = route
                && let Some(path) = self.routes.path(node.grid, group.max_hops)
            {
                if let Some((_, steps)) = path.split_last() {
                    intermediate.extend(steps.iter().copied());
                }
                let color = path_color(group);
                let thickness = width(settings.path_thickness, scale);
                for edge in path.windows(2) {
                    if let (Some(from), Some(to)) = (graph_center(edge[0]), graph_center(edge[1]))
                        && (visible(from) || visible(to))
                    {
                        paths.push(Mark::Line {
                            from,
                            to,
                            color,
                            width: thickness,
                        });
                    }
                }
                for (i, &grid) in path.iter().enumerate() {
                    if settings.hide_intermediate_maps && grid != node.grid {
                        continue;
                    }
                    if let Some(at) = graph_center(grid).filter(|&at| visible(at)) {
                        let color = if i == 0 { ENTRY } else { color };
                        dots.push(Mark::Dot {
                            at,
                            color,
                            radius: (if i == 0 { thickness + 2 } else { thickness }).max(3),
                            outline: Some(OUTLINE),
                        });
                    }
                }
                if path.len() > 1 {
                    starts
                        .entry([path[0], path[1]])
                        .or_default()
                        .push((format!("{name} ({})", path.len() - 1), color));
                }
            }
            let Some(&mid) = centers.get(&node.grid).filter(|&&p| visible(p)) else {
                continue;
            };
            let group = if settings.only_selected_categories {
                selected_group
            } else {
                first_category(settings, false, matches)
            };
            maps.push((
                node,
                tags,
                name.clone(),
                group,
                visible_map,
                selected_group.is_some(),
                search_content,
                mid,
            ));
        }
        for (node, tags, name, group, visible_map, selected, search_content, mid) in maps {
            if !show_map(
                settings,
                visible_map,
                selected,
                intermediate.contains(&node.grid),
            ) {
                continue;
            }
            let has = |term: &str| {
                search_content
                    .iter()
                    .any(|tag| tag.to_ascii_lowercase().contains(term))
            };
            let (foreground, background) = group
                .map_or((settings.text, settings.background), |group| {
                    (group.text, group.background)
                });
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
            let border = if has("vaal beacon") {
                Some([255, 214, 0, 255])
            } else if has("corruption") {
                Some(border_color("Corrupted Nexus", [115, 0, 0, 255]))
            } else if has("ritual") {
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
                self.routes.links.get(&node.grid).map_or(0, Vec::len),
                at,
                font,
                scale,
                foreground,
                settings,
                lang,
            );
        }
        frame.marks.extend(paths);
        frame.marks.extend(dots);
        frame.marks.extend(labels);
        for ([from, to], names) in starts {
            if let (Some(from), Some(to)) = (graph_center(from), graph_center(to)) {
                let x = (from[0] + to[0]) / 2;
                let y = (from[1] + to[1]) / 2 - (names.len() as i32 - 1) * line_height(font) / 2;
                for (i, (text, color)) in names.into_iter().enumerate() {
                    let at = [x, y + i as i32 * line_height(font)];
                    if visible(at) {
                        frame
                            .marks
                            .push(label(at, text, font, color, Some(OUTLINE)));
                    }
                }
            }
        }
        frame
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_ships(
        &self,
        game: &Game,
        bounds: Bounds,
        mouse: Option<Screen>,
        centers: &BTreeMap<Grid, Screen>,
        graph_center: &impl Fn(Grid) -> Option<Screen>,
        settings: &AtlasSettings,
        scale: f32,
        marks: &mut Vec<Mark>,
        labels: &mut Vec<Mark>,
    ) {
        if !settings.show_fog_ships && !settings.show_leylines {
            return;
        }
        let visible =
            |[x, y]: Screen| (0..bounds.width).contains(&x) && (0..bounds.height).contains(&y);
        let mut hovered = self
            .snapshot
            .ships
            .iter()
            .filter(|ship| ship.visible)
            .find_map(|ship| {
                let rect = ship.widget.rect(game, bounds)?;
                contains(rect, mouse?).then_some(chunk(ship.grid))
            });
        if settings.show_fog_ships {
            let size = width(settings.ship_size, scale);
            let panel = (super::reader::Widget {
                address: self.panel.address,
                index: 0,
            })
            .rect(game, bounds);
            let ships = self
                .snapshot
                .ships
                .iter()
                .map(|ship| (ship.grid, ship.visible));
            for (region, at) in fog_markers(ships, centers) {
                if visible(at) && panel.is_some_and(|rect| contains(rect, at)) {
                    labels.push(Mark::Icon {
                        at,
                        radius: (size / 2).max(4),
                        glyph: Glyph::Ship,
                    });
                    if hovered.is_none()
                        && mouse.is_some_and(|[x, y]| {
                            (x - at[0]).abs() <= size / 2 && (y - at[1]).abs() <= size / 2
                        })
                    {
                        hovered = Some(region);
                    }
                }
            }
        }
        if let Some(region) = hovered.filter(|_| settings.show_leylines) {
            let points = centers
                .keys()
                .filter(|&&grid| chunk(grid) == region)
                .filter_map(|&grid| Some((grid, graph_center(grid)?)))
                .collect();
            paint_leylines(
                &points,
                &self.snapshot.edges,
                visible,
                settings.leyline_color,
                settings.leyline_thickness * scale,
                marks,
            );
        }
    }
}

fn show_map(settings: &AtlasSettings, visible: bool, selected: bool, intermediate: bool) -> bool {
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

fn first_category(
    settings: &AtlasSettings,
    selected_only: bool,
    matches: impl Fn(&Group) -> bool,
) -> Option<&Group> {
    settings
        .groups
        .iter()
        .find(|group| (!selected_only || group.route) && matches(group))
}

fn paint_leylines(
    region: &BTreeMap<Grid, Screen>,
    edges: &[[Grid; 2]],
    visible: impl Fn(Screen) -> bool,
    color: Rgba,
    thickness: f32,
    marks: &mut Vec<Mark>,
) {
    let thickness = thickness.max(1.0);
    for &[from, to] in edges {
        if let (Some(&from), Some(&to)) = (region.get(&from), region.get(&to))
            && (visible(from) || visible(to))
        {
            marks.push(Mark::Line {
                from,
                to,
                color,
                width: thickness.round() as i32,
            });
        }
    }
    marks.extend(
        region
            .values()
            .copied()
            .filter(|&point| visible(point))
            .map(|at| Mark::Dot {
                at,
                color,
                radius: (thickness * 0.9).round().max(2.0) as i32,
                outline: None,
            }),
    );
}

fn chunk([x, y]: Grid) -> Grid {
    [x.div_euclid(16), y.div_euclid(16)]
}

fn fog_markers(
    ships: impl IntoIterator<Item = (Grid, bool)>,
    centers: &BTreeMap<Grid, Screen>,
) -> BTreeMap<Grid, Screen> {
    let ships: Vec<_> = ships.into_iter().collect();
    let visible: BTreeSet<_> = ships
        .iter()
        .filter(|(_, visible)| *visible)
        .map(|&(grid, _)| chunk(grid))
        .collect();
    let mut markers = BTreeMap::new();
    for (grid, shown) in ships {
        let region = chunk(grid);
        if shown || visible.contains(&region) || markers.contains_key(&region) {
            continue;
        }
        let at = centers.get(&grid).or_else(|| {
            centers
                .iter()
                .filter(|(neighbor, _)| chunk(**neighbor) == region)
                .min_by_key(|(neighbor, _)| {
                    u64::from(neighbor[0].abs_diff(grid[0]))
                        + u64::from(neighbor[1].abs_diff(grid[1]))
                })
                .map(|(_, at)| at)
        });
        if let Some(&at) = at {
            markers.insert(region, at);
        }
    }
    markers
}

#[allow(clippy::too_many_arguments)]
fn paint_content(
    marks: &mut Vec<Mark>,
    badge_count: usize,
    tags: &[Tag],
    linked: usize,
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
        let text = format!(
            "{}: {linked}  {}: {}",
            lang.text("Связи", "Links"),
            lang.text("Бейджи", "Badges"),
            badge_count
        );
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

fn center((position, size): Rect) -> Option<Screen> {
    let xy = [position[0] + size[0] * 0.5, position[1] + size[1] * 0.5];
    xy.iter()
        .all(|&v| v.abs() < 1_000_000.0)
        .then(|| xy.map(|v| v.round() as i32))
}

fn contains((p, size): Rect, [x, y]: Screen) -> bool {
    let [x, y] = [x as f32, y as f32];
    x >= p[0] && y >= p[1] && x <= p[0] + size[0] && y <= p[1] + size[1]
}

fn cursor(bounds: Bounds) -> Option<Screen> {
    let mut p = POINT { x: 0, y: 0 };
    (unsafe { GetCursorPos(&mut p) } != 0).then_some([p.x - bounds.x, p.y - bounds.y])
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::atlas_revealer::reader::{Node, Widget};

    #[test]
    fn intermediate_maps_bridge_filtered_routes_and_can_be_hidden_without_hiding_targets() {
        let mut settings = AtlasSettings {
            only_selected_categories: true,
            ..AtlasSettings::default()
        };
        assert!(show_map(&settings, false, false, true));
        assert!(!show_map(&settings, true, false, false));
        settings.hide_intermediate_maps = true;
        assert!(!show_map(&settings, true, false, true));
        assert!(show_map(&settings, true, true, true));
        settings.only_selected_categories = false;
        assert!(!show_map(&settings, true, false, true));
        assert!(show_map(&settings, true, false, false));
    }

    #[test]
    fn selected_categories_use_route_priority() {
        let mut settings = AtlasSettings::default();
        settings.groups = ["Disabled", "First", "Second"]
            .into_iter()
            .map(|name| {
                let mut group = settings.custom_group(name.into());
                group.maps.push("Dunes".into());
                group
            })
            .collect();
        let node = Node {
            widget: Widget {
                address: 0,
                index: 0,
            },
            grid: [0, 0],
            id: "Dunes".into(),
            name: "Dunes".into(),
            biome: 0,
            state: State::Accessible,
            badges: vec![],
            badge_widgets: vec![],
            content_labels: vec![],
            tokens: vec![],
        };
        let matches =
            |group: &Group| matches_group(group, &node, &[&node.name], false, false, false);
        assert!(first_category(&settings, true, matches).is_none());
        settings.groups[1].route = true;
        settings.groups[2].route = true;
        assert_eq!(
            first_category(&settings, true, matches).unwrap().name,
            "First"
        );
        assert_eq!(
            first_category(&settings, false, matches).unwrap().name,
            "Disabled"
        );
    }

    #[test]
    fn content_override_changes_only_the_configured_badge_fields() {
        let tag = Tag {
            id: 100,
            name: "Powerful Map Boss".into(),
            raw: 100,
            abbreviation: "B",
            glyph: Some(Glyph::Boss),
        };
        let draw = |override_json| {
            let mut marks = Vec::new();
            let mut settings = AtlasSettings::default();
            settings
                .content
                .insert(100, serde_json::from_value(override_json).unwrap());
            paint_content(
                &mut marks,
                1,
                std::slice::from_ref(&tag),
                0,
                [100, 100],
                12,
                1.0,
                [255; 4],
                &settings,
                Language::En,
            );
            marks
        };
        let marks = draw(serde_json::json!({"background": [10, 20, 30, 40]}));
        assert!(
            matches!(&marks[0], Mark::Label { text, background: Some([10, 20, 30, 40]), .. } if text == "B")
        );
        let marks = draw(serde_json::json!({"show": false}));
        assert!(
            matches!(marks.as_slice(), [Mark::Label { text, .. }] if text == "Powerful Map Boss")
        );
    }

    #[test]
    fn hovered_ship_draws_only_its_region_and_keeps_edges_crossing_the_viewport() {
        let origin = [-16, 0];
        let offscreen = [-15, 0];
        let other_region = [-17, 0];
        let points = BTreeMap::from([(origin, [10, 10]), (offscreen, [101, 10])]);
        let mut marks = Vec::new();
        paint_leylines(
            &points,
            &[[origin, offscreen], [origin, other_region]],
            |[x, _]| (0..100).contains(&x),
            [255; 4],
            10.0,
            &mut marks,
        );
        assert_eq!(
            marks,
            [
                Mark::Line {
                    from: [10, 10],
                    to: [101, 10],
                    color: [255; 4],
                    width: 10
                },
                Mark::Dot {
                    at: [10, 10],
                    color: [255; 4],
                    radius: 9,
                    outline: None
                },
            ]
        );
    }

    #[test]
    fn fog_ship_snaps_inside_its_chunk_and_respects_visible_ship() {
        let centers = BTreeMap::from([
            ([-18, 0], [4, 20]),
            ([-15, 0], [12, 20]),
            ([-3, 0], [24, 20]),
            ([3, 0], [36, 20]),
        ]);
        assert_eq!(
            fog_markers(
                [
                    ([-16, 0], false),
                    ([-2, 0], false),
                    ([3, 0], false),
                    ([5, 3], true)
                ],
                &centers
            ),
            BTreeMap::from([([-1, 0], [12, 20])]),
        );
    }
}
