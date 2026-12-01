//! Builds Crimson's existing local keyboard overlay from the matching original game files.

use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;

use serde::Deserialize;
use sha2::{Digest, Sha256};
use tempfile::NamedTempFile;

const FOLDER: &str = "crimson-pc-action-prompts";
const OLD_FOLDER: &str = "scarlett-pc-action-prompts";
#[cfg(crimson_embedded_prompts)]
const DATA_DELTA: &[u8] = include_bytes!("../assets/crimson-prompts/data.rpf.xor");
#[cfg(not(crimson_embedded_prompts))]
const DATA_DELTA: &[u8] = &[];
#[cfg(crimson_embedded_prompts)]
const PREVIEW_DELTA: &[u8] = include_bytes!("../assets/crimson-prompts/platform.ttpf.xor");
#[cfg(not(crimson_embedded_prompts))]
const PREVIEW_DELTA: &[u8] = &[];

const SOURCES: [(&str, &str, &[u8]); 2] = [
    ("data.rpf", "data.rpf", DATA_DELTA),
    (
        "data/ttdb/ui/platform.ttpf",
        "platform.ttpf",
        PREVIEW_DELTA,
    ),
];

#[derive(Deserialize)]
struct Manifest {
    title_sha256: String,
    overlays: [Overlay; 2],
}

#[derive(Deserialize)]
struct Overlay {
    size: u64,
    base_sha256: String,
    installed_sha256: String,
}

fn manifest() -> Manifest {
    serde_json::from_str(include_str!("../assets/crimson-prompts/manifest.json"))
        .expect("built-in PC prompts manifest")
}

fn present(path: &Path, size: u64) -> bool {
    path.metadata().is_ok_and(|item| item.is_file() && item.len() == size)
}

pub fn installed(folder: &Path) -> bool {
    let manifest = manifest();
    [FOLDER, OLD_FOLDER].into_iter().any(|name| {
        let directory = folder.join(name);
        SOURCES.iter().zip(&manifest.overlays)
            .all(|((_, output, _), overlay)| present(&directory.join(output), overlay.size))
    })
}

/// An existing, complete local overlay is also supported by Crimson.
pub fn prepare(folder: &Path) -> Result<bool, String> {
    if installed(folder) {
        return Ok(true);
    }
    if DATA_DELTA.is_empty() || PREVIEW_DELTA.is_empty() {
        return Ok(false);
    }
    let manifest = manifest();
    if !matches_hash(&folder.join("game_scarlett_master.exe"), &manifest.title_sha256) {
        return Ok(false);
    }

    let directory = folder.join(FOLDER);
    let files = SOURCES.iter().zip(manifest.overlays.iter());
    for ((source, output, _), expected) in files.clone() {
        if !present(&directory.join(output), expected.size)
            && (!present(&folder.join(source), expected.size)
                || !matches_hash(&folder.join(source), &expected.base_sha256))
        {
            return Ok(false);
        }
    }

    fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
    let mut pending = Vec::new();
    for ((source, output, delta), expected) in files {
        let output = directory.join(output);
        if present(&output, expected.size) {
            continue;
        }
        let mut temporary = NamedTempFile::new_in(&directory).map_err(|error| error.to_string())?;
        let mut original = File::open(folder.join(source)).map_err(|error| error.to_string())?;
        io::copy(&mut original, temporary.as_file_mut()).map_err(|error| error.to_string())?;
        apply_delta(temporary.as_file_mut(), expected.size, delta).map_err(|error| error.to_string())?;
        temporary.as_file().sync_all().map_err(|error| error.to_string())?;
        if !matches_hash(temporary.path(), &expected.installed_sha256) {
            return Err("The built-in PC prompts could not be verified.".into());
        }
        pending.push((temporary, output));
    }

    for (temporary, output) in pending {
        temporary.persist(output).map_err(|error| error.to_string())?;
    }
    Ok(true)
}

fn apply_delta(file: &mut File, size: u64, mut delta: &[u8]) -> io::Result<()> {
    let invalid = || io::Error::new(io::ErrorKind::InvalidData, "Invalid built-in PC prompts delta");
    let mut previous_end = 0;
    while !delta.is_empty() {
        let (header, payload) = delta.split_at_checked(12).ok_or_else(invalid)?;
        let offset = u64::from_le_bytes(header[..8].try_into().expect("u64 header"));
        let length = u32::from_le_bytes(header[8..].try_into().expect("u32 header")) as usize;
        let end = offset.checked_add(length as u64).ok_or_else(invalid)?;
        if length == 0 || length > 64 * 1024 || offset < previous_end || end > size {
            return Err(invalid());
        }
        let (changes, rest) = payload.split_at_checked(length).ok_or_else(invalid)?;
        let mut data = vec![0; length];
        file.seek(SeekFrom::Start(offset))?;
        file.read_exact(&mut data)?;
        for (byte, diff) in data.iter_mut().zip(changes) {
            *byte ^= diff;
        }
        file.seek(SeekFrom::Start(offset))?;
        file.write_all(&data)?;
        previous_end = end;
        delta = rest;
    }
    Ok(())
}

fn matches_hash(path: &Path, expected: &str) -> bool {
    let Ok(mut file) = File::open(path) else { return false };
    let mut digest = Sha256::new();
    let mut buffer = [0; 64 * 1024];
    loop {
        match file.read(&mut buffer) {
            Ok(0) => break,
            Ok(size) => digest.update(&buffer[..size]),
            Err(_) => return false,
        }
    }
    let hex: String = digest.finalize().iter().map(|byte| format!("{byte:02x}")).collect();
    hex == expected
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn applies_sparse_prompt_changes_at_the_expected_offsets() {
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(b"abcd").unwrap();
        let mut delta = Vec::new();
        delta.extend_from_slice(&1_u64.to_le_bytes());
        delta.extend_from_slice(&2_u32.to_le_bytes());
        delta.extend_from_slice(&[b'b' ^ b'X', b'c' ^ b'Y']);
        apply_delta(&mut file, 4, &delta).unwrap();
        file.rewind().unwrap();
        let mut installed = String::new();
        file.read_to_string(&mut installed).unwrap();
        assert_eq!(installed, "aXYd");
        assert!(apply_delta(&mut file, 2, &delta).is_err());
    }
}
