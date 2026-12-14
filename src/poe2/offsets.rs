//! PoE2 executable structure offsets and signature, isolated from the reader.
//! Changes to these offsets require independent live validation.

// GameStates global-slot signature. Immediate operands after the RIP-relative reference are
// wildcarded; the stable post-call instructions keep the pattern unique.
pub(super) const GAME_STATE_PATTERN: [Option<u8>; 31] = [
    Some(0x48),
    Some(0x39),
    Some(0x2D),
    None,
    None,
    None,
    None,
    Some(0x0F),
    Some(0x85),
    None,
    None,
    None,
    None,
    Some(0xB9),
    None,
    None,
    None,
    None,
    Some(0xE8),
    None,
    None,
    None,
    None,
    Some(0x48),
    Some(0x8B),
    Some(0xF8),
    Some(0x48),
    Some(0x89),
    Some(0x44),
    Some(0x24),
    Some(0x50),
];

pub(super) const GAME_STATE_CURRENT_STATE_PTR: usize = 0x08;
pub(super) const GAME_STATE_STATES: usize = 0x48;
pub(super) const GAME_STATE_SLOT_STRIDE: usize = 0x10;
pub(super) const GAME_STATE_SLOT_COUNT: usize = 12;

// Primary offsets are validated before use. Narrow fallback searches tolerate minor layout drift.
pub(super) const IN_GAME_STATE_AREA_INSTANCE: usize = 0x2A0;
pub(super) const AREA_INSTANCE_LOCAL_PLAYER: usize = 0x5E8;

pub(super) const ENTITY_DETAILS_PTR: usize = 0x08;
pub(super) const ENTITY_DETAILS_NAME: usize = 0x08;
pub(super) const PLAYER_NAME: usize = 0x1B0;

pub(super) const LIFE_HEALTH: usize = 0x1B0;
pub(super) const LIFE_MANA: usize = 0x208;
pub(super) const LIFE_ENERGY_SHIELD: usize = 0x248;
pub(super) const LIFE_WARD: usize = 0x338;

pub(super) const VITAL_OWNER: usize = 0x08;
pub(super) const VITAL_RESERVED_FLAT: usize = 0x10;
pub(super) const VITAL_RESERVED_FRACTION: usize = 0x14;
pub(super) const VITAL_TOTAL: usize = 0x2C;
pub(super) const VITAL_CURRENT: usize = 0x30;
pub(super) const VITAL_READ_LEN: usize = VITAL_CURRENT + 4 - VITAL_RESERVED_FLAT;

/// Fixed PoE2 WorldData and WorldArea offsets.
pub(super) mod area {
    pub(crate) const IN_GAME_WORLD_DATA: usize = 0x338;
    pub(crate) const WORLD_DATA_SEARCH_START: usize = 0x310;
    pub(crate) const WORLD_DATA_SEARCH_END: usize = 0x360;
    pub(crate) const WORLD_DATA_SEARCH_STEP: usize = 8;
    pub(crate) const WORLD_DATA_AREA_DETAILS: usize = 0x98;
    pub(crate) const WORLD_AREA_DETAILS_ROW: usize = 0xA8;
    pub(crate) const AREA_ROW_ID_PTR: usize = 0x00;
    pub(crate) const AREA_ROW_NAME_PTR: usize = 0x08;
    pub(crate) const AREA_ROW_ACT: usize = 0x10;
    pub(crate) const AREA_ROW_IS_TOWN: usize = 0x14;
    pub(crate) const AREA_ROW_HAS_WAYPOINT: usize = 0x15;
    pub(crate) const AREA_ROW_READ_LEN: usize = 0x16;
}

/// Fixed PoE2 buff/status structures.
pub(super) mod buffs {
    pub(crate) const ENTITY_ID: usize = 0x88;
    pub(crate) const BUFFS_STATUS_EFFECT_VECTOR: usize = 0x160;
    pub(crate) const STATUS_BUFF_DEFINITION_PTR: usize = 0x08;
    pub(crate) const STATUS_TOTAL_TIME: usize = 0x18;
    pub(crate) const STATUS_TIME_LEFT: usize = 0x1C;
    pub(crate) const STATUS_SOURCE_ENTITY_ID: usize = 0x28;
    pub(crate) const STATUS_CHARGES: usize = 0x40;
    pub(crate) const STATUS_FLASK_SLOT: usize = 0x42;
    pub(crate) const STATUS_SOURCE_SKILL: usize = 0x44;
    pub(crate) const BUFF_DEFINITION_NAME_PTR: usize = 0x00;
    pub(crate) const BUFF_DEFINITION_MERGE_MODE: usize = 0x2B;
    pub(crate) const BUFF_DEFINITION_TYPE: usize = 0x67;
    pub(crate) const BUFF_DEFINITION_MAX_STACKS: usize = 0x6F;
}

/// Fixed PoE2 flask inventory and charge structures.
pub(super) mod flasks {
    pub(crate) const PLAYER_INFO_LOCAL_PLAYER: usize = 0x20;
    pub(crate) const SERVER_DATA_PLAYER_DATA_VECTOR: usize = 0x48;
    pub(crate) const PLAYER_DATA_INVENTORIES_VECTOR: usize = 0x320;
    pub(crate) const INVENTORY_DESCRIPTOR_STRIDE: usize = 0x18;
    pub(crate) const INVENTORY_TOTAL_BOXES: usize = 0x150;
    pub(crate) const INVENTORY_ITEM_LIST: usize = 0x170;
    pub(crate) const INVENTORY_ITEM_ENTITY: usize = 0x00;
    pub(crate) const CHARGES_INTERNAL_PTR: usize = 0x10;
    pub(crate) const CHARGES_CURRENT: usize = 0x18;
    pub(crate) const CHARGES_INTERNAL_PER_USE: usize = 0x18;
}

pub(super) mod metadata {
    #[rustfmt::skip]
    pub const CACHE_GETTER_PATTERN: [Option<u8>; 50] = [
        Some(0x83), Some(0x3D), None, None, None, None, Some(0xFF), Some(0x75), None,
        Some(0xE8), None, None, None, None,
        Some(0x48), Some(0x8D), Some(0x0D), None, None, None, None,
        Some(0xE8), None, None, None, None,
        Some(0x48), Some(0x8D), Some(0x0D), None, None, None, None,
        Some(0xE8), None, None, None, None,
        Some(0x48), Some(0x8B), Some(0x05), None, None, None, None,
        Some(0x48), Some(0x83), Some(0xC4), Some(0x28), Some(0xC3),
    ];
    pub const GRANTED_EFFECT_LEVEL_ROW_STRIDE: usize = 0x78;
    pub const GRANTED_EFFECT_ROW_STRIDE: usize = 0x12A;
    pub const GRANTED_EFFECT_ACTIVE_SKILL: usize = 0x50;
    pub const ACTIVE_SKILL_TYPES: usize = 0x40;
    pub const GRANTED_EFFECT_ANIMATION: usize = 0x72;
    pub const GRANTED_EFFECT_MINION_TYPE: usize = 0x10E;
    pub const BUCKETS: usize = 16;
    pub const BUCKET_STRIDE: usize = 0x40;
    pub const CACHE_ENTRY_STRIDE: usize = 16;
    pub const CACHE_ENTRY_FILE: usize = 8;
    pub const FILE_PATH: usize = 8;
    pub const FILE_ROWS: usize = 0x28;
    pub const STAT_ROW_STRIDE: usize = 0x6A;
    pub const ANIMATION_ROW_STRIDE: usize = 0x72;
}

pub(super) mod stats {
    pub const ITEMS: usize = 0x160;
    pub const WEAPON_SET: usize = 0x168;
    pub const BUFFS_AND_ACTIONS: usize = 0x1C8;
    pub const VALUES: usize = 0xF8;
}

pub(super) mod skills {
    pub const ANIMATION: usize = 0x8D0;
    pub const ACTIVE_SKILLS: usize = 0xB28;
    pub const COOLDOWNS: usize = 0xB40;
    pub const DEPLOYMENTS: usize = 0xC48;
    pub const SKILL_RUNTIME_ID: usize = 0x40;
    pub const SKILL_GRANT: usize = 0x48;
    pub const SKILL_LEVEL_KEY: usize = 0x58;
    pub const SKILL_COOLDOWN_MS: usize = 0xE8;
    pub const COOLDOWN_STRIDE: usize = 0x50;
    pub const COOLDOWN_USES: usize = 0x10;
    pub const COOLDOWN_MAX: usize = 0x30;
    pub const COOLDOWN_RUNTIME_ID: usize = 0x3C;
    pub const DEPLOYMENT_STRIDE: usize = 0x18;
}

// Read-only Combo paths used by the HUD and the skill requirement check in
// the inspected Steam executable. These are separate from Buffs.Charges.
pub(super) mod trackers {
    pub const PLAYER_TRACKERS: usize = 0x58;
    pub const LINK_STRIDE: usize = 0x10;
    pub const FLAGS: usize = 0x08;
    pub const KIND: usize = 0x0A;
    pub const OWNER: usize = 0x10;
}

pub(super) mod combo {
    pub const TRACKER_SKILLS: usize = 0xF8;
    pub const TRACKER_SKILL_STRIDE: usize = 0x38;
    pub const POINTS: usize = 0x28;
    pub const ADDITIONAL_REQUIRED: usize = 0x30;
}

pub(super) mod tree {
    pub const LEFT: usize = 0;
    pub const ROOT: usize = 8;
    pub const RIGHT: usize = 0x10;
    pub const NIL: usize = 0x19;
}

pub(super) mod ammo {
    pub const TRACKER_RECORDS: usize = 0x1B0;
    #[cfg(test)]
    pub use super::tree::LEFT as TREE_LEFT;
    #[cfg(test)]
    pub use super::tree::NIL as TREE_NIL;
    #[cfg(test)]
    pub use super::tree::RIGHT as TREE_RIGHT;
    #[cfg(test)]
    pub use super::tree::ROOT as TREE_ROOT;
    pub const TREE_SKILL_ID: usize = 0x20;
    pub const REMAINING: usize = 0x50;
    pub const RECORD_READ_LEN: usize = REMAINING + 4;
    pub const SOURCE_KIND_MASK: u32 = 0xE000_0000;
    pub const EQUIPMENT_SOURCE: u32 = 0x8000_0000;
    pub const SOURCE_GROUP_MASK: u32 = 0x0FFF_0000;
    pub const SOURCE_VARIANT_MASK: u32 = 0x0000_0F00;
    pub const SOURCE_SLOT_MASK: u32 = 0x0000_00FF;
    pub const SUBSKILL_SHIFT: u32 = 12;
    pub const SUBSKILL_MASK: u32 = 3;
}

pub(super) mod glory {
    pub const TRACKER_RECORDS: usize = 0x168;
    #[cfg(test)]
    pub use super::tree::LEFT as TREE_LEFT;
    #[cfg(test)]
    pub use super::tree::NIL as TREE_NIL;
    #[cfg(test)]
    pub use super::tree::RIGHT as TREE_RIGHT;
    #[cfg(test)]
    pub use super::tree::ROOT as TREE_ROOT;
    pub const TREE_SKILL_ID: usize = 0x20;
    pub const POINTS: usize = 0x3C;
    pub const POINTS_SCALE: u32 = 100;
    pub const RECORD_READ_LEN: usize = POINTS + 4;
}

pub(super) mod commands {
    pub const METADATA_ROW_STRIDE: usize = 0x40;
    pub const METADATA_BLOCKING_BUFF: usize = 0x10;
    pub const MINION_TYPE_ROW_STRIDE: usize = 0x6D;
    pub const MINION_TYPE_COMMAND_TARGET: usize = 0x28;
    pub const DEPLOYMENT_SOURCE: usize = 4;
    pub const DEPLOYMENT_MINION_TYPE: usize = 0x0C;
    pub const SOURCE_GROUP: u32 = 0x0FFF_0000;
    pub const SOURCE_SUBSKILL: u32 = 0x0000_FF00;
    pub const SKILL_ACTIVE: usize = 0x1B7;
    pub const SKILL_INACTIVE_REASON: usize = 0x1B8;
    pub const SKILL_AVAILABLE: usize = 0x1BC;
    pub const SKILL_SUPPRESSED: usize = 0x1BF;
}

pub(super) mod skill_stats {
    pub const SKILL_STATS: usize = 0x170;
    pub const OVERRIDE_INTERFACE: usize = 0xE0;
    pub const OVERRIDE_PARENT_CONTROL: usize = 0xF0;
    pub const OVERRIDE_PARENT: usize = 0xE8;
    pub const OVERRIDE_RECORDS: usize = 0xF8;
    pub const OVERRIDE_STRIDE: usize = 0x08;
    pub const OVERRIDE_VALUE: usize = 0x04;
    pub const COMPUTED_SELF: usize = 0xE0;
    pub const COMPUTED_FILE: usize = 0xF0;
    pub const COMPUTED_PARENT: usize = 0xF8;
    pub const COMPUTED_RECORDS: usize = 0x1F0;
    pub const COMPUTED_STRIDE: usize = 0x28;
    pub const COMPUTED_VALUE: usize = 0x08;
    pub const COMPUTED_PRESENT: usize = 0x268;
}

pub(super) mod components {
    pub const LIST: usize = 0x10;
    pub const LOOKUP: usize = 0x28;
    pub const NAMES: usize = 0x28;
    pub const MAX_COUNT: usize = 256;
}

pub(super) mod entities {
    pub const AWAKE_FROM_LOCAL_PLAYER: [usize; 3] = [0x168, 0x120, 0x140];
    pub const VALID: usize = 0x8C;
    pub const RENDER_XY: usize = 0x138;
    pub const REACTION: usize = 0x1E0;
    pub const TARGETABLE: usize = 0x69;
    pub const RARITY: usize = 0x144;
}

pub(super) mod hotbar {
    pub const KEYBOARD_UI: usize = 0x318;
    pub const HUD: usize = 0x38;
    pub const SKILL_BAR: usize = 0x5B8;
    pub const CHAT_BOX: usize = 0x668;
    pub const SELF: usize = 0x08;
    pub const CHILDREN: usize = 0x10;
    pub const ID: usize = 0x98;
    pub const PARENT: usize = 0xB8;
    pub const FLAGS: usize = 0x168;
    pub const VISIBLE: u32 = 1 << 11;
    pub const CHAT_ACTIVE: u32 = 1 << 18;
    pub const ACTIVE_SKILL: usize = 0x2D8;
    pub const BINDING_INDEX: usize = 0x430;

    // Update the button flag, mirror it into its visual object and mark that
    // object dirty. The two branches share this shape and write opposite values.
    #[rustfmt::skip]
    pub const BLOCK_FLAG_WRITE: [Option<u8>; 51] = [
        Some(0x80), Some(0xbe), None, None, None, None, None, Some(0x74), None,
        Some(0xc6), Some(0x86), None, None, None, None, None,
        Some(0x48), Some(0x8b), Some(0x86), None, None, None, None,
        Some(0x48), Some(0x85), Some(0xc0), Some(0x74), None,
        Some(0x80), Some(0xb8), None, None, None, None, None, Some(0x74), None,
        Some(0xc6), Some(0x80), None, None, None, None, None,
        Some(0xc6), Some(0x80), None, None, None, None, Some(0x01),
    ];
}

// PoE2 warcry Power and canonical grid geometry. Numeric stat IDs are resolved
// by name from loaded game data; rarity weights come from the client getter.
pub(super) mod monster_power {
    pub const GRID_XY: usize = 0x44C;
    pub const COLLISION_RADIUS: usize = 0x1FA;
    pub const MONSTER_DEFINITION: usize = 0x18;
    pub const DEFINITION_ROW: usize = 0x10;
    pub const BASE_POWER: usize = 0xA8;
    pub const SKILL_HANDLER: usize = 0x180;
    pub const EXECUTION_METHOD: usize = 0x248;
    pub const MINIMUM_METHOD: usize = 0x940;
    pub const CAST_POWER: u32 = 0x560;
}
