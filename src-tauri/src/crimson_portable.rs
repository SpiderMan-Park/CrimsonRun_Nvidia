//! Self-contained Windows launcher files from the verified Crimson build.

use std::io::{self, Read, Write};
use std::path::Path;

use flate2::read::DeflateDecoder;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tempfile::NamedTempFile;

pub const ENGINE_NAME: &str = "Crimson.exe";
pub const ENGINE_NAMES: &[&str] = &[ENGINE_NAME, "Scarlett.exe", "Scarlett-RTX5060.exe"];

pub fn uses_legacy_name(path: &Path) -> bool {
    path.file_name().and_then(|name| name.to_str()).is_some_and(|name| {
        ENGINE_NAMES[1..].iter().any(|legacy| name.eq_ignore_ascii_case(legacy))
    })
}
const BINDINGS_NAME: &str = "bindings.ini";
#[cfg(crimson_embedded_engine)]
const ENGINE: &[u8] = include_bytes!("../assets/crimson-portable/engine.deflate");
#[cfg(not(crimson_embedded_engine))]
const ENGINE: &[u8] = &[];

pub fn has_embedded_engine() -> bool {
    !ENGINE.is_empty()
}
const BINDINGS: &[u8] = include_bytes!("../assets/crimson-portable/bindings.ini");

#[derive(Deserialize)]
struct FileSpec {
    size: usize,
    sha256: String,
}

#[derive(Deserialize)]
struct Manifest {
    engine: FileSpec,
    legacy_engine: FileSpec,
    #[serde(default)]
    previous_engines: Vec<FileSpec>,
    bindings: FileSpec,
}

fn manifest() -> Manifest {
    serde_json::from_str(include_str!("../assets/crimson-portable/manifest.json"))
        .expect("built-in Crimson manifest")
}

fn verified(data: &[u8], spec: &FileSpec) -> bool {
    data.len() == spec.size
        && Sha256::digest(data)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
            == spec.sha256
}

pub fn is_bundled_legacy_engine(path: &Path) -> bool {
    let files = manifest();
    has_spec(path, &files.legacy_engine) || files.previous_engines.iter().any(|old| has_spec(path, old))
}

#[cfg(all(test, crimson_embedded_engine))]
pub fn is_bundled_engine(path: &Path) -> bool {
    has_spec(path, &manifest().engine)
}

/// The earlier executors in this manifest use the same bindings catalogue.
pub(crate) fn planned_engine_hash(path: &Path) -> Option<String> {
    let files = manifest();
    let size = path.metadata().ok()?.len();
    let mut candidates = std::iter::once(&files.engine).chain(&files.previous_engines)
        .filter(|spec| spec.size as u64 == size);
    if candidates.clone().next().is_none() {
        return None;
    }
    let digest: String = Sha256::digest(std::fs::read(path).ok()?)
        .iter().map(|byte| format!("{byte:02x}")).collect();
    candidates.any(|spec| spec.sha256 == digest).then(|| {
        // A recognized earlier image will be replaced by the verified payload at launch.
        if has_embedded_engine() { files.engine.sha256 } else { digest }
    })
}

fn has_spec(path: &Path, spec: &FileSpec) -> bool {
    if !path.metadata().is_ok_and(|metadata| metadata.len() == spec.size as u64) {
        return false;
    }
    std::fs::read(path).is_ok_and(|bytes| verified(&bytes, spec))
}

fn engine_bytes(spec: &FileSpec) -> Result<Vec<u8>, String> {
    if !has_embedded_engine() {
        return Err("This build has no embedded engine. Place Crimson.exe in the game folder.".into());
    }
    let invalid = "The built-in Crimson executable could not be verified.";
    let mut bytes = Vec::with_capacity(spec.size);
    DeflateDecoder::new(ENGINE)
        .take(spec.size as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| invalid)?;
    if !verified(&bytes, spec) {
        return Err(invalid.into());
    }
    Ok(bytes)
}

pub fn install_engine(path: &Path) -> Result<(), String> {
    let bytes = engine_bytes(&manifest().engine)?;
    publish(path, &bytes).map_err(|error| format!("{} · {error}", path.display()))
}

/// Refresh an earlier CrimsonRun payload when starting from an existing game folder.
pub fn prepare_engine(path: &Path) -> Result<bool, String> {
    let files = manifest();
    if has_spec(path, &files.engine) {
        return Ok(true);
    }
    if !has_embedded_engine() || !files.previous_engines.iter().any(|old| has_spec(path, old)) {
        return Ok(false);
    }
    let bytes = engine_bytes(&files.engine)?;
    let write = || -> io::Result<()> {
        let mut temporary = NamedTempFile::new_in(path.parent().expect("a file in the game directory"))?;
        temporary.write_all(&bytes)?;
        temporary.as_file().sync_all()?;
        temporary.persist(path).map_err(|error| error.error)?;
        Ok(())
    };
    write().map_err(|error| format!("{} · {error}", path.display()))?;
    Ok(true)
}

pub fn ensure_bindings(folder: &Path) -> Result<(), String> {
    let path = folder.join(BINDINGS_NAME);
    if path.is_file() {
        return Ok(());
    }
    if !verified(BINDINGS, &manifest().bindings) {
        return Err("The built-in keyboard bindings could not be verified.".into());
    }
    publish(&path, BINDINGS).map_err(|error| format!("{} · {error}", path.display()))
}

pub(crate) fn publish(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut temporary = NamedTempFile::new_in(path.parent().expect("a file in the game directory"))?;
    temporary.write_all(bytes)?;
    match temporary.persist_noclobber(path) {
        Ok(_) => Ok(()),
        Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists && path.is_file() => Ok(()),
        Err(error) => Err(error.error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_earlier_bundled_executor_is_upgraded() {
        let directory = tempfile::tempdir().unwrap();
        let executable = directory.path().join(ENGINE_NAME);
        std::fs::write(&executable, b"another engine").unwrap();
        assert!(!prepare_engine(&executable).unwrap());
        assert_eq!(std::fs::read(&executable).unwrap(), b"another engine");

        #[cfg(crimson_embedded_engine)]
        if let Some(previous) = std::env::var_os("CRIMSONRUN_PREVIOUS_ENGINE_TEST") {
            std::fs::copy(previous, &executable).unwrap();
            assert!(!is_bundled_engine(&executable));
            assert!(prepare_engine(&executable).unwrap());
            assert!(is_bundled_engine(&executable));
        }
    }
}
