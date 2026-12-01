//! PresentX draws the interface over the scene. The planes can use different
//! color spaces and can arrive in either order.

use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::ID3DBlob;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::{PCSTR, s};

use crate::host::Host;

const SOURCE: &str = r#"
#define RS "RootConstants(num32BitConstants=2, b0, visibility=SHADER_VISIBILITY_PIXEL), DescriptorTable(SRV(t0, numDescriptors=2), visibility=SHADER_VISIBILITY_PIXEL), StaticSampler(s0, filter=FILTER_MIN_MAG_MIP_LINEAR, addressU=TEXTURE_ADDRESS_CLAMP, addressV=TEXTURE_ADDRESS_CLAMP)"
cbuffer SceneSettings : register(b0) { float sharpen; uint spaces; };
Texture2D<float4> scene : register(t0);
Texture2D<float4> over : register(t1);
SamplerState smooth_ : register(s0);
static const float M1 = 0.1593017578125;
static const float M2 = 78.84375;
static const float C1 = 0.8359375;
static const float C2 = 18.8515625;
static const float C3 = 18.6875;
static const float PAPER_WHITE = 203.0;
static const float3x3 TO_2020 = { 0.627404, 0.329283, 0.043313, 0.069097, 0.919540, 0.011362, 0.016391, 0.088013, 0.895595 };
static const float3x3 TO_709 = { 1.660491, -0.587641, -0.072850, -0.124550, 1.132900, -0.008349, -0.018151, -0.100579, 1.118730 };
float3 from_pq(float3 e) {
    float3 p = pow(saturate(e), 1.0 / M2);
    return 10000.0 * pow(max(p - C1, 0.0) / (C2 - C3 * p), 1.0 / M1);
}
float3 to_pq(float3 n) {
    float3 p = pow(saturate(n / 10000.0), M1);
    return pow((C1 + C2 * p) / (1.0 + C3 * p), M2);
}
float3 from_srgb(float3 c) {
    c = saturate(c);
    return lerp(c / 12.92, pow((c + 0.055) / 1.055, 2.4), step(0.04045, c));
}
float3 to_srgb(float3 c) {
    c = saturate(c);
    return lerp(c * 12.92, 1.055 * pow(c, 1.0 / 2.4) - 0.055, step(0.0031308, c));
}
float3 in_nits(float3 c, bool pq) {
    return pq ? from_pq(c) : mul(TO_2020, from_srgb(c)) * PAPER_WHITE;
}
struct V { float4 at : SV_Position; float2 uv : TEXCOORD0; };
[RootSignature(RS)]
V vs(uint id : SV_VertexID) {
    V v;
    v.uv = float2((id << 1) & 2, id & 2);
    v.at = float4(v.uv * float2(2, -2) + float2(-1, 1), 0, 1);
    return v;
}
[RootSignature(RS)]
float4 ps(V v) : SV_Target {
    float4 s = scene.SampleLevel(smooth_, v.uv, 0);
    if (sharpen > 0.0 && (spaces & 1) == 0) {
        uint width, height;
        scene.GetDimensions(width, height);
        float2 pixel = 1.0 / float2(width, height);
        float3 n = scene.SampleLevel(smooth_, v.uv - float2(0.0, pixel.y), 0).rgb;
        float3 b = scene.SampleLevel(smooth_, v.uv + float2(0.0, pixel.y), 0).rgb;
        float3 l = scene.SampleLevel(smooth_, v.uv - float2(pixel.x, 0.0), 0).rgb;
        float3 r = scene.SampleLevel(smooth_, v.uv + float2(pixel.x, 0.0), 0).rgb;
        float3 lo = min(s.rgb, min(min(n, b), min(l, r)));
        float3 hi = max(s.rgb, max(max(n, b), max(l, r)));
        float3 contrast = sqrt(saturate(min(lo, 1.0 - hi) / max(hi, 1e-4)));
        float3 weight = contrast * (-sharpen * 0.2);
        s.rgb = saturate((s.rgb + (n + b + l + r) * weight) / (1.0 + 4.0 * weight));
    }
    float4 o = over.SampleLevel(smooth_, v.uv, 0);
    float a = saturate(o.a);
    if (spaces == 0) {
        return float4(saturate(o.rgb + s.rgb * (1 - a)), 1);
    }
    // Input UI is premultiplied in its encoded space. Blend the two
    // layers in linear light before encoding for the swap chain.
    float3 ui = (spaces & 16) != 0 ? to_srgb(o.rgb) : o.rgb;
    float3 base = (spaces & 8) != 0 ? to_srgb(s.rgb) : s.rgb;
    float3 ui_nits = in_nits(ui / max(a, 1e-6), (spaces & 2) != 0) * a;
    float3 nits = ui_nits + in_nits(base, (spaces & 1) != 0) * (1 - a);
    return float4((spaces & 4) != 0 ? to_pq(nits) : to_srgb(mul(TO_709, nits) / PAPER_WHITE), 1);
}
"#;

pub(crate) fn alpha_bits(format: DXGI_FORMAT) -> u8 {
    match format {
        DXGI_FORMAT_R16G16B16A16_FLOAT | DXGI_FORMAT_R16G16B16A16_UNORM => 16,
        DXGI_FORMAT_R8G8B8A8_UNORM | DXGI_FORMAT_R8G8B8A8_UNORM_SRGB |
        DXGI_FORMAT_R8G8B8A8_TYPELESS | DXGI_FORMAT_B8G8R8A8_UNORM |
        DXGI_FORMAT_B8G8R8A8_UNORM_SRGB | DXGI_FORMAT_B8G8R8A8_TYPELESS => 8,
        DXGI_FORMAT_R10G10B10A2_UNORM | DXGI_FORMAT_R10G10B10A2_TYPELESS => 2,
        _ => 0,
    }
}

pub(crate) const HDR10: DXGI_COLOR_SPACE_TYPE = DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020;

/// VIctory-LITE 99099e9: five taps on the scaled scene before the UI blend.
/// At native size the compositor keeps the original sample.
fn scene_sharpen(scene: (u64, u32), output: (u32, u32)) -> f32 {
    let (width, height) = scene;
    if width < 2 || height < 2 || output.0 == 0 || output.1 == 0 {
        return 0.0;
    }
    let scale = (width as f32 / output.0 as f32).min(height as f32 / output.1 as f32);
    (1.0 - scale).clamp(0.0, 0.5) * 0.8
}

fn picture_rect(scene: (u64, u32), output: (u32, u32)) -> (u32, u32) {
    let (sw, sh) = (scene.0.max(1), u64::from(scene.1.max(1)));
    let (w, h) = (u64::from(output.0), u64::from(output.1));
    if w * sh <= h * sw {
        (output.0, (w * sh / sw).max(1) as u32)
    } else {
        ((h * sw / sh).max(1) as u32, output.1)
    }
}

pub(crate) struct Composer {
    root: ID3D12RootSignature,
    pso: ID3D12PipelineState,
    views: Vec<ID3D12DescriptorHeap>,
    step: u32,
}
// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Composer {}
// SAFETY: as above.
unsafe impl Sync for Composer {}

fn compile(entry: PCSTR, target: PCSTR) -> windows::core::Result<ID3DBlob> {
    let mut code: Option<ID3DBlob> = None;
    // SAFETY: the source and names live through the call; the out pointer is
    // ours.
    unsafe {
        D3DCompile(
            SOURCE.as_ptr().cast(),
            SOURCE.len(),
            s!("compose"),
            None,
            None,
            entry,
            target,
            0,
            0,
            &mut code,
            None,
        )?;
    }
    code.ok_or_else(windows::core::Error::empty)
}

impl Composer {
    pub(crate) fn new(host: &Host, format: DXGI_FORMAT) -> windows::core::Result<Self> {
        let (vs, ps) = (
            compile(s!("vs"), s!("vs_5_1"))?,
            compile(s!("ps"), s!("ps_5_1"))?,
        );
        // SAFETY: the blobs' own bytes, alive through the calls.
        unsafe {
            let bytes = |b: &ID3DBlob| {
                std::slice::from_raw_parts(b.GetBufferPointer().cast::<u8>(), b.GetBufferSize())
            };
            let device = &host.device;
            let root: ID3D12RootSignature = device.CreateRootSignature(0, bytes(&vs))?;
            let code = |b: &ID3DBlob| D3D12_SHADER_BYTECODE {
                pShaderBytecode: b.GetBufferPointer(),
                BytecodeLength: b.GetBufferSize(),
            };
            let mut desc = D3D12_GRAPHICS_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::transmute_copy(&root),
                VS: code(&vs),
                PS: code(&ps),
                SampleMask: u32::MAX,
                RasterizerState: D3D12_RASTERIZER_DESC {
                    FillMode: D3D12_FILL_MODE_SOLID,
                    CullMode: D3D12_CULL_MODE_NONE,
                    ..Default::default()
                },
                PrimitiveTopologyType: D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
                NumRenderTargets: 1,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                ..Default::default()
            };
            desc.RTVFormats[0] = format;
            desc.BlendState.RenderTarget[0].RenderTargetWriteMask =
                D3D12_COLOR_WRITE_ENABLE_ALL.0 as u8;
            let pso = device.CreateGraphicsPipelineState(&desc)?;
            Ok(Composer {
                root,
                pso,
                views: Vec::new(),
                step: device
                    .GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV),
            })
        }
    }

    /// Each presenter command-list slot owns its own pair of SRVs. The swap
    /// chain may have several outstanding presents; the slot is selected by
    /// the completion fence, and its descriptors are only overwritten on reuse.
    pub(crate) fn record(
        &mut self,
        host: &Host,
        slot: usize,
        list: &ID3D12GraphicsCommandList,
        planes: [(&ID3D12Resource, DXGI_FORMAT); 2],
        back: &ID3D12Resource,
        (width, height): (u32, u32),
        colors: [bool; 3],
    ) -> windows::core::Result<()> {
        while self.views.len() <= slot {
            let heap = unsafe {
                host.device
                    .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                        Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                        NumDescriptors: 2,
                        Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                        NodeMask: 0,
                    })?
            };
            self.views.push(heap);
        }
        let views = &self.views[slot];
        // SAFETY: an open list; the views are made in slots no frame in flight
        // reads; live textures.
        unsafe {
            let scene = planes[0].0.GetDesc();
            let (picture_width, picture_height) = picture_rect((scene.Width, scene.Height), (width, height));
            let sharpen = scene_sharpen((scene.Width, scene.Height), (picture_width, picture_height));
            let (cpu, gpu) = (
                views.GetCPUDescriptorHandleForHeapStart(),
                views.GetGPUDescriptorHandleForHeapStart(),
            );
            for (i, plane) in planes.iter().enumerate() {
                let at = D3D12_CPU_DESCRIPTOR_HANDLE {
                    ptr: cpu.ptr + (i * self.step as usize),
                };
                let desc = D3D12_SHADER_RESOURCE_VIEW_DESC {
                    Format: plane.1,
                    ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
                    Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
                    Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                        Texture2D: D3D12_TEX2D_SRV {
                            MipLevels: 1,
                            ..Default::default()
                        },
                    },
                };
                host.device
                    .CreateShaderResourceView(Some(plane.0), Some(&desc), at);
            }
            let rtv = host.rtv(Some(back), None);
            if (picture_width, picture_height) != (width, height) {
                list.ClearRenderTargetView(rtv, &[0.0, 0.0, 0.0, 1.0], None);
            }
            list.OMSetRenderTargets(1, Some(&rtv), false, None);
            list.SetDescriptorHeaps(&[Some(views.clone())]);
            list.SetGraphicsRootSignature(&self.root);
            list.SetPipelineState(&self.pso);
            list.SetGraphicsRoot32BitConstant(0, sharpen.to_bits(), 0);
            let mut spaces = u32::from(colors[0]) | (u32::from(colors[1]) << 1) | (u32::from(colors[2]) << 2);
            if spaces != 0 {
                for (index, &(_, format)) in planes.iter().enumerate() {
                    if matches!(format, DXGI_FORMAT_R8G8B8A8_UNORM_SRGB | DXGI_FORMAT_B8G8R8A8_UNORM_SRGB) {
                        spaces |= 1 << (index + 3);
                    }
                }
            }
            list.SetGraphicsRoot32BitConstant(0, spaces, 1);
            list.SetGraphicsRootDescriptorTable(1, gpu);
            list.IASetPrimitiveTopology(
                windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
            );
            list.RSSetViewports(&[D3D12_VIEWPORT {
                TopLeftX: (width - picture_width) as f32 * 0.5,
                TopLeftY: (height - picture_height) as f32 * 0.5,
                Width: picture_width as f32,
                Height: picture_height as f32,
                MaxDepth: 1.0,
                ..Default::default()
            }]);
            list.RSSetScissorRects(&[windows::Win32::Foundation::RECT {
                left: 0,
                top: 0,
                right: width as i32,
                bottom: height as i32,
            }]);
            list.DrawInstanced(3, 1, 0, 0);
        }
        Ok(())
    }
}

/// Select a legal float-sampled view of a display plane, preserving a typed
/// resource's format. Typeless resources use the corresponding display type.
pub(crate) fn view(d: &D3D12_RESOURCE_DESC) -> Option<DXGI_FORMAT> {
    if d.Dimension != D3D12_RESOURCE_DIMENSION_TEXTURE2D
        || d.DepthOrArraySize != 1
        || d.SampleDesc.Count != 1
        || d.Flags.contains(D3D12_RESOURCE_FLAG_DENY_SHADER_RESOURCE)
    {
        return None;
    }
    match d.Format.0 {
        9 => Some(DXGI_FORMAT_R16G16B16A16_FLOAT),
        23 => Some(DXGI_FORMAT_R10G10B10A2_UNORM),
        27 => Some(DXGI_FORMAT_R8G8B8A8_UNORM),
        90 => Some(DXGI_FORMAT_B8G8R8A8_UNORM),
        10 | 11 | 13 | 24 | 26 | 28 | 29 | 31 | 67 | 87 | 91 => Some(d.Format),
        _ => None,
    }
}

#[cfg(all(test, feature = "diagnostics"))]
mod tests {
    use super::*;

    #[test]
    fn sharpens_only_when_the_scene_is_scaled_up() {
        assert_eq!(scene_sharpen((1920, 1080), (1920, 1080)), 0.0);
        assert_eq!(scene_sharpen((3840, 2160), (1920, 1080)), 0.0);
        assert_eq!(scene_sharpen((1, 720), (1920, 1080)), 0.0);
        assert!(scene_sharpen((1280, 720), (1920, 1080)) > 0.0);
        assert!(scene_sharpen((960, 540), (1920, 1080)) <= 0.4);
        assert_eq!(picture_rect((1920, 1080), (1200, 1200)), (1200, 675));
        assert_eq!(picture_rect((1920, 1080), (2560, 1080)), (1920, 1080));
    }

    #[test]
    fn composes_scaled_premultiplied_plane_on_gpu() {
        let Some(host) = crate::host::host() else {
            eprintln!("skipping display-plane readback: no D3D12 device");
            return;
        };
        let format = DXGI_FORMAT_R8G8B8A8_UNORM;
        let mut compositor = Composer::new(host, format).unwrap();
        let list = host.new_list().unwrap();
        let texture = |width: u64, height: u32| -> ID3D12Resource {
            let mut resource = None;
            let desc = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                Width: width,
                Height: height,
                DepthOrArraySize: 1,
                MipLevels: 1,
                Format: format,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
                ..Default::default()
            };
            unsafe {
                host.device
                    .CreateCommittedResource(
                        &D3D12_HEAP_PROPERTIES {
                            Type: D3D12_HEAP_TYPE_DEFAULT,
                            ..Default::default()
                        },
                        D3D12_HEAP_FLAG_NONE,
                        &desc,
                        D3D12_RESOURCE_STATE_RENDER_TARGET,
                        None,
                        &mut resource,
                    )
                    .unwrap()
            };
            resource.unwrap()
        };
        // Overlay a half-red base with transparent, half-opaque green and
        // fully opaque blue pixels.
        let base = texture(3, 1);
        let overlay = texture(3, 1);
        let output = texture(3, 1);
        let target = D3D12_RESOURCE_STATE_RENDER_TARGET;
        let read = D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE;
        let cmds = &list.list;
        unsafe {
            cmds.ClearRenderTargetView(host.rtv(Some(&base), None), &[0.5, 0.0, 0.0, 1.0], None);
            let overlay_rtv = host.rtv(Some(&overlay), None);
            let colors = [
                [0.0, 0.0, 0.0, 0.0],
                [0.0, 0.5, 0.0, 0.5],
                [0.0, 0.0, 1.0, 1.0],
            ];
            for (i, color) in colors.iter().enumerate() {
                let rect = windows::Win32::Foundation::RECT {
                    left: i as i32,
                    right: i as i32 + 1,
                    top: 0,
                    bottom: 1,
                };
                cmds.ClearRenderTargetView(overlay_rtv, color, Some(&[rect]));
            }
            cmds.ResourceBarrier(&[
                crate::host::transition(&base, target, read),
                crate::host::transition(&overlay, target, read),
            ]);
            compositor
                .record(
                    host,
                    0,
                    cmds,
                    [(&base, format), (&overlay, format)],
                    &output,
                    (3, 1),
                    [false; 3],
                )
                .unwrap();
            cmds.ResourceBarrier(&[crate::host::transition(
                &output,
                target,
                D3D12_RESOURCE_STATE_COPY_SOURCE,
            )]);
            let (buffer, footprint) =
                crate::capture::read_back(&host.device, cmds, &output).unwrap();
            list.close();
            host.execute(&[&list]);
            host.device.GetDeviceRemovedReason().unwrap();
            let mut mapped = std::ptr::null_mut();
            buffer.Map(0, None, Some(&mut mapped)).unwrap();
            let start = mapped.cast::<u8>().add(footprint.Offset as usize);
            let pixels: [u8; 12] = std::slice::from_raw_parts(start, 12).try_into().unwrap();
            buffer.Unmap(0, None);
            for (actual, expected) in pixels
                .iter()
                .zip([128, 0, 0, 255, 64, 128, 0, 255, 0, 0, 255, 255])
            {
                assert!(
                    actual.abs_diff(expected) <= 1,
                    "unexpected composite {pixels:?}"
                );
            }
            eprintln!("D3D12 display-plane readback RGBA: {pixels:?}");
        }

        // A scaled edge exercises the five taps. The opaque UI pixel keeps
        // its exact value even where that edge is sharpened underneath it.
        let (base, overlay, output) = (texture(2, 2), texture(4, 4), texture(4, 4));
        let list = host.new_list().unwrap();
        let cmds = &list.list;
        let rect = |left, right, bottom| windows::Win32::Foundation::RECT {
            left, right, top: 0, bottom,
        };
        unsafe {
            let base_rtv = host.rtv(Some(&base), None);
            let overlay_rtv = host.rtv(Some(&overlay), None);
            cmds.ClearRenderTargetView(base_rtv, &[0.65, 0.65, 0.65, 1.0], None);
            cmds.ClearRenderTargetView(base_rtv, &[0.25, 0.25, 0.25, 1.0], Some(&[rect(0, 1, 2)]));
            cmds.ClearRenderTargetView(overlay_rtv, &[0.0; 4], None);
            cmds.ClearRenderTargetView(overlay_rtv, &[0.0, 0.0, 1.0, 1.0], Some(&[rect(3, 4, 4)]));
            cmds.ResourceBarrier(&[
                crate::host::transition(&base, target, read),
                crate::host::transition(&overlay, target, read),
            ]);
            compositor.record(host, 0, cmds, [(&base, format), (&overlay, format)], &output, (4, 4), [false; 3]).unwrap();
            cmds.ResourceBarrier(&[crate::host::transition(
                &output, target, D3D12_RESOURCE_STATE_COPY_SOURCE,
            )]);
            let (buffer, footprint) = crate::capture::read_back(&host.device, cmds, &output).unwrap();
            list.close();
            host.execute(&[&list]);
            host.device.GetDeviceRemovedReason().unwrap();
            let mut mapped = std::ptr::null_mut();
            buffer.Map(0, None, Some(&mut mapped)).unwrap();
            let start = mapped.cast::<u8>().add(footprint.Offset as usize);
            let pixels: [u8; 16] = std::slice::from_raw_parts(start, 16).try_into().unwrap();
            buffer.Unmap(0, None);
            assert!(pixels[4] < 88, "the scaled scene edge should sharpen: {pixels:?}");
            assert_eq!(&pixels[12..], &[0, 0, 255, 255]);
            eprintln!("D3D12 sharpened scene with opaque UI RGBA: {pixels:?}");
        }

        // 0.5 PQ represents about 92 nits, which is visibly lighter than
        // 0.5 sRGB when mapped to a 203-nit white. Exercise the HDR-to-SDR
        // branch on any D3D12 adapter without requiring an HDR monitor.
        let (scene, ui, output) = (texture(1, 1), texture(1, 1), texture(1, 1));
        let list = host.new_list().unwrap();
        let cmds = &list.list;
        unsafe {
            cmds.ClearRenderTargetView(host.rtv(Some(&scene), None), &[0.5, 0.5, 0.5, 1.0], None);
            cmds.ClearRenderTargetView(host.rtv(Some(&ui), None), &[0.0; 4], None);
            cmds.ResourceBarrier(&[
                crate::host::transition(&scene, target, read),
                crate::host::transition(&ui, target, read),
            ]);
            compositor.record(host, 0, cmds, [(&scene, format), (&ui, format)], &output, (1, 1), [true, false, false]).unwrap();
            cmds.ResourceBarrier(&[crate::host::transition(&output, target, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
            let (buffer, footprint) = crate::capture::read_back(&host.device, cmds, &output).unwrap();
            list.close();
            host.execute(&[&list]);
            let mut mapped = std::ptr::null_mut();
            buffer.Map(0, None, Some(&mut mapped)).unwrap();
            let rgba = mapped.cast::<[u8; 4]>().byte_add(footprint.Offset as usize).read();
            buffer.Unmap(0, None);
            assert!(rgba[..3].iter().all(|channel| (171..=190).contains(channel)), "{rgba:?}");
            assert_eq!(rgba[3], 255);
            eprintln!("D3D12 HDR plane mapped to SDR RGBA: {rgba:?}");
        }
    }
}
