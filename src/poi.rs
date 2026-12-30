mod entity;
pub(crate) use entity::Entity;

pub fn supplies_chest(path: &str) -> bool {
    path.starts_with("metadata/chests/conquerors/supplieschest")
}

pub fn breach(path: &str) -> bool {
    matches!(
        path.split('@').next(),
        Some(
            "metadata/miscellaneousobjects/brequel/brequelinitiator"
                | "metadata/miscellaneousobjects/brequel/brequelstabiliser"
        )
    ) || path.contains("breachinitiator")
}

pub fn mechanic(
    path: &str,
    icon: &str,
    model: &str,
    mod_names: &[String],
) -> Option<(&'static str, &'static str)> {
    if icon == "conquerorsencounter"
        || (supplies_chest(path) && icon != "conquerorsencounterinactive")
    {
        return Some(("supplies_chest", "Supplies Chest"));
    }
    if icon == "essence" {
        return Some(("essence", "Essence"));
    }
    if breach(path) {
        return Some(("breach", "Breach"));
    }
    if let Some(spirit) =
        path.strip_prefix("metadata/monsters/tormentedspirits/tormentedspiritofthe")
    {
        if !icon.is_empty() {
            return [
                ("oxwild", "azmeri_ox", "Ox (Wild)"),
                ("boarwild", "azmeri_boar", "Boar (Wild)"),
                ("bearwild", "azmeri_bear", "Bear (Wild)"),
                ("catvivid", "azmeri_cat", "Cat (Vivid)"),
                ("wolfvivid", "azmeri_wolf", "Wolf (Vivid)"),
                ("stagvivid", "azmeri_stag", "Stag (Vivid)"),
                ("owlprimal", "azmeri_owl", "Owl (Primal)"),
                ("serpentprimal", "azmeri_serpent", "Serpent (Primal)"),
                ("primateprimal", "azmeri_primate", "Primate (Primal)"),
                ("rabbitsacred", "azmeri_rabbit", "Rabbit (Sacred)"),
                ("foxsacred", "azmeri_fox", "Fox (Sacred)"),
                ("abyss", "azmeri_abyss", "Abyss (Sacred)"),
            ]
            .into_iter()
            .find_map(|(prefix, key, name)| spirit.starts_with(prefix).then_some((key, name)));
        }
        return None;
    }
    if path.contains("expeditionmarker") {
        return Some(match icon {
            "rewardchestexpedition" => ("expedition_splinter", "Splinter Chest"),
            "rewardchestarmour" => ("expedition_armour", "Armour Chest"),
            "rewardchestweapon" => ("expedition_weapon", "Weapon Chest"),
            "rewardchesttrinkets" => ("expedition_trinkets", "Trinkets Chest"),
            "rewardchestcurrency" => ("expedition_currency", "Currency Chest"),
            "rewardchestmaps" => ("expedition_maps", "Maps Chest"),
            "expeditioncavernentrance" => ("expedition_cavern", "Cavern Entrance"),
            _ => {
                let stem = model
                    .rsplit(['/', '\\'])
                    .next()
                    .unwrap_or(model)
                    .trim_end_matches(".ao");
                let unsuffixed = stem
                    .rsplit_once('_')
                    .filter(|(_, suffix)| {
                        !suffix.is_empty() && suffix.bytes().all(|byte| byte.is_ascii_digit())
                    })
                    .map_or(stem, |(root, _)| root);
                match unsuffixed {
                    "chestmarker" => ("expedition_marker", "Chest Marker"),
                    "chestmarker2" => ("expedition_marker_2", "Chest Marker 2"),
                    "chestmarker3" => ("expedition_marker_3", "Chest Marker 3"),
                    "chestmarker_signpost" => ("expedition_signpost", "Chest Signpost"),
                    "elitemarker" => ("expedition_elite", "Elite Marker"),
                    "monstermarker" => ("expedition_monster", "Monster Marker"),
                    _ => ("expedition_unknown", "Unknown Expedition Marker"),
                }
            }
        });
    }
    if path.contains("expedition")
        && mod_names
            .iter()
            .any(|name| name.contains("itemquantitychest"))
    {
        return Some(("expedition_quantity", "Chest Item Quantity Remnant"));
    }
    if icon == "expedition2remnantactive" || path.contains("expedition2encounter") {
        return Some(("runestone_encounter", "Runestone Encounter"));
    }
    [
        (
            "researchstrongbox",
            "research_strongbox",
            "Research Strongbox",
        ),
        (
            "armourerstrongbox",
            "armourer_strongbox",
            "Armourer Strongbox",
        ),
        ("abysscrack", "abyss_crack", "Abyss Crack"),
        ("abyssfinalnodebase", "abyss_pit", "Abyss Pit"),
        ("ritualrune", "ritual", "Ritual"),
        (
            "deliriumshardseethingchyme",
            "loathsome_mire",
            "Loathsome Mire",
        ),
        ("deliriumshardboss", "delirium_boss", "Delirium Shard Boss"),
        ("deliriumbomb", "delirium_bomb", "Delirium Bomb"),
        ("shardpack", "delirium_spawner", "Delirium Spawner"),
        ("sacredwater", "sacred_water", "Sacred Water"),
    ]
    .into_iter()
    .find_map(|(fragment, key, name)| path.contains(fragment).then_some((key, name)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn breach_targets_include_brequel_portals_but_not_scenery_or_rewards() {
        for path in [
            "metadata/miscellaneousobjects/brequel/brequelinitiator@81",
            "metadata/miscellaneousobjects/brequel/brequelstabiliser",
            "metadata/miscellaneousobjects/breach/breachinitiator",
        ] {
            assert_eq!(mechanic(path, "", "", &[]), Some(("breach", "Breach")));
        }
        for path in [
            "metadata/miscellaneousobjects/brequel/brequelblocker",
            "metadata/terrain/leagues/breach/doodads/hands12.ao",
            "metadata/chests/breach/breachchest",
        ] {
            assert_eq!(mechanic(path, "", "", &[]), None);
        }
    }

    #[test]
    fn supplies_are_distinct_from_spoils_and_inactive_encounters() {
        let path = "metadata/chests/conquerors/supplieschestcampaign@1";
        for (p, icon) in [
            (path, ""),
            ("metadata/terrain/encounter", "conquerorsencounter"),
        ] {
            assert_eq!(mechanic(p, icon, "", &[]).unwrap().0, "supplies_chest");
        }
        assert_eq!(mechanic(path, "conquerorsencounterinactive", "", &[]), None);
        assert_eq!(
            mechanic(
                "metadata/chests/conquerors/act1missionsspoilssmall",
                "",
                "",
                &[]
            ),
            None
        );
    }

    #[test]
    fn expedition_rewards_take_priority_and_preserve_model_variants() {
        let path = "metadata/expeditionmarker";
        assert_eq!(
            mechanic(path, "rewardchestmaps", "chestmarker2_04.ao", &[])
                .unwrap()
                .0,
            "expedition_maps"
        );
        assert_eq!(
            mechanic(path, "", "chestmarker2_04.ao", &[]).unwrap().0,
            "expedition_marker_2"
        );
    }
}
#[test]
fn essence_requires_the_encounter_icon() {
    assert_eq!(
        mechanic("metadata/monsters/example", "essence", "", &[]),
        Some(("essence", "Essence"))
    );
    assert_eq!(
        mechanic("metadata/items/essences/example", "", "", &[]),
        None
    );
}
