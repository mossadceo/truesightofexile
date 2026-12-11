use std::{
    collections::{HashMap, HashSet},
    sync::LazyLock,
};

#[derive(Default)]
pub(crate) struct Encounters {
    bosses: HashMap<&'static str, &'static str>,
    arenas: HashSet<&'static str>,
    room_arenas: HashSet<&'static str>,
}

static CATALOG: LazyLock<HashMap<&str, Encounters>> = LazyLock::new(|| {
    let mut catalog: HashMap<_, Encounters> = HashMap::new();
    for line in include_str!("../data/radar-encounters.tsv")
        .lines()
        .chain(include_str!("../data/radar-campaign-encounters.tsv").lines())
    {
        let mut fields = line.split('\t');
        let (Some(area), Some(kind)) = (fields.next(), fields.next()) else {
            continue;
        };
        let entry = catalog.entry(area).or_default();
        match (kind, fields.next(), fields.next()) {
            ("boss", Some(path), Some(name)) => {
                entry.bosses.insert(path, name);
            }
            ("arena", Some(path), None) => {
                entry.arenas.insert(path);
            }
            ("room_arena", Some(path), None) => {
                entry.room_arenas.insert(path);
            }
            _ => {}
        }
    }
    catalog
});

pub(crate) fn for_area(code: &str) -> Option<&'static Encounters> {
    CATALOG.get(code)
}

impl Encounters {
    pub(crate) fn boss(&self, path: &str) -> Option<&'static str> {
        let path = path.split('@').next()?;
        self.bosses
            .get(path)
            .or_else(|| CATALOG.get("*")?.bosses.get(path))
            .copied()
    }

    pub(crate) fn arena(&self, path: &str) -> bool {
        self.arenas.contains(path) || self.room_arena(path)
    }

    pub(crate) fn room_arena(&self, path: &str) -> bool {
        self.room_arenas.contains(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_exact_boss_ids_and_indexed_terrain_in_endgame() {
        let mire = for_area("MapMire").unwrap();
        assert!(
            mire.boss("metadata/monsters/hags/urchinhagbossmap@82")
                .is_some()
        );
        assert!(
            mire.boss("metadata/monsters/hags/urchinhagbossmap_minion")
                .is_none()
        );
        assert!(mire.arena("metadata/terrain/maps/mire/tiles/mirearena.tdt"));
        assert!(
            !for_area("MapAugury")
                .unwrap()
                .arena("metadata/terrain/maps/mire/tiles/mirearena.tdt")
        );
        assert!(for_area("G1_2").is_none());
    }

    #[test]
    fn matches_campaign_bosses_in_their_own_areas() {
        let harbour = for_area("G5_1").unwrap();
        let sergeant = "metadata/monsters/twilightorder/twilightorderharbourguard/harbourguardboss";
        assert_eq!(harbour.boss(sergeant), Some("Odyg, the Watch Sergeant"));

        let nexus = for_area("G6_6_2").unwrap();
        assert_eq!(nexus.boss(sergeant), None);
        for path in [
            "metadata/monsters/thebeast/phase1/thebeastphase1",
            "metadata/monsters/thebeast/phase2/thebeastphase2_@65",
        ] {
            assert_eq!(nexus.boss(path), Some("The Beast"));
        }
        assert!(for_area("G5_3_2").is_none());
    }

    #[test]
    fn trenches_matches_boss_room_tiles_with_neutral_asset_names() {
        let trenches = for_area("MapTrenches").unwrap();
        let prefix = "metadata/terrain/maps/trenches/tiles/";
        for tile in [
            "mudburrow_devourertrap_01.tdt",
            "mudburrow_devourertrap_02.tdt",
        ] {
            assert!(trenches.arena(&format!("{prefix}{tile}")));
        }
        assert!(!trenches.arena(&format!("{prefix}burrowsfill_v01_01.tdt")));
    }

    #[test]
    fn room_signature_can_use_local_or_imported_tiles() {
        let chasm = for_area("MapChasm").unwrap();
        let fortress = for_area("MapFortress").unwrap();
        let local = "metadata/terrain/maps/chasm/tiles/features/sirendonut_01.tdt";
        let imported = "metadata/terrain/desert/buriedcity/features/fortress/fortress_boss_01.tdt";
        assert!(chasm.room_arena(local));
        assert!(fortress.room_arena(imported));
        assert!(!chasm.arena(imported));
    }
}
