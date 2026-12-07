//! The map drawn with wgpu inside GPUI's main render pass, through
//! `gpui_wgpu::WgpuCustomPainter`. The shader is `map.wgsl`.

use std::any::Any;
use std::sync::{Arc, Mutex};

use gpui_wgpu::{WgpuCustomPaint, WgpuCustomPaintInfo, WgpuCustomPainter, WgpuCustomPrepare, wgpu};

use crate::map::{Am1, MIP_LEVELS, TERRAINS, TILE, Tiles, ViewUniform};

pub const BACKEND: &str = "wgpu";

/// The value to pass to `Window::paint_custom` every frame.
pub fn new_paint(
    map: Arc<Am1>,
    tiles: Tiles,
    view: Arc<Mutex<ViewUniform>>,
) -> Arc<dyn Any + Send + Sync> {
    WgpuCustomPaint::new(Arc::new(MapPainter {
        map,
        tiles,
        view,
        gpu: Mutex::new(None),
    }))
}

struct Gpu {
    pipeline: wgpu::RenderPipeline,
    bind_group: wgpu::BindGroup,
    view_buffer: wgpu::Buffer,
    uploaded_view: ViewUniform,
}

/// The map's GPU side. Shared between the view, which sets [`Self::view`] while
/// painting, and the renderer, which calls `prepare` and `paint`.
struct MapPainter {
    map: Arc<Am1>,
    tiles: Tiles,
    view: Arc<Mutex<ViewUniform>>,
    gpu: Mutex<Option<Gpu>>,
}

impl MapPainter {
    fn create_gpu(&self, cx: &mut WgpuCustomPrepare<'_>) -> Gpu {
        let device = cx.device;
        let queue = cx.queue;

        // One byte per cell, four to a word.
        let mut packed = vec![0u32; self.map.terrain.len().div_ceil(4)];
        for (index, terrain) in self.map.terrain.iter().enumerate() {
            packed[index / 4] |= (*terrain as u32) << ((index % 4) * 8);
        }
        let cell_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("map cells"),
            size: (packed.len() * 4) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(&cell_buffer, 0, bytemuck::cast_slice(&packed));

        let view_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("map view"),
            size: size_of::<ViewUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        // Not an sRGB format, to match the render target: values pass through as
        // they are in the file, as GPUI's own image sprites do.
        let atlas = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("map atlas"),
            size: wgpu::Extent3d {
                width: TILE,
                height: TILE,
                depth_or_array_layers: TERRAINS,
            },
            mip_level_count: MIP_LEVELS,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            // Bound as an array even on devices that fix the view dimension at
            // creation.
            texture_binding_view_dimension: Some(wgpu::TextureViewDimension::D2Array),
        });
        for (layer, chain) in self.tiles.iter().enumerate() {
            for (level, image) in chain.iter().enumerate() {
                queue.write_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: &atlas,
                        mip_level: level as u32,
                        origin: wgpu::Origin3d {
                            x: 0,
                            y: 0,
                            z: layer as u32,
                        },
                        aspect: wgpu::TextureAspect::All,
                    },
                    image.as_raw(),
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(4 * image.width()),
                        rows_per_image: Some(image.height()),
                    },
                    wgpu::Extent3d {
                        width: image.width(),
                        height: image.height(),
                        depth_or_array_layers: 1,
                    },
                );
            }
        }
        let atlas_view = atlas.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        // Nearest when magnified, so zoomed-in pixel art stays crisp; mipmapped
        // when minified, so zoomed-out tiles do not shimmer.
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("map atlas"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });

        let fragment = wgpu::ShaderStages::FRAGMENT;
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("map"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: fragment,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: fragment,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: fragment,
                    ty: wgpu::BindingType::Texture {
                        multisampled: false,
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: fragment,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("map"),
            layout: &layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: view_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: cell_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&atlas_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
            ],
        });

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("map"),
            source: wgpu::ShaderSource::Wgsl(include_str!("map.wgsl").into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("map"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("map"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: cx.targets.color_format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: Some(cx.targets.depth_stencil_state()),
            multisample: wgpu::MultisampleState {
                count: cx.targets.sample_count,
                ..Default::default()
            },
            multiview_mask: None,
            cache: None,
        });

        Gpu {
            pipeline,
            bind_group,
            view_buffer,
            uploaded_view: ViewUniform::default(),
        }
    }
}

impl WgpuCustomPainter for MapPainter {
    fn prepare(&self, cx: &mut WgpuCustomPrepare<'_>) {
        let mut gpu = self.gpu.lock().unwrap();
        let gpu = gpu.get_or_insert_with(|| self.create_gpu(cx));
        let view = *self.view.lock().unwrap();
        if view != gpu.uploaded_view {
            cx.queue
                .write_buffer(&gpu.view_buffer, 0, bytemuck::bytes_of(&view));
            gpu.uploaded_view = view;
        }
    }

    fn paint(&self, pass: &mut wgpu::RenderPass<'_>, _info: &WgpuCustomPaintInfo) {
        let gpu = self.gpu.lock().unwrap();
        let Some(gpu) = gpu.as_ref() else {
            return;
        };
        pass.set_pipeline(&gpu.pipeline);
        pass.set_bind_group(0, &gpu.bind_group, &[]);
        pass.draw(0..4, 0..1);
    }
}
