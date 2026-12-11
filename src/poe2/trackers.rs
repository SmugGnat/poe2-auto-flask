//! Process-local tracker identities learned from verified live skill records.
use std::{io, sync::OnceLock};

use crate::process::Process;

use super::{
    memory::{invalid, u64_at, valid_ptr, vector},
    offsets::trackers::*,
    Probe,
};

const MAX_TRACKERS: usize = 256;

#[derive(Clone, Copy)]
pub(super) enum Kind {
    Combo,
    Ammo,
    Glory,
}

#[derive(Debug, Default)]
pub(super) struct Trackers {
    combo: OnceLock<Identity>,
    ammo: OnceLock<Identity>,
    glory: OnceLock<Identity>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Identity {
    vtable: usize,
    kind: [u8; 2],
}

fn identity(
    header: &[u8; OWNER + 8],
    link_kind: &[u8],
    player: usize,
    module: std::ops::Range<usize>,
) -> io::Result<Identity> {
    let vtable = u64_at(header, 0) as usize;
    if u64_at(header, OWNER) as usize != player
        || header[KIND..KIND + 2] != *link_kind
        || !module.contains(&vtable)
    {
        return Err(invalid("PoE2 tracker ownership or type is invalid"));
    }
    Ok(Identity {
        vtable,
        kind: [header[KIND], header[KIND + 1]],
    })
}

pub(super) struct Selection {
    pub address: Option<usize>,
    links: Vec<u8>,
    identity: Option<[u8; OWNER + 8]>,
}

impl Selection {
    pub(super) fn verify(&self, process: &Process, player: usize) -> io::Result<()> {
        if vector(process, player + PLAYER_TRACKERS, LINK_STRIDE, MAX_TRACKERS)? != self.links
            || self
                .address
                .zip(self.identity)
                .is_some_and(|(address, expected)| {
                    process
                        .read_exact::<{ OWNER + 8 }>(address)
                        .map_or(true, |header| header != expected)
                })
        {
            return Err(invalid("PoE2 player tracker changed during read"));
        }
        Ok(())
    }
}

impl Trackers {
    fn cell(&self, kind: Kind) -> &OnceLock<Identity> {
        match kind {
            Kind::Combo => &self.combo,
            Kind::Ammo => &self.ammo,
            Kind::Glory => &self.glory,
        }
    }

    pub(super) fn known(&self, kind: Kind) -> bool {
        self.cell(kind).get().is_some()
    }

    pub(super) fn select(
        &self,
        process: &Process,
        probe: &Probe,
        kind: Kind,
        mut identifies: impl FnMut(usize) -> io::Result<bool>,
    ) -> io::Result<Selection> {
        let cell = self.cell(kind);
        let known = cell.get().copied();
        let links = vector(
            process,
            probe.local_player + PLAYER_TRACKERS,
            LINK_STRIDE,
            MAX_TRACKERS,
        )?;
        let mut selected = None;
        for row in links.chunks_exact(LINK_STRIDE) {
            if known.is_some_and(|known| known.kind != row[..2]) {
                continue;
            }
            let address = u64_at(row, 8) as usize;
            if !valid_ptr(address) {
                return Err(invalid("PoE2 tracker link is invalid"));
            }
            let header = process.read_exact::<{ OWNER + 8 }>(address)?;
            if header[FLAGS] & 1 != 0 {
                continue;
            }
            let module = process.main_module();
            let found = identity(
                &header,
                &row[..2],
                probe.local_player,
                module.base_address..module.base_address + module.size as usize,
            )?;
            if known.is_some_and(|known| known != found) {
                return Err(invalid("PoE2 tracker type changed"));
            }
            if known.is_none() && !identifies(address).unwrap_or(false) {
                continue;
            }
            if selected.replace((address, header, found)).is_some() {
                return Err(invalid("PoE2 tracker identity is ambiguous"));
            }
        }
        if selected.is_none() && known.is_none() {
            return Err(invalid("PoE2 tracker has no identifiable skill records"));
        }
        let selection = Selection {
            address: selected.map(|s| s.0),
            identity: selected.map(|s| s.1),
            links,
        };
        selection.verify(process, probe.local_player)?;
        if let Some((_, _, found)) = selected {
            if cell.get().is_some_and(|&existing| existing != found) {
                return Err(invalid("PoE2 tracker type changed"));
            }
            let _ = cell.set(found);
        }
        Ok(selection)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tracker_identity_requires_matching_owner_type_and_module() {
        let mut header = [0; OWNER + 8];
        header[..8].copy_from_slice(&0x1800u64.to_le_bytes());
        header[OWNER..OWNER + 8].copy_from_slice(&0x9000u64.to_le_bytes());
        header[KIND..KIND + 2].copy_from_slice(&[7, 23]);
        let found = identity(&header, &[7, 23], 0x9000, 0x1000..0x2000).unwrap();
        assert_eq!(found.kind, [7, 23]);
        assert!(identity(&header, &[7, 23], 0x8000, 0x1000..0x2000).is_err());
        assert!(identity(&header, &[7, 22], 0x9000, 0x1000..0x2000).is_err());
        assert!(identity(&header, &[7, 23], 0x9000, 0x2000..0x3000).is_err());
    }
}
