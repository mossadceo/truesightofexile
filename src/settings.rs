mod migrations;
#[cfg(test)]
mod tests;

use crate::route_presets::{Preset, PresetBook};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, io, path::Path};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    #[default]
    Ru,
    En,
}

impl Language {
    pub fn text(self, russian: &'static str, english: &'static str) -> &'static str {
        match self {
            Self::Ru => russian,
            Self::En => english,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) schema_version: Option<u32>,
    #[serde(default)]
    pub language: Language,
    pub auto_connect: bool,
    pub atlas: String,
    #[serde(default)]
    pub atlas_revealer: crate::atlas_revealer::settings::AtlasSettings,
    #[serde(default)]
    pub expedition: crate::expedition::Settings,
    pub hide_hubs: bool,
    pub hide_sleeping: bool,
    pub auto_coop: bool,
    pub contour: bool,
    pub settings_hotkey: String,
    pub large: MapSettings,
    pub mini: MapSettings,
    pub large_clip: Option<[i32; 4]>,
    pub contour_in_clip: bool,
    pub poi_in_clip: bool,
    pub show_routes: bool,
    pub routes: RouteSettings,
    #[serde(default)]
    pub route_presets: PresetBook,
    pub styles: BTreeMap<String, Style>,
    pub uniform_icons: bool,
    pub uniform_icon_size: u8,
    pub rules: Vec<Rule>,
    pub landmarks: Vec<Landmark>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MapSettings {
    pub scale: f32,
    pub offset: [f32; 2],
    pub icon_scale: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RouteSettings {
    pub selected: bool,
    pub multiple: bool,
    pub smooth: bool,
    pub thickness: u8,
    pub hide_reached: bool,
    pub reached_distance: u16,
    pub interval_ms: u64,
    pub full_interval_ms: u64,
    pub reuse_segments: usize,
    pub hide_sockets_near: bool,
    pub socket_offset: [i32; 2],
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Style {
    pub show: bool,
    pub cell: Option<[u8; 2]>,
    pub size: u8,
    pub path: bool,
    pub color: [u8; 3],
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub prefix: String,
    pub rarity: Option<u32>,
    pub component: Option<String>,
    pub mod_contains: Option<String>,
    pub stat: Option<[i32; 2]>,
    pub style: String,
    pub label: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Landmark {
    pub area: String,
    pub tile: String,
    pub anchor: [u8; 2],
    pub label: String,
    pub style: String,
}

impl Default for MapSettings {
    fn default() -> Self {
        Self {
            scale: 1.0,
            offset: [0.0; 2],
            icon_scale: 1.0,
        }
    }
}

impl Default for RouteSettings {
    fn default() -> Self {
        Self {
            selected: true,
            multiple: false,
            smooth: true,
            thickness: 2,
            hide_reached: true,
            reached_distance: 50,
            interval_ms: 80,
            full_interval_ms: 3000,
            reuse_segments: 3,
            hide_sockets_near: true,
            socket_offset: [0, 0],
        }
    }
}

impl Default for Style {
    fn default() -> Self {
        Self {
            show: true,
            cell: None,
            size: 16,
            path: false,
            color: [77, 213, 220],
        }
    }
}

impl Default for Settings {
    fn default() -> Self {
        let profile = serde_json::from_str(crate::resources::DEFAULT_PROFILE)
            .expect("bundled default profile must be valid JSON");
        Self::from_value(profile).expect("bundled default profile must contain valid settings")
    }
}

impl Settings {
    pub fn profile_source(path: &Path) -> io::Result<Option<Vec<u8>>> {
        match fs::read(path) {
            Ok(source) => Ok(Some(source)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    pub fn from_source(
        path: &Path,
        source: Option<&[u8]>,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let Some(source) = source else {
            return Ok(Self::default());
        };
        let input: serde_json::Value = serde_json::from_slice(source)
            .map_err(|error| format!("{}: {error}", path.display()))?;
        Self::from_profile(input).map_err(|error| format!("{}: {error}", path.display()).into())
    }

    #[cfg(test)]
    pub fn read(path: &Path) -> Result<Self, Box<dyn std::error::Error>> {
        Self::from_source(path, Self::profile_source(path)?.as_deref())
    }

    pub fn from_value(value: serde_json::Value) -> Result<Self, Box<dyn std::error::Error>> {
        let mut settings: Self = serde_json::from_value(value)?;
        settings.seed_route_presets();
        settings.validate()?;
        settings.normalize_ritual_filter();
        for &name in crate::atlas_revealer::ritual::reward_names().iter().skip(1) {
            settings
                .atlas_revealer
                .ritual_weights
                .entry(name.into())
                .or_insert(0);
        }
        Ok(settings)
    }

    pub fn normalize_ritual_filter(&mut self) {
        let rewards = crate::atlas_revealer::ritual::reward_names();
        let filter = &mut self.atlas_revealer.ritual_reward_filter;
        *filter = rewards
            .iter()
            .copied()
            .filter(|name| {
                filter
                    .iter()
                    .any(|value| value.trim().eq_ignore_ascii_case(name))
            })
            .map(str::to_owned)
            .collect();
    }

    pub fn validate(&self) -> Result<(), Box<dyn std::error::Error>> {
        if let Preset::Personal(index) = self.route_presets.active
            && index >= self.route_presets.personal.len()
        {
            return Err(self
                .language
                .text("Личный пресет не найден.", "Personal preset not found.")
                .into());
        }
        let lang = self.language;
        if crate::platform::parse_hotkey(&self.settings_hotkey).is_none() {
            return Err(lang
                .text(
                    "Поддерживаются F1–F11 или буква/цифра с Ctrl, Alt или Shift.",
                    "Use F1–F11 or a letter or digit with Ctrl, Alt, or Shift.",
                )
                .into());
        }
        if self.uniform_icon_size == 0 {
            return Err(lang
                .text(
                    "Общий размер иконок должен быть от 1 до 255.",
                    "Uniform icon size must be between 1 and 255.",
                )
                .into());
        }
        if !self.atlas_revealer.valid() {
            return Err(lang
                .text("Некорректные настройки Атласа.", "Invalid Atlas settings.")
                .into());
        }
        for map in [&self.large, &self.mini] {
            if !(0.01..=3.0).contains(&map.scale)
                || !(0.0..=4.0).contains(&map.icon_scale)
                || map
                    .offset
                    .iter()
                    .any(|offset| !(-8192.0..=8192.0).contains(offset))
            {
                return Err(lang
                    .text(
                        "Некорректный масштаб или смещение карты.",
                        "Invalid map scale or offset.",
                    )
                    .into());
            }
        }
        Ok(())
    }

    pub fn style(&self, name: &str) -> Style {
        self.styles.get(name).copied().unwrap_or_default()
    }

    pub fn icon_size(&self, style: Style) -> u8 {
        if self.uniform_icons && style.size != 0 {
            self.uniform_icon_size
        } else {
            style.size
        }
    }

    pub fn atlas_path(&self, config: &Path) -> std::path::PathBuf {
        let path = config.with_file_name(&self.atlas);
        if path.is_file() || self.atlas != "radar-icons.png" {
            return path;
        }
        std::env::current_exe().map_or(path, |exe| exe.with_file_name("radar-icons.png"))
    }

    pub fn load_atlas(
        &self,
        config: &Path,
    ) -> Result<Option<crate::atlas::Atlas>, Box<dyn std::error::Error>> {
        if self.atlas.is_empty() {
            return Ok(None);
        }
        match crate::atlas::Atlas::read(&self.atlas_path(config)) {
            Err(_) if self.atlas == "radar-icons.png" => crate::atlas::Atlas::bundled().map(Some),
            result => result.map(Some),
        }
    }
}
