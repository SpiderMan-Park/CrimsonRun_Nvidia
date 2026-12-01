//! Import a readable ASAV slot into the existing Xbox save provider.
//! Container layout and checksums follow ScarlettPort's PS5 importer.

use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use super::{Source, commit, container_dir};

const FILE_HEADER: usize = 0x170;
const SLOT_HEADER: usize = 0x128;

fn checksum(bytes: &[u8], seed: u32) -> u32 {
    let mut h = seed;
    for &byte in bytes {
        h = h.wrapping_add(byte as i8 as i32 as u32);
        h = h.wrapping_add(h << 10);
        h ^= h >> 6;
    }
    h = h.wrapping_add(h << 3);
    h ^= h >> 11;
    h.wrapping_mul(0x8001)
}

fn header_checksum(header: &[u8; SLOT_HEADER]) -> u32 {
    [
        (0x10, 8),
        (0x24, 0x100),
        (0x18, 4),
        (0x1c, 4),
        (0x20, 4),
        (8, 4),
    ]
    .into_iter()
    .fold(0, |seed, (at, len)| checksum(&header[at..at + len], seed))
}

fn check(data: &[u8]) -> io::Result<()> {
    let valid = data.len() >= FILE_HEADER
        && &data[..4] == b"ASAV"
        && data[8..12] == 1u32.to_le_bytes()
        && u32::from_le_bytes(data[0x168..0x16c].try_into().unwrap()) as usize == data.len();
    if valid {
        Ok(())
    } else {
        Err(io::Error::new(
            ErrorKind::InvalidData,
            "expected a complete, readable ASAV save slot",
        ))
    }
}

fn make_slot(data: &mut [u8], slot: u32, name: &str) -> [u8; SLOT_HEADER] {
    data[0x128..0x130].copy_from_slice(name.as_bytes());
    data[0x15c..0x160].copy_from_slice(&slot.to_le_bytes());
    let mut header = [0; SLOT_HEADER];
    header[..4].copy_from_slice(&6u32.to_le_bytes());
    header[4..8].copy_from_slice(&(data.len() as u32).to_le_bytes());
    header[8..12].copy_from_slice(&checksum(data, 0).to_le_bytes());
    header[0x10..0x18].copy_from_slice(&data[0x20..0x28]);
    header[0x18..0x1c].copy_from_slice(&data[0x154..0x158]);
    header[0x1c..0x24].copy_from_slice(&data[0x18..0x20]);
    header[0x24..0x124].copy_from_slice(&data[0x28..0x128]);
    let check = header_checksum(&header);
    header[12..16].copy_from_slice(&check.to_le_bytes());
    header
}

fn directories(path: &Path) -> impl Iterator<Item = PathBuf> + use<> {
    fs::read_dir(path)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|ty| ty.is_dir()))
        .map(|entry| entry.path())
}

/// Uses the most recently written existing provider for this title and
/// publishes a new manual slot without changing or replacing any other slot.
pub fn import(file: &Path, saves: &Path) -> io::Result<String> {
    let mut data = fs::read(file)?;
    check(&data)?;
    let provider = directories(saves)
        .flat_map(|user| directories(&user))
        .filter_map(|root| {
            let last = directories(&root)
                .filter_map(|p| p.metadata().ok()?.modified().ok())
                .max()?;
            Some((last, root))
        })
        .max()
        .map(|(_, root)| root)
        .ok_or_else(|| {
            io::Error::new(
                ErrorKind::NotFound,
                "this title has no existing local save provider",
            )
        })?;
    let (slot, name, path) = (0..15)
        .find_map(|slot| {
            let name = format!("SARC{slot:04}");
            let path = container_dir(&provider, &name);
            (!path.exists()).then_some((slot, name, path))
        })
        .ok_or_else(|| {
            io::Error::new(
                ErrorKind::AlreadyExists,
                "there is no free manual save slot",
            )
        })?;
    let header = make_slot(&mut data, slot, &name);
    let staged = tempfile::Builder::new()
        .prefix(".crimson-import-")
        .tempdir_in(&provider)?;
    commit(
        staged.path(),
        1,
        &name,
        &name,
        &[
            ("Save Game Data", Source::Data(&data)),
            ("Save Game Header", Source::Data(&header)),
        ],
    )?;
    if path.exists() {
        return Err(io::Error::new(
            ErrorKind::AlreadyExists,
            "the selected slot became occupied",
        ));
    }
    fs::rename(staged.path(), path)?;
    Ok(name)
}

#[cfg(test)]
#[test]
fn imports_a_complete_save_into_a_fresh_manual_slot() {
    let tmp = tempfile::tempdir().unwrap();
    let saves = tmp.path().join("saves");
    let provider = saves.join("user").join("config");
    let occupied = container_dir(&provider, "SARC0000");
    fs::create_dir_all(&occupied).unwrap();
    let data_path = tmp.path().join("ASAV");
    let mut data = [0; FILE_HEADER];
    data[..4].copy_from_slice(b"ASAV");
    data[8..12].copy_from_slice(&1u32.to_le_bytes());
    data[0x168..0x16c].copy_from_slice(&(FILE_HEADER as u32).to_le_bytes());
    fs::write(&data_path, data).unwrap();
    assert_eq!(import(&data_path, &saves).unwrap(), "SARC0001");
    assert_eq!(fs::read_dir(&occupied).unwrap().count(), 0);
    let committed = container_dir(&provider, "SARC0001").join("v1");
    let written = fs::read(committed.join("0")).unwrap();
    let header: [u8; SLOT_HEADER] = fs::read(committed.join("1")).unwrap().try_into().unwrap();
    assert_eq!(&written[0x128..0x130], b"SARC0001");
    assert_eq!(&header[8..12], &checksum(&written, 0).to_le_bytes());
    assert_eq!(&header[12..16], &header_checksum(&header).to_le_bytes());
}
