//! PoE2-local bounded component, vector and byte-reading primitives.
use std::io;

use crate::process::Process;

use super::offsets::{components::*, ENTITY_DETAILS_PTR};

pub(super) fn prioritized_offsets(
    center: usize,
    start: usize,
    end: usize,
    step: usize,
) -> Vec<usize> {
    let mut offsets = Vec::new();
    if center >= start && center <= end {
        offsets.push(center);
    }

    let mut distance = step;
    while center.saturating_sub(distance) >= start || center.saturating_add(distance) <= end {
        if let Some(lower) = center.checked_sub(distance) {
            if lower >= start && lower <= end {
                offsets.push(lower);
            }
        }
        if let Some(upper) = center.checked_add(distance) {
            if upper >= start && upper <= end {
                offsets.push(upper);
            }
        }
        distance = match distance.checked_add(step) {
            Some(next) => next,
            None => break,
        };
    }

    offsets
}

pub(super) fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

pub(super) fn valid_ptr(address: usize) -> bool {
    (0x1_0000..=0x0000_7FFF_FFFF_FFFF).contains(&address)
}

pub(super) fn u64_at(bytes: &[u8], offset: usize) -> u64 {
    u64::from_le_bytes(bytes[offset..offset + 8].try_into().expect("eight bytes"))
}

pub(super) fn u32_at(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().expect("four bytes"))
}

pub(super) fn i32_at(bytes: &[u8], offset: usize) -> i32 {
    u32_at(bytes, offset) as i32
}
pub(super) fn i16_at(bytes: &[u8], offset: usize) -> i16 {
    i16::from_le_bytes(bytes[offset..offset + 2].try_into().expect("two bytes"))
}
pub(super) fn f32_at(bytes: &[u8], offset: usize) -> f32 {
    f32::from_bits(u32_at(bytes, offset))
}

pub(super) fn read_utf16_z(
    process: &Process,
    address: usize,
    max_units: usize,
) -> io::Result<String> {
    let bytes = process.read_bytes(address, max_units.saturating_mul(2))?;
    let units = bytes
        .chunks_exact(2)
        .map(|p| u16::from_le_bytes([p[0], p[1]]))
        .collect::<Vec<_>>();
    let end = units
        .iter()
        .position(|&unit| unit == 0)
        .ok_or_else(|| invalid("PoE2 string is unterminated"))?;
    Ok(String::from_utf16_lossy(&units[..end]))
}

pub(super) fn vector_range(
    bytes: &[u8],
    stride: usize,
    limit: usize,
) -> io::Result<(usize, usize)> {
    let first = u64_at(bytes, 0) as usize;
    let last = u64_at(bytes, 8) as usize;
    if first == 0 && last == 0 {
        return Ok((0, 0));
    }
    let length = last
        .checked_sub(first)
        .ok_or_else(|| invalid("PoE2 vector is reversed"))?;
    if !valid_ptr(first) || !valid_ptr(last) || length % stride != 0 || length / stride > limit {
        return Err(invalid("PoE2 vector outside reader bounds"));
    }
    Ok((first, length))
}

pub(super) fn vector(
    process: &Process,
    address: usize,
    stride: usize,
    limit: usize,
) -> io::Result<Vec<u8>> {
    let header = process.read_exact::<16>(address)?;
    let (first, length) = vector_range(&header, stride, limit)?;
    let result = if length == 0 {
        Vec::new()
    } else {
        process.read_bytes(first, length)?
    };
    if process.read_exact::<16>(address)? != header {
        return Err(invalid("PoE2 vector changed during read"));
    }
    Ok(result)
}

pub(super) fn resolve_component(process: &Process, entity: usize, wanted: &str) -> Option<usize> {
    let details = process.read_u64(entity + ENTITY_DETAILS_PTR).ok()? as usize;
    if !valid_ptr(details) {
        return None;
    }
    let lookup = process.read_u64(details + LOOKUP).ok()? as usize;
    if !valid_ptr(lookup) {
        return None;
    }
    let list = process.read_exact::<16>(entity + LIST).ok()?;
    let (first, length) = vector_range(&list, 8, MAX_COUNT).ok()?;
    let entries = vector(process, lookup + NAMES, 16, MAX_COUNT).ok()?;
    for entry in entries.chunks_exact(16) {
        let name = u64_at(entry, 0) as usize;
        let index = u32_at(entry, 8) as usize;
        if index >= length / 8
            || !valid_ptr(name)
            || process.read_utf8_z(name, 32).ok().as_deref() != Some(wanted)
        {
            continue;
        }
        let address = process.read_u64(first + index * 8).ok()? as usize;
        if valid_ptr(address) {
            return Some(address);
        }
    }
    None
}

pub(super) fn component(process: &Process, entity: usize, name: &str) -> io::Result<usize> {
    let address = resolve_component(process, entity, name)
        .ok_or_else(|| invalid("PoE2 component is unavailable"))?;
    if process.read_u64(address + 8)? as usize != entity {
        return Err(invalid("PoE2 component owner changed"));
    }
    Ok(address)
}

/// Bounded traversal of PoE2's ordered counter containers. Values are decoded
/// by the owning reader, not interpreted by this structural helper.
pub(super) fn tree_records<const N: usize>(
    process: &Process,
    head: usize,
    limit: usize,
) -> io::Result<Vec<[u8; N]>> {
    use super::offsets::tree::*;
    if !valid_ptr(head) || process.read_exact::<1>(head + NIL)?[0] != 1 {
        return Err(invalid("PoE2 counter tree is unavailable"));
    }
    let root = process.read_u64(head + ROOT)? as usize;
    let mut pending = vec![root];
    let mut seen = std::collections::BTreeSet::new();
    let mut records = Vec::new();
    while let Some(node) = pending.pop() {
        if node == head {
            continue;
        }
        if !valid_ptr(node) || !seen.insert(node) || seen.len() > limit {
            return Err(invalid("PoE2 counter tree changed or exceeded its limit"));
        }
        let bytes = process.read_exact::<N>(node)?;
        if bytes[NIL] != 0 {
            return Err(invalid("PoE2 counter tree record is invalid"));
        }
        pending.extend([
            u64_at(&bytes, LEFT) as usize,
            u64_at(&bytes, RIGHT) as usize,
        ]);
        records.push(bytes);
    }
    if process.read_u64(head + ROOT)? as usize != root {
        return Err(invalid("PoE2 counter tree changed during read"));
    }
    Ok(records)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vector_ranges_distinguish_empty_from_malformed_and_bound_reads() {
        fn bounds(first: u64, last: u64) -> [u8; 16] {
            let mut data = [0; 16];
            data[..8].copy_from_slice(&first.to_le_bytes());
            data[8..].copy_from_slice(&last.to_le_bytes());
            data
        }
        assert_eq!(vector_range(&bounds(0, 0), 8, 4).unwrap(), (0, 0));
        assert_eq!(
            vector_range(&bounds(0x20000, 0x20020), 8, 4).unwrap(),
            (0x20000, 32)
        );
        for invalid in [
            bounds(0, 0x20000),
            bounds(0x20020, 0x20000),
            bounds(0x20000, 0x2000F),
            bounds(0x20000, 0x20028),
        ] {
            assert!(vector_range(&invalid, 8, 4).is_err());
        }
    }
}
