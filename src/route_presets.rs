use crate::settings::{Language, Settings};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    fs::File,
    io::{self, Read},
    path::Path,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Preset {
    Acts,
    BossRush,
    Full,
    Personal(usize),
}

impl Preset {
    pub fn label(self, lang: Language) -> &'static str {
        match self {
            Self::Acts => lang.text("Акты", "Acts"),
            Self::BossRush => lang.text("Боссраш", "Boss Rush"),
            Self::Full => lang.text("Фулл мод", "Full Mode"),
            Self::Personal(_) => lang.text("Личный", "Personal"),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoutePreset {
    name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    slot_number: Option<usize>,
    targets: BTreeSet<String>,
    selected: bool,
    multiple: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PresetBook {
    pub active: Preset,
    pub personal: Vec<RoutePreset>,
}

impl Default for PresetBook {
    fn default() -> Self {
        Self {
            active: Preset::Personal(0),
            personal: Vec::new(),
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PresetFile {
    version: u32,
    name: String,
    targets: BTreeSet<String>,
    selected: bool,
    multiple: bool,
}

impl RoutePreset {
    fn capture(settings: &Settings) -> Self {
        Self {
            name: String::new(),
            slot_number: None,
            targets: settings
                .styles
                .iter()
                .filter(|(_, style)| style.path)
                .map(|(key, _)| key.clone())
                .collect(),
            selected: settings.routes.selected,
            multiple: settings.routes.multiple,
        }
    }

    pub fn label(&self, index: usize, lang: Language) -> String {
        if self.name.is_empty() {
            format!(
                "{} {}",
                Preset::Personal(index).label(lang),
                self.slot_number.unwrap_or(index + 1)
            )
        } else {
            self.name.clone()
        }
    }

    fn apply(&self, settings: &mut Settings) {
        settings.routes.selected = self.selected;
        settings.routes.multiple = self.multiple;
        for (key, style) in &mut settings.styles {
            style.path = self.targets.contains(key);
        }
    }
}

impl Settings {
    pub fn seed_route_presets(&mut self) {
        if self.route_presets.personal.is_empty()
            && self.route_presets.active == Preset::Personal(0)
        {
            self.route_presets = PresetBook {
                active: Preset::Personal(0),
                personal: vec![
                    RoutePreset::capture(self),
                    RoutePreset {
                        name: String::new(),
                        slot_number: None,
                        targets: BTreeSet::new(),
                        selected: false,
                        multiple: true,
                    },
                ],
            };
        }
    }

    pub fn remember_route_preset(&mut self) {
        if let Preset::Personal(index) = self.route_presets.active {
            let mut snapshot = RoutePreset::capture(self);
            if let Some(preset) = self.route_presets.personal.get_mut(index) {
                snapshot.name.clone_from(&preset.name);
                snapshot.slot_number = preset.slot_number;
                *preset = snapshot;
            }
        }
    }

    pub fn apply_route_preset(&mut self, selection: Preset) {
        let preset = match selection {
            Preset::Personal(index) => {
                let Some(preset) = self.route_presets.personal.get(index) else {
                    return;
                };
                preset.clone()
            }
            _ => RoutePreset {
                name: String::new(),
                slot_number: None,
                targets: self
                    .styles
                    .keys()
                    .filter(|key| builtin_target(selection, key))
                    .cloned()
                    .collect(),
                selected: true,
                multiple: true,
            },
        };
        self.route_presets.active = selection;
        preset.apply(self);
    }

    pub fn save_personal_route_preset(&mut self, name: &str) -> io::Result<()> {
        let mut snapshot = RoutePreset::capture(self);
        snapshot.name = name.trim().to_owned();
        self.add_personal_route_preset(snapshot)
    }

    pub fn delete_active_personal_preset(&mut self) -> bool {
        let Preset::Personal(index) = self.route_presets.active else {
            return false;
        };
        let presets = &mut self.route_presets.personal;
        if index >= presets.len() {
            return false;
        }
        // Keep default slot names stable when removing an earlier entry.
        for (index, preset) in presets.iter_mut().enumerate() {
            if preset.name.is_empty() {
                preset.slot_number.get_or_insert(index + 1);
            }
        }
        presets.remove(index);
        let next = if presets.is_empty() {
            Preset::Acts
        } else {
            Preset::Personal(index.min(presets.len() - 1))
        };
        self.apply_route_preset(next);
        true
    }

    fn add_personal_route_preset(&mut self, mut preset: RoutePreset) -> io::Result<()> {
        if preset.name.is_empty()
            || preset.name.chars().count() > 80
            || preset.name.chars().any(char::is_control)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                self.language.text(
                    "Введите имя пресета длиной от 1 до 80 символов.",
                    "Enter a preset name between 1 and 80 characters.",
                ),
            ));
        }
        let original = preset.name.clone();
        let mut suffix = 2;
        while self
            .route_presets
            .personal
            .iter()
            .enumerate()
            .any(|(index, existing)| {
                [Language::Ru, Language::En].iter().any(|&lang| {
                    existing.label(index, lang).to_lowercase() == preset.name.to_lowercase()
                })
            })
        {
            let suffix_text = format!(" ({suffix})");
            let base: String = original.chars().take(80 - suffix_text.len()).collect();
            preset.name = format!("{base}{suffix_text}");
            suffix += 1;
        }
        let index = self.route_presets.personal.len();
        self.route_presets.personal.push(preset);
        self.apply_route_preset(Preset::Personal(index));
        Ok(())
    }

    pub fn import_route_preset(&mut self, path: &Path) -> io::Result<usize> {
        let mut source = Vec::new();
        File::open(path)?
            .take(1024 * 1024 + 1)
            .read_to_end(&mut source)?;
        if source.len() > 1024 * 1024 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                self.language.text(
                    "Файл пресета слишком большой.",
                    "The preset file is too large.",
                ),
            ));
        }
        let mut file: PresetFile = serde_json::from_slice(&source)?;
        if file.version != 1 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                self.language.text(
                    "Версия файла пресета не поддерживается.",
                    "Unsupported preset file version.",
                ),
            ));
        }
        let count = file.targets.len();
        file.targets.retain(|key| self.styles.contains_key(key));
        let skipped = count - file.targets.len();
        self.add_personal_route_preset(RoutePreset {
            name: file.name.trim().to_owned(),
            slot_number: None,
            targets: file.targets,
            selected: file.selected,
            multiple: file.multiple,
        })?;
        Ok(skipped)
    }

    pub fn export_route_preset(&self) -> io::Result<Vec<u8>> {
        let Preset::Personal(index) = self.route_presets.active else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                self.language.text(
                    "Экспорт доступен только для личных пресетов.",
                    "Only personal presets can be exported.",
                ),
            ));
        };
        let preset = &self.route_presets.personal[index];
        let mut bytes = serde_json::to_vec_pretty(&PresetFile {
            version: 1,
            name: preset.label(index, self.language),
            targets: preset.targets.clone(),
            selected: preset.selected,
            multiple: preset.multiple,
        })?;
        bytes.push(b'\n');
        Ok(bytes)
    }
}

fn builtin_target(selection: Preset, key: &str) -> bool {
    let boss = matches!(key, "boss" | "boss_arena");
    match selection {
        Preset::Acts => {
            boss || matches!(
                key,
                "quest" | "exit" | "waypoint" | "stairs" | "checkpoint" | "special_npc"
            )
        }
        Preset::BossRush => boss || key == "delirium_boss",
        Preset::Full => {
            boss || matches!(
                key,
                "delirium_boss"
                    | "breach"
                    | "runestone"
                    | "runestone_encounter"
                    | "abyss_pit"
                    | "ritual"
                    | "loathsome_mire"
                    | "supplies_chest"
                    | "strongbox"
                    | "shrine"
                    | "vaal_ruins"
                    | "essence"
                    | "azmeri_abyss"
                    | "azmeri_bear"
                    | "azmeri_boar"
                    | "azmeri_cat"
                    | "azmeri_fox"
                    | "azmeri_owl"
                    | "azmeri_ox"
                    | "azmeri_primate"
                    | "azmeri_rabbit"
                    | "azmeri_serpent"
                    | "azmeri_stag"
                    | "azmeri_wolf"
            )
        }
        Preset::Personal(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::{Preset, Settings};
    use std::{fs, path::Path};

    #[test]
    fn deleting_personal_presets_preserves_remaining_names_and_chooses_a_valid_fallback() {
        let mut settings = Settings::default();
        assert!(settings.delete_active_personal_preset());
        assert_eq!(settings.route_presets.active, Preset::Personal(0));
        assert_eq!(
            settings.route_presets.personal[0].label(0, crate::settings::Language::En),
            "Personal 2"
        );
        assert!(settings.routes.multiple);
        assert!(settings.styles.values().all(|style| !style.path));

        assert!(settings.delete_active_personal_preset());
        assert_eq!(settings.route_presets.active, Preset::Acts);
        assert!(!settings.delete_active_personal_preset());
        let bytes = serde_json::to_vec(&settings).unwrap();
        let restored = Settings::from_source(Path::new("profile.json"), Some(&bytes)).unwrap();
        assert!(restored.route_presets.personal.is_empty());
        assert!(restored.style("quest").path);
    }

    #[test]
    fn personal_routes_survive_switching_and_built_in_edits_reset_on_reload() {
        let mut settings = Settings::from_source(
            Path::new("legacy.json"),
            Some(br#"{"routes":{"multiple":true},"styles":{"checkpoint":{"path":true}}}"#),
        )
        .unwrap();
        assert_eq!(settings.route_presets.active, Preset::Personal(0));
        let personal = settings.export_route_preset().unwrap();
        settings.apply_route_preset(Preset::Acts);
        assert!(settings.style("checkpoint").path);
        assert!(!settings.style("checkpoint").show);
        assert!(settings.export_route_preset().is_err());
        settings.styles.get_mut("boss").unwrap().path = false;
        settings.remember_route_preset();
        let saved = serde_json::to_vec(&settings).unwrap();
        let mut restarted = Settings::from_source(Path::new("restart.json"), Some(&saved)).unwrap();
        assert!(restarted.style("boss").path);
        restarted.apply_route_preset(Preset::Personal(0));
        assert_eq!(restarted.export_route_preset().unwrap(), personal);
    }

    #[test]
    fn built_in_presets_have_the_expected_targets() {
        let mut settings = Settings::default();
        for (preset, count) in [(Preset::Acts, 8), (Preset::BossRush, 3), (Preset::Full, 26)] {
            settings.apply_route_preset(preset);
            assert_eq!(
                settings.style("supplies_chest").path,
                preset == Preset::Full
            );
            assert_eq!(
                settings.styles.values().filter(|style| style.path).count(),
                count
            );
            assert!(settings.style("boss").path && settings.routes.multiple);
        }
        for key in [
            "breach",
            "runestone",
            "runestone_encounter",
            "essence",
            "abyss_pit",
        ] {
            assert!(settings.style(key).path, "{key}");
        }
        for key in [
            "abyss_crack",
            "expedition_marker",
            "expedition_chest",
            "breach_chest",
        ] {
            assert!(!settings.style(key).path, "{key}");
        }
    }

    #[test]
    fn personal_preset_files_round_trip_without_replacing_existing_slots() {
        let path = std::env::temp_dir().join(format!(
            "truesightofexile-preset-test-{}.json",
            std::process::id()
        ));
        let mut settings = Settings::default();
        settings.save_personal_route_preset("My routes").unwrap();
        let mut file: serde_json::Value =
            serde_json::from_slice(&settings.export_route_preset().unwrap()).unwrap();
        file["targets"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!("unknown_target"));
        fs::write(&path, serde_json::to_vec(&file).unwrap()).unwrap();
        assert_eq!(settings.import_route_preset(&path).unwrap(), 1);
        assert_eq!(settings.route_presets.active, Preset::Personal(3));
        let exported: serde_json::Value =
            serde_json::from_slice(&settings.export_route_preset().unwrap()).unwrap();
        assert_eq!(exported["name"], "My routes (2)");
        assert!(!settings.style("unknown_target").path);
        fs::write(&path, b"{ invalid").unwrap();
        assert!(settings.import_route_preset(&path).is_err());
        assert_eq!(settings.route_presets.active, Preset::Personal(3));
        assert_eq!(settings.route_presets.personal.len(), 4);
        fs::remove_file(path).unwrap();
    }
}
