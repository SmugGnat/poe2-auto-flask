//! Cached client Power rules discovered through a live warcry's handler.
//! Only reads instructions/data; no game function is invoked.
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    io,
    sync::{Arc, Mutex},
};

use iced_x86::{Decoder, DecoderOptions, FlowControl, Instruction, Mnemonic, OpKind, Register};

use crate::poe2::{
    memory::{invalid, u32_at, valid_ptr},
    offsets::{entities::RARITY, monster_power::*, skills::SKILL_RUNTIME_ID},
    skills::Skill,
};
use crate::process::{PeSection, Process};

const MAX_FUNCTIONS: usize = 1024;
const MAX_FUNCTION_BYTES: usize = 0x4000;
const MAX_DEPTH: usize = 8;
const MATRIX_SIZE: usize = 256 * 256 / 8;
type CachedRules = crate::discovery_cache::DiscoveryCache<Arc<Values>>;

#[derive(Debug, Default)]
pub(in crate::poe2) struct Cache(Mutex<BTreeMap<usize, CachedRules>>);

#[derive(Debug)]
pub(in crate::poe2) struct Values {
    pub weights: [u32; 4],
    pub minimum: i32,
    pub infinite: u32,
    pub relations: Vec<u8>,
}

impl Cache {
    pub fn read(
        &self,
        process: &Process,
        skill: &Skill,
        keys: [u32; 12],
        entity_keys: [u32; 9],
    ) -> io::Result<Arc<Values>> {
        let handler = process.read_u64(skill.address + SKILL_HANDLER)? as usize;
        if !valid_ptr(handler) {
            return Err(invalid("PoE2 Power handler is unavailable"));
        }
        let table = process.read_u64(handler)? as usize;
        let result = self.get(table, || discover(process, table, keys, entity_keys));
        // Never reuse a result across a skill/handler replacement mid-read.
        if process.read_u64(skill.address + SKILL_HANDLER)? as usize != handler
            || process.read_u64(handler)? as usize != table
            || process.read_i32(skill.address + SKILL_RUNTIME_ID)? as u32 != skill.runtime_id
        {
            return Err(invalid("PoE2 Power handler changed during read"));
        }
        result
    }

    fn get(
        &self,
        table: usize,
        discover: impl FnOnce() -> io::Result<Values>,
    ) -> io::Result<Arc<Values>> {
        let mut cache = self
            .0
            .lock()
            .map_err(|_| invalid("PoE2 Power cache is unavailable"))?;
        if cache.len() >= 256 && !cache.contains_key(&table) {
            return Err(invalid("PoE2 Power handler cache exceeds its limit"));
        }
        cache
            .entry(table)
            .or_default()
            .get_or_try_init(std::time::Instant::now(), || discover().map(Arc::new))
            .cloned()
    }
}

struct Function {
    end: usize,
    instructions: Vec<Instruction>,
}

struct Image<'a> {
    process: &'a Process,
    text: PeSection,
    data: PeSection,
    ranges: Vec<(usize, usize)>,
    decoded: BTreeMap<usize, Arc<Function>>,
}

impl<'a> Image<'a> {
    fn read(process: &'a Process) -> io::Result<Self> {
        let text = process.find_pe_section(".text")?;
        let data = process.find_pe_section(".rdata")?;
        let pdata = process.find_pe_section(".pdata")?;
        if pdata.size > 16 * 1024 * 1024 {
            return Err(invalid("PoE2 Power function index exceeds the read limit"));
        }
        let bytes = process.read_bytes(pdata.address, pdata.size)?;
        let ranges = function_ranges(&bytes, process.main_module().base_address, &text)?;
        Ok(Self {
            process,
            text,
            data,
            ranges,
            decoded: BTreeMap::new(),
        })
    }

    fn range(&self, address: usize) -> Option<(usize, usize)> {
        let index = self
            .ranges
            .partition_point(|&(start, _)| start <= address)
            .checked_sub(1)?;
        let range = self.ranges[index];
        (address < range.1).then_some(range)
    }

    fn function(&mut self, address: usize) -> io::Result<Arc<Function>> {
        if let Some(value) = self.decoded.get(&address) {
            return Ok(Arc::clone(value));
        }
        if self.decoded.len() >= MAX_FUNCTIONS {
            return Err(invalid("PoE2 Power discovery exceeded its function limit"));
        }
        let (start, end) = self
            .range(address)
            .filter(|&(start, end)| start == address && end - start <= MAX_FUNCTION_BYTES)
            .ok_or_else(|| invalid("PoE2 Power function boundary is unrecognized"))?;
        let code = self.process.read_bytes(start, end - start)?;
        let value = Arc::new(Function {
            end,
            instructions: decode(&code, start)?,
        });
        self.decoded.insert(address, Arc::clone(&value));
        Ok(value)
    }

    fn entry(&self, address: usize) -> bool {
        self.range(address)
            .is_some_and(|(start, end)| start == address && end - start <= MAX_FUNCTION_BYTES)
    }

    fn virtual_method(&self, table: usize, slot: usize) -> io::Result<usize> {
        if !inside(&self.data, table, slot + 8) {
            return Err(invalid("PoE2 Power function table is outside client data"));
        }
        let address = self.process.read_u64(table + slot)? as usize;
        if !self.entry(address) {
            return Err(invalid("PoE2 Power virtual method is unrecognized"));
        }
        Ok(address)
    }

    fn successors(&self, function: &Function) -> Vec<usize> {
        let mut result = BTreeSet::new();
        for instruction in &function.instructions {
            if matches!(
                instruction.flow_control(),
                FlowControl::Call
                    | FlowControl::ConditionalBranch
                    | FlowControl::UnconditionalBranch
            ) && instruction.op0_kind() == OpKind::NearBranch64
            {
                let address = instruction.near_branch_target() as usize;
                if instruction.flow_control() == FlowControl::Call {
                    if self.entry(address) {
                        result.insert(address);
                    }
                } else if let Some((start, _)) = self.range(address) {
                    if self.entry(start) {
                        result.insert(start);
                    }
                }
            }
        }
        // Windows can split one function into adjacent unwind fragments.
        if function.instructions.last().is_some_and(|i| {
            i.next_ip() as usize == function.end
                && matches!(
                    i.flow_control(),
                    FlowControl::Next
                        | FlowControl::Call
                        | FlowControl::IndirectCall
                        | FlowControl::ConditionalBranch
                )
        }) && self.entry(function.end)
        {
            result.insert(function.end);
        }
        result.into_iter().collect()
    }
}

fn inside(section: &PeSection, address: usize, length: usize) -> bool {
    address >= section.address
        && address
            .checked_add(length)
            .is_some_and(|end| end <= section.address + section.size)
}

fn function_ranges(bytes: &[u8], base: usize, text: &PeSection) -> io::Result<Vec<(usize, usize)>> {
    let mut ranges = Vec::new();
    for row in bytes.chunks_exact(12) {
        if row == [0; 12] {
            continue;
        }
        let start = base
            .checked_add(u32_at(row, 0) as usize)
            .ok_or_else(|| invalid("PoE2 Power function address overflow"))?;
        let end = base
            .checked_add(u32_at(row, 4) as usize)
            .ok_or_else(|| invalid("PoE2 Power function address overflow"))?;
        if end <= start
            || !inside(text, start, end - start)
            || ranges
                .last()
                .is_some_and(|&(_, previous_end)| start < previous_end)
        {
            return Err(invalid("PoE2 Power function index is unrecognized"));
        }
        ranges.push((start, end));
    }
    if ranges.is_empty() || bytes[bytes.len() / 12 * 12..].iter().any(|&b| b != 0) {
        return Err(invalid("PoE2 Power function index is incomplete"));
    }
    Ok(ranges)
}

fn decode(code: &[u8], address: usize) -> io::Result<Vec<Instruction>> {
    // .text functions can contain jump tables. Decode reachable instruction
    // blocks, never table bytes that happen to resemble calls or constants.
    let mut result = BTreeMap::<usize, Instruction>::new();
    let mut pending = VecDeque::from([address]);
    let end = address
        .checked_add(code.len())
        .ok_or_else(|| invalid("PoE2 Power code range overflow"))?;
    while let Some(start) = pending.pop_front() {
        if !(address..end).contains(&start) {
            continue;
        }
        let mut decoder = Decoder::with_ip(
            64,
            &code[start - address..],
            start as u64,
            DecoderOptions::NONE,
        );
        while decoder.can_decode() {
            let ip = decoder.ip() as usize;
            if result.contains_key(&ip) {
                break;
            }
            let instruction = decoder.decode();
            if instruction.is_invalid()
                || result
                    .range(ip..instruction.next_ip() as usize)
                    .next()
                    .is_some()
                || result
                    .range(..ip)
                    .next_back()
                    .is_some_and(|(_, i)| i.next_ip() as usize > ip)
            {
                return Err(invalid("PoE2 Power instruction layout is unrecognized"));
            }
            let flow = instruction.flow_control();
            if matches!(
                flow,
                FlowControl::ConditionalBranch | FlowControl::UnconditionalBranch
            ) && instruction.op0_kind() == OpKind::NearBranch64
            {
                pending.push_back(instruction.near_branch_target() as usize);
            }
            result.insert(ip, instruction);
            if matches!(
                flow,
                FlowControl::Return
                    | FlowControl::UnconditionalBranch
                    | FlowControl::IndirectBranch
                    | FlowControl::Exception
            ) {
                break;
            }
        }
    }
    Ok(result.into_values().collect())
}

fn calls(instructions: &[Instruction]) -> BTreeSet<usize> {
    instructions
        .iter()
        .filter(|i| i.flow_control() == FlowControl::Call && i.op0_kind() == OpKind::NearBranch64)
        .map(|i| i.near_branch_target() as usize)
        .collect()
}

fn loads_stat(instructions: &[Instruction], key: u32) -> bool {
    instructions.iter().any(|i| {
        i.mnemonic() == Mnemonic::Mov
            && i.op0_kind() == OpKind::Register
            && i.op0_register() == Register::EDX
            && i.op1_kind() == OpKind::Immediate32
            && i.immediate32() == key
    })
}

fn unique<T>(mut values: Vec<T>, error: &str) -> io::Result<T> {
    if values.len() != 1 {
        return Err(invalid(error));
    }
    Ok(values.remove(0))
}

fn minimum(instructions: &[Instruction], keys: [u32; 12]) -> io::Result<i32> {
    if ![keys[5], keys[6], keys[7]]
        .into_iter()
        .all(|key| loads_stat(instructions, key))
    {
        return Err(invalid("PoE2 minimum Power stat checks are unrecognized"));
    }
    let values = instructions
        .windows(4)
        .filter(|w| {
            w[0].mnemonic() == Mnemonic::Neg
                && w[0].op0_register() == Register::EAX
                && w[1].mnemonic() == Mnemonic::Mov
                && w[1].op0_kind() == OpKind::Register
                && w[1].op1_kind() == OpKind::Register
                && w[2].mnemonic() == Mnemonic::Sbb
                && w[2].op0_register() == Register::EBX
                && w[2].op1_register() == Register::EBX
                && w[3].mnemonic() == Mnemonic::And
                && w[3].op0_register() == Register::EBX
                && w[3].op1_kind() == OpKind::Immediate8to32
        })
        .map(|w| w[3].immediate8to32())
        .filter(|&v| v > 0 && v <= 100_000)
        .collect();
    unique(
        values,
        "PoE2 minimum Power selector is unavailable or ambiguous",
    )
}

fn infinite(instructions: &[Instruction], key: u32) -> io::Result<u32> {
    if !loads_stat(instructions, key) {
        return Err(invalid("PoE2 infinite Power stat check is unrecognized"));
    }
    let values = instructions
        .iter()
        .filter(|i| {
            i.mnemonic() == Mnemonic::Mov
                && i.op0_kind() == OpKind::Memory
                && i.memory_base() == Register::RDI
                && i.memory_index() == Register::None
                && i.memory_displacement64() == u64::from(CAST_POWER)
                && i.op1_kind() == OpKind::Immediate32
        })
        .map(Instruction::immediate32)
        .filter(|&v| v > 0 && v <= i32::MAX as u32)
        .collect();
    unique(
        values,
        "PoE2 infinite Power selector is unavailable or ambiguous",
    )
}

fn matrix(instructions: &[Instruction], data: &PeSection) -> io::Result<Option<usize>> {
    let values = instructions
        .windows(2)
        .filter_map(|w| {
            let (load, test) = (&w[0], &w[1]);
            (load.mnemonic() == Mnemonic::Lea
                && load.op0_register() == Register::RCX
                && load.is_ip_rel_memory_operand()
                && test.mnemonic() == Mnemonic::Test
                && test.op0_kind() == OpKind::Memory
                && test.memory_base() == Register::RDX
                && test.memory_index() == Register::RCX
                && test.memory_index_scale() == 1
                && test.op1_register() == Register::AL)
                .then(|| load.ip_rel_memory_address() as usize)
        })
        .collect::<Vec<_>>();
    if values.is_empty() {
        return Ok(None);
    }
    let address = unique(values, "PoE2 Power relation selector is ambiguous")?;
    if !inside(data, address, MATRIX_SIZE) {
        return Err(invalid("PoE2 Power relation matrix is outside client data"));
    }
    Ok(Some(address))
}

fn rarity(instructions: &[Instruction]) -> io::Result<[u32; 4]> {
    let starts = instructions
        .iter()
        .enumerate()
        .filter_map(|(index, i)| {
            (i.mnemonic() == Mnemonic::Mov
                && i.op0_register() == Register::ECX
                && i.op1_kind() == OpKind::Memory
                && i.memory_base() == Register::RDI
                && i.memory_index() == Register::None
                && i.memory_displacement64() == RARITY as u64)
                .then_some(index + 1)
        })
        .collect();
    let start = unique(
        starts,
        "PoE2 Power rarity selector is unavailable or ambiguous",
    )?;
    let mut weights = [0; 4];
    for (rank, result) in weights.iter_mut().enumerate() {
        let mut ecx = rank as u32;
        let mut zero = false;
        let mut index = start;
        for _ in 0..32 {
            let i = instructions
                .get(index)
                .ok_or_else(|| invalid("PoE2 Power rarity branch is incomplete"))?;
            match i.mnemonic() {
                Mnemonic::Test
                    if i.op0_register() == Register::ECX && i.op1_register() == Register::ECX =>
                {
                    zero = ecx == 0
                }
                Mnemonic::Sub | Mnemonic::Cmp
                    if i.op0_register() == Register::ECX
                        && i.op1_kind() == OpKind::Immediate8to32 =>
                {
                    let value = ecx.wrapping_sub(i.immediate8to32() as u32);
                    zero = value == 0;
                    if i.mnemonic() == Mnemonic::Sub {
                        ecx = value;
                    }
                }
                Mnemonic::Je | Mnemonic::Jne if i.op0_kind() == OpKind::NearBranch64 => {
                    if (i.mnemonic() == Mnemonic::Je) == zero {
                        index = instructions
                            .binary_search_by_key(&i.near_branch_target(), Instruction::ip)
                            .map_err(|_| invalid("PoE2 Power rarity branch leaves the selector"))?;
                        continue;
                    }
                }
                Mnemonic::Mov
                    if i.op0_register() == Register::EAX && i.op1_kind() == OpKind::Immediate32 =>
                {
                    *result = i.immediate32();
                    break;
                }
                _ => return Err(invalid("PoE2 Power rarity branch is unrecognized")),
            }
            index += 1;
        }
        if *result == 0 || *result > 1000 {
            return Err(invalid("PoE2 Power rarity weight is invalid"));
        }
    }
    Ok(weights)
}

fn discover(
    process: &Process,
    table: usize,
    keys: [u32; 12],
    entity_keys: [u32; 9],
) -> io::Result<Values> {
    let mut image = Image::read(process)?;
    resolve(&mut image, table, keys, entity_keys)
}

fn resolve(
    image: &mut Image<'_>,
    table: usize,
    keys: [u32; 12],
    entity_keys: [u32; 9],
) -> io::Result<Values> {
    let process = image.process;
    let minimum_method = image.virtual_method(table, MINIMUM_METHOD)?;
    let minimum = minimum(&image.function(minimum_method)?.instructions, keys)?;
    let execution = image.virtual_method(table, EXECUTION_METHOD)?;
    let mut candidates = Vec::new();
    for target in calls(&image.function(execution)?.instructions) {
        if !image.entry(target) {
            continue;
        }
        let f = image.function(target)?;
        if loads_stat(&f.instructions, keys[8]) {
            candidates.push((target, infinite(&f.instructions, keys[8])?));
        }
    }
    let (calculator, infinite) = unique(
        candidates,
        "PoE2 Power calculator is unavailable or ambiguous",
    )?;
    let mut queue = VecDeque::from([(calculator, 0)]);
    let mut seen = BTreeSet::new();
    while let Some((address, depth)) = queue.pop_front() {
        if !seen.insert(address) {
            continue;
        }
        if seen.len() > MAX_FUNCTIONS {
            break;
        }
        let f = image.function(address)?;
        if let Some(matrix) = matrix(&f.instructions, &image.data)? {
            let mut candidates = Vec::new();
            for target in calls(&f.instructions) {
                if !image.entry(target) {
                    continue;
                }
                let called = image.function(target)?;
                // Identify the getter by its ignore-Power and flat-modifier
                // checks. The client no longer reads the player stat here.
                if loads_stat(&called.instructions, entity_keys[0])
                    && loads_stat(&called.instructions, entity_keys[2])
                    && loads_stat(&called.instructions, entity_keys[3])
                {
                    candidates.push(target);
                }
            }
            if !candidates.is_empty() {
                let target = unique(candidates, "PoE2 Power rarity getter is ambiguous")?;
                // Its small switch spans several adjacent Windows unwind fragments.
                if !inside(&image.text, target, 0x180) {
                    return Err(invalid("PoE2 Power rarity getter is outside client code"));
                }
                let (_, end) = image
                    .range(target + 0x17F)
                    .ok_or_else(|| invalid("PoE2 Power rarity getter is incomplete"))?;
                if end - target > MAX_FUNCTION_BYTES {
                    return Err(invalid("PoE2 Power rarity getter exceeds its read limit"));
                }
                let code = process.read_bytes(target, end - target)?;
                let weights = rarity(&decode(&code, target)?)?;
                let relations = process.read_bytes(matrix, MATRIX_SIZE)?;
                return Ok(Values {
                    weights,
                    minimum,
                    infinite,
                    relations,
                });
            }
        }
        if depth < MAX_DEPTH {
            for target in image.successors(&f) {
                queue.push_back((target, depth + 1));
            }
        }
    }
    Err(invalid("PoE2 Power client rules could not be discovered"))
}

#[cfg(test)]
mod tests;
