//! Rebuild guest pipeline descriptions from the installed title's shader archive.
//! The regular warm workers create the host pipelines and own driver failure recovery.
use std::collections::HashMap;
use std::path::Path;

use anyhow::{Context, Result};
use victory_game::{pipelines, sgd5, shaderpack};
use victory_hle::known_pipelines::ArchiveCatalog;
use victory_shader::{Container, FourCC, HwStage, native_programs};

use crate::shader;

pub fn record(archive: &Path, cache: &Path) -> Result<()> {
    let bytes = std::fs::read(archive).with_context(|| format!("reading {}", archive.display()))?;
    let Some(raw) = shaderpack::find(&bytes) else {
        println!("No pipeline descriptions in the shader archive; continuing with recorded pipelines.");
        return Ok(());
    };
    let pack = shaderpack::Pack::parse(&raw).map_err(anyhow::Error::msg)?;
    let sources = shader::sources(&bytes);
    let mut programs = HashMap::new();
    for (index, source) in sources.iter().enumerate() {
        let Some(code) = source.bytes() else { continue };
        let Ok(container) = Container::parse(&code) else { continue };
        let Some(part) = container.part(FourCC::DXIL).or_else(|| container.part(FourCC::ACCC)) else { continue };
        if let Ok(native) = native_programs(part.data) {
            for program in native {
                if let Some(id) = shaderpack::program_id(&program.code) {
                    programs.entry(id).or_insert((index, program.stage));
                }
            }
        }
    }
    let container = |program: &[u8]| {
        let &(index, stage) = programs.get(&shaderpack::program_id(program)?)?;
        let bytes = sources[index].bytes()?;
        let size = u32::from_le_bytes(bytes.get(0x18..0x1c)?.try_into().ok()?) as usize;
        Some((bytes.get(..size)?.to_vec(), stage))
    };
    let named = pipelines::Named::find(&pack, &sgd5::databases(&bytes));
    let mut catalog = ArchiveCatalog::open(cache).context("opening the pipeline journal for offline preparation")?;
    let (mut candidates, mut recovered, mut added) = (0usize, 0usize, 0usize);
    for pipeline in pack.compute() {
        candidates += 1;
        if let Some((cs, HwStage::Cs)) = container(pipeline.stage.program) {
            added += usize::from(catalog.compute(&cs)?);
            recovered += 1;
        }
    }
    for g in pack.graphics() {
        candidates += 1;
        let [ps, vs, gs, ..] = g.stages;
        if g.stages[3..].iter().any(Option::is_some) { continue }
        let Some((first, stage)) = vs.or(gs).and_then(|s| container(s.program)) else { continue };
        let mesh = match stage {
            HwStage::Ms => true,
            HwStage::Vs => false,
            _ => continue,
        };
        let pixel = match ps {
            Some(s) => match container(s.program) {
                Some((p, HwStage::Ps)) => Some(p),
                _ => continue,
            },
            None => None,
        };
        let Ok(stream) = pipelines::stream(&g, &named, &first, mesh, pixel.as_deref()) else { continue };
        // SAFETY: the stream owns the layout and borrows the two live shader containers.
        added += usize::from(unsafe { catalog.graphics(stream.bytes()) }?);
        recovered += 1;
    }
    catalog.finish()?;
    println!("Archive pipelines: {candidates} candidates, {recovered} reconstructed, {added} new journal entries.");
    Ok(())
}
