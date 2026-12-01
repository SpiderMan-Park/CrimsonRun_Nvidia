//! Evidence for tracing the presented scene color back through
//! recorded draws, dispatches and texture transfers. Texture descriptors are
//! storage/view metadata; a shader's effective sampling or write rectangle
//! still has to be established from its code and captured arguments. The
//! optional HDR probe brackets selected commands with sparse FP16 GPU reads.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use windows::Win32::Graphics::Direct3D12::*;
use windows::core::Interface;

use crate::descriptor::View;
use crate::host::HostList;
use crate::object::This;

const COMMAND_LIMIT: u64 = 16_384;
const SUBMIT_LIMIT: u64 = 4_096;
const PRESENT_LIMIT: u64 = 128;
pub(crate) const VIEW_LIMIT: usize = 24;
pub(crate) const CONSTANT_LIMIT: usize = 8;
pub(crate) const RASTER_LIMIT: usize = 16;

static CONSTANT_SHADERS: OnceLock<Vec<String>> = OnceLock::new();

pub fn enable(shaders: Vec<String>) -> Result<(), &'static str> {
    if shaders.len() > 32
        || shaders
            .iter()
            .any(|s| s.len() != 16 || !s.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return Err("scene constants need at most 32 full 16-digit hexadecimal shader hashes");
    }
    let count = shaders.len();
    let _ = CONSTANT_SHADERS.set(
        shaders
            .into_iter()
            .map(|s| s.to_ascii_lowercase())
            .collect(),
    );
    tracing::info!(
        command_limit = COMMAND_LIMIT,
        constant_shaders = count,
        hdr_probe = hdr_enabled(),
        dof_probe = dof_enabled(),
        lighting_probe = lighting_enabled(),
        material_probe = material_enabled(),
        thin_requested = crate::list::thin::wanted(),
        "Scene color trace enabled"
    );
    Ok(())
}

pub(crate) fn enabled() -> bool {
    CONSTANT_SHADERS.get().is_some()
}

pub(crate) fn constants(shader: &str) -> bool {
    selected_shader(shader).is_some()
}

pub(crate) fn selected_shader(shader: &str) -> Option<&'static str> {
    CONSTANT_SHADERS.get()?.iter().find(|key| *key == shader).map(String::as_str)
}

pub(crate) fn frame() -> Option<u64> {
    if !enabled() {
        return None;
    }
    let frame = crate::capture::recording_frame();
    crate::capture::render_trace_frame(frame).then_some(frame)
}

fn next_row(rows: &AtomicU64, cap: u64, kind: &str) -> Option<u64> {
    let row = rows.fetch_add(1, Relaxed) + 1;
    if row == cap + 1 {
        tracing::warn!(kind, cap, "Scene trace row limit reached");
    }
    (row <= cap).then_some(row)
}

fn command_id(list: &HostList) -> Option<(u64, u64)> {
    static COMMANDS: AtomicU64 = AtomicU64::new(0);
    let sequence = next_row(&COMMANDS, COMMAND_LIMIT, "commands")?;
    Some((list.tag_scene_recording(), sequence))
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(dead_code)] // Printed in trace rows.
pub(crate) struct Texture {
    resource: usize,
    host_generation: u64,
    host_object: usize,
    storage: [u64; 2],
    storage_format: i32,
    flags: i32,
    allocation_first_title_mip: u32,
    allocation_mip_count: u16,
    allocation_array_size: u16,
}

fn texture(resource: This, expected: Option<usize>) -> Option<Texture> {
    let copy = crate::resource::peek_copy(resource)?;
    let host_object = copy.texture.as_raw() as usize;
    if expected.is_some_and(|expected| expected != host_object) {
        return None;
    }
    // SAFETY: the shared copy holds the resource across GetDesc.
    let desc = unsafe { copy.texture.GetDesc() };
    if desc.Dimension != D3D12_RESOURCE_DIMENSION_TEXTURE2D {
        return None;
    }
    Some(Texture {
        resource: resource as usize,
        host_generation: copy.serial,
        host_object,
        storage: [desc.Width, u64::from(desc.Height)],
        storage_format: desc.Format.0,
        flags: desc.Flags.0,
        allocation_first_title_mip: copy.base,
        allocation_mip_count: desc.MipLevels,
        allocation_array_size: desc.DepthOrArraySize,
    })
}

impl Texture {
    fn color_target(&self) -> bool {
        self.flags & D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL.0 == 0
            && self.flags
                & (D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET.0
                    | D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS.0)
                != 0
    }

    fn main_hdr(&self) -> bool {
        self.storage_format == 10 && self.storage == [2560, 1440] && self.color_target()
    }
}

#[derive(Debug, Clone, Copy)]
#[allow(dead_code)] // Printed in trace rows.
pub(crate) struct ViewRange {
    first_mip: u32,
    mip_count: u32,
    first_slice: u32,
    slice_count: u32,
    plane: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Usage {
    Rtv,
    Srv,
    Uav,
}

#[derive(Debug)]
#[allow(dead_code)] // Printed in trace rows.
pub(crate) struct TextureView {
    pub(crate) texture: Texture,
    usage: Usage,
    binding_source: &'static str,
    root: Option<(u8, u32)>,
    descriptor_token: Option<[u32; 2]>,
    view_format: Option<u32>,
    view_dimension: Option<u32>,
    /// Title view selection within the currently observed host storage.
    range: Option<ViewRange>,
    first_mip_storage: Option<[u64; 2]>,
    raw_view: Option<Vec<u32>>,
}

fn range(usage: Usage, raw: &[u32], texture: &Texture) -> Option<ViewRange> {
    let d = *raw.get(1)? as i32;
    let (first_mip, mip_count, first_slice, slice_count, plane) = match usage {
        Usage::Rtv if d == D3D12_RTV_DIMENSION_TEXTURE2D.0 => (*raw.get(2)?, 1, 0, 1, *raw.get(3)?),
        Usage::Rtv if d == D3D12_RTV_DIMENSION_TEXTURE2DARRAY.0 => {
            (*raw.get(2)?, 1, *raw.get(3)?, *raw.get(4)?, *raw.get(5)?)
        }
        Usage::Uav if d == D3D12_UAV_DIMENSION_TEXTURE2D.0 => (*raw.get(2)?, 1, 0, 1, *raw.get(3)?),
        Usage::Uav if d == D3D12_UAV_DIMENSION_TEXTURE2DARRAY.0 => {
            (*raw.get(2)?, 1, *raw.get(3)?, *raw.get(4)?, *raw.get(5)?)
        }
        Usage::Srv if d == D3D12_SRV_DIMENSION_TEXTURE2D.0 => {
            (*raw.get(4)?, *raw.get(5)?, 0, 1, *raw.get(6)?)
        }
        Usage::Srv if d == D3D12_SRV_DIMENSION_TEXTURE2DARRAY.0 => (
            *raw.get(4)?,
            *raw.get(5)?,
            *raw.get(6)?,
            *raw.get(7)?,
            *raw.get(8)?,
        ),
        _ => return None,
    };
    let first_host_mip = first_mip.checked_sub(texture.allocation_first_title_mip)?;
    let left = u32::from(texture.allocation_mip_count).checked_sub(first_host_mip)?;
    let mip_count = mip_count.min(left);
    let slice_count =
        slice_count.min(u32::from(texture.allocation_array_size).checked_sub(first_slice)?);
    (mip_count > 0 && slice_count > 0).then_some(ViewRange {
        first_mip,
        mip_count,
        first_slice,
        slice_count,
        plane,
    })
}

impl TextureView {
    fn new(texture: Texture, usage: Usage, root: Option<(u8, u32)>, raw: Option<&[u32]>) -> Self {
        let range = match raw {
            Some(words) => range(usage, words, &texture),
            None if texture.allocation_mip_count == 1 && texture.allocation_array_size == 1 => {
                Some(ViewRange {
                    first_mip: texture.allocation_first_title_mip,
                    mip_count: 1,
                    first_slice: 0,
                    slice_count: 1,
                    plane: 0,
                })
            }
            None => None,
        };
        let first_mip_storage = range.map(|range| {
            let level = range.first_mip - texture.allocation_first_title_mip;
            texture
                .storage
                .map(|n| n.checked_shr(level).unwrap_or(0).max(1))
        });
        Self {
            texture,
            usage,
            root,
            descriptor_token: None,
            range,
            first_mip_storage,
            binding_source: if usage == Usage::Rtv {
                "bound_host_rtv"
            } else {
                "title_shader_table_at_recording"
            },
            view_format: raw.and_then(|words| words.first().copied()),
            view_dimension: raw.and_then(|words| words.get(1).copied()),
            raw_view: raw.map(<[u32]>::to_vec),
        }
    }
}

pub(crate) fn rtv(host_object: usize, resource: usize, words: &[u32; 7]) -> Option<TextureView> {
    if host_object == 0 {
        return None;
    }
    let copy = texture(resource as This, Some(host_object))?;
    let raw = if words[0] != 0 {
        Some(&words[1..])
    } else {
        // State::set_targets uses RtvRecord::desc, which builds a 2D mip-0
        // view for a descriptor omitted by the title when it has a format.
        None
    };
    Some(TextureView::new(copy, Usage::Rtv, None, raw))
}

pub(crate) fn shader_view(
    view: &View,
    usage: Usage,
    root: (u8, u32),
    descriptor_token: [u32; 2],
) -> Option<TextureView> {
    let (id, words) = match (view, usage) {
        (View::Shader(id, raw), Usage::Srv) | (View::Unordered(id, _, raw), Usage::Uav) => {
            (*id as This, raw.as_ref().map(|words| &words[..]))
        }
        (View::Placed(false, resource, desc), Usage::Srv) if resource[0] != 1 => {
            let address = u64::from(desc[10]) | u64::from(desc[11]) << 32;
            (
                crate::resource::texture_at_made(address, resource)?,
                Some(&desc[..10]),
            )
        }
        _ => return None,
    };
    let copy = texture(id, None).filter(Texture::color_target)?;
    let mut view = TextureView::new(copy, usage, Some(root), words);
    view.descriptor_token = Some(descriptor_token);
    Some(view)
}

#[derive(Debug)]
#[allow(dead_code)] // Printed in trace rows.
pub(crate) struct ConstantPrefix<'a> {
    pub(crate) shader: &'a str,
    pub(crate) root: (u8, u32),
    pub(crate) address: u64,
    pub(crate) words: Vec<u32>,
}

pub(crate) fn constant<'a>(
    shader: &'a str,
    root: (u8, u32),
    view: &View,
) -> Option<ConstantPrefix<'a>> {
    let View::Constant(address, size) = *view else {
        return None;
    };
    let n = ((size / 4) as usize).min(16);
    let mut bytes = [0; 64];
    if n == 0 || !crate::host::read_into(address as *const u8, &mut bytes[..n * 4]) {
        return None;
    }
    let words = bytes[..n * 4]
        .chunks_exact(4)
        .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
        .collect();
    Some(ConstantPrefix {
        shader,
        root,
        address,
        words,
    })
}

#[derive(Debug)]
#[allow(dead_code)] // Printed in trace rows.
pub(crate) enum Work {
    Draw {
        vertices: u32,
        instances: u32,
    },
    Indexed {
        indices: u32,
        instances: u32,
    },
    Dispatch {
        groups: [u32; 3],
    },
    Mesh {
        groups: [u32; 3],
    },
    Indirect {
        kind: u32,
        stride: u32,
        max: u32,
        counted: bool,
    },
}

pub(crate) struct Pass<'a> {
    pub(crate) work: Work,
    pub(crate) pipeline: usize,
    pub(crate) pso: usize,
    pub(crate) label: &'a str,
    pub(crate) shaders: Vec<(&'a str, &'a str, Option<[u32; 3]>)>,
    pub(crate) views: Vec<TextureView>,
    pub(crate) constants: Vec<ConstantPrefix<'a>>,
    pub(crate) viewports: Vec<[f32; 4]>,
    pub(crate) scissors: Vec<[i32; 4]>,
    pub(crate) raster_override: bool,
    pub(crate) dynamic_views_unresolved: bool,
    pub(crate) truncated: bool,
}

pub(crate) fn pass(frame: u64, list: &HostList, pass: Pass<'_>) {
    if pass.views.is_empty() {
        return;
    }
    if early_hdr_enabled()
        && !pass.views.iter().any(|v| v.texture.main_hdr() && matches!(v.usage, Usage::Rtv | Usage::Uav))
    {
        return;
    }
    let Some((recording_id, sequence)) = command_id(list) else {
        return;
    };
    let raster_write_bounds: Vec<_> = match (pass.viewports.as_slice(), pass.scissors.as_slice()) {
        ([viewport], [scissor]) if !pass.raster_override => pass
            .views
            .iter()
            .filter(|view| view.usage == Usage::Rtv)
            .filter_map(|view| {
                let bound = raster_bound(*viewport, *scissor, view.first_mip_storage?)?;
                Some((view.texture.resource, bound))
            })
            .collect(),
        _ => Vec::new(),
    };
    tracing::info!(
        frame, recording_id, sequence, pso = pass.pso, pipeline = pass.pipeline, label = pass.label,
        work = ?pass.work, shaders = ?pass.shaders, views = ?pass.views,
        viewports = ?pass.viewports, scissors = ?pass.scissors, raster_override = pass.raster_override,
        ?raster_write_bounds, constants_source = "title_cpu_memory_at_recording", constants = ?pass.constants,
        effective_shader_rect = "unverified",
        dynamic_views_unresolved = pass.dynamic_views_unresolved, truncated = pass.truncated,
        "Scene color pass"
    );
}

fn raster_bound(
    [x, y, w, h]: [f32; 4],
    [l, t, r, b]: [i32; 4],
    [tw, th]: [u64; 2],
) -> Option<[f32; 4]> {
    if ![x, y, w, h].iter().all(|v| v.is_finite()) {
        return None;
    }
    let x0 = x.max(l as f32).max(0.0);
    let y0 = y.max(t as f32).max(0.0);
    let x1 = (x + w).min(r as f32).min(tw as f32);
    let y1 = (y + h).min(b as f32).min(th as f32);
    (x1 > x0 && y1 > y0).then_some([x0, y0, x1, y1])
}

pub(crate) fn missing_pso(frame: u64, pipeline: usize, pso: usize, work: &Work) {
    static ROWS: AtomicU64 = AtomicU64::new(0);
    if next_row(&ROWS, 16, "commands missing pipeline metadata").is_some() {
        tracing::info!(
            frame,
            pipeline,
            pso,
            ?work,
            "Scene color pass metadata unavailable"
        );
    }
}

pub(crate) fn transfer(
    list: &HostList,
    kind: &str,
    src: (This, usize),
    dst: (This, usize),
    src_subresource: Option<u32>,
    dst_subresource: Option<u32>,
    subresources: Option<u32>,
    source_box: Option<[u32; 6]>,
    destination_origin: [u32; 3],
) {
    let Some(frame) = frame() else { return };
    let (src, dst) = (texture(src.0, Some(src.1)), texture(dst.0, Some(dst.1)));
    if early_hdr_enabled()
        && !src.as_ref().is_some_and(Texture::main_hdr)
        && !dst.as_ref().is_some_and(Texture::main_hdr)
    {
        return;
    }
    if !src.as_ref().is_some_and(Texture::color_target)
        && !dst.as_ref().is_some_and(Texture::color_target)
    {
        return;
    }
    let Some((recording_id, sequence)) = command_id(list) else {
        return;
    };
    tracing::info!(
        frame,
        recording_id,
        sequence,
        kind,
        ?src,
        ?dst,
        ?src_subresource,
        ?dst_subresource,
        ?subresources,
        ?source_box,
        ?destination_origin,
        "Scene color transfer"
    );
}

pub(crate) fn clear_hdr(list: &HostList, resource: This, host_object: usize, color: [f32; 4], rect_count: usize) {
    if !early_hdr_enabled() {
        return;
    }
    let Some(frame) = frame() else { return };
    let Some(target) = texture(resource, Some(host_object)).filter(Texture::main_hdr) else { return };
    let Some((recording_id, sequence)) = command_id(list) else { return };
    tracing::info!(frame, recording_id, sequence, ?target, ?color, rect_count, "Scene main HDR clear");
}

/// Title Present plane before layer blit/composition. Keep this separate
/// from swap-chain buffers and from the upstream 3D input.
pub(crate) fn present(frame: u64, role: &str, resource: This, host: &ID3D12Resource) {
    if !enabled() || !crate::capture::render_trace_frame(frame) {
        return;
    }
    static ROWS: AtomicU64 = AtomicU64::new(0);
    let host_object = host.as_raw() as usize;
    let texture = texture(resource, Some(host_object));
    if next_row(&ROWS, PRESENT_LIMIT, "present planes").is_some() {
        // SAFETY: the caller is submitting/holding this live texture.
        let desc = unsafe { host.GetDesc() };
        tracing::info!(
            frame,
            role,
            resource = resource as usize,
            host_object,
            ?texture,
            width = desc.Width,
            height = desc.Height,
            "Scene title Present plane"
        );
    }
}

const PIXEL_PROBE_LIMIT: u64 = 64;

pub(crate) fn hdr_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| crate::switch::on("CRIMSON_SCENE_HDR_PROBE"))
}

pub(crate) fn dof_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| crate::switch::on("CRIMSON_SCENE_DOF_PROBE"))
}

pub(crate) fn lighting_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| !material_enabled() && crate::switch::on("CRIMSON_SCENE_LIGHTING_PROBE"))
}

pub(crate) fn material_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("CRIMSON_SCENE_LIGHTING_PROBE").is_some_and(|v| v == "materials"))
}

pub(crate) fn early_hdr_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("CRIMSON_SCENE_LIGHTING_PROBE").is_some_and(|v| v == "early-hdr"))
}

pub(crate) fn pixels_enabled() -> bool {
    hdr_enabled() || dof_enabled() || lighting_enabled() || material_enabled() || early_hdr_enabled()
}

/// Use the scene trace's absolute frames, or offsets from its first 3D frame for lighting.
pub(crate) fn pixel_frame() -> Option<u64> {
    if !pixels_enabled() {
        return None;
    }
    if lighting_enabled() || material_enabled() || early_hdr_enabled() {
        static OFFSETS: OnceLock<Option<Vec<u64>>> = OnceLock::new();
        let offsets = OFFSETS.get_or_init(|| {
            let text = std::env::var("CRIMSON_SCENE_LIGHTING_WORLD").ok()?;
            let offsets: Vec<_> = text.split(',').filter_map(|s| s.trim().parse().ok()).collect();
            (!offsets.is_empty()).then_some(offsets)
        });
        if let Some(offsets) = offsets {
            let frame = crate::capture::recording_frame();
            return (enabled() && offsets.contains(&crate::capture::frames_since_world(frame)?)).then_some(frame);
        }
    }
    frame()
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProbeRegion {
    Frame,
    Window,
    Lighting,
    Material,
}

/// Window coordinates are pixel centers in the 1920x1080 QA capture.
/// Project them into each texture's own extent, including the tile map.
fn probe_points(region: ProbeRegion, width: u32, height: u32) -> [[u32; 2]; 9] {
    const WINDOW: [[u32; 2]; 9] = [
        [1090, 936], [1097, 936], [1094, 932], [1094, 941], [960, 486],
        [1246, 486], [1252, 486], [1260, 486], [478, 130],
    ];
    // In the diner witness, the first three are on the dark face, the
    // next two on the neighboring lit face, then a shirt and three sill points.
    const LIGHTING: [[u32; 2]; 9] = [
        [707, 240], [710, 320], [737, 381], [1140, 575], [1195, 624],
        [602, 555], [1090, 936], [1097, 936], [1094, 932],
    ];
    let points = match region {
        ProbeRegion::Frame => {
            let xs = [0, width / 2, width - 1];
            let ys = [0, height / 2, height - 1];
            return std::array::from_fn(|i| [xs[i % 3], ys[i / 3]]);
        }
        ProbeRegion::Window => WINDOW,
        ProbeRegion::Lighting | ProbeRegion::Material => LIGHTING,
    };
    points.map(|[x, y]| [
        ((2 * u64::from(x) + 1) * u64::from(width) / 3840) as u32,
        ((2 * u64::from(y) + 1) * u64::from(height) / 2160) as u32,
    ])
}

pub(crate) struct PixelProbe {
    frame: u64,
    recording_id: u64,
    probe: u64,
    shader: &'static str,
    region: ProbeRegion,
    outputs: Vec<TextureView>,
}

impl PixelProbe {
    pub(crate) fn early_hdr(list: &HostList, frame: u64, shader: &'static str, target: TextureView) -> Option<Self> {
        if !target.texture.main_hdr() {
            return None;
        }
        Self::begin(list, frame, shader, ProbeRegion::Material, Vec::new(), vec![target])
    }

    pub(crate) fn begin(
        list: &HostList,
        frame: u64,
        shader: &'static str,
        region: ProbeRegion,
        inputs: Vec<TextureView>,
        outputs: Vec<TextureView>,
    ) -> Option<Self> {
        static PROBES: AtomicU64 = AtomicU64::new(0);
        let this = Self {
            frame,
            recording_id: list.tag_scene_recording(),
            probe: next_row(&PROBES, PIXEL_PROBE_LIMIT, "pixel probe batches")?,
            shader,
            region,
            outputs,
        };
        for input in &inputs {
            this.capture(list, "input_before", input);
        }
        for output in &this.outputs {
            this.capture(list, "output_before", output);
        }
        Some(this)
    }

    pub(crate) fn after(self, list: &HostList) {
        for output in &self.outputs {
            self.capture(list, "output_after", output);
        }
    }

    fn capture(&self, list: &HostList, phase: &'static str, view: &TextureView) {
        let capture = || -> Option<PixelReadback> {
            let range = view.range?;
            let t = &view.texture;
            let bc = crate::capture::bc_family(t.storage_format);
            let compatible_view = view.view_format.is_none_or(|format| {
                format == t.storage_format as u32
                    || t.storage_format == 27 && matches!(format, 28 | 29)
                    || t.storage_format == 60 && matches!(format, 61 | 62)
                    || bc.is_some_and(|family| crate::capture::bc_family(format as i32) == Some(family))
            });
            if (bc.is_none() && !matches!(t.storage_format, 10 | 26..=29 | 41 | 42 | 54 | 57 | 60..=62)) || !compatible_view
                || range.first_mip != t.allocation_first_title_mip
                || range.first_slice != 0 || range.slice_count != 1 || range.plane != 0
            {
                return None;
            }
            let copy = crate::resource::peek_copy(t.resource as This)?;
            if copy.serial != t.host_generation || copy.texture.as_raw() as usize != t.host_object {
                return None;
            }
            let state = list.tracked_texture_state(&copy)?;
            let allowed = match view.usage {
                Usage::Rtv => state == D3D12_RESOURCE_STATE_RENDER_TARGET,
                Usage::Uav => state == D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                Usage::Srv => state.contains(D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE)
                    || state.contains(D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE),
            };
            if !allowed {
                return None;
            }
            let [width, height] = t.storage;
            let w = u32::try_from(width).ok()?;
            let h = u32::try_from(height).ok()?;
            if w == 0 || h == 0 {
                return None;
            }
            let points = probe_points(self.region, w, h);
            let host = crate::host::host()?;
            let copy_source = D3D12_RESOURCE_STATE_COPY_SOURCE;
            // SAFETY: the exact allocation is held in the list's state table. Return it
            // to the recorded state before the title's next command.
            let buffer = unsafe {
                list.list.ResourceBarrier(&[crate::host::transition(&copy.texture, state, copy_source)]);
                let buffer = crate::capture::probe_points(&host.device, &list.list, &copy.texture, &points);
                list.list.ResourceBarrier(&[crate::host::transition(&copy.texture, copy_source, state)]);
                buffer?
            };
            Some(PixelReadback {
                frame: self.frame, recording_id: self.recording_id, probe: self.probe, shader: self.shader,
                phase, texture: t.clone(), root: view.root, descriptor: view.descriptor_token,
                region: self.region, points, buffer,
            })
        };
        if let Some(readback) = capture() {
            list.pixel_readbacks.lock().unwrap_or_else(|e| e.into_inner()).reads.push(readback);
        } else {
            tracing::info!(
                frame = self.frame, recording_id = self.recording_id, probe = self.probe,
                shader = self.shader, phase, view = ?view,
                "Scene pixel probe skipped: no matching tracked color mip-0 view"
            );
        }
    }
}

struct PixelReadback {
    frame: u64,
    recording_id: u64,
    probe: u64,
    shader: &'static str,
    phase: &'static str,
    texture: Texture,
    root: Option<(u8, u32)>,
    descriptor: Option<[u32; 2]>,
    region: ProbeRegion,
    points: [[u32; 2]; 9],
    buffer: ID3D12Resource,
}

const DRAW_RECORD_BYTES: usize = size_of::<D3D12_DRAW_ARGUMENTS>();
const DRAW_STATS_OFFSET: usize = 2 * DRAW_RECORD_BYTES;
const DRAW_OCCLUSION_OFFSET: usize = DRAW_STATS_OFFSET + size_of::<D3D12_QUERY_DATA_PIPELINE_STATISTICS>();
const DRAW_READBACK_BYTES: usize = DRAW_OCCLUSION_OFFSET + size_of::<u64>();

pub(crate) struct DrawReadback {
    frame: u64,
    recording_id: u64,
    shader: &'static str,
    title_argument_address: u64,
    counted: bool,
    buffer: ID3D12Resource,
    stats: Option<ID3D12QueryHeap>,
    occlusion: Option<ID3D12QueryHeap>,
}

/// The translated draw record and the title argument buffer at ExecuteIndirect.
pub(crate) fn material_draw_args(
    list: &HostList,
    pipeline: &crate::pipeline::host::HostPipeline,
    (args, offset): (&ID3D12Resource, u64),
    (source, source_offset): (&ID3D12Resource, u64),
    title_argument_address: u64,
    counted: bool,
) -> Option<DrawReadback> {
    const SKIN: &str = "01999631eaafe981";
    const SKIN_ALT: &str = "e3bcc5316b65b7b0";
    const TILED: &str = "1cd9bc634417a981";
    let frame = pixel_frame()?;
    let shader = pipeline.stages.iter().find_map(|stage| match stage.shader.hash.as_str() {
        SKIN => Some(SKIN),
        SKIN_ALT => Some(SKIN_ALT),
        TILED => Some(TILED),
        _ => None,
    })?;

    static DRAWS: AtomicU64 = AtomicU64::new(0);
    next_row(&DRAWS, PIXEL_PROBE_LIMIT, "material draw records")?;
    let host = crate::host::host()?;
    let bytes = DRAW_RECORD_BYTES as u64;
    let capture = || -> Option<ID3D12Resource> {
        // Both standalone and batched clamps leave this exact buffer in
        // INDIRECT_ARGUMENT for the ExecuteIndirect recorded next.
        let state = D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT;
        // SAFETY: the clamped allocation and its input shadow are both live.
        let (clamped_desc, source_desc) = unsafe { (args.GetDesc(), source.GetDesc()) };
        if clamped_desc.Dimension != D3D12_RESOURCE_DIMENSION_BUFFER
            || source_desc.Dimension != D3D12_RESOURCE_DIMENSION_BUFFER
            || offset.checked_add(bytes)? > clamped_desc.Width
            || source_offset.checked_add(bytes)? > source_desc.Width
        {
            return None;
        }
        let buffer = host.read_back_buffer(DRAW_READBACK_BYTES as u64)?;
        let copy = D3D12_RESOURCE_STATE_COPY_SOURCE;
        // SAFETY: the clamp's input shadow stays in COMMON/GENERIC_READ via
        // buffer promotion, and the clamped output returns to INDIRECT_ARGUMENT.
        unsafe {
            list.list.ResourceBarrier(&[crate::host::transition(args, state, copy)]);
            list.list.CopyBufferRegion(&buffer, 0, args, offset, bytes);
            list.list.CopyBufferRegion(&buffer, bytes, source, source_offset, bytes);
            list.list.ResourceBarrier(&[crate::host::transition(args, copy, state)]);
        }
        Some(buffer)
    };
    let Some(buffer) = capture() else {
        tracing::info!(frame, shader, title_argument_address, "Scene material indirect argument readback skipped");
        return None;
    };
    let query = |kind, heap_type| -> Option<ID3D12QueryHeap> {
        let mut heap: Option<ID3D12QueryHeap> = None;
        // SAFETY: a valid host device and direct command list with a fresh one-entry heap.
        unsafe {
            host.device.CreateQueryHeap(&D3D12_QUERY_HEAP_DESC { Type: heap_type, Count: 1, NodeMask: 0 }, &mut heap).ok()?;
            let heap = heap?;
            list.list.BeginQuery(&heap, kind, 0);
            Some(heap)
        }
    };
    Some(DrawReadback {
        frame, recording_id: list.tag_scene_recording(), shader, title_argument_address, counted, buffer,
        stats: query(D3D12_QUERY_TYPE_PIPELINE_STATISTICS, D3D12_QUERY_HEAP_TYPE_PIPELINE_STATISTICS),
        occlusion: query(D3D12_QUERY_TYPE_OCCLUSION, D3D12_QUERY_HEAP_TYPE_OCCLUSION),
    })
}

impl DrawReadback {
    pub(crate) fn after(self, list: &HostList) {
        for (query, kind, offset) in [
            (&self.stats, D3D12_QUERY_TYPE_PIPELINE_STATISTICS, DRAW_STATS_OFFSET),
            (&self.occlusion, D3D12_QUERY_TYPE_OCCLUSION, DRAW_OCCLUSION_OFFSET),
        ] {
            if let Some(heap) = query {
                // SAFETY: a matching BeginQuery was recorded immediately before the draw.
                unsafe {
                    list.list.EndQuery(heap, kind, 0);
                    list.list.ResolveQueryData(heap, kind, 0, 1, &self.buffer, offset as u64);
                }
            }
        }
        list.pixel_readbacks.lock().unwrap_or_else(|e| e.into_inner()).draws.push(self);
    }
}

struct DrawMeasurements {
    arguments: [u32; 4],
    original: [u32; 4],
    stats: Option<D3D12_QUERY_DATA_PIPELINE_STATISTICS>,
    samples_passed: Option<u64>,
}

fn read_draw_records(row: &DrawReadback) -> Option<DrawMeasurements> {
    let mut data = std::ptr::null_mut();
    // SAFETY: the list's fence completed, and all copies and resolves fit in this allocation.
    unsafe {
        row.buffer.Map(0, Some(&D3D12_RANGE { Begin: 0, End: DRAW_READBACK_BYTES }), Some(&mut data)).ok()?;
        let values = (!data.is_null()).then(|| {
            let data = data.cast::<u8>();
            DrawMeasurements {
                arguments: data.cast::<[u32; 4]>().read_unaligned(),
                original: data.add(DRAW_RECORD_BYTES).cast::<[u32; 4]>().read_unaligned(),
                stats: row.stats.as_ref().map(|_| data.add(DRAW_STATS_OFFSET).cast::<D3D12_QUERY_DATA_PIPELINE_STATISTICS>().read_unaligned()),
                samples_passed: row.occlusion.as_ref().map(|_| data.add(DRAW_OCCLUSION_OFFSET).cast::<u64>().read_unaligned()),
            }
        });
        row.buffer.Unmap(0, Some(&D3D12_RANGE { Begin: 0, End: 0 }));
        values
    }
}

/// Readbacks belong to the native list and are read at reset, after its last execution.
#[derive(Default)]
pub(crate) struct PixelReadbacks {
    reads: Vec<PixelReadback>,
    draws: Vec<DrawReadback>,
    last_submission: Option<(u64, u64)>,
}

impl PixelReadbacks {
    pub(crate) fn is_empty(&self) -> bool {
        self.reads.is_empty() && self.draws.is_empty()
    }

    fn submitted(&mut self, submission: u64, fence: u64, signal_queued: bool) {
        if !self.is_empty() {
            self.last_submission = signal_queued.then_some((submission, fence));
        }
    }

    pub(crate) fn finish(&mut self, completed: u64) {
        let reads = std::mem::take(&mut self.reads);
        let draws = std::mem::take(&mut self.draws);
        let submitted = self.last_submission.take();
        if reads.is_empty() && draws.is_empty() {
            return;
        }
        let Some((submission, fence)) = submitted.filter(|&(_, fence)| fence <= completed && completed != u64::MAX)
        else {
            tracing::info!(?submitted, completed, samples = reads.len() + draws.len(), "Scene readbacks discarded without completed submission");
            return;
        };
        for row in reads {
            let t = &row.texture;
            let rgba16_bits = (t.storage_format == 10)
                .then(|| crate::capture::read_half_probe(&row.buffer, row.points.len())).flatten();
            let packed_bits = crate::capture::read_packed_probe(&row.buffer, row.points.len(), t.storage_format);
            let bc_blocks = crate::capture::read_bc_probe(&row.buffer, row.points.len(), t.storage_format);
            let zero_bc_blocks = bc_blocks.as_ref().map(|blocks| blocks.iter().filter(|&&block| block == [0; 16]).count());
            let message = match row.region {
                ProbeRegion::Frame => "Scene HDR pixels",
                ProbeRegion::Window => "Scene DoF pixels",
                ProbeRegion::Lighting => "Scene lighting pixels",
                ProbeRegion::Material => "Scene material pixels",
            };
            tracing::info!(
                frame = row.frame, recording_id = row.recording_id, probe = row.probe,
                shader = row.shader, phase = row.phase, submission, fence, completed_through = completed,
                resource = t.resource, host_object = t.host_object, generation = t.host_generation,
                width = t.storage[0], height = t.storage[1], format = t.storage_format,
                host_mip = 0, root = ?row.root, descriptor = ?row.descriptor, points = ?row.points,
                ?rgba16_bits, ?packed_bits, ?bc_blocks, ?zero_bc_blocks, "{message}"
            );
        }
        for row in draws {
            let records = read_draw_records(&row);
            let arguments = records.as_ref().map(|record| record.arguments);
            let source_at_execute = records.as_ref().map(|record| record.original);
            let stats = records.as_ref().and_then(|record| record.stats.as_ref());
            let ia_vertices = stats.map(|s| s.IAVertices);
            let vs_invocations = stats.map(|s| s.VSInvocations);
            let clip_invocations = stats.map(|s| s.CInvocations);
            let clip_primitives = stats.map(|s| s.CPrimitives);
            let ps_invocations = stats.map(|s| s.PSInvocations);
            let samples_passed = records.and_then(|record| record.samples_passed);
            tracing::info!(
                frame = row.frame, recording_id = row.recording_id, shader = row.shader,
                title_argument_address = row.title_argument_address, counted = row.counted,
                submission, fence, completed_through = completed, ?arguments, ?source_at_execute,
                ?ia_vertices, ?vs_invocations, ?clip_invocations, ?clip_primitives, ?ps_invocations, ?samples_passed,
                "Scene material indirect arguments"
            );
        }
    }
}


pub(crate) fn submitted(
    runs: &[&HostList],
    submission: u64,
    fence: u64,
    signal_queued: bool,
) -> bool {
    if !enabled() {
        return false;
    }
    static ROWS: AtomicU64 = AtomicU64::new(0);
    let mut emitted = false;
    for (list_index, list) in runs.iter().enumerate() {
        let recording_id = list.scene_recording();
        if recording_id != 0 && pixels_enabled() {
            list.pixel_readbacks.lock().unwrap_or_else(|e| e.into_inner())
                .submitted(submission, fence, signal_queued);
        }
        if recording_id != 0 && next_row(&ROWS, SUBMIT_LIMIT, "submission lists").is_some() {
            emitted = true;
            tracing::info!(
                recording_id,
                list_index,
                submission,
                fence,
                signal_queued,
                "Scene host submit"
            );
        }
    }
    emitted
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texture_array_view_keeps_mip_slice_and_plane() {
        let texture = Texture {
            resource: 1,
            host_generation: 2,
            host_object: 3,
            storage: [2560, 1440],
            storage_format: 24,
            flags: 1,
            allocation_first_title_mip: 0,
            allocation_mip_count: 6,
            allocation_array_size: 4,
        };
        let words = [
            24,
            D3D12_SRV_DIMENSION_TEXTURE2DARRAY.0 as u32,
            0,
            0,
            2,
            3,
            1,
            2,
            0,
            0,
        ];
        let view = TextureView::new(texture, Usage::Srv, Some((1, 0)), Some(&words));
        let range = view.range.unwrap();
        assert_eq!(
            (
                range.first_mip,
                range.mip_count,
                range.first_slice,
                range.slice_count,
                range.plane
            ),
            (2, 3, 1, 2, 0)
        );
        assert_eq!(view.first_mip_storage, Some([640, 360]));
        assert_eq!(
            raster_bound([0.0, 0.0, 640.0, 360.0], [10, 20, 700, 400], [640, 360]),
            Some([10.0, 20.0, 640.0, 360.0])
        );
    }
}
