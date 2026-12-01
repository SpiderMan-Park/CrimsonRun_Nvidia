//! Every pipeline the title has ever created, kept on disk
//! (`CRIMSON_PIPELINE_BOOK=1`), and their host pipelines made ahead of a run
//! (`crimson warm`), so that the driver's own cache on disk has them before
//! a draw asks for one.
//!
//! The title creates 84,000 pipelines while it loads and draws with some
//! 2,000 of them; which ones is known from earlier runs (`library`), and
//! those are made during loading. One met for the first time (a place never
//! seen, or everything after a change of the translator or of the driver) is
//! compiled when a draw wants it. Making all of them in the running title
//! (`CRIMSON_EARLY_ALL=1`) ended it inside the driver's compiler; made here,
//! a compiler that crashes or hangs ends a child process, costs that pipeline
//! alone and is named in `warm-bad.txt`.
//!
//! Two files beside the library, both only ever added to (a torn end is cut
//! off): `known-shaders.bin` (stage, hash, length, container) and
//! `known-pipelines.bin` (length, then the key, the shaders' stages and
//! hashes, and the graphics state). They hold the title's own code: they stay
//! in the cache folder.

use std::collections::{HashMap, HashSet};
use std::ffi::CString;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::PCSTR;

use super::Shader;
use super::host::{GraphicsState, HostPipeline};

const SHADERS: &str = "known-shaders.bin";
const PIPELINES: &str = "known-pipelines.bin";
/// Stages by their number in the files.
const STAGES: [&str; 8] =
    ["vertex", "pixel", "domain", "hull", "geometry", "compute", "amplification", "mesh"];

/// `CRIMSON_PIPELINE_BOOK=1`: the pipelines the title creates are kept.
fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("CRIMSON_PIPELINE_BOOK").is_some_and(|v| v == "1"))
}

struct Book {
    dir: PathBuf,
    keys: HashSet<[u8; 16]>,
    shaders: HashSet<[u8; 32]>,
    /// Not yet written: shaders, then pipelines.
    new: [Vec<u8>; 2],
    added: usize,
}

static BOOK: OnceLock<Option<Mutex<Book>>> = OnceLock::new();

fn book() -> Option<&'static Mutex<Book>> {
    BOOK.get_or_init(|| {
        let dir = super::library::folder().filter(|_| on())?;
        std::fs::create_dir_all(&dir).ok()?;
        let mut keys = HashSet::new();
        let mut shaders = HashSet::new();
        let saved = scan_shaders(&dir, true, |_, hash, _, _| { shaders.insert(hash); })
            .and_then(|_| scan_pipelines(&dir, true, |_, bytes| {
                keys.extend(bytes.first_chunk::<16>().copied());
            }));
        if let Err(error) = saved {
            tracing::warn!(%error, "title pipeline book unavailable for writes");
            return None;
        }
        tracing::info!(pipelines = keys.len(), shaders = shaders.len(), "title pipelines known from earlier runs");
        let spawned = std::thread::Builder::new().name("crimson-known".into()).spawn(|| {
            loop {
                std::thread::sleep(std::time::Duration::from_secs(2));
                flush();
            }
        });
        spawned.ok()?;
        Some(Mutex::new(Book { dir, keys, shaders, new: Default::default(), added: 0 }))
    })
    .as_ref()
}

/// The title created a pipeline.
pub(super) fn note(key: &str, shaders: &[Arc<Shader>], graphics: Option<&GraphicsState>) {
    let Some(book) = book() else { return };
    let mut id = [0u8; 16];
    for (at, b) in id.iter_mut().enumerate() {
        *b = key.get(2 * at..2 * at + 2).and_then(|x| u8::from_str_radix(x, 16).ok()).unwrap_or(0);
    }
    let mut book = book.lock().unwrap_or_else(|e| e.into_inner());
    if shaders.is_empty() || !book.keys.insert(id) {
        return;
    }
    let mut entry = id.to_vec();
    entry.push(shaders.len() as u8);
    for s in shaders {
        let hash = *blake3::hash(&s.container).as_bytes();
        let stage = STAGES.iter().position(|&x| x == s.stage).unwrap_or(0) as u8;
        entry.push(stage);
        entry.extend(hash);
        if book.shaders.insert(hash) {
            let new = &mut book.new[0];
            new.push(stage);
            new.extend(hash);
            new.extend((s.container.len() as u32).to_le_bytes());
            new.extend(&s.container);
        }
    }
    entry.push(u8::from(graphics.is_some()));
    if let Some(g) = graphics {
        g.put(&mut entry);
    }
    book.new[1].extend((entry.len() as u32).to_le_bytes());
    book.new[1].extend(entry);
    book.added += 1;
}

/// Writes what was noted.
fn flush() {
    let Some(Some(book)) = BOOK.get() else { return };
    let (dir, new, added) = {
        let mut book = book.lock().unwrap_or_else(|e| e.into_inner());
        if book.added == 0 {
            return;
        }
        (book.dir.clone(), std::mem::take(&mut book.new), std::mem::take(&mut book.added))
    };
    let mut new = new.map(Some);
    for (name, buffer) in [SHADERS, PIPELINES].into_iter().zip(&mut new) {
        let bytes = buffer.take().unwrap_or_default();
        if let Err(error) = append_recipe_bytes(&dir.join(name), &bytes) {
            *buffer = Some(bytes);
            // Keep failed records ahead of anything a producer added while
            // writing. A recipe must follow the shader data it references.
            let mut book = book.lock().unwrap_or_else(|e| e.into_inner());
            for (pending, current) in new.into_iter().zip(&mut book.new) {
                if let Some(mut pending) = pending {
                    pending.append(current);
                    *current = pending;
                }
            }
            book.added += added;
            tracing::warn!(%error, file = name, "could not append the pipeline book; will retry");
            return;
        }
    }
    tracing::info!(pipelines = added, "title pipelines written down");
}

fn append_recipe_bytes(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::os::windows::fs::OpenOptionsExt;
    if bytes.is_empty() {
        return Ok(());
    }
    let mut file = std::fs::OpenOptions::new().write(true).append(true).create(true)
        .share_mode(0).open(path)?;
    let end = file.metadata()?.len();
    if let Err(error) = file.write_all(bytes) {
        file.set_len(end)?;
        return Err(error);
    }
    Ok(())
}

/// Scan a cache snapshot. The title writer opens its private copy for
/// repair, so an incomplete tail is never truncated through a shared handle.
fn open_journal(path: &Path, repair: bool, scan: impl FnOnce(&mut std::fs::File, u64) -> io::Result<u64>) -> io::Result<()> {
    use std::os::windows::fs::OpenOptionsExt;
    let mut options = std::fs::OpenOptions::new();
    options.read(true).write(repair);
    if repair {
        options.share_mode(0);
    }
    let result = (|| {
        let mut file = match options.open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error),
        };
        let size = file.metadata()?.len();
        let valid = scan(&mut file, size)?;
        if valid < size {
            tracing::warn!(file = %path.display(), valid, size, repair, "incomplete pipeline cache tail");
            if repair {
                file.set_len(valid)?;
            }
        }
        Ok(())
    })();
    result.map_err(|error| io::Error::new(error.kind(), format!("{}: {error}", path.display())))
}

fn scan_shaders(dir: &Path, repair: bool, mut f: impl FnMut(u8, [u8; 32], u64, u32)) -> io::Result<()> {
    open_journal(&dir.join(SHADERS), repair, |file, len| {
        let mut file = io::BufReader::new(file);
        let mut at = 0;
        let mut head = [0u8; 37];
        while len - at >= head.len() as u64 {
            file.read_exact(&mut head)?;
            let size = u32::from_le_bytes([head[33], head[34], head[35], head[36]]);
            let next = at + 37 + u64::from(size);
            if next > len {
                break;
            }
            file.seek_relative(i64::from(size))?;
            let mut hash = [0; 32];
            hash.copy_from_slice(&head[1..33]);
            f(head[0], hash, at + 37, size);
            at = next;
        }
        Ok(at)
    })
}

fn scan_pipelines(dir: &Path, repair: bool, mut f: impl FnMut(usize, &[u8])) -> io::Result<()> {
    open_journal(&dir.join(PIPELINES), repair, |file, len| {
        let mut file = io::BufReader::new(file);
        let (mut at, mut number) = (0, 0);
        let mut entry = Vec::new();
        while len - at >= 4 {
            let mut header = [0; 4];
            file.read_exact(&mut header)?;
            let size = u32::from_le_bytes(header);
            let next = at + 4 + u64::from(size);
            // Key, shader count, at least one shader reference and the
            // graphics presence byte. Oversized entries cannot be recipes.
            if !(51..=1024 * 1024).contains(&size) || next > len {
                break;
            }
            entry.resize(size as usize, 0);
            file.read_exact(&mut entry)?;
            let shader_count = usize::from(entry[16]);
            let Some(graphics) = entry.get(17 + 33 * shader_count) else { break };
            if !(1..=STAGES.len()).contains(&shader_count) || *graphics > 1 {
                break;
            }
            f(number, &entry);
            (at, number) = (next, number + 1);
        }
        Ok(at)
    })
}

/// The key of each intact pipeline known in `dir`.
pub fn keys(dir: &Path) -> io::Result<Vec<String>> {
    let mut all = Vec::new();
    scan_pipelines(dir, false, |_, entry| {
        all.push(entry[..16].iter().map(|b| format!("{b:02x}")).collect());
    })?;
    Ok(all)
}

pub fn used_file(dir: &Path) -> PathBuf {
    dir.join(super::library::EARLY_FILE)
}

/// Shared parsing for the used recipe list. A missing list is a cold run;
/// a damaged line is ignored without losing its valid neighbours.
pub fn used_keys(dir: &Path) -> io::Result<HashSet<String>> {
    let text = match std::fs::read(used_file(dir)) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(HashSet::new()),
        Err(error) => return Err(error),
    };
    let text = String::from_utf8_lossy(&text);
    let mut keys = HashSet::new();
    let mut bad = 0;
    for line in text.trim_start_matches('\u{feff}').lines().map(str::trim).filter(|line| !line.is_empty()) {
        if line.len() == 32 && line.bytes().all(|b| b.is_ascii_hexdigit()) {
            keys.insert(line.to_ascii_lowercase());
        } else {
            bad += 1;
        }
    }
    if bad > 0 {
        tracing::warn!(bad, "ignored malformed entries in the used pipeline list");
    }
    Ok(keys)
}

/// What a driver's cached pipelines depend on besides the title's: the
/// translator with its settings, and the driver.
pub fn fingerprint() -> String {
    let mut h = blake3::Hasher::new();
    h.update(&crate::shader_cache::translation());
    if let Some(host) = crate::host::host() {
        h.update(&host.driver().to_le_bytes());
    }
    h.finalize().to_hex()[..16].to_owned()
}

/// The translations of earlier runs are in `dir`.
pub fn use_translations(dir: PathBuf) {
    crate::shader_cache::use_shader_cache(dir);
}

/// A host library is scoped to the selected adapter as well as the translator and driver.
pub fn local_library_fingerprint() -> String {
    let mut hash = blake3::Hasher::new();
    hash.update(fingerprint().as_bytes());
    if let Some(host) = crate::host::host()
        && let Some(id) = host.adapter_id()
    {
        for value in id {
            hash.update(&value.to_le_bytes());
        }
    }
    hash.finalize().to_hex()[..16].to_owned()
}

pub fn local_library_file(dir: &Path) -> PathBuf {
    super::library::saved_path(dir)
}

pub fn use_local_library(dir: PathBuf) {
    super::library::use_pipeline_cache(dir);
}

pub fn save_local_library() -> io::Result<(u64, u64)> {
    super::library::save_offline()?;
    Ok((
        super::library::LOADED.load(std::sync::atomic::Ordering::Relaxed),
        super::library::SAVED.load(std::sync::atomic::Ordering::Relaxed),
    ))
}

/// Events reported by the offline PSO worker.
pub enum WarmAttempt {
    Starting,
    Unavailable,
    Finished { ms: f64, host_pipeline: bool },
}

/// Make the selected pipeline recipes in order, letting the driver's cache
/// keep them. A malformed recipe or a missing shader affects only that
/// recipe. An index that disappeared from the book asks the caller to retry.
pub fn make(dir: &Path, which: &[usize], mut each: impl FnMut(usize, WarmAttempt)) -> io::Result<()> {
    let mut places = HashMap::new();
    scan_shaders(dir, false, |stage, hash, at, len| {
        places.insert(hash, (stage, at, len));
    })?;
    let shader_book = dir.join(SHADERS);
    let mut file = std::fs::File::open(&shader_book).map_err(|err| {
        io::Error::new(err.kind(), format!("reading {}: {err}", shader_book.display()))
    })?;
    let wanted: HashSet<usize> = which.iter().copied().collect();
    let mut entries = HashMap::new();
    scan_pipelines(dir, false, |n, bytes| {
        if wanted.contains(&n) {
            entries.insert(n, bytes.to_vec());
        }
    })?;
    let mut read = |hash: &[u8; 32]| {
        let &(_, at, len) = places.get(hash)?;
        let mut bytes = vec![0; len as usize];
        file.seek(SeekFrom::Start(at)).ok()?;
        file.read_exact(&mut bytes).ok()?;
        Some(bytes)
    };
    for n in which {
        let began = std::time::Instant::now();
        let entry = entries.get(n).ok_or_else(|| io::Error::new(
            io::ErrorKind::InvalidData,
            format!("pipeline recipe {n} is missing from the current book"),
        ))?;
        let Some((shaders, graphics)) = parse(entry, &mut read) else {
            each(*n, WarmAttempt::Unavailable);
            continue;
        };
        each(*n, WarmAttempt::Starting);
        let host_pipeline = HostPipeline::new(&shaders, graphics.as_deref()).is_some();
        let ms = began.elapsed().as_secs_f64() * 1e3;
        each(*n, WarmAttempt::Finished { ms, host_pipeline });
    }
    Ok(())
}

#[allow(clippy::type_complexity)]
fn parse(
    entry: &[u8],
    read: &mut impl FnMut(&[u8; 32]) -> Option<Vec<u8>>,
) -> Option<(Vec<Arc<Shader>>, Option<Box<GraphicsState>>)> {
    let mut rest = entry.get(16..)?;
    let (&count, after) = rest.split_first()?;
    rest = after;
    let mut shaders = Vec::new();
    for _ in 0..count {
        let (head, after) = rest.split_first_chunk::<33>()?;
        rest = after;
        let mut hash = [0; 32];
        hash.copy_from_slice(&head[1..]);
        shaders.push(super::shader(STAGES.get(usize::from(head[0]))?, &read(&hash)?));
    }
    let (&graphics, rest) = rest.split_first()?;
    let g = match graphics {
        0 => None,
        _ => Some(Box::new(GraphicsState::get(rest)?)),
    };
    Some((shaders, g))
}

/// Calls `$f` with each number of a graphics state but its input elements',
/// as a place of 32 bits, in one order.
macro_rules! numbers {
    ($g:expr, $f:ident) => {{
        $f!($g.blend.AlphaToCoverageEnable.0);
        $f!($g.blend.IndependentBlendEnable.0);
        for t in &mut $g.blend.RenderTarget {
            $f!(t.BlendEnable.0);
            $f!(t.LogicOpEnable.0);
            $f!(t.SrcBlend.0);
            $f!(t.DestBlend.0);
            $f!(t.BlendOp.0);
            $f!(t.SrcBlendAlpha.0);
            $f!(t.DestBlendAlpha.0);
            $f!(t.BlendOpAlpha.0);
            $f!(t.LogicOp.0);
            $f!(t.RenderTargetWriteMask);
        }
        $f!($g.sample_mask);
        $f!($g.rasterizer.FillMode.0);
        $f!($g.rasterizer.CullMode.0);
        $f!($g.rasterizer.FrontCounterClockwise.0);
        $f!($g.rasterizer.DepthBias);
        $f!($g.rasterizer.DepthClipEnable.0);
        $f!($g.rasterizer.MultisampleEnable.0);
        $f!($g.rasterizer.AntialiasedLineEnable.0);
        $f!($g.rasterizer.ForcedSampleCount);
        $f!($g.rasterizer.ConservativeRaster.0);
        $f!($g.depth.DepthEnable.0);
        $f!($g.depth.DepthWriteMask.0);
        $f!($g.depth.DepthFunc.0);
        $f!($g.depth.StencilEnable.0);
        $f!($g.depth.StencilReadMask);
        $f!($g.depth.StencilWriteMask);
        for face in [&mut $g.depth.FrontFace, &mut $g.depth.BackFace] {
            $f!(face.StencilFailOp.0);
            $f!(face.StencilDepthFailOp.0);
            $f!(face.StencilPassOp.0);
            $f!(face.StencilFunc.0);
        }
        $f!($g.strip_cut.0);
        $f!($g.topology.0);
        $f!($g.targets.NumRenderTargets);
        for format in &mut $g.targets.RTFormats {
            $f!(format.0);
        }
        $f!($g.depth_format.0);
        $f!($g.samples.Count);
        $f!($g.samples.Quality);
    }};
}

impl GraphicsState {
    /// The state as bytes.
    fn put(&self, out: &mut Vec<u8>) {
        out.push(u8::from(self.depth_bounds));
        for f in [self.rasterizer.DepthBiasClamp, self.rasterizer.SlopeScaledDepthBias] {
            out.extend(f.to_le_bytes());
        }
        let mut plain = GraphicsState {
            blend: self.blend,
            sample_mask: self.sample_mask,
            rasterizer: self.rasterizer,
            depth: self.depth,
            strip_cut: self.strip_cut,
            topology: self.topology,
            targets: self.targets,
            depth_format: self.depth_format,
            samples: self.samples,
            ..Default::default()
        };
        macro_rules! write {
            ($x:expr) => {
                out.extend(($x as u32).to_le_bytes())
            };
        }
        numbers!(plain, write);
        out.push(self.inputs.len() as u8);
        for (e, name) in self.inputs.iter().zip(&self.names) {
            let name = name.as_bytes();
            out.push(name.len() as u8);
            out.extend(name);
            for v in [
                e.SemanticIndex,
                e.Format.0 as u32,
                e.InputSlot,
                e.AlignedByteOffset,
                e.InputSlotClass.0 as u32,
                e.InstanceDataStepRate,
            ] {
                out.extend(v.to_le_bytes());
            }
        }
    }

    fn get(bytes: &[u8]) -> Option<GraphicsState> {
        let mut g = GraphicsState::default();
        let (&bounds, mut rest) = bytes.split_first()?;
        g.depth_bounds = bounds != 0;
        let mut next = || {
            let (head, after) = rest.split_first_chunk::<4>()?;
            rest = after;
            Some(u32::from_le_bytes(*head))
        };
        g.rasterizer.DepthBiasClamp = f32::from_bits(next()?);
        g.rasterizer.SlopeScaledDepthBias = f32::from_bits(next()?);
        macro_rules! read {
            ($x:expr) => {
                $x = next()? as _
            };
        }
        numbers!(g, read);
        let (&count, mut rest) = rest.split_first()?;
        let mut elements = Vec::new();
        for _ in 0..count {
            let (&len, after) = rest.split_first()?;
            let (name, after) = after.split_at_checked(usize::from(len))?;
            let (numbers, after) = after.split_first_chunk::<24>()?;
            rest = after;
            let mut v = [0u32; 6];
            for (v, b) in v.iter_mut().zip(numbers.chunks_exact(4)) {
                *v = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
            }
            elements.push((CString::new(name).ok()?, v));
        }
        g.names = elements.iter().map(|e| e.0.clone()).collect();
        g.inputs = g
            .names
            .iter()
            .zip(&elements)
            .map(|(name, (_, v))| D3D12_INPUT_ELEMENT_DESC {
                SemanticName: PCSTR(name.as_ptr().cast()),
                SemanticIndex: v[0],
                Format: DXGI_FORMAT(v[1] as i32),
                InputSlot: v[2],
                AlignedByteOffset: v[3],
                InputSlotClass: D3D12_INPUT_CLASSIFICATION(v[4] as i32),
                InstanceDataStepRate: v[5],
            })
            .collect();
        Some(g)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_incomplete_shader_book_does_not_start_compiling_the_recipe() {
        let dir = tempfile::tempdir().unwrap();
        let mut entry = vec![0x12; 16];
        entry.extend([1, 5]);
        entry.extend([0xab; 32]);
        entry.push(0);
        let mut book = (entry.len() as u32).to_le_bytes().to_vec();
        book.extend(entry);
        std::fs::write(dir.path().join(PIPELINES), book).unwrap();
        std::fs::write(dir.path().join(SHADERS), b"").unwrap();

        let mut reported = Vec::new();
        make(dir.path(), &[0], |n, attempt| {
            assert!(matches!(attempt, WarmAttempt::Unavailable));
            reported.push(n);
        }).unwrap();
        assert_eq!(reported, [0]);
    }

    #[test]
    fn a_state_comes_back_as_it_was() {
        let mut g = GraphicsState { sample_mask: 7, depth_bounds: true, ..Default::default() };
        g.rasterizer.DepthBias = -3;
        g.rasterizer.SlopeScaledDepthBias = 1.25;
        g.blend.RenderTarget[3].RenderTargetWriteMask = 5;
        g.depth.StencilReadMask = 9;
        g.targets.NumRenderTargets = 2;
        g.targets.RTFormats[1] = DXGI_FORMAT_R8_UNORM;
        g.depth_format = DXGI_FORMAT_D32_FLOAT;
        g.names = vec![CString::new("POSITION").unwrap(), CString::new("T").unwrap()];
        g.inputs = g
            .names
            .iter()
            .enumerate()
            .map(|(n, name)| D3D12_INPUT_ELEMENT_DESC {
                SemanticName: PCSTR(name.as_ptr().cast()),
                SemanticIndex: n as u32,
                Format: DXGI_FORMAT_R32G32_FLOAT,
                InputSlot: 2,
                AlignedByteOffset: D3D12_APPEND_ALIGNED_ELEMENT,
                InputSlotClass: D3D12_INPUT_CLASSIFICATION_PER_INSTANCE_DATA,
                InstanceDataStepRate: 4,
            })
            .collect();
        let mut bytes = Vec::new();
        g.put(&mut bytes);
        let back = GraphicsState::get(&bytes).expect("whole");
        assert_eq!(back.describe(), g.describe());
        assert!(GraphicsState::get(&bytes[..bytes.len() - 1]).is_none());
        assert!(GraphicsState::get(&bytes[..9]).is_none());
    }

    #[test]
    fn torn_cache_tail_keeps_and_repairs_the_intact_prefix() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let mut bytes = Vec::new();
        for n in 0..3u8 {
            let mut entry = [n; 51];
            entry[16] = 1;
            entry[50] = 0;
            bytes.extend((entry.len() as u32).to_le_bytes());
            bytes.extend(entry);
        }
        let path = dir.join(PIPELINES);
        let before = bytes.len() - 5;
        std::fs::write(&path, &bytes[..before]).unwrap();
        assert_eq!(keys(dir).unwrap(), ["00".repeat(16), "01".repeat(16)]);
        assert_eq!(std::fs::metadata(&path).unwrap().len(), before as u64);
        scan_pipelines(dir, true, |_, _| {}).unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().len(), 2 * 55);
        append_recipe_bytes(&path, &bytes[..55]).unwrap();
        assert_eq!(keys(dir).unwrap().len(), 3);

        let mut shader = vec![5u8];
        shader.extend([9; 32]);
        shader.extend(4u32.to_le_bytes());
        shader.extend([1, 2, 3, 4]);
        let one = shader.len() as u64;
        shader.extend_from_within(..20);
        let path = dir.join(SHADERS);
        std::fs::write(&path, &shader).unwrap();
        let mut seen = Vec::new();
        scan_shaders(dir, true, |stage, hash, at, len| seen.push((stage, hash[0], at, len))).unwrap();
        assert_eq!(seen, [(5, 9, 37, 4)]);
        assert_eq!(std::fs::metadata(path).unwrap().len(), one);
    }

    #[test]
    fn unavailable_pipeline_recipes_do_not_stop_the_worker() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let mut book = Vec::new();
        for n in 0..2u8 {
            let mut recipe = [n; 51];
            recipe[16] = 1;
            recipe[50] = 0;
            book.extend(51u32.to_le_bytes());
            book.extend(recipe);
        }
        std::fs::write(dir.join(PIPELINES), book).unwrap();
        std::fs::write(dir.join(SHADERS), []).unwrap();
        let mut processed = Vec::new();
        make(dir, &[1, 0], |n, attempt| {
            assert!(matches!(attempt, WarmAttempt::Unavailable));
            processed.push(n);
        }).unwrap();
        assert_eq!(processed, [1, 0]);
        assert!(make(dir, &[2], |_, _| panic!("an absent index cannot be compiled")).is_err());
    }

    #[test]
    fn used_recipe_keys_keep_neighbours_of_damaged_lines() {
        let temp = tempfile::tempdir().unwrap();
        assert!(used_keys(temp.path()).unwrap().is_empty());
        let valid = "aA".repeat(16);
        std::fs::write(temp.path().join(super::super::library::EARLY_FILE),
            format!("\u{feff}{valid}\nbad\n{valid}\n")).unwrap();
        assert_eq!(used_keys(temp.path()).unwrap(), HashSet::from([valid.to_ascii_lowercase()]));
    }
}
