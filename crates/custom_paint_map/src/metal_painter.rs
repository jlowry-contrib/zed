//! The map drawn with Metal inside GPUI's render pass, through
//! `gpui_apple::MetalCustomPainter`. The shaders are `map.metal`, compiled from
//! source when the painter first prepares.

use std::any::Any;
use std::ptr::{self, NonNull};
use std::sync::{Arc, Mutex};

use anyhow::{Context as _, Result, anyhow};
use gpui_apple::{
    MetalCustomPaint, MetalCustomPaintContext, MetalCustomPainter, MetalCustomPrepare,
    MetalCustomTargets,
};
use objc2::Message as _;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_foundation::NSString;
use objc2_metal::{
    MTLDevice, MTLLibrary, MTLOrigin, MTLPixelFormat, MTLPrimitiveType, MTLRegion,
    MTLRenderCommandEncoder, MTLRenderPipelineDescriptor, MTLRenderPipelineState,
    MTLSamplerAddressMode, MTLSamplerDescriptor, MTLSamplerMinMagFilter, MTLSamplerMipFilter,
    MTLSamplerState, MTLSize, MTLTexture, MTLTextureDescriptor, MTLTextureType, MTLTextureUsage,
};

use crate::map::{Am1, MIP_LEVELS, TERRAINS, TILE, Tiles, ViewUniform};

pub const BACKEND: &str = "Metal";

const SHADER_SOURCE: &str = include_str!("map.metal");

/// The value to pass to `Window::paint_custom` every frame.
pub fn new_paint(
    map: Arc<Am1>,
    tiles: Tiles,
    view: Arc<Mutex<ViewUniform>>,
) -> Arc<dyn Any + Send + Sync> {
    MetalCustomPaint::new(Arc::new(MapPainter {
        map,
        tiles,
        view,
        gpu: Mutex::new(None),
    }))
}

struct Gpu {
    /// The device these resources belong to. Each window's renderer has its
    /// own device, which may differ between windows on different GPUs.
    device: Retained<ProtocolObject<dyn MTLDevice>>,
    /// The pass these pipelines were made for.
    targets: MetalCustomTargets,
    pipeline: Retained<ProtocolObject<dyn MTLRenderPipelineState>>,
    /// The map's terrain, one `R8Uint` texel per cell.
    cells: Retained<ProtocolObject<dyn MTLTexture>>,
    /// One layer per terrain, with mips.
    atlas: Retained<ProtocolObject<dyn MTLTexture>>,
    sampler: Retained<ProtocolObject<dyn MTLSamplerState>>,
}

// SAFETY: Metal resources may be used from any thread (Apple's "Metal Best
// Practices": textures and other resources are thread-safe to reference).
// objc2-metal marks devices, pipelines and samplers `Send + Sync` but not
// textures; they are written once, at creation, and only read afterwards.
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
    fn create_gpu(
        &self,
        device: &ProtocolObject<dyn MTLDevice>,
        targets: MetalCustomTargets,
    ) -> Result<Gpu> {
        let library = device
            .newLibraryWithSource_options_error(&NSString::from_str(SHADER_SOURCE), None)
            .map_err(|error| anyhow!("compiling map.metal: {error:?}"))?;
        let function = |name: &str| {
            library
                .newFunctionWithName(&NSString::from_str(name))
                .with_context(|| format!("no function {name} in map.metal"))
        };
        let descriptor = MTLRenderPipelineDescriptor::new();
        descriptor.setLabel(Some(&NSString::from_str("custom_paint_map")));
        descriptor.setVertexFunction(Some(&*function("map_vertex")?));
        descriptor.setFragmentFunction(Some(&*function("map_fragment")?));
        // Opaque: blending stays off, so the shader's color is written as it is.
        targets.configure(&descriptor);
        let pipeline = device
            .newRenderPipelineStateWithDescriptor_error(&descriptor)
            .map_err(|error| anyhow!("creating the map pipeline: {error:?}"))?;

        let map = &self.map;
        let cells = new_texture(
            device,
            MTLTextureType::Type2D,
            MTLPixelFormat::R8Uint,
            (map.width, map.height),
            1,
            1,
        )?;
        // SAFETY: the region is the whole of level 0, and `terrain` holds one
        // byte per cell, `width` bytes per row.
        unsafe {
            cells.replaceRegion_mipmapLevel_withBytes_bytesPerRow(
                region(map.width, map.height),
                0,
                NonNull::from(map.terrain.as_slice()).cast(),
                map.width as usize,
            );
        }

        // Not an sRGB format, to match the render target: values pass through
        // as they are in the file, as GPUI's own image sprites do.
        let atlas = new_texture(
            device,
            MTLTextureType::Type2DArray,
            MTLPixelFormat::RGBA8Unorm,
            (TILE, TILE),
            MIP_LEVELS,
            TERRAINS,
        )?;
        anyhow::ensure!(self.tiles.len() == TERRAINS as usize);
        for (layer, levels) in self.tiles.iter().enumerate() {
            anyhow::ensure!(levels.len() == MIP_LEVELS as usize);
            for (level, image) in levels.iter().enumerate() {
                let bytes_per_row = 4 * image.width() as usize;
                // SAFETY: the region is the whole of this level, whose size the
                // image has, and the image holds `bytes_per_row` × height bytes.
                unsafe {
                    atlas.replaceRegion_mipmapLevel_slice_withBytes_bytesPerRow_bytesPerImage(
                        region(image.width(), image.height()),
                        level,
                        layer,
                        NonNull::from(image.as_raw().as_slice()).cast(),
                        bytes_per_row,
                        bytes_per_row * image.height() as usize,
                    );
                }
            }
        }

        // Nearest when magnified, so zoomed-in pixel art stays crisp;
        // mipmapped when minified, so zoomed-out tiles do not shimmer.
        let sampler_descriptor = MTLSamplerDescriptor::new();
        sampler_descriptor.setMinFilter(MTLSamplerMinMagFilter::Linear);
        sampler_descriptor.setMagFilter(MTLSamplerMinMagFilter::Nearest);
        sampler_descriptor.setMipFilter(MTLSamplerMipFilter::Linear);
        sampler_descriptor.setSAddressMode(MTLSamplerAddressMode::ClampToEdge);
        sampler_descriptor.setTAddressMode(MTLSamplerAddressMode::ClampToEdge);
        sampler_descriptor.setRAddressMode(MTLSamplerAddressMode::ClampToEdge);
        let sampler = device
            .newSamplerStateWithDescriptor(&sampler_descriptor)
            .context("creating the atlas sampler")?;

        Ok(Gpu {
            device: device.retain(),
            targets,
            pipeline,
            cells,
            atlas,
            sampler,
        })
    }
}

fn region(width: u32, height: u32) -> MTLRegion {
    MTLRegion {
        origin: MTLOrigin { x: 0, y: 0, z: 0 },
        size: MTLSize {
            width: width as usize,
            height: height as usize,
            depth: 1,
        },
    }
}

/// A texture the shaders only read, filled from the CPU with `replaceRegion`.
fn new_texture(
    device: &ProtocolObject<dyn MTLDevice>,
    texture_type: MTLTextureType,
    format: MTLPixelFormat,
    (width, height): (u32, u32),
    mip_levels: u32,
    layers: u32,
) -> Result<Retained<ProtocolObject<dyn MTLTexture>>> {
    let descriptor = MTLTextureDescriptor::new();
    descriptor.setTextureType(texture_type);
    descriptor.setPixelFormat(format);
    descriptor.setUsage(MTLTextureUsage::ShaderRead);
    // SAFETY: the sizes are those of the map and its tiles, far below Metal's
    // limits (16384 texels a side, 2048 layers), and the mip count fits the size.
    unsafe {
        descriptor.setWidth(width as usize);
        descriptor.setHeight(height as usize);
        descriptor.setMipmapLevelCount(mip_levels as usize);
        descriptor.setArrayLength(layers as usize);
    }
    device
        .newTextureWithDescriptor(&descriptor)
        .with_context(|| format!("creating a {width}×{height} {format:?} texture"))
}

impl MetalCustomPainter for MapPainter {
    fn prepare(&self, cx: &MetalCustomPrepare<'_>) {
        let mut gpu = self.gpu.lock().unwrap();
        if gpu
            .as_ref()
            .is_some_and(|gpu| !ptr::eq(&*gpu.device, cx.device) || gpu.targets != cx.targets)
        {
            *gpu = None;
        }
        if gpu.is_none() {
            match self.create_gpu(cx.device, cx.targets) {
                Ok(created) => *gpu = Some(created),
                Err(error) => log::error!("creating the map's Metal resources: {error:#}"),
            }
        }
    }

    fn paint(&self, cx: &MetalCustomPaintContext<'_>) {
        let gpu = self.gpu.lock().unwrap();
        let Some(gpu) = gpu.as_ref() else {
            return;
        };
        // The view goes in with the draw, so frames still queued on the GPU
        // keep the values they were encoded with.
        let view = *self.view.lock().unwrap();
        let encoder: &ProtocolObject<dyn MTLRenderCommandEncoder> = cx.encoder;
        encoder.setRenderPipelineState(&gpu.pipeline);
        // SAFETY: `View` in map.metal has `ViewUniform`'s layout and is
        // fragment buffer 0; the textures and sampler match the shader's slots,
        // and the command buffer retains them until the frame completes.
        unsafe {
            encoder.setFragmentBytes_length_atIndex(
                NonNull::from(&view).cast(),
                size_of::<ViewUniform>(),
                0,
            );
            encoder.setFragmentTexture_atIndex(Some(&gpu.cells), 0);
            encoder.setFragmentTexture_atIndex(Some(&gpu.atlas), 1);
            encoder.setFragmentSamplerState_atIndex(Some(&gpu.sampler), 0);
            encoder.drawPrimitives_vertexStart_vertexCount(MTLPrimitiveType::TriangleStrip, 0, 4);
        }
    }
}
