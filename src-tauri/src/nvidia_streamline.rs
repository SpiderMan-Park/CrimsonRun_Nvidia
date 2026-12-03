//! NVIDIA Streamline 2.14.16 with its three Microsoft x64 app-local runtime libraries.

use std::fs;
use std::io::{Read, Write};
use std::path::Path;

use flate2::read::DeflateDecoder;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tempfile::NamedTempFile;

const MARKER: &str = ".crimsonrun-installing";
#[cfg(crimson_embedded_streamline)]
const PAYLOAD: &[u8] = include_bytes!("../assets/nvidia-streamline-2.14.16.bin");
#[cfg(not(crimson_embedded_streamline))]
const PAYLOAD: &[u8] = &[];

#[cfg(crimson_embedded_streamline)]
const VC: &[u8] = include_bytes!("../assets/vc-runtime.bin");
#[cfg(not(crimson_embedded_streamline))]
const VC: &[u8] = &[];

#[derive(Deserialize)]
struct Dll<'a> {
    name: &'a str,
    size: usize,
    sha256: &'a str,
}

fn manifest() -> Vec<Dll<'static>> {
    let mut files: Vec<Dll<'static>> = serde_json::from_str(include_str!("../assets/nvidia-streamline-2.14.16.json"))
        .expect("built-in Streamline manifest");
    let vc: [Dll<'static>; 3] =
        serde_json::from_str(include_str!("../assets/vc-runtime.json")).expect("built-in Microsoft runtime manifest");
    files.extend(vc);
    files
}

pub fn embedded() -> bool {
    !PAYLOAD.is_empty() && !VC.is_empty()
}

fn valid_dll(directory: &Path, dll: &Dll<'_>) -> bool {
    let path = directory.join(dll.name);
    if !path
        .symlink_metadata()
        .is_ok_and(|m| m.is_file() && m.len() == dll.size as u64)
    {
        return false;
    }
    fs::read(&path).is_ok_and(|bytes| {
        let hash: String = Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect();
        hash == dll.sha256
    })
}

pub fn missing(directory: &Path) -> Vec<&'static str> {
    let interrupted = directory.join(MARKER).exists();
    manifest()
        .into_iter()
        .filter(|dll| interrupted || !valid_dll(directory, dll))
        .map(|dll| dll.name)
        .collect()
}

pub fn install(directory: &Path) -> Result<(), String> {
    let mut files = unpack()?;
    files.push((
        "license.txt",
        include_bytes!("../assets/nvidia-streamline-license.txt").to_vec(),
    ));
    files.push(("nvngx_dlss.license.txt", include_bytes!("../assets/nvngx_dlss.license.txt").to_vec()));
    publish(directory, files)?;
    if !missing(directory).is_empty() {
        return Err("The installed NVIDIA components could not be verified.".into());
    }
    Ok(())
}

fn unpack() -> Result<Vec<(&'static str, Vec<u8>)>, String> {
    if !embedded() {
        return Err("This build has no embedded NVIDIA components.".into());
    }
    let combined = [PAYLOAD, VC].concat();
    let mut payload = &combined[..];
    let mut files = Vec::new();
    for dll in manifest() {
        let invalid = || format!("Could not verify NVIDIA component {}.", dll.name);
        let (size, body) = payload.split_at_checked(4).ok_or_else(invalid)?;
        let length = u32::from_le_bytes(size.try_into().expect("four-byte length")) as usize;
        let (encoded, rest) = body.split_at_checked(length).ok_or_else(invalid)?;
        let mut decoded = Vec::with_capacity(dll.size);
        DeflateDecoder::new(encoded)
            .take(dll.size as u64 + 1)
            .read_to_end(&mut decoded)
            .map_err(|_| invalid())?;
        let digest: String = Sha256::digest(&decoded)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        if decoded.len() != dll.size || digest != dll.sha256 {
            return Err(invalid());
        }
        files.push((dll.name, decoded));
        payload = rest;
    }
    if !payload.is_empty() {
        return Err("The built-in NVIDIA components could not be verified.".into());
    }
    Ok(files)
}

fn publish(directory: &Path, files: Vec<(&str, Vec<u8>)>) -> Result<(), String> {
    fs::create_dir_all(directory).map_err(|e| e.to_string())?;
    let mut pending = Vec::new();
    for (name, bytes) in files {
        let mut temporary = NamedTempFile::new_in(directory).map_err(|e| e.to_string())?;
        temporary.write_all(&bytes).map_err(|e| e.to_string())?;
        pending.push((temporary, directory.join(name)));
    }
    let marker = directory.join(MARKER);
    fs::write(&marker, b"Streamline 2.14.16\n").map_err(|e| e.to_string())?;
    for (temporary, target) in pending {
        temporary.persist(target).map_err(|e| e.to_string())?;
    }
    fs::remove_file(marker).map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(all(test, crimson_embedded_streamline))]
mod tests {
    use super::*;

    #[test]
    fn restores_the_app_local_vc_runtime_without_system_installation() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        install(root).unwrap();
        for name in ["msvcp140.dll", "vcruntime140.dll", "vcruntime140_1.dll"] {
            fs::remove_file(root.join(name)).unwrap();
        }
        assert_eq!(missing(root).len(), 3);
        install(root).unwrap();
        assert!(missing(root).is_empty());
    }

    #[test]
    fn rejects_a_modified_library_of_identical_size() {
        let dir = tempfile::tempdir().unwrap();
        install(dir.path()).unwrap();
        let file = dir.path().join("sl.pcl.dll");
        let mut data = fs::read(&file).unwrap();
        data[128] ^= 1;
        fs::write(&file, data).unwrap();
        assert_eq!(missing(dir.path()), ["sl.pcl.dll"]);
        install(dir.path()).unwrap();
        assert!(missing(dir.path()).is_empty());
    }

    #[test]
    fn installs_the_verified_embedded_runtime() {
        let directory = tempfile::tempdir().unwrap();
        assert_eq!(missing(directory.path()).len(), manifest().len());
        install(directory.path()).unwrap();
        assert!(directory.path().join("nvngx_dlss.license.txt").is_file());
        assert!(missing(directory.path()).is_empty());
        for dll in manifest() {
            let file = fs::read(directory.path().join(dll.name)).unwrap();
            let digest: String = Sha256::digest(file).iter().map(|byte| format!("{byte:02x}")).collect();
            assert_eq!(digest, dll.sha256, "{}", dll.name);
        }
    }
}
