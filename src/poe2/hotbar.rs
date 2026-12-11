//! Read PoE2 keyboard hotbar assignments and the game's skill requirement flag.
use std::collections::BTreeSet;
use std::io;

use crate::input::KeyBinding;
use crate::process::Process;

use super::memory::{invalid, u32_at, u64_at, valid_ptr, vector};
use super::offsets::hotbar::*;
use super::reader::with_player;
use super::skills::{Skill, Skills};
use super::Probe;

const PRIMARY_SLOTS: usize = 8;
pub(crate) const SLOT_COUNT: usize = 13;
const MAX_BLOCK_WRITE_SEPARATION: usize = 0x1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Slot {
    index: usize,
    button: usize,
    skill: usize,
    visible: bool,
}

pub(crate) struct Hotbar([Slot; SLOT_COUNT]);

impl Hotbar {
    pub(crate) fn read(process: &Process, probe: &Probe) -> io::Result<Self> {
        with_player(process, probe, || snapshot(process, probe).map(Self))
    }

    pub(crate) fn matches_key(
        &self,
        skills: &Skills,
        name: &str,
        keys: &[Option<KeyBinding>; SLOT_COUNT],
        key: KeyBinding,
    ) -> bool {
        binding_index(keys, key).is_some_and(|index| skills.matches_slot(name, self.0[index].skill))
    }

    pub(crate) fn allows_skill(
        &self,
        process: &Process,
        readiness: (&Probe, usize),
        skills: &Skills,
        name: &str,
        binding: Option<usize>,
    ) -> Option<bool> {
        let (probe, block_offset) = readiness;
        with_player(process, probe, || {
            let location = bar_location(process, probe)?;
            let mut result = None;
            let mut unavailable = false;
            for slot in self.0.iter().filter(|slot| {
                binding.is_none_or(|index| index == slot.index)
                    && skills.matches_slot(name, slot.skill)
            }) {
                match slot_blocked(process, location.1, slot, block_offset) {
                    Ok(false) => {
                        result = Some(true);
                        break;
                    }
                    Ok(true) => result = Some(false),
                    Err(_) => unavailable = true,
                }
            }
            if bar_location(process, probe)? != location {
                return Err(invalid("PoE2 skill bar changed during the readiness check"));
            }
            Ok(result.filter(|&allowed| allowed || !unavailable))
        })
        .ok()
        .flatten()
    }

    pub(crate) fn suggested_key(
        &self,
        skills: &Skills,
        name: &str,
        keys: &[Option<KeyBinding>; SLOT_COUNT],
    ) -> Option<KeyBinding> {
        keys.iter()
            .flatten()
            .copied()
            .find(|&key| self.matches_key(skills, name, keys, key))
    }

    pub(crate) fn assigned_names(&self, skills: &Skills) -> Vec<String> {
        skills
            .entries
            .iter()
            .filter(|skill| self.0.iter().any(|slot| slot.skill == skill.address))
            .map(|skill| skill.preferred_id().to_owned())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }

    pub(crate) fn report(
        &self,
        skills: &Skills,
        keys: Option<&[Option<KeyBinding>; SLOT_COUNT]>,
    ) -> String {
        let weapon_set = skills.weapon_set().map_or_else(
            || "Weapon Set Unavailable".into(),
            |set| format!("Weapon Set {}", set + 1),
        );
        let mut report = vec![format!("Skill Bar · {weapon_set}")];
        for slot in self.0 {
            if slot.index == 0 {
                report.push("Primary Bindings".into());
            } else if slot.index == PRIMARY_SLOTS {
                report.push("Secondary Bindings".into());
            }
            let assignment = if slot.skill == 0 {
                "Empty"
            } else {
                skills
                    .entries
                    .iter()
                    .find(|skill| skill.address == slot.skill)
                    .map_or("Unresolved Assignment", Skill::preferred_id)
            };
            let key = keys
                .and_then(|keys| keys[slot.index])
                .map_or_else(String::new, |key| format!(" · {}", key.label()));
            report.push(format!("Slot {}{key} · {assignment}", slot.index + 1));
        }
        report.join("\n")
    }
}

pub(crate) fn binding_index(
    keys: &[Option<KeyBinding>; SLOT_COUNT],
    key: KeyBinding,
) -> Option<usize> {
    let mut matches = keys
        .iter()
        .enumerate()
        .filter(|(_, binding)| **binding == Some(key));
    let (index, _) = matches.next()?;
    matches.next().is_none().then_some(index)
}

pub(super) fn discover_block_offset(process: &Process, probe: &Probe) -> io::Result<usize> {
    let text = &probe.text_section;
    let mut writes = [None; 2];
    for address in process.scan_pattern(text.address, text.size, &BLOCK_FLAG_WRITE)? {
        let data = process.read_exact::<{ BLOCK_FLAG_WRITE.len() }>(address)?;
        let Some((state, fields)) = decode_block_write(&data) else {
            continue;
        };
        if writes[state].replace((address, fields)).is_some() {
            return Err(invalid("PoE2 hotbar readiness signature is ambiguous"));
        }
    }
    let [Some((clear, clear_fields)), Some((set, set_fields))] = writes else {
        return Err(invalid("PoE2 hotbar readiness signature is unavailable"));
    };
    // The two branches update the same button and visual fields in one routine.
    if clear_fields != set_fields || clear.abs_diff(set) > MAX_BLOCK_WRITE_SEPARATION {
        return Err(invalid("PoE2 hotbar readiness fields disagree"));
    }
    Ok(clear_fields[0] as usize)
}

fn decode_block_write(data: &[u8; BLOCK_FLAG_WRITE.len()]) -> Option<(usize, [u32; 4])> {
    // Each compare/store pair must use the same byte field and boolean value.
    let state = data[6];
    let fields = [2, 19, 30, 46].map(|offset| u32_at(data, offset));
    (state <= 1
        && data[15] == state
        && data[34] == state
        && data[43] == state
        && u32_at(data, 11) == fields[0]
        && u32_at(data, 39) == fields[2]
        && (1..0x2000).contains(&fields[0]))
    .then_some((state as usize, fields))
}

fn slot_blocked(
    process: &Process,
    bar: usize,
    slot: &Slot,
    block_offset: usize,
) -> io::Result<bool> {
    let is_current = || -> io::Result<bool> {
        let button = slot.button;
        Ok(process.read_u64(button + SELF)? as usize == button
            && process.read_u64(button + PARENT)? as usize == bar
            && process.read_u64(button + ACTIVE_SKILL)? as usize == slot.skill
            && process.read_i32(button + BINDING_INDEX)? as usize == slot.index)
    };
    if !is_current()? {
        return Err(invalid("PoE2 hotbar assignment changed"));
    }
    let address = slot.button + block_offset;
    let value = process.read_exact::<1>(address)?;
    if !is_current()? || process.read_exact::<1>(address)? != value {
        return Err(invalid("PoE2 hotbar readiness changed during the read"));
    }
    match value[0] {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(invalid("PoE2 hotbar readiness flag is invalid")),
    }
}

pub(crate) fn chat_active(process: &Process, probe: &Probe) -> io::Result<bool> {
    let ui = keyboard_ui(process, probe)?;
    let chat = process.read_u64(ui + CHAT_BOX)? as usize;
    if !named_element(process, chat, "chat_box")? {
        return Err(invalid("PoE2 chat state is unavailable"));
    }
    let active = process.read_i32(chat + FLAGS)? as u32 & CHAT_ACTIVE != 0;
    if keyboard_ui(process, probe)? != ui || process.read_u64(ui + CHAT_BOX)? as usize != chat {
        return Err(invalid("PoE2 chat state changed during read"));
    }
    Ok(active)
}

pub(super) fn visible_addresses(
    process: &Process,
    probe: &Probe,
    skills: &[Skill],
) -> io::Result<BTreeSet<usize>> {
    Ok(snapshot(process, probe)?
        .into_iter()
        .filter(|slot| slot.visible && skills.iter().any(|skill| skill.address == slot.skill))
        .map(|slot| slot.skill)
        .collect())
}

fn snapshot(process: &Process, probe: &Probe) -> io::Result<[Slot; SLOT_COUNT]> {
    let location = bar_location(process, probe)?;
    let (_, bar) = location;
    let first = read_slots(process, bar)?;
    if read_slots(process, bar)? != first || bar_location(process, probe)? != location {
        return Err(invalid("PoE2 skill bar changed during read"));
    }
    Ok(first)
}

fn bar_location(process: &Process, probe: &Probe) -> io::Result<(usize, usize)> {
    let ui = keyboard_ui(process, probe)?;
    let bar = process.read_u64(ui + SKILL_BAR)? as usize;
    if !named_element(process, bar, "skills_bar")? {
        return Err(invalid("PoE2 keyboard skill bar is unavailable"));
    }
    let right = process.read_u64(bar + PARENT)? as usize;
    let hud = process.read_u64(ui + HUD)? as usize;
    if !named_element(process, right, "HUDRight")?
        || !named_element(process, hud, "HUD")?
        || process.read_u64(right + PARENT)? as usize != hud
    {
        return Err(invalid("PoE2 keyboard skill bar has an unexpected parent"));
    }
    if process.read_i32(bar + FLAGS)? as u32 & VISIBLE == 0 {
        return Err(invalid("PoE2 keyboard skill bar is hidden"));
    }
    Ok((ui, bar))
}

fn keyboard_ui(process: &Process, probe: &Probe) -> io::Result<usize> {
    let ui = process.read_u64(probe.in_game_state + KEYBOARD_UI)? as usize;
    if !valid_ptr(ui) || process.read_u64(ui + SELF)? as usize != ui {
        return Err(invalid("PoE2 keyboard HUD root is unavailable"));
    }
    Ok(ui)
}

fn read_slots(process: &Process, bar: usize) -> io::Result<[Slot; SLOT_COUNT]> {
    let children = vector(process, bar + CHILDREN, 8, 32)?;
    let first = children
        .get(..8)
        .map(|child| u64_at(child, 0) as usize)
        .filter(|&child| valid_ptr(child))
        .ok_or_else(|| invalid("PoE2 keyboard skill bar has no slots"))?;
    let class = process.read_u64(first)?;
    let mut slots = Vec::with_capacity(SLOT_COUNT);
    for child in children.chunks_exact(8) {
        let button = u64_at(child, 0) as usize;
        if !valid_ptr(button) || process.read_u64(button)? != class {
            continue;
        }
        let data = process.read_exact::<{ BINDING_INDEX + 4 }>(button)?;
        if u64_at(&data, SELF) as usize != button || u64_at(&data, PARENT) as usize != bar {
            return Err(invalid("PoE2 keyboard skill slot changed"));
        }
        let skill = u64_at(&data, ACTIVE_SKILL) as usize;
        if skill != 0 && !valid_ptr(skill) {
            return Err(invalid("PoE2 keyboard skill slot has an invalid skill"));
        }
        slots.push(Slot {
            index: u32_at(&data, BINDING_INDEX) as usize,
            button,
            skill,
            visible: u32_at(&data, FLAGS) & VISIBLE != 0,
        });
    }
    order_slots(slots)
}

fn order_slots(mut slots: Vec<Slot>) -> io::Result<[Slot; SLOT_COUNT]> {
    slots.sort_unstable_by_key(|slot| slot.index);
    if slots
        .iter()
        .enumerate()
        .any(|(index, slot)| slot.index != index)
    {
        return Err(invalid(
            "PoE2 keyboard binding indices are missing or duplicated",
        ));
    }
    slots
        .try_into()
        .map_err(|_| invalid("PoE2 keyboard skill bar has an unexpected slot count"))
}

fn named_element(process: &Process, address: usize, expected: &str) -> io::Result<bool> {
    if !valid_ptr(address) || process.read_u64(address + SELF)? as usize != address {
        return Ok(false);
    }
    let id = address + ID;
    let data = process.read_exact::<32>(id)?;
    let length = u64_at(&data, 16) as usize;
    let capacity = u64_at(&data, 24) as usize;
    if length != expected.len() || length > capacity || capacity > 8192 {
        return Ok(false);
    }
    let text = if capacity < 8 {
        id
    } else {
        u64_at(&data, 0) as usize
    };
    Ok(valid_ptr(text) && process.read_utf16_len(text, length)? == expected)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyboard_bar_orders_both_binding_rows_and_preserves_empty_slots() {
        let slots = (0..SLOT_COUNT)
            .rev()
            .map(|index| Slot {
                index,
                button: index + 1,
                skill: if index == PRIMARY_SLOTS { 0 } else { index + 1 },
                visible: index < PRIMARY_SLOTS,
            })
            .collect::<Vec<_>>();
        let ordered = order_slots(slots.clone()).unwrap();
        assert_eq!(ordered[0].skill, 1);
        assert_eq!(ordered[PRIMARY_SLOTS].skill, 0);
        assert!(!ordered[PRIMARY_SLOTS].visible);
        assert!(order_slots(slots[..SLOT_COUNT - 1].to_vec()).is_err());

        let mut duplicate = slots;
        duplicate[0].index = duplicate[1].index;
        assert!(order_slots(duplicate).is_err());
    }

    #[test]
    fn hotbar_signature_extracts_the_button_field_from_both_instructions() {
        let mut code = BLOCK_FLAG_WRITE.map(|byte| byte.unwrap_or_default());
        let offset = 0x59c_u32.to_le_bytes();
        code[2..6].copy_from_slice(&offset);
        code[11..15].copy_from_slice(&offset);
        assert_eq!(decode_block_write(&code), Some((0, [0x59c, 0, 0, 0])));

        for index in [6, 15, 34, 43] {
            code[index] = 1;
        }
        assert_eq!(decode_block_write(&code), Some((1, [0x59c, 0, 0, 0])));
        code[11] ^= 1;
        assert_eq!(decode_block_write(&code), None);
    }

    #[test]
    fn skill_button_reads_block_flag_and_rejects_an_invalid_or_stale_slot() {
        fn pointer(buffer: &mut [u8], offset: usize, value: usize) {
            buffer[offset..offset + 8].copy_from_slice(&(value as u64).to_le_bytes());
        }

        let process = Process::current_for_tests().unwrap();
        const TEST_BLOCK_OFFSET: usize = BINDING_INDEX + 8;
        let mut button = [0u8; TEST_BLOCK_OFFSET + 1];
        let button_address = button.as_ptr() as usize;
        let bar = 0x20000;
        let slot = Slot {
            index: 0,
            button: button_address,
            skill: 0x30000,
            visible: true,
        };
        pointer(&mut button, SELF, button_address);
        pointer(&mut button, PARENT, bar);
        pointer(&mut button, ACTIVE_SKILL, slot.skill);
        assert!(!slot_blocked(&process, bar, &slot, TEST_BLOCK_OFFSET).unwrap());

        button[TEST_BLOCK_OFFSET] = 1;
        std::hint::black_box(&button);
        assert!(slot_blocked(&process, bar, &slot, TEST_BLOCK_OFFSET).unwrap());

        button[TEST_BLOCK_OFFSET] = 2;
        std::hint::black_box(&button);
        assert!(slot_blocked(&process, bar, &slot, TEST_BLOCK_OFFSET).is_err());

        button[TEST_BLOCK_OFFSET] = 0;
        pointer(&mut button, ACTIVE_SKILL, 0);
        std::hint::black_box(&button);
        assert!(slot_blocked(&process, bar, &slot, TEST_BLOCK_OFFSET).is_err());
    }
}
