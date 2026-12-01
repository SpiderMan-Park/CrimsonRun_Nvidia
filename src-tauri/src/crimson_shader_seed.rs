//! The portable executable can carry a verified cache of translated DXIL.

use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use crimsonrun_core::model::Game;
use flate2::read::ZlibDecoder;
use sha2::{Digest, Sha256};

const FOOTER_MAGIC: &[u8; 8] = b"CRSEED1\n";
const FOOTER_BYTES: usize = 56;
const PAYLOAD_MAGIC: &[u8; 8] = b"CRDXIL2\n";
const MAX_ENTRY_SIZE: usize = 16 * 1024 * 1024;

struct Seed {
    file: File,
    offset: u64,
    compressed_size: u64,
    archive_size: u64,
    checksum: [u8; 32],
}

pub(crate) struct Install {
    seed: Seed,
    root: PathBuf,
    marker: PathBuf,
}

#[derive(Debug)]
pub(crate) struct Installed {
    pub(crate) entries: u32,
    pub(crate) written: u32,
}

pub(crate) fn pending(game: &Game, adapter: Option<&str>) -> io::Result<Option<Install>> {
    if !adapter.is_some_and(|name| name.to_ascii_lowercase().contains("nvidia")) {
        return Ok(None);
    }
    let seed = match Seed::open(&std::env::current_exe()?)? {
        Some(seed) => Some(seed),
        None => {
            let patch = crate::crimson_cache_patch::patch_file(&game.install_dir, "shaders.seed");
            match Seed::open(&patch) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => None,
                result => result?,
            }
        }
    };
    let Some(seed) = seed else { return Ok(None) };
    let archive = game.install_dir.join("shaders.rpf");
    if !fs::metadata(archive).is_ok_and(|file| file.is_file() && file.len() == seed.archive_size) {
        return Ok(None);
    }
    let Some(root) = crate::crimson::cache_dir(game) else { return Ok(None) };
    Ok(Install::pending(seed, root.join("shaders")))
}

impl Seed {
    fn open(executable: &Path) -> io::Result<Option<Self>> {
        let mut file = File::open(executable)?;
        let length = file.metadata()?.len();
        let Some(footer_start) = length.checked_sub(FOOTER_BYTES as u64) else {
            return Ok(None);
        };
        file.seek(SeekFrom::Start(footer_start))?;
        let mut footer = [0u8; FOOTER_BYTES];
        file.read_exact(&mut footer)?;
        if &footer[..8] != FOOTER_MAGIC {
            return Ok(None);
        }
        let compressed_size = u64::from_le_bytes(footer[8..16].try_into().unwrap());
        let archive_size = u64::from_le_bytes(footer[16..24].try_into().unwrap());
        let offset = footer_start
            .checked_sub(compressed_size)
            .filter(|&offset| offset > 0 && compressed_size > 0 && archive_size > 0)
            .ok_or_else(|| invalid("Invalid built-in shader cache footer."))?;
        let checksum = footer[24..56].try_into().unwrap();
        Ok(Some(Self {
            file,
            offset,
            compressed_size,
            archive_size,
            checksum,
        }))
    }

    fn verify(&mut self) -> io::Result<()> {
        self.file.seek(SeekFrom::Start(self.offset))?;
        let mut checksum = Sha256::new();
        let mut compressed = (&mut self.file).take(self.compressed_size);
        let mut buffer = vec![0u8; 128 * 1024];
        loop {
            let size = compressed.read(&mut buffer)?;
            if size == 0 {
                break;
            }
            checksum.update(&buffer[..size]);
        }
        if compressed.limit() != 0 || checksum.finalize()[..] != self.checksum {
            return Err(invalid("The built-in shader cache failed verification."));
        }
        self.file.seek(SeekFrom::Start(self.offset))?;
        Ok(())
    }
}

impl Install {
    fn pending(seed: Seed, root: PathBuf) -> Option<Self> {
        let marker = root.join(format!(".crimsonrun-shaders-{}", hex(&seed.checksum)));
        (!marker.is_file()).then_some(Self { seed, root, marker })
    }

    pub(crate) fn run(mut self) -> io::Result<Installed> {
        self.seed.verify()?;
        let mut input = ZlibDecoder::new(self.seed.file.take(self.seed.compressed_size));
        let mut magic = [0; 8];
        input.read_exact(&mut magic)?;
        if &magic != PAYLOAD_MAGIC {
            return Err(invalid("Unknown built-in shader cache format."));
        }
        let entries = read_u32(&mut input)?;
        let groups = read_u32(&mut input)?;
        if groups == 0 || groups > entries {
            return Err(invalid("Invalid built-in shader cache index."));
        }
        fs::create_dir_all(&self.root)?;
        let mut group = Vec::new();
        let mut made_bucket = [false; 256];
        let mut remaining = entries;
        let mut written = 0;
        for _ in 0..groups {
            let size = read_u32(&mut input)? as usize;
            let keys = read_u32(&mut input)?;
            if !(12..=MAX_ENTRY_SIZE).contains(&size) || keys == 0 || keys > remaining {
                return Err(invalid("Invalid built-in shader cache record."));
            }
            remaining -= keys;
            group.resize(size, 0);
            input.read_exact(&mut group)?;
            if !group.starts_with(b"VSH1") {
                return Err(invalid("Invalid translated shader cache entry."));
            }
            for _ in 0..keys {
                let mut key = [0u8; 32];
                input.read_exact(&mut key)?;
                let bucket = usize::from(key[0]);
                let name = hex(&key);
                let folder = self.root.join(&name[..2]);
                let path = folder.join(&name[2..]);
                if path.is_file() {
                    continue;
                }
                if !made_bucket[bucket] {
                    fs::create_dir_all(&folder)?;
                    made_bucket[bucket] = true;
                }
                crate::crimson_portable::publish(&path, &group)?;
                written += 1;
            }
        }
        if remaining != 0 || input.read(&mut [0u8; 1])? != 0 {
            return Err(invalid("Incomplete built-in shader cache."));
        }
        crate::crimson_portable::publish(&self.marker, entries.to_string().as_bytes())?;
        Ok(Installed { entries, written })
    }
}

fn read_u32(input: &mut impl Read) -> io::Result<u32> {
    let mut bytes = [0; 4];
    input.read_exact(&mut bytes)?;
    Ok(u32::from_le_bytes(bytes))
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8] = b"0123456789abcdef";
    let mut output = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        output.push(DIGITS[usize::from(byte >> 4)] as char);
        output.push(DIGITS[usize::from(byte & 15)] as char);
    }
    output
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{Compression, write::ZlibEncoder};
    use std::io::Write;

    fn example(dir: &Path, corrupt: bool) -> PathBuf {
        let path = dir.join("launcher.exe");
        let mut payload = ZlibEncoder::new(Vec::new(), Compression::fast());
        let translated = b"VSH1test-shader";
        payload.write_all(PAYLOAD_MAGIC).unwrap();
        for value in [2u32, 1, translated.len() as u32, 2] {
            payload.write_all(&value.to_le_bytes()).unwrap();
        }
        payload.write_all(translated).unwrap();
        payload.write_all(&[1u8; 32]).unwrap();
        payload.write_all(&[2u8; 32]).unwrap();
        let payload = payload.finish().unwrap();
        let mut file = File::create(&path).unwrap();
        file.write_all(b"MZ test launcher").unwrap();
        file.write_all(&payload).unwrap();
        file.write_all(FOOTER_MAGIC).unwrap();
        file.write_all(&(payload.len() as u64).to_le_bytes()).unwrap();
        file.write_all(&123u64.to_le_bytes()).unwrap();
        if corrupt {
            file.write_all(&[0; 32]).unwrap();
        } else {
            file.write_all(&Sha256::digest(&payload)).unwrap();
        }
        path
    }

    #[test]
    fn installs_missing_cache_entries_and_preserves_existing_data() {
        let dir = tempfile::tempdir().unwrap();
        let executable = example(dir.path(), false);
        let shaders = dir.path().join("shaders");
        let existing = shaders.join("01").join("01".repeat(31));
        fs::create_dir_all(existing.parent().unwrap()).unwrap();
        fs::write(&existing, b"existing cache").unwrap();

        let seed = Seed::open(&executable).unwrap().unwrap();
        assert_eq!(seed.archive_size, 123);
        let installed = Install::pending(seed, shaders.clone()).unwrap().run().unwrap();
        assert_eq!((installed.entries, installed.written), (2, 1));
        assert_eq!(fs::read(&existing).unwrap(), b"existing cache");
        assert_eq!(
            fs::read(shaders.join("02").join("02".repeat(31))).unwrap(),
            b"VSH1test-shader"
        );
        assert!(Install::pending(Seed::open(&executable).unwrap().unwrap(), shaders).is_none());
    }

    #[test]
    fn rejects_a_damaged_archive_before_installing_entries() {
        let dir = tempfile::tempdir().unwrap();
        let executable = example(dir.path(), true);
        let shaders = dir.path().join("shaders");
        let install = Install::pending(Seed::open(&executable).unwrap().unwrap(), shaders.clone()).unwrap();
        assert_eq!(install.run().unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert!(!shaders.exists());
    }

    #[test]
    #[ignore = "installs the full packaged shader cache outside the source tree"]
    fn extracts_the_full_packaged_cache() {
        let package = PathBuf::from(std::env::var_os("CRIMSONRUN_TEST_SHADER_PACKAGE").unwrap());
        let cache = PathBuf::from(std::env::var_os("CRIMSONRUN_TEST_SHADER_CACHE").unwrap()).join("shaders");
        let seed = Seed::open(&package).unwrap().unwrap();
        assert!(!cache.exists());
        let installed = Install::pending(seed, cache.clone()).unwrap().run().unwrap();
        assert_eq!(installed.entries, installed.written);
        assert!(installed.entries > 0);
        assert!(Install::pending(Seed::open(&package).unwrap().unwrap(), cache).is_none());
        println!("Restored {} real shader cache entries.", installed.entries);
    }
}
