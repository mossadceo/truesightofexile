use crate::{
    game::{Game, Session, WorldSession, float},
    memory::dword,
    offsets::*,
    settings::Settings,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub clip: [i32; 4],
    pub center: [f32; 2],
    pub scale: f32,
    pub large: bool,
    pub icon_scale: f32,
}

#[cfg(feature = "diagnostics")]
impl View {
    pub(crate) fn diagnostic(self) -> serde_json::Value {
        serde_json::json!({
            "large": self.large,
            "clip": self.clip,
            "center": self.center,
            "scale": self.scale,
            "icon_scale": self.icon_scale,
        })
    }
}

impl Game {
    fn steam_map_widget(&self, widget: usize) -> bool {
        const MAP_BASIS: usize = 0x3c8;
        let Some(data) = self.mem.array::<28>(widget + MAP_BASIS) else {
            return false;
        };
        let [x, y, z] = [float(&data, 0), float(&data, 4), float(&data, 8)];
        (0.0..1.0).contains(&x)
            && x > 0.0
            && (-1.0..0.0).contains(&y)
            && (0.0..1.0).contains(&z)
            && z > 0.0
            && [float(&data, 16), float(&data, 20), float(&data, 24)] == [-x, y, z]
    }

    fn desktop_map_container(
        &self,
        root: usize,
        index: usize,
    ) -> Option<(usize, [Option<usize>; 2])> {
        let container = self.child(root, index)?;
        let views = [self.child(container, 0), self.child(container, 1)];
        (views
            .into_iter()
            .flatten()
            .any(|view| self.steam_map_widget(view)))
        .then_some((container, views))
    }

    pub fn passive_tree_visible(&self, session: WorldSession) -> bool {
        let Some(root) = self.mem.pointer(session.state + IN_GAME_UI) else {
            return false;
        };
        let panels = if self
            .desktop_map_container(root, MAP_VIEWPORTS - 1)
            .is_some()
        {
            24..=25
        } else {
            25..=26
        };
        panels
            .filter_map(|index| self.child(root, index))
            .any(|panel| self.ui_visibility(panel) == Some(true))
    }

    pub(crate) fn map_layout(&self, session: Session) -> Option<(usize, [Option<usize>; 2], bool)> {
        let desktop = self
            .mem
            .pointer(session.world.state + IN_GAME_UI)
            .and_then(|ui| {
                self.desktop_map_container(ui, MAP_VIEWPORTS)
                    .or_else(|| self.desktop_map_container(ui, MAP_VIEWPORTS - 1))
            });
        // A visible large map takes precedence even if another HUD still
        // exposes its minimap. Keep the first layout on equal visibility.
        let priority = |(maps, views, _): &(usize, [Option<usize>; 2], bool)| {
            if self.ui_visibility(*maps) == Some(false) {
                0
            } else if views[0].and_then(|p| self.ui_visibility(p)) == Some(true) {
                2
            } else {
                u8::from(views[1].and_then(|p| self.ui_visibility(p)) == Some(true))
            }
        };
        let mut selected = desktop.map(|(maps, views)| (maps, views, false));
        if let Some(ui) = self
            .mem
            .pointer(session.world.state + IN_GAME_CONTROLLER_UI)
        {
            for index in [0, 2] {
                let Some(maps) = self.child(ui, index) else {
                    continue;
                };
                if self.mem.u32(maps + UI_FLAGS).map(|flags| flags & !0x800) != Some(0x5026f5) {
                    continue;
                }
                let views = [self.child(maps, 1), self.child(maps, 2)];
                if views == [None, None] {
                    continue;
                }
                let candidate = (maps, views, true);
                if selected
                    .as_ref()
                    .is_none_or(|current| priority(&candidate) > priority(current))
                {
                    selected = Some(candidate);
                }
            }
        }
        selected
    }

    pub fn map_view(
        &self,
        session: Session,
        width: i32,
        height: i32,
        settings: &Settings,
        previous: Option<View>,
    ) -> Option<View> {
        let layout = self
            .map_layout(session)
            .map(|(maps, views, _)| (maps, views));
        let Some((maps, views)) = layout else {
            return previous;
        };
        // A hidden map container overrides any previously calibrated view.
        if self.ui_visibility(maps) == Some(false) {
            return None;
        }
        let visibility = views.map(|view| view.and_then(|view| self.ui_visibility(view)));
        if visibility == [Some(false), Some(false)] {
            return None;
        }
        let large_visible = visibility[0] == Some(true)
            || (visibility[0].is_none()
                && visibility[1] != Some(true)
                && previous.is_some_and(|view| view.large));
        self.project_map(views, width, height, settings, large_visible)
            .or_else(|| {
                previous.filter(|view| {
                    let index = if view.large { 0 } else { 1 };
                    visibility[index] != Some(false)
                })
            })
    }

    fn project_map(
        &self,
        [large, small]: [Option<usize>; 2],
        width: i32,
        height: i32,
        settings: &Settings,
        large_visible: bool,
    ) -> Option<View> {
        let map = if large_visible { large? } else { small? };

        let data = self.mem.array::<{ MAP_ZOOM + 4 }>(map)?;
        let shift = [
            float(&data, MAP_SHIFT) + float(&data, MAP_SHIFT + 8),
            float(&data, MAP_SHIFT + 4) + float(&data, MAP_SHIFT + 12),
        ];
        let zoom = float(&data, MAP_ZOOM);
        if !(0.05..=4.0).contains(&zoom) || shift.iter().any(|value| !value.is_finite()) {
            return None;
        }
        let scale_x = width as f32 / 2560.0;
        let scale_y = height as f32 / 1600.0;
        let diagonal_per_height = 2560.0_f32.hypot(1600.0) / 1600.0;

        let (clip, center, size_y, calibration) = if large_visible {
            let center = self.ui_rect(map, scale_x, scale_y)?.0;
            // Steam 1.0 renders the same reported zoom at a smaller map scale.
            let calibration = 0.09333333;
            ([0, 0, width, height], center, height as f32, calibration)
        } else {
            let (position, size) = self.ui_rect(map, scale_x, scale_y)?;
            if size[0] < 24.0 || size[1] < 24.0 {
                return None;
            }
            let clip = [
                (position[0].round() as i32).clamp(0, width),
                (position[1].round() as i32).clamp(0, height),
                ((position[0] + size[0]).round() as i32).clamp(0, width),
                ((position[1] + size[1]).round() as i32).clamp(0, height),
            ];
            // Steam 1.0 centers the player marker and halves the minimap scale.
            let calibration = 0.374;
            let center = [position[0] + size[0] / 2.0, position[1] + size[1] / 2.0];
            (clip, center, size[1], calibration)
        };
        let map = if large_visible {
            &settings.large
        } else {
            &settings.mini
        };
        let clip = if large_visible {
            settings
                .large_clip
                .map_or(clip, |[left, top, right, bottom]| {
                    [
                        left.clamp(0, width),
                        top.clamp(0, height),
                        right.clamp(0, width),
                        bottom.clamp(0, height),
                    ]
                })
        } else {
            clip
        };
        Some(View {
            clip,
            center: [
                center[0] + shift[0] + map.offset[0],
                center[1] + shift[1] + map.offset[1],
            ],
            scale: zoom * calibration * size_y * diagonal_per_height / 240.0 * map.scale,
            large: large_visible,
            icon_scale: (zoom * map.icon_scale).clamp(0.0, 4.0),
        })
    }

    pub(crate) fn child(&self, element: usize, index: usize) -> Option<usize> {
        let (first, count) = self.mem.vector(element + UI_CHILDREN, 8, 4096)?;
        let child = (index < count).then(|| self.mem.pointer(first + index * 8))??;
        (self.mem.pointer(child + 8) == Some(child)).then_some(child)
    }

    pub(crate) fn ui_visibility(&self, mut element: usize) -> Option<bool> {
        for _ in 0..24 {
            if self.mem.u32(element + UI_FLAGS)? & 0x800 == 0 {
                return Some(false);
            }
            match self.mem.pointer(element + UI_PARENT) {
                Some(parent) => element = parent,
                None => return Some(true),
            }
        }
        None
    }

    pub(crate) fn ui_rect(
        &self,
        mut element: usize,
        sx: f32,
        sy: f32,
    ) -> Option<([f32; 2], [f32; 2])> {
        let mut result = [0.0; 2];
        let mut size = [0.0; 2];
        let mut modify = false;
        for depth in 0..24 {
            let data = self.mem.array::<{ UI_SIZE + 8 }>(element)?;
            let multiplier = float(&data, UI_MULTIPLIER);
            let scale = match data[UI_SCALE_INDEX] {
                1 => [sx * multiplier, sx * multiplier],
                2 => [sy * multiplier, sy * multiplier],
                3 => [sx * multiplier, sy * multiplier],
                _ => [multiplier; 2],
            };
            for axis in 0..2 {
                let shift = if modify {
                    float(&data, UI_MODIFIER + axis * 4)
                } else {
                    0.0
                };
                result[axis] += (float(&data, UI_POSITION + axis * 4) + shift) * scale[axis];
                if depth == 0 {
                    size[axis] = float(&data, UI_SIZE + axis * 4) * scale[axis];
                }
            }
            modify = dword(&data, UI_FLAGS) & 0x400 != 0;
            let Some(parent) = self.mem.pointer(element + UI_PARENT) else {
                return result
                    .into_iter()
                    .chain(size)
                    .all(f32::is_finite)
                    .then_some((result, size));
            };
            element = parent;
        }
        None
    }
}
