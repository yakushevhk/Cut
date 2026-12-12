//! Experimental wgpu compositor for the future incremental realtime renderer.
//!
//! The FFmpeg backend remains the correctness reference. This module composites
//! decoded RGBA layers on GPU with canvas-space translation, scale, rotation,
//! opacity, and the main blend modes used by the editor model.

use wgpu::util::DeviceExt;

#[derive(Debug, Clone)]
pub struct GpuLayer {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
    pub x: f32,
    pub y: f32,
    pub scale_x: f32,
    pub scale_y: f32,
    pub rotation_degrees: f32,
    pub opacity: f32,
    pub blend_mode: crate::model::BlendMode,
}

pub struct GpuCompositor {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::RenderPipeline,
    bind_group_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
}

impl GpuCompositor {
    pub fn new() -> Result<Self, String> {
        pollster::block_on(Self::new_async())
    }

    async fn new_async() -> Result<Self, String> {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: wgpu::Backends::all(),
            ..Default::default()
        });
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: None,
                force_fallback_adapter: false,
            })
            .await
            .map_err(|error| format!("no suitable GPU adapter: {error}"))?;
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("rustcut-compositor-device"),
                required_features: wgpu::Features::empty(),
                required_limits: wgpu::Limits::default(),
                memory_hints: wgpu::MemoryHints::Performance,
                trace: wgpu::Trace::Off,
            })
            .await
            .map_err(|error| format!("GPU device creation failed: {error}"))?;
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("rustcut-compositor-shader"),
            source: wgpu::ShaderSource::Wgsl(COMPOSITOR_SHADER.into()),
        });
        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("rustcut-compositor-layout"),
            entries: &[
                texture_entry(0),
                texture_entry(1),
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(48),
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("rustcut-compositor-pipeline-layout"),
            bind_group_layouts: &[&bind_group_layout],
            push_constant_ranges: &[],
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("rustcut-compositor-pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("rustcut-compositor-sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Ok(Self {
            device,
            queue,
            pipeline,
            bind_group_layout,
            sampler,
        })
    }

    /// Composite layers in painter order and return tightly packed canvas RGBA pixels.
    pub fn composite(
        &self,
        width: u32,
        height: u32,
        layers: &[GpuLayer],
    ) -> Result<Vec<u8>, String> {
        if width == 0 || height == 0 {
            return Err("canvas dimensions must be non-zero".into());
        }
        let size = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        let usages = wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::COPY_DST;
        let textures = [
            self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("rustcut-compositor-a"),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: usages,
                view_formats: &[],
            }),
            self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("rustcut-compositor-b"),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: usages,
                view_formats: &[],
            }),
        ];
        self.clear_texture(&textures[0], width, height);
        self.clear_texture(&textures[1], width, height);
        let mut source_index = 0usize;
        for (layer_index, layer) in layers.iter().enumerate() {
            if layer.width == 0
                || layer.height == 0
                || layer.pixels.len() != layer.width as usize * layer.height as usize * 4
            {
                return Err(format!("layer {layer_index} has invalid RGBA dimensions"));
            }
            let target_index = 1 - source_index;
            self.composite_layer(
                &textures[source_index],
                &textures[target_index],
                layer,
                width,
                height,
                layer_index,
            )?;
            source_index = target_index;
        }
        self.read_texture(&textures[source_index], width, height)
    }

    fn clear_texture(&self, texture: &wgpu::Texture, width: u32, height: u32) {
        let zeroes = vec![0u8; width as usize * height as usize * 4];
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &zeroes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * 4),
                rows_per_image: Some(height),
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
    }

    fn composite_layer(
        &self,
        base: &wgpu::Texture,
        target: &wgpu::Texture,
        layer: &GpuLayer,
        canvas_width: u32,
        canvas_height: u32,
        layer_index: usize,
    ) -> Result<(), String> {
        let layer_size = wgpu::Extent3d {
            width: layer.width,
            height: layer.height,
            depth_or_array_layers: 1,
        };
        let layer_texture = self.device.create_texture_with_data(
            &self.queue,
            &wgpu::TextureDescriptor {
                label: Some("rustcut-layer-texture"),
                size: layer_size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            &layer.pixels,
        );
        let params = compositor_params(layer, canvas_width, canvas_height);
        let uniform = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("rustcut-compositor-uniform"),
                contents: &params,
                usage: wgpu::BufferUsages::UNIFORM,
            });
        let base_view = base.create_view(&Default::default());
        let layer_view = layer_texture.create_view(&Default::default());
        let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("rustcut-compositor-bind-group"),
            layout: &self.bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&base_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&layer_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: uniform.as_entire_binding(),
                },
            ],
        });
        let target_view = target.create_view(&Default::default());
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("rustcut-compositor-encoder"),
            });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("rustcut-compositor-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                occlusion_query_set: None,
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &bind_group, &[]);
            pass.draw(0..3, 0..1);
        }
        self.queue.submit([encoder.finish()]);
        self.device
            .poll(wgpu::PollType::Wait)
            .map_err(|error| format!("GPU compositing layer {layer_index} failed: {error}"))?;
        Ok(())
    }

    fn read_texture(
        &self,
        texture: &wgpu::Texture,
        width: u32,
        height: u32,
    ) -> Result<Vec<u8>, String> {
        let unpadded_row = width as usize * 4;
        let padded_row = unpadded_row.div_ceil(256) * 256;
        let buffer_size = padded_row * height as usize;
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("rustcut-compositor-readback"),
            size: buffer_size as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("rustcut-readback-encoder"),
            });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_row as u32),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit([encoder.finish()]);
        let slice = buffer.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        self.device
            .poll(wgpu::PollType::Wait)
            .map_err(|error| format!("GPU readback failed: {error}"))?;
        let data = slice.get_mapped_range();
        let mut output = vec![0u8; width as usize * height as usize * 4];
        for row in 0..height as usize {
            let source = row * padded_row;
            let target = row * unpadded_row;
            output[target..target + unpadded_row]
                .copy_from_slice(&data[source..source + unpadded_row]);
        }
        drop(data);
        buffer.unmap();
        Ok(output)
    }
}

fn texture_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

fn compositor_params(layer: &GpuLayer, canvas_width: u32, canvas_height: u32) -> [u8; 48] {
    let values = [
        canvas_width as f32,
        canvas_height as f32,
        layer.width as f32,
        layer.height as f32,
        layer.x,
        layer.y,
        layer.scale_x.max(0.001),
        layer.scale_y.max(0.001),
        layer.rotation_degrees.to_radians(),
        layer.opacity.clamp(0.0, 1.0),
        blend_mode_number(layer.blend_mode) as f32,
        0.0,
    ];
    let mut bytes = [0u8; 48];
    for (index, value) in values.iter().enumerate() {
        bytes[index * 4..index * 4 + 4].copy_from_slice(&value.to_le_bytes());
    }
    bytes
}

fn blend_mode_number(mode: crate::model::BlendMode) -> u32 {
    use crate::model::BlendMode;
    match mode {
        BlendMode::Normal => 0,
        BlendMode::Add => 1,
        BlendMode::Multiply => 2,
        BlendMode::Screen => 3,
        BlendMode::Overlay => 4,
        BlendMode::Darken => 5,
        BlendMode::Lighten => 6,
        BlendMode::Difference => 7,
        BlendMode::Exclusion => 8,
        BlendMode::SoftLight => 9,
        BlendMode::HardLight => 10,
        BlendMode::Dodge => 11,
        BlendMode::Burn => 12,
        BlendMode::Subtract => 13,
    }
}

const COMPOSITOR_SHADER: &str = r#"
struct Params {
    canvas: vec2<f32>,
    layer: vec2<f32>,
    translation: vec2<f32>,
    scale: vec2<f32>,
    rotation: f32,
    opacity: f32,
    blend_mode: f32,
    padding: f32,
};

@group(0) @binding(0) var base_texture: texture_2d<f32>;
@group(0) @binding(1) var layer_texture: texture_2d<f32>;
@group(0) @binding(2) var texture_sampler: sampler;
@group(0) @binding(3) var<uniform> params: Params;

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VertexOutput {
    var positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -3.0),
        vec2<f32>(-1.0, 1.0),
        vec2<f32>(3.0, 1.0)
    );
    let position = positions[index];
    var output: VertexOutput;
    output.position = vec4<f32>(position, 0.0, 1.0);
    output.uv = vec2<f32>(position.x * 0.5 + 0.5, 0.5 - position.y * 0.5);
    return output;
}

fn overlay_channel(base: f32, top: f32, mode: u32) -> f32 {
    if mode == 1u { return min(base + top, 1.0); }
    if mode == 2u { return base * top; }
    if mode == 3u { return 1.0 - (1.0 - base) * (1.0 - top); }
    if mode == 4u {
        if base < 0.5 { return 2.0 * base * top; }
        return 1.0 - 2.0 * (1.0 - base) * (1.0 - top);
    }
    if mode == 5u { return min(base, top); }
    if mode == 6u { return max(base, top); }
    if mode == 7u { return abs(base - top); }
    if mode == 8u { return base + top - 2.0 * base * top; }
    if mode == 9u {
        if top < 0.5 { return base - (1.0 - 2.0 * top) * base * (1.0 - base); }
        let d = select(sqrt(base), 1.0 - (1.0 - 2.0 * (base - 0.5)) * (1.0 - base), base > 0.25);
        return base + (2.0 * top - 1.0) * (d - base);
    }
    if mode == 10u {
        if top < 0.5 { return 2.0 * base * top; }
        return 1.0 - 2.0 * (1.0 - base) * (1.0 - top);
    }
    if mode == 11u { return select(min(1.0, base / max(1.0 - top, 0.0001)), 1.0, top >= 1.0); }
    if mode == 12u { return select(1.0 - min(1.0, (1.0 - base) / max(top, 0.0001)), 0.0, top <= 0.0); }
    if mode == 13u { return max(base - top, 0.0); }
    return top;
}

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    let base = textureSample(base_texture, texture_sampler, input.uv);
    let pixel = input.uv * params.canvas;
    var centered = (pixel - params.canvas * 0.5 - params.translation) / params.scale;
    let cosine = cos(-params.rotation);
    let sine = sin(-params.rotation);
    centered = vec2<f32>(
        centered.x * cosine - centered.y * sine,
        centered.x * sine + centered.y * cosine
    );
    let layer_uv = (centered + params.layer * 0.5) / params.layer;
    var top = vec4<f32>(0.0);
    if layer_uv.x >= 0.0 && layer_uv.x <= 1.0 && layer_uv.y >= 0.0 && layer_uv.y <= 1.0 {
        top = textureSample(layer_texture, texture_sampler, layer_uv);
    }
    top = vec4<f32>(top.rgb, top.a * params.opacity);
    let mode = u32(params.blend_mode + 0.5);
    let blended = vec3<f32>(
        overlay_channel(base.r, top.r, mode),
        overlay_channel(base.g, top.g, mode),
        overlay_channel(base.b, top.b, mode)
    );
    let out_alpha = top.a + base.a * (1.0 - top.a);
    if out_alpha <= 0.00001 {
        return vec4<f32>(0.0);
    }
    let rgb = (blended * top.a + base.rgb * base.a * (1.0 - top.a)) / out_alpha;
    return vec4<f32>(rgb, out_alpha);
}
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn composites_overlay_when_adapter_available() {
        let Ok(compositor) = GpuCompositor::new() else {
            return;
        };
        let red = GpuLayer {
            width: 64,
            height: 64,
            pixels: [255, 0, 0, 255].repeat(64 * 64),
            x: 0.0,
            y: 0.0,
            scale_x: 1.0,
            scale_y: 1.0,
            rotation_degrees: 0.0,
            opacity: 1.0,
            blend_mode: crate::model::BlendMode::Normal,
        };
        let mut blue = red.clone();
        blue.width = 16;
        blue.height = 16;
        blue.pixels = [0, 0, 255, 255].repeat(16 * 16);
        let output = compositor.composite(64, 64, &[red, blue]).unwrap();
        let center = (32 * 64 + 32) * 4;
        assert_eq!(&output[center..center + 3], &[0, 0, 255]);
        let corner = 0;
        assert_eq!(&output[corner..corner + 3], &[255, 0, 0]);
    }

    #[test]
    fn params_are_48_bytes() {
        let layer = GpuLayer {
            width: 1,
            height: 1,
            pixels: vec![255, 0, 0, 255],
            x: 0.0,
            y: 0.0,
            scale_x: 1.0,
            scale_y: 1.0,
            rotation_degrees: 0.0,
            opacity: 1.0,
            blend_mode: crate::model::BlendMode::Normal,
        };
        assert_eq!(compositor_params(&layer, 16, 16).len(), 48);
    }
}
