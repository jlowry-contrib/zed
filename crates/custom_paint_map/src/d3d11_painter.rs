//! The map drawn with Direct3D 11 between GPUI's own draws, through
//! `gpui_d3d11::D3D11CustomPainter`. The shaders are `map.hlsl`, compiled at
//! build time.

use std::any::Any;
use std::sync::{Arc, Mutex};

use anyhow::{Context as _, Result};
use gpui_d3d11::{
    D3D11CustomPaint, D3D11CustomPaintContext, D3D11CustomPainter, D3D11CustomPrepare,
};
use windows::Win32::Graphics::{
    Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP,
    Direct3D11::{
        D3D11_BIND_CONSTANT_BUFFER, D3D11_BIND_SHADER_RESOURCE, D3D11_BUFFER_DESC,
        D3D11_COMPARISON_NEVER, D3D11_FILTER_MIN_LINEAR_MAG_POINT_MIP_LINEAR, D3D11_FLOAT32_MAX,
        D3D11_SAMPLER_DESC, D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE_ADDRESS_CLAMP,
        D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_USAGE_IMMUTABLE, ID3D11Buffer,
        ID3D11Device, ID3D11PixelShader, ID3D11SamplerState, ID3D11ShaderResourceView,
        ID3D11Texture2D, ID3D11VertexShader,
    },
    Dxgi::Common::{
        DXGI_FORMAT, DXGI_FORMAT_R8_UINT, DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC,
    },
};

use crate::map::{Am1, MIP_LEVELS, TERRAINS, TILE, Tiles, ViewUniform};

pub const BACKEND: &str = "Direct3D 11";

const VERTEX_SHADER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/map_vs.cso"));
const PIXEL_SHADER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/map_ps.cso"));

/// The value to pass to `Window::paint_custom` every frame.
pub fn new_paint(
    map: Arc<Am1>,
    tiles: Tiles,
    view: Arc<Mutex<ViewUniform>>,
) -> Arc<dyn Any + Send + Sync> {
    D3D11CustomPaint::new(Arc::new(MapPainter {
        map,
        tiles,
        view,
        gpu: Mutex::new(None),
    }))
}

struct Gpu {
    /// The device these resources belong to. The renderer replaces its device
    /// when it recovers from losing it, and then they must be made again.
    device: ID3D11Device,
    vertex_shader: ID3D11VertexShader,
    pixel_shader: ID3D11PixelShader,
    view_buffer: ID3D11Buffer,
    /// The map's terrain, one `R8_UINT` texel per cell.
    cells: ID3D11ShaderResourceView,
    /// One layer per terrain, with mips.
    atlas: ID3D11ShaderResourceView,
    sampler: ID3D11SamplerState,
    uploaded_view: Option<ViewUniform>,
}

// SAFETY: the renderer calls the painter only from the thread that draws the
// window. The device is free-threaded; the immediate context, which is not, is
// only reached through the renderer on that thread.
unsafe impl Send for Gpu {}

/// The map's GPU side. Shared between the view, which writes `view` while
/// painting, and the renderer, which calls `prepare` and `paint`.
struct MapPainter {
    map: Arc<Am1>,
    tiles: Tiles,
    view: Arc<Mutex<ViewUniform>>,
    gpu: Mutex<Option<Gpu>>,
}

impl MapPainter {
    fn create_gpu(&self, device: &ID3D11Device) -> Result<Gpu> {
        unsafe {
            let mut vertex_shader = None;
            device
                .CreateVertexShader(VERTEX_SHADER, None, Some(&mut vertex_shader))
                .context("creating the map vertex shader")?;
            let mut pixel_shader = None;
            device
                .CreatePixelShader(PIXEL_SHADER, None, Some(&mut pixel_shader))
                .context("creating the map pixel shader")?;

            let mut view_buffer = None;
            device.CreateBuffer(
                &D3D11_BUFFER_DESC {
                    ByteWidth: size_of::<ViewUniform>() as u32,
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut view_buffer),
            )?;

            let map = &self.map;
            let cells = create_texture(
                device,
                map.width,
                map.height,
                1,
                1,
                DXGI_FORMAT_R8_UINT,
                &[D3D11_SUBRESOURCE_DATA {
                    pSysMem: map.terrain.as_ptr().cast(),
                    SysMemPitch: map.width,
                    SysMemSlicePitch: 0,
                }],
            )?;

            // Subresources go by layer, then by mip level within a layer. Not an
            // sRGB format, to match the render target: values pass through as
            // they are in the file, as GPUI's own image sprites do.
            let levels: Vec<D3D11_SUBRESOURCE_DATA> = self
                .tiles
                .iter()
                .flatten()
                .map(|image| D3D11_SUBRESOURCE_DATA {
                    pSysMem: image.as_raw().as_ptr().cast(),
                    SysMemPitch: 4 * image.width(),
                    SysMemSlicePitch: 0,
                })
                .collect();
            let atlas = create_texture(
                device,
                TILE,
                TILE,
                MIP_LEVELS,
                TERRAINS,
                DXGI_FORMAT_R8G8B8A8_UNORM,
                &levels,
            )?;

            // Nearest when magnified, so zoomed-in pixel art stays crisp;
            // mipmapped when minified, so zoomed-out tiles do not shimmer.
            let mut sampler = None;
            device.CreateSamplerState(
                &D3D11_SAMPLER_DESC {
                    Filter: D3D11_FILTER_MIN_LINEAR_MAG_POINT_MIP_LINEAR,
                    AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                    AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                    AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                    MipLODBias: 0.0,
                    MaxAnisotropy: 1,
                    ComparisonFunc: D3D11_COMPARISON_NEVER,
                    BorderColor: [0.0; 4],
                    MinLOD: 0.0,
                    MaxLOD: D3D11_FLOAT32_MAX,
                },
                Some(&mut sampler),
            )?;

            Ok(Gpu {
                device: device.clone(),
                vertex_shader: vertex_shader.context("no vertex shader")?,
                pixel_shader: pixel_shader.context("no pixel shader")?,
                view_buffer: view_buffer.context("no view buffer")?,
                cells,
                atlas,
                sampler: sampler.context("no sampler")?,
                uploaded_view: None,
            })
        }
    }
}

/// An immutable 2D texture (an array when `layers` > 1) and its shader view.
unsafe fn create_texture(
    device: &ID3D11Device,
    width: u32,
    height: u32,
    mip_levels: u32,
    layers: u32,
    format: DXGI_FORMAT,
    data: &[D3D11_SUBRESOURCE_DATA],
) -> Result<ID3D11ShaderResourceView> {
    anyhow::ensure!(data.len() == (mip_levels * layers) as usize);
    let mut texture: Option<ID3D11Texture2D> = None;
    let mut view = None;
    unsafe {
        device.CreateTexture2D(
            &D3D11_TEXTURE2D_DESC {
                Width: width,
                Height: height,
                MipLevels: mip_levels,
                ArraySize: layers,
                Format: format,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_IMMUTABLE,
                BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            },
            Some(data.as_ptr()),
            Some(&mut texture),
        )?;
        // No description: the view covers every level and, for an array, every
        // layer, as a Texture2DArray.
        device.CreateShaderResourceView(&texture.context("no texture")?, None, Some(&mut view))?;
    }
    view.context("no texture view")
}

impl D3D11CustomPainter for MapPainter {
    fn prepare(&self, cx: &D3D11CustomPrepare<'_>) {
        let mut gpu = self.gpu.lock().unwrap();
        if gpu.as_ref().is_some_and(|gpu| &gpu.device != cx.device) {
            *gpu = None;
        }
        if gpu.is_none() {
            match self.create_gpu(cx.device) {
                Ok(created) => *gpu = Some(created),
                Err(error) => {
                    log::error!("creating the map's Direct3D 11 resources: {error:#}");
                    return;
                }
            }
        }
        let Some(gpu) = gpu.as_mut() else {
            return;
        };
        let view = *self.view.lock().unwrap();
        if gpu.uploaded_view != Some(view) {
            unsafe {
                cx.context.UpdateSubresource(
                    &gpu.view_buffer,
                    0,
                    None,
                    (&raw const view).cast(),
                    0,
                    0,
                );
            }
            gpu.uploaded_view = Some(view);
        }
    }

    fn paint(&self, cx: &D3D11CustomPaintContext<'_>) {
        let gpu = self.gpu.lock().unwrap();
        let Some(gpu) = gpu.as_ref() else {
            return;
        };
        let context = cx.context;
        unsafe {
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            context.IASetInputLayout(None);
            context.VSSetShader(&gpu.vertex_shader, None);
            context.PSSetShader(&gpu.pixel_shader, None);
            context.PSSetConstantBuffers(0, Some(&[Some(gpu.view_buffer.clone())]));
            context
                .PSSetShaderResources(0, Some(&[Some(gpu.cells.clone()), Some(gpu.atlas.clone())]));
            context.PSSetSamplers(0, Some(&[Some(gpu.sampler.clone())]));
            // Opaque: the default blend state writes the shader's color as it is.
            context.OMSetBlendState(None, None, 0xFFFF_FFFF);
            context.Draw(4, 0);
            // Leave no view of the map bound where GPUI's shaders look.
            context.PSSetShaderResources(0, Some(&[None, None]));
        }
    }
}
