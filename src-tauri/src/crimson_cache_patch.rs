//! Import recorded pipeline recipes from the portable patch in the game folder.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use crimsonrun_core::model::Game;
use flate2::read::ZlibDecoder;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tempfile::NamedTempFile;

const FOLDER: &str = "crimson-graphics-cache";
const OLD_FOLDER: &str = "scarlett-graphics-cache";

pub(crate) fn patch_file(folder: &Path, file: &str) -> PathBuf {
    let current = folder.join(FOLDER).join(file);
    let previous = folder.join(OLD_FOLDER).join(file);
    if !current.is_file() && previous.is_file() { previous } else { current }
}
const SHADERS: &str = "known-shaders.bin";
const PIPELINES: &str = "known-pipelines.bin";
const EARLY: &str = "early-pipelines.txt";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    version: u32,
    title_sha256: String,
    recorded_pipelines: u32,
    shaders: FileSpec,
    pipelines: FileSpec,
    early: FileSpec,
}

#[derive(Deserialize)]
struct FileSpec {
    size: u64,
    sha256: String,
}

pub(crate) struct Import {
    source: PathBuf,
    target: PathBuf,
    manifest: Manifest,
}

pub(crate) fn pending(game: &Game) -> io::Result<Option<Import>> {
    let Some(cache) = crate::crimson::cache_dir(game) else { return Ok(None) };
    pending_at(
        patch_file(&game.install_dir, "manifest.json").parent()
            .expect("the cache patch has a directory").to_path_buf(),
        &game.install_dir.join("game_scarlett_master.exe"),
        cache.join("pipelines"),
    )
}

fn pending_at(source: PathBuf, title: &Path, target: PathBuf) -> io::Result<Option<Import>> {
    if has_records(&target.join(SHADERS)) && has_records(&target.join(PIPELINES)) {
        return Ok(None);
    }
    let input = match fs::read(source.join("manifest.json")) {
        Ok(input) => input,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let manifest: Manifest = serde_json::from_slice(&input).map_err(io::Error::other)?;
    if manifest.version != 1 || manifest.recorded_pipelines == 0 {
        return Err(invalid("Unknown graphics cache patch format."));
    }
    let (_, title_sha256) = copy_and_hash(&mut File::open(title)?, &mut io::sink())?;
    if title_sha256 != manifest.title_sha256 {
        return Err(invalid("The graphics cache patch belongs to a different game build."));
    }
    // An interrupted import can have published the shader journal first.
    // Resume only if the existing half is the same snapshot.
    for (file, expected) in [(SHADERS, &manifest.shaders), (PIPELINES, &manifest.pipelines)] {
        let path = target.join(file);
        if has_records(&path) && !file_matches(&path, expected)? {
            return Ok(None);
        }
    }
    Ok(Some(Import { source, target, manifest }))
}

pub(crate) fn installed_line(recipes: u32) -> String {
    format!("Graphics cache patch imported {recipes} recorded pipeline recipes.")
}

impl Import {
    pub(crate) fn run(self) -> io::Result<u32> {
        fs::create_dir_all(&self.target)?;
        let mut staged = Vec::new();
        // Publish shader containers ahead of the pipelines that refer to them.
        for (name, expected) in [
            (SHADERS, &self.manifest.shaders),
            (PIPELINES, &self.manifest.pipelines),
            (EARLY, &self.manifest.early),
        ] {
            let target = self.target.join(name);
            if has_records(&target) {
                if name != EARLY && !file_matches(&target, expected)? {
                    return Err(invalid("The local pipeline cache changed during import."));
                }
                continue;
            }
            let source = File::open(self.source.join(format!("{name}.zlib")))?;
            let limit = expected.size.checked_add(1).ok_or_else(|| invalid("Invalid patch size."))?;
            let mut input = ZlibDecoder::new(source).take(limit);
            let mut temporary = NamedTempFile::new_in(&self.target)?;
            let (size, checksum) = copy_and_hash(&mut input, &mut temporary)?;
            if size != expected.size || checksum != expected.sha256 {
                return Err(invalid(format!("Graphics cache patch checksum differs for {name}.")));
            }
            temporary.as_file().sync_all()?;
            staged.push((name, target, temporary, expected));
        }

        for (name, target, temporary, expected) in staged {
            match fs::metadata(&target) {
                Ok(meta) if meta.is_file() && meta.len() == 0 => {
                    temporary.persist(&target).map_err(|error| error.error)?;
                }
                Ok(_) => {
                    if name != EARLY && !file_matches(&target, expected)? {
                        return Err(invalid("The local pipeline cache changed during import."));
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    match temporary.persist_noclobber(&target) {
                        Ok(_) => {}
                        Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists
                            && (name == EARLY || file_matches(&target, expected)?) => {}
                        Err(error) => return Err(error.error),
                    }
                }
                Err(error) => return Err(error),
            }
        }
        Ok(self.manifest.recorded_pipelines)
    }
}

fn has_records(path: &Path) -> bool {
    path.metadata().is_ok_and(|file| file.is_file() && file.len() > 0)
}

fn file_matches(path: &Path, expected: &FileSpec) -> io::Result<bool> {
    let file = File::open(path)?;
    if file.metadata()?.len() != expected.size {
        return Ok(false);
    }
    let (_, checksum) = copy_and_hash(&mut io::BufReader::new(file), &mut io::sink())?;
    Ok(checksum == expected.sha256)
}

fn copy_and_hash(input: &mut impl Read, output: &mut impl Write) -> io::Result<(u64, String)> {
    let mut buffer = [0; 64 * 1024];
    let mut digest = Sha256::new();
    let mut size = 0;
    loop {
        let count = input.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        let block = &buffer[..count];
        digest.update(block);
        output.write_all(block)?;
        size += count as u64;
    }
    let checksum = digest.finalize().iter().map(|byte| format!("{byte:02x}")).collect();
    Ok((size, checksum))
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{Compression, write::ZlibEncoder};
    use serde_json::json;

    fn fixture(parent: &Path) -> (PathBuf, PathBuf, PathBuf) {
        let source = parent.join(FOLDER);
        let target = parent.join("cache").join("pipelines");
        let title = parent.join("game_scarlett_master.exe");
        fs::create_dir_all(&source).unwrap();
        fs::write(&title, b"matching title").unwrap();
        let (_, title_sha256) = copy_and_hash(&mut File::open(&title).unwrap(), &mut io::sink()).unwrap();
        let record = |name: &str, bytes: &[u8]| {
            let mut packed = ZlibEncoder::new(Vec::new(), Compression::fast());
            packed.write_all(bytes).unwrap();
            fs::write(source.join(format!("{name}.zlib")), packed.finish().unwrap()).unwrap();
            let mut input = bytes;
            let (size, sha256) = copy_and_hash(&mut input, &mut io::sink()).unwrap();
            json!({ "size": size, "sha256": sha256 })
        };
        let manifest = json!({
            "version": 1,
            "titleSha256": title_sha256,
            "recordedPipelines": 2,
            "shaders": record(SHADERS, b"shader containers"),
            "pipelines": record(PIPELINES, b"pipeline records"),
            "early": record(EARLY, b"early list"),
        });
        fs::write(source.join("manifest.json"), manifest.to_string()).unwrap();
        (source, title, target)
    }

    #[test]
    fn imports_a_clean_machine_and_preserves_the_locally_warmed_records() {
        let directory = tempfile::tempdir().unwrap();
        let (source, title, target) = fixture(directory.path());
        let get = || pending_at(source.clone(), &title, target.clone()).unwrap();
        assert_eq!(get().unwrap().run().unwrap(), 2);
        assert_eq!(fs::read(target.join(SHADERS)).unwrap(), b"shader containers");
        assert_eq!(fs::read(target.join(PIPELINES)).unwrap(), b"pipeline records");
        assert_eq!(fs::read(target.join(EARLY)).unwrap(), b"early list");
        assert!(!target.join("warm-done.txt").exists());

        fs::write(target.join("warm-done.txt"), b"this adapter").unwrap();
        fs::write(target.join(PIPELINES), b"local recipes").unwrap();
        assert!(get().is_none());
        assert_eq!(fs::read(target.join(PIPELINES)).unwrap(), b"local recipes");
        assert_eq!(fs::read(target.join("warm-done.txt")).unwrap(), b"this adapter");
    }

    #[test]
    fn a_damaged_payload_cannot_publish_part_of_the_recipe_pair() {
        let directory = tempfile::tempdir().unwrap();
        let (source, title, target) = fixture(directory.path());
        fs::write(source.join(format!("{PIPELINES}.zlib")), b"damaged").unwrap();
        let import = pending_at(source, &title, target.clone()).unwrap().unwrap();
        assert!(import.run().is_err());
        assert!(!target.join(PIPELINES).exists());
        assert!(!target.join(SHADERS).exists());
    }

    #[test]
    fn imports_the_recorded_patch_into_an_empty_cache_when_supplied() {
        let Some(game) = std::env::var_os("CRIMSONRUN_CACHE_PATCH_TEST_GAME") else { return };
        let game = PathBuf::from(game);
        let temp = tempfile::tempdir().unwrap();
        let target = temp.path().join("pipelines");
        let source = game.join(FOLDER);
        let saved = fs::read(source.join("manifest.json")).unwrap();
        let expected: Manifest = serde_json::from_slice(&saved).unwrap();
        let title = game.join("game_scarlett_master.exe");
        let import = pending_at(source.clone(), &title, target.clone()).unwrap().unwrap();
        assert_eq!(import.run().unwrap(), expected.recorded_pipelines);
        assert!(file_matches(&target.join(SHADERS), &expected.shaders).unwrap());
        assert!(file_matches(&target.join(PIPELINES), &expected.pipelines).unwrap());
        assert!(pending_at(source, &title, target).unwrap().is_none());
    }
}
