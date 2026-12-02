use super::{Display, GraphicsAdapter, Hardware, HardwareRequirement};

#[derive(Default)]
struct GraphicsProbe {
    adapter: Option<GraphicsAdapter>,
    missing_requirement: Option<HardwareRequirement>,
}

pub fn detect() -> (Hardware, Option<HardwareRequirement>) {
    let graphics = graphics_adapter();
    let memory = memory_sample();
    let pc = Hardware {
        gpu: graphics.adapter,
        display: current_display(),
        cpu_name: None,
        logical_cores: std::thread::available_parallelism().map_or(0, |n| n.get()),
        memory_bytes: memory.map_or(0, |m| m.total),
        available_bytes: memory.map(|m| m.physical),
        commit_bytes: memory.map(|m| m.commit),
    };
    (pc, graphics.missing_requirement)
}

#[derive(Clone, Copy)]
pub(super) struct Memory {
    pub total: u64,
    pub physical: u64,
    pub commit: u64,
}

#[cfg(windows)]
pub(super) fn memory_sample() -> Option<Memory> {
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut status = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: the correctly sized output is writable for the duration of the query.
    unsafe { GlobalMemoryStatusEx(&mut status) }.ok()?;
    Some(Memory {
        total: status.ullTotalPhys,
        physical: status.ullAvailPhys,
        commit: status.ullAvailPageFile,
    })
}

#[cfg(not(windows))]
pub(super) fn memory_sample() -> Option<Memory> {
    None
}

#[cfg(windows)]
fn current_display() -> Option<Display> {
    use windows::Win32::Graphics::Gdi::{DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW};
    use windows::core::PCWSTR;

    let mut mode = DEVMODEW {
        dmSize: size_of::<DEVMODEW>() as u16,
        ..Default::default()
    };
    // SAFETY: DEVMODEW is sized and writable. A null device selects the current display.
    unsafe { EnumDisplaySettingsW(PCWSTR::null(), ENUM_CURRENT_SETTINGS, &mut mode) }
        .as_bool()
        .then_some(Display {
            width: mode.dmPelsWidth,
            height: mode.dmPelsHeight,
            refresh_hz: (mode.dmDisplayFrequency > 1).then_some(mode.dmDisplayFrequency),
        })
}

#[cfg(not(windows))]
fn current_display() -> Option<Display> {
    None
}

#[cfg(windows)]
fn graphics_adapter() -> GraphicsProbe {
    use windows::Win32::Graphics::{
        Direct3D::D3D_FEATURE_LEVEL_12_0,
        Direct3D12::{D3D12CreateDevice, ID3D12Device},
        Dxgi::{
            CreateDXGIFactory2, DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_CREATE_FACTORY_FLAGS,
            DXGI_ERROR_NOT_FOUND, DXGI_ERROR_UNSUPPORTED, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
            IDXGIAdapter1, IDXGIDevice, IDXGIFactory6,
        },
    };
    use windows::core::Interface;

    let mut complete = true;
    // SAFETY: all interfaces come from DXGI, and D3D12 receives a valid device out pointer.
    // Match the engine's high-performance D3D12 adapter selection, including on hybrid laptops.
    unsafe {
        let factory: IDXGIFactory6 = match CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)) {
            Ok(factory) => factory,
            Err(_) => return GraphicsProbe::default(),
        };
        for index in 0.. {
            let adapter: IDXGIAdapter1 = match factory
                .EnumAdapterByGpuPreference(index, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE)
            {
                Ok(adapter) => adapter,
                Err(error) if error.code() == DXGI_ERROR_NOT_FOUND => {
                    return GraphicsProbe {
                        adapter: None,
                        missing_requirement: complete.then_some(HardwareRequirement::Direct3d12),
                    };
                }
                Err(_) => return GraphicsProbe::default(),
            };
            let Ok(desc) = adapter.GetDesc1() else {
                complete = false;
                continue;
            };
            if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
                continue;
            }
            let mut device: Option<ID3D12Device> = None;
            if let Err(error) = D3D12CreateDevice(&adapter, D3D_FEATURE_LEVEL_12_0, &mut device) {
                complete &= error.code() == DXGI_ERROR_UNSUPPORTED;
                continue;
            }
            let Some(device) = device else {
                complete = false;
                continue;
            };
            let name = String::from_utf16_lossy(&desc.Description)
                .trim_end_matches('\0')
                .trim()
                .to_owned();
            return GraphicsProbe {
                adapter: Some(GraphicsAdapter {
                    frame_generation_limit: if desc.VendorId == 0x10de {
                        frame_generation_limit(&name)
                    } else {
                        1
                    },
                    name,
                    dedicated_bytes: desc.DedicatedVideoMemory as u64,
                    budget_bytes: complete.then(|| local_budget(&adapter)).flatten(),
                    device_id: [desc.VendorId, desc.DeviceId, desc.SubSysId, desc.Revision],
                    driver: if complete {
                        adapter
                            .CheckInterfaceSupport(&IDXGIDevice::IID)
                            .ok()
                            .filter(|version| *version != 0)
                    } else {
                        None
                    },
                }),
                // If an earlier adapter could not be tested, it might actually be selected.
                missing_requirement: if complete {
                    graphics_requirement(&device)
                } else {
                    None
                },
            };
        }
    }
    GraphicsProbe::default()
}

/// WDDM's current per-process local budget. CurrentUsage here belongs to
/// the probing process, not the future game. Do not subtract it as global use.
#[cfg(windows)]
fn local_budget(adapter: &windows::Win32::Graphics::Dxgi::IDXGIAdapter1) -> Option<u64> {
    use windows::Win32::Graphics::Dxgi::{
        DXGI_MEMORY_SEGMENT_GROUP_LOCAL, DXGI_QUERY_VIDEO_MEMORY_INFO, IDXGIAdapter3,
    };
    use windows::core::Interface;
    let adapter: IDXGIAdapter3 = adapter.cast().ok()?;
    let mut info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
    // SAFETY: node zero, live adapter, writable output structure.
    unsafe { adapter.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut info) }.ok()?;
    (info.Budget != 0).then_some(info.Budget)
}

#[cfg(windows)]
fn graphics_requirement(
    device: &windows::Win32::Graphics::Direct3D12::ID3D12Device,
) -> Option<HardwareRequirement> {
    use windows::Win32::Foundation::E_INVALIDARG;
    use windows::Win32::Graphics::Direct3D12::{
        D3D_SHADER_MODEL_6_6, D3D12_FEATURE_D3D12_OPTIONS7, D3D12_FEATURE_DATA_D3D12_OPTIONS7,
        D3D12_FEATURE_DATA_SHADER_MODEL, D3D12_FEATURE_SHADER_MODEL,
        D3D12_MESH_SHADER_TIER_NOT_SUPPORTED,
    };

    let mut model = D3D12_FEATURE_DATA_SHADER_MODEL {
        HighestShaderModel: D3D_SHADER_MODEL_6_6,
    };
    // SAFETY: the query receives the writable structure of its documented size.
    let result = unsafe {
        device.CheckFeatureSupport(
            D3D12_FEATURE_SHADER_MODEL,
            (&raw mut model).cast(),
            size_of_val(&model) as u32,
        )
    };
    let missing_shader_model = match result {
        Ok(()) => model.HighestShaderModel.0 < D3D_SHADER_MODEL_6_6.0,
        // An older D3D12 runtime returns E_INVALIDARG for a shader model it does not know.
        Err(error) => error.code() == E_INVALIDARG,
    };
    if missing_shader_model {
        return Some(HardwareRequirement::ShaderModel66);
    }

    let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS7::default();
    // SAFETY: the query receives the writable structure of its documented size.
    let result = unsafe {
        device.CheckFeatureSupport(
            D3D12_FEATURE_D3D12_OPTIONS7,
            (&raw mut options).cast(),
            size_of_val(&options) as u32,
        )
    };
    let missing_mesh_shaders = match result {
        Ok(()) => options.MeshShaderTier == D3D12_MESH_SHADER_TIER_NOT_SUPPORTED,
        Err(error) => error.code() == E_INVALIDARG,
    };
    missing_mesh_shaders.then_some(HardwareRequirement::MeshShaders)
}

#[cfg(not(windows))]
fn graphics_adapter() -> GraphicsProbe {
    GraphicsProbe::default()
}

pub fn frame_generation_limit(name: &str) -> u8 {
    let upper = name.to_ascii_uppercase();
    let Some(model) = upper
        .strip_prefix("NVIDIA GEFORCE RTX ")
        .or_else(|| upper.strip_prefix("GEFORCE RTX "))
        .and_then(|model| model.split_whitespace().next())
    else {
        return 1;
    };
    match model.parse::<u16>() {
        Ok(4000..=4999) => 2,
        Ok(5000..=5999) => 6,
        _ => 1,
    }
}
