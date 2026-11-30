//! PoE1 offsets from GameHelper structures. The 3.30 candidates below were
//! extracted from updated GameOffsets.dll metadata (2026-11-13); UI/chat fields
//! refreshed from the 2026-11-18 DLL. Live verification is still required.
//! Older C# reference: branch reference/gamehelper-poe1, references/GameHelper/GameOffsets.
pub(super) const GAME_STATE_PATTERN: [Option<u8>; 16] = [
    Some(0x48),
    Some(0x83),
    Some(0xEC),
    None,
    Some(0x48),
    Some(0x8B),
    Some(0xF1),
    Some(0x33),
    Some(0xED),
    Some(0x48),
    Some(0x39),
    Some(0x2D),
    None,
    None,
    None,
    None,
];
pub(super) const GAME_STATE_DISPLACEMENT: usize = 12;
pub(super) const GAME_STATE_CURRENT_VECTOR: usize = 0x10;
pub(super) const GAME_STATE_STATES: usize = 0x50;
pub(super) const IN_GAME_STATE_INDEX: usize = 4;
pub(super) const GAME_STATE_SLOT_STRIDE: usize = 0x10;
pub(super) const IN_GAME_AREA: usize = 0x218;
pub(super) const IN_GAME_WORLD: usize = 0x270;
pub(super) const AREA_PLAYER_INFO: usize = 0x978;
pub(super) const PLAYER_INFO_LOCAL_PLAYER: usize = 0x08;
pub(super) const ENTITY_DETAILS: usize = 0x08;
pub(super) const ENTITY_METADATA: usize = 0x08;
pub(super) const ENTITY_ID: usize = 0x88;
pub(super) const LIFE_HEALTH: usize = 0x178;
pub(super) const LIFE_MANA: usize = 0x1C8;
pub(super) const LIFE_ES: usize = 0x210;
pub(super) const VITAL_FLAT: usize = 0x10;
pub(super) const VITAL_PERCENT: usize = 0x14;
pub(super) const VITAL_TOTAL: usize = 0x2C;
pub(super) const VITAL_CURRENT: usize = 0x30;
pub(super) const WORLD_AREA_DETAILS: usize = 0xA0;
pub(super) const WORLD_DETAILS_ROW: usize = 0xC0;
// GameHelper's ServerDataStructure omits SKIP (0xAD00) bytes from its C# field
// layout: actual game offset = DLL FieldLayout (0x2170) + SKIP (0xAD00).
pub(super) const SERVER_PLAYER_INVENTORIES: usize = 0xCE70;
pub(super) const INVENTORY_DESCRIPTOR_STRIDE: usize = 0x18;
pub(super) const FLASK_INVENTORY_ID: i32 = 12;
pub(super) const INVENTORY_SIZE: usize = 0x150;
pub(super) const INVENTORY_ITEMS: usize = 0x170;
pub(super) const CHARGES_INTERNAL: usize = 0x10;
pub(super) const CHARGES_CURRENT: usize = 0x18;
pub(super) const CHARGES_PER_USE: usize = 0x18;
pub(super) const BUFFS_EFFECTS: usize = 0x160;
pub(super) const STATUS_DEFINITION: usize = 0x08;
pub(super) const STATUS_TOTAL_TIME: usize = 0x18;
pub(super) const STATUS_TIME_LEFT: usize = 0x1C;
pub(super) const STATUS_SOURCE_ID: usize = 0x28;
pub(super) const STATUS_CHARGES: usize = 0x40;
pub(super) const STATUS_FLASK_SLOT: usize = 0x42;
pub(super) const STATUS_SOURCE_SKILL: usize = 0x48;
pub(super) const DEFINITION_SHOW_COUNT: usize = 0x2F;
pub(super) const DEFINITION_BUFF_TYPE: usize = 0x67;

// From chat.rs:
pub(super) const IN_GAME_UI: usize = 0xBE8;
pub(super) const CHAT_PARENT: usize = 0x570;
pub(super) const CHAT_BACKGROUND_COLOR: usize = 0x2BC;

// From movement.rs:
pub(super) const ACTOR_ANIMATION_ID: usize = 0x248;

// Actor active-skill and cooldown structures (2026-09 GameHelper candidate layout).
pub(super) const ACTOR_SKILLS: usize = 0x6F0;
pub(super) const ACTOR_COOLDOWNS: usize = 0x708;
pub(super) const ACTOR_DEPLOYED_ENTITIES: usize = 0x740;
pub(super) const SKILL_DETAIL_ID: usize = 0x40;
pub(super) const SKILL_DETAIL_GRANTED_ROW: usize = 0x58;
pub(super) const SKILL_DETAIL_CANNOT_USE: usize = 0xB1;
pub(super) const COOLDOWN_SKILL_ID: usize = 0x3C;
pub(super) const COOLDOWN_USES: usize = 0x30;
pub(super) const COOLDOWN_VECTOR: usize = 0x10;
pub(super) const GRANTED_EFFECT_ACTIVE_SKILL: usize = 0x63;
pub(super) const ACTIVE_SKILL_TYPES: usize = 0x40;

// From charge_cost.rs:
pub(super) const STATS_DATA_PTR: usize = 0x20;
pub(super) const STATS_VECTOR: usize = 0xF0;
pub(super) const STAT_STRIDE: usize = 8;
pub(super) const EXPLICIT_MODS_VECTOR: usize = 0xD8;
pub(super) const MOD_STRIDE: usize = 0x38;
pub(super) const MOD_VALUE: usize = 0x18;
pub(super) const MOD_DATA_PTR: usize = 0x28;

// Monster-side offsets. ObjectMagicProperties has a different base from
// the inventory item's Mods component.
pub(super) mod nearby {
    pub(crate) const AREA_AWAKE_ENTITIES: usize = 0xA58;
    pub(crate) const MAP_NODE_SIZE: usize = 0x30;
    pub(crate) const MAP_KEY_ID: usize = 0x20;
    pub(crate) const MAP_ENTITY_PTR: usize = 0x28;
    pub(crate) const MAP_IS_NIL: usize = 0x19;
    pub(crate) const RENDER_POSITION: usize = 0x120;
    pub(crate) const LIFE_CURRENT: usize = 0x178 + 0x30;
    pub(crate) const POSITIONED_REACTION: usize = 0x1E0;
    pub(crate) const TARGETABLE_FLAG: usize = 0x50;
    // Diagnostic-only candidates from current GameHelper Targetable/StateMachine.
    pub(crate) const TARGETABLE_EXTRA: usize = 0x54;
    pub(crate) const STATE_MACHINE_STATES_PTR: usize = 0x158;
    pub(crate) const STATE_MACHINE_VALUES: usize = 0x160;
    pub(crate) const STATE_MACHINE_NAMES: usize = 0x10;
    pub(crate) const STATE_MACHINE_NAME_STRIDE: usize = 0xC0;
    pub(crate) const MONSTER_RARITY: usize = 0x90 + 0xB4;
    // ObjectMagicProperties.Details1.Mods: five StdVector<ModArrayStruct> fields.
    pub(crate) const MONSTER_MODS: usize = 0x90 + 0xC0;
    pub(crate) const MONSTER_MOD_VECTOR_COUNT: usize = 5;
    pub(crate) const MOD_VECTOR_STRIDE: usize = 0x18;
}

#[cfg(test)]
mod november_2026_ui_offset_tests {
    use super::*;

    #[test]
    fn ui_and_chat_offsets_match_2026_11_18_gameoffsets_dll() {
        assert_eq!(IN_GAME_UI, 0xBE8);
        assert_eq!(CHAT_PARENT, 0x570);
        assert_eq!(CHAT_BACKGROUND_COLOR, 0x2BC);
    }
}

#[cfg(test)]
mod gameoffsets_dll_2026_11_18_tests {
    use super::*;

    #[test]
    fn compiled_poe1_struct_layout_offsets() {
        // FieldLayout metadata in GameOffsets.dll, dated 2026-11-18.
        // ServerDataStructure.PlayerInventories = 0x2170 + SKIP (0xAD00).
        assert_eq!(GAME_STATE_CURRENT_VECTOR, 0x10);
        assert_eq!(GAME_STATE_STATES, 0x50);
        assert_eq!(AREA_PLAYER_INFO, 0x978);
        assert_eq!(nearby::AREA_AWAKE_ENTITIES, 0xA58);
        assert_eq!(WORLD_DETAILS_ROW, 0xC0);
        assert_eq!(SERVER_PLAYER_INVENTORIES, 0xCE70);
        assert_eq!(IN_GAME_UI, 0xBE8);
        assert_eq!(CHAT_PARENT, 0x570);
        assert_eq!(CHAT_BACKGROUND_COLOR, 0x2BC);
    }
}
