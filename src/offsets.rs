// Layout references: Gordin/GameHelper2 GameOffsets (0.5.5g), Sikaka/POE2Radar v0.18.
pub const STATES_PATTERN: &str =
    "48 39 2D ?? ?? ?? ?? 0F 85 ?? ?? ?? ?? B9 ?? ?? ?? ?? E8 ?? ?? ?? ?? 48 8B F8 48 89 44 24 50";
pub const ROTATION_PATTERN: &str = "48 83 EC 38 41 0F B6 C0 4C 8B D1 4C 8B CA 48 8D 0D ?? ?? ?? ?? 44 0F B6 04 08 B8 08 00 00 00 8B 0A 44 3B C0 89 4C 24 24 BA 16 00 00 00 44 0F 47 C0 48 8D 05 ?? ?? ?? ??";

pub const STATE_VECTOR: usize = 0x10;
pub const IN_GAME_SLOT: usize = 0x90;
pub const ESCAPE_STATE_SLOT: usize = 0x80;
pub const IN_GAME_AREA: usize = 0x290;
pub const IN_GAME_UI: usize = 0x308;
pub const IN_GAME_CONTROLLER_UI: usize = 0x318;
pub const AREA_HASH: usize = 0x12c;
pub const AREA_STATS: usize = 0x148;
pub const LOCAL_PLAYER: usize = 0x5e8;
pub const ENTITY_MAPS: [usize; 2] = [0x750, 0x760];
pub const TERRAIN: usize = 0x940;
pub const WORLD_AREA_IS_TOWN: usize = 0x14;
pub const TILES: usize = 0x18;
pub const TILE_VECTOR: usize = 0x28;
pub const TILE_STRIDE: usize = 0x38;
pub const TILE_FILE_DETAILS: usize = 0x28;
pub const WALKABLE_VECTOR: usize = 0xd0;
pub const BYTES_PER_ROW: usize = 0x130;

pub const ENTITY_DETAILS: usize = 8;
pub const ENTITY_COMPONENTS: usize = 0x10;
pub const ENTITY_ID: usize = 0x88;
pub const CHEST_OPENED: usize = 0x168;
pub const TARGETABLE_FLAG: usize = 0x51;
pub const COMPONENT_LOOKUP: usize = 0x28;
pub const COMPONENT_NAMES: usize = 0x28;
// Steam 27775983. The Genesis Tree and GetCurrentGoldAmount use the same resource data.
pub const PLAYER_NAME: usize = 0x1b0;
pub const PLAYER_SERVER_DATA: usize = 0x498;
pub const PLAYER_RESOURCES: usize = 0x1b0;
pub const RESOURCE_GOLD: usize = 0x3cd8;
pub const RESOURCE_HIVEBLOOD: usize = 0x3d48;
pub const RENDER_POSITION: usize = 0x138;
pub const RENDER_HEIGHT: usize = 0x1b0;
pub const POSITIONED_GRID: usize = 0x44c;
pub const GRID_TO_WORLD: f32 = 250.0 / TILE_CELLS as f32;
pub const TILE_CELLS: usize = 23;

pub const MAP_VIEWPORTS: usize = 6;
pub const UI_CHILDREN: usize = 0x10;
pub const UI_PARENT: usize = 0xb8;
pub const UI_POSITION: usize = 0x100;
pub const UI_MODIFIER: usize = 0x108;
pub const UI_MULTIPLIER: usize = 0x118;
pub const UI_FLAGS: usize = 0x168;
pub const UI_SCALE_INDEX: usize = 0x172;
pub const UI_SIZE: usize = 0x270;
pub const MAP_SHIFT: usize = 0x350;
pub const MAP_ZOOM: usize = 0x390;
