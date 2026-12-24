//! Static rules are parsed once. Per-visit assets keep the normalized path,
//! encounter lookup and only those labels that apply to the current area.
use crate::radar_encounters::Encounters;
use std::{collections::HashMap, sync::LazyLock};

struct Label {
    area: &'static str,
    anchor: [u8; 2],
    name: &'static str,
    exit: bool,
}

impl Label {
    fn applies(&self, code: &str) -> bool {
        match self.area.strip_suffix('*') {
            Some(prefix) => code.starts_with(prefix),
            None => self.area == code,
        }
    }
}

#[derive(Default)]
struct Rules {
    labels: Vec<Label>,
    styles: Vec<([u8; 2], &'static str)>,
}

static CATALOG: LazyLock<HashMap<String, Rules>> = LazyLock::new(|| {
    let mut catalog = HashMap::<String, Rules>::new();
    for line in crate::resources::LANDMARKS.lines() {
        let mut fields = line.split('\t');
        let (Some(area), Some(path), Some(x), Some(y), Some(name)) = (
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
        ) else {
            continue;
        };
        if let (Ok(x), Ok(y)) = (x.parse(), y.parse()) {
            catalog
                .entry(path.to_ascii_lowercase())
                .or_default()
                .labels
                .push(Label {
                    area,
                    anchor: [x, y],
                    name,
                    exit: fields.eq(["exit"]),
                });
        }
    }
    for line in crate::resources::TERRAIN_ANCHORS.lines() {
        let mut fields = line.split('\t');
        let (Some(path), Some(x), Some(y), Some(style), None) = (
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
        ) else {
            continue;
        };
        if let (Ok(x), Ok(y)) = (x.parse(), y.parse()) {
            catalog
                .entry(path.to_ascii_lowercase())
                .or_default()
                .styles
                .push(([x, y], style));
        }
    }
    catalog
});

pub(super) struct Asset {
    pub path: String,
    pub lower: String,
    pub arena: bool,
    pub room: bool,
    labels: Vec<&'static Label>,
    styles: &'static [([u8; 2], &'static str)],
}

impl Asset {
    pub fn new(path: String, area: &str, encounters: Option<&Encounters>) -> Self {
        let lower = path.to_ascii_lowercase();
        let rules = CATALOG.get(&lower);
        Self {
            labels: rules
                .into_iter()
                .flat_map(|r| &r.labels)
                .filter(|l| l.applies(area))
                .collect(),
            styles: rules.map_or(&[], |r| r.styles.as_slice()),
            room: encounters.is_some_and(|c| c.room_arena(&lower)),
            arena: encounters.is_some_and(|c| c.arena(&lower)),
            path,
            lower,
        }
    }

    pub fn has_labels(&self) -> bool {
        !self.labels.is_empty()
    }

    pub fn label(&self, anchor: [u8; 2]) -> Option<(&'static str, bool)> {
        // Later declarations override earlier ones, including wildcards.
        self.labels
            .iter()
            .rev()
            .find(|l| l.anchor == anchor)
            .map(|l| (l.name, l.exit))
    }

    pub fn style(&self, anchor: [u8; 2]) -> Option<&'static str> {
        self.styles
            .iter()
            .rev()
            .find(|(at, _)| *at == anchor)
            .map(|(_, style)| *style)
    }
}

pub(super) fn stem(path: &str) -> &str {
    path.rsplit('/')
        .next()
        .unwrap_or(path)
        .split('.')
        .next()
        .unwrap_or(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn path_matching_keeps_the_exit_role_and_area_restriction() {
        let path = "metadata/terrain/woods/graveyard/feature/MAUSOLEUM_01.tdt";
        let tomb = Asset::new(path.into(), "G1_7", None);
        assert!(tomb.has_labels());
        assert_eq!(tomb.label([0, 1]), Some(("Mausoleum of the Praetor", true)));
        assert_eq!(tomb.label([1, 0]), None);
        assert!(!Asset::new(path.into(), "G1_70", None).has_labels());
    }

    #[test]
    fn global_labels_and_style_anchors_work_without_an_area_catalog() {
        let gate = Asset::new(
            "Metadata/Terrain/islands/tiles/coraldungeon/features/area_transition_stww_01.tdt"
                .into(),
            "Example",
            None,
        );
        assert_eq!(gate.label([0, 0]), Some(("Transition", false)));
        let stairs = Asset::new(
            "Metadata/Terrain/Maps/SwampTower/Tiles/CentrePillar_02.tdt".into(),
            "Example",
            None,
        );
        assert_eq!(stairs.style([1, 5]), Some("stairs"));
        assert_eq!(stairs.style([5, 1]), None);
    }
}
