pub fn is_tower(id: &str) -> bool {
    id.starts_with("MapPrecursorTower")
        || matches!(
            id,
            "MapAlpineRidge"
                | "MapBluff"
                | "MapLostTowers"
                | "MapMesa"
                | "MapSwampTower"
                | "MapUniqueInitialTower"
        )
}

pub fn is_arbiter(id: &str) -> bool {
    id.starts_with("MapMothersoul_")
        || matches!(
            id,
            "MapUberBoss_CopperCitadel"
                | "MapUberBoss_CopperCitadel_Quest"
                | "MapUberBoss_IronCitadel"
                | "MapUberBoss_StoneCitadel"
        )
}

pub fn is_hideout(id: &str) -> bool {
    id.to_ascii_lowercase().contains("hideout")
}

pub fn is_unique(id: &str) -> bool {
    id.starts_with("MapUnique") || id == "ExpeditionLogBook_Heath"
}

// WorldAreas IDs make the stock categories work with localized clients.
pub fn stock_name(id: &str) -> Option<&'static str> {
    Some(match id {
        "MapAlpineRidge" => "Alpine Ridge",
        "MapUniqueReactor_02" => "Ancient Gateway",
        "ExpeditionLogBook_Atoll" => "Barren Atoll",
        "ExpeditionLogBook_Reef" => "Bleached Shoals",
        "MapBluff" => "Bluff",
        "MapBurialBog" => "Burial Bog",
        "MapUberBoss_Ritual" => "Caer Tarth",
        "MapUniqueCastaway" => "Castaway",
        "ExpeditionLogBook_Peninsula" => "Craggy Peninsula",
        "MapCreek" => "Creek",
        "RitualLeagueBoss" => "Crux of Nothingness",
        "MapDerelictMansion" => "Derelict Mansion",
        "MapUberBoss_StoneCitadel_Quest" => "Eastern Enigma Chamber",
        "MapUniqueReactor_03" => "Eastern Gateway",
        "ExpeditionLogBook_Digsite" => "Exhumed Ruins",
        "MapUniqueFreight_" => "Freight",
        "ExpeditionLogBook_Tundra" => "Frigid Bluffs",
        "ExpeditionLogBook_Prairie" => "Grazed Prairie",
        "ChayulaLeague_TowerBoss" => "Hive Colony",
        "ChayulaLeague_Tower" => "Hive Fortress",
        "Map_HildaCampsite" => "Hilda's Campsite",
        "MapIceCave" => "Ice Cave",
        "MapUniqueMerchant01_Oasis" => "Jado's Campsite",
        "MapLostTowers" => "Lost Towers",
        "ExpeditionLogBook_Tropical" => "Lush Isle",
        "MapUniqueMerchant01_Chimeral"
        | "MapUniqueMerchant01_Sandswept"
        | "MapUniqueMerchant02_Crimson"
        | "MapUniqueMerchant02_Farmland" => "Merchant's Campsite",
        "MapMesa" => "Mesa",
        "ChayulaLeague" => "Monastery of the Keepers",
        "MapUniqueMerchant03_Beach"
        | "MapUniqueMerchant03_Raft"
        | "MapUniqueMerchant03_Tropical" => "Moment of Zen",
        "ExpeditionLogBook_Heath" => "Moor of Fallen Skies",
        "ExpeditionSubArea_VoranaBoss" => "Mournful Cliffside",
        "ExpeditionSubArea_OlrothBoss" => "Obscure Island",
        "MapUniqueInitialTower" => "Precursor Tower",
        "MapUberBoss_FallenStar" => "Ruins of Kingsmarch",
        "MapRustbowl" => "Rustbowl",
        "MapCavernCity" => "Sacred Reservoir",
        "MapSandspit" => "Sandspit",
        "MapSavanna" => "Savannah",
        "ExpeditionLogBook_Wastes" => "Scorched Cay",
        "MapVaalVault" => "Sealed Vault",
        "ExpeditionSubArea_UhtredBoss" => "Secluded Temple",
        "MapSwampTower" => "Sinking Spire",
        "Delirium_Act1Town_Quest" => "Simulacrum of Delusion",
        "MapUniqueReactor_04" => "Site of the Chosen",
        "ExpeditionLogBook_Gully" => "Sloughed Gully",
        "ExpeditionSubArea_MedvedBoss" => "Sprawling Jungle",
        "ExpeditionLogBook_Basin" => "Stagnant Basin",
        "MapSteamingSprings" => "Steaming Springs",
        "MapSteppe" => "Steppe",
        "MapUberBoss_Monolith" => "The Burning Monolith",
        "EndgameDoodad_BeastGroundZero" => "The Chained Beast",
        "MapUberBoss_CopperCitadel" | "MapUberBoss_CopperCitadel_Quest" => "The Copper Citadel",
        "MapUniqueMegalith" => "The Ezomyte Megaliths",
        "EndgameDoodad_MeteorCrater" => "The Fallen Star",
        "MapUniqueLake" => "The Fractured Lake",
        "MapUberBoss_IronCitadel" => "The Iron Citadel",
        "MapUberBoss_JadeCitadel" => "The Jade Isles",
        "MapMothersoul_Female" | "MapMothersoul_Female_Quest" => "The Matriarch Halls",
        "MapUberBoss_Divinity" => "The Origin Tower",
        "MapMothersoul_Male" | "MapMothersoul_Male_Quest" => "The Patriarch Halls",
        "MapUniqueSelenite" => "The Silent Cave",
        "MapUberBoss_StoneCitadel" => "The Stone Citadel",
        "MapUniqueWildwood" => "The Viridian Wildwood",
        "MapUniqueMerchant04_PirateShip" => "The Voyage",
        "Abyss_Hub" | "Abyss_Pinnacle" => "The Well of Souls",
        "MapUberBoss_Delirium" => "The Withered Willow",
        "ExpeditionSubArea_BlackKnightBoss" => "Tomb of the Fallen Knight",
        "MapUniqueUntaintedParadise" => "Untainted Paradise",
        "IncursionHub" | "IncursionHubEndgame" => "Vaal Ruins",
        "MapUniqueVault" => "Vaults of Kamasa",
        "MapUberBoss_IronCitadel_Quest" => "Western Enigma Chamber",
        "MapUniqueReactor_01" => "Western Gateway",
        "MapWetlands" => "Wetlands",
        "MapWillow" => "Willow",
        id if id.starts_with("MapPrecursorTower") => "Precursor Tower",
        _ => return None,
    })
}
