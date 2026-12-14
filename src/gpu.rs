//! Experimental wgpu compositor for the future incremental realtime renderer.
//!
//! The FFmpeg backend remains the correctness reference. This module composites
//! decoded RGBA layers on GPU with canvas-space translation, scale, rotation,
//! opacity, and the main blend modes used by the editor model.

use crate::animation::{animated_property, sample_keyframes, speed_ramp_source_offset};
use crate::media::{probe_media, probe_media_lenient};
use crate::model::{AssetType, Clip, FitMode, Project};
use crate::render::{adjustment_effect_filters, clip_visual_prefilters};
use std::cell::RefCell;
use std::collections::HashMap;
use std::io::{BufReader, Read};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering as AtomicOrdering};
use std::sync::{Mutex, OnceLock};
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
    pub anchor_x: f32,
    pub anchor_y: f32,
    pub rotation_degrees: f32,
    pub opacity: f32,
    pub blend_mode: crate::model::BlendMode,
}

/// Persistent wgpu context: device, queue, and the single compositing
/// pipeline every frame reuses. One compositor is shared process-wide
/// (behind a OnceLock) because device creation costs hundreds of
/// milliseconds — and on this codebase's llvmpipe-only CI machines the
/// same code path still runs end to end, just in software.
///
/// Frames are composited on GPU but encoded by ffmpeg downstream: the
/// pipeline deliberately avoids hardware-encoder dependencies (nvenc
/// and friends), so the render path is identical on any machine.
pub struct GpuCompositor {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::RenderPipeline,
    bind_group_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    layer_texture_pool: Mutex<Vec<(u32, u32, wgpu::Texture)>>,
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
                        min_binding_size: wgpu::BufferSize::new(64),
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
            layer_texture_pool: Mutex::new(Vec::new()),
        })
    }

    /// Composite layers in painter order and return tightly packed canvas RGBA pixels.
    /// Composites one frame: uploads every layer to a pooled texture,
    /// runs the layer shader bottom-to-top, and reads back packed RGBA.
    /// Textures are pooled by size rather than reallocated per frame —
    /// export loops composite thousands of same-sized frames and pool
    /// hits turn per-frame allocation cost into a pointer swap.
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
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("rustcut-compositor-encoder"),
            });
        let mut borrowed_textures = Vec::new();
        let mut source_index = 0usize;
        for (layer_index, layer) in layers.iter().enumerate() {
            if layer.width == 0
                || layer.height == 0
                || layer.pixels.len() != layer.width as usize * layer.height as usize * 4
            {
                return Err(format!("layer {layer_index} has invalid RGBA dimensions"));
            }
            let target_index = 1 - source_index;
            borrowed_textures.push(self.encode_composite_layer(
                &mut encoder,
                &textures[source_index],
                &textures[target_index],
                layer,
                width,
                height,
            ));
            source_index = target_index;
        }
        self.queue.submit([encoder.finish()]);
        self.device
            .poll(wgpu::PollType::Wait)
            .map_err(|error| format!("GPU compositing failed: {error}"))?;
        if let Ok(mut pool) = self.layer_texture_pool.lock() {
            for texture in borrowed_textures {
                if pool.len() < 32 {
                    pool.push((texture.width(), texture.height(), texture));
                }
            }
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

    fn encode_composite_layer(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        base: &wgpu::Texture,
        target: &wgpu::Texture,
        layer: &GpuLayer,
        canvas_width: u32,
        canvas_height: u32,
    ) -> wgpu::Texture {
        let layer_size = wgpu::Extent3d {
            width: layer.width,
            height: layer.height,
            depth_or_array_layers: 1,
        };
        let reused = self.layer_texture_pool.lock().ok().and_then(|mut pool| {
            pool.iter()
                .position(|(width, height, _)| *width == layer.width && *height == layer.height)
                .map(|index| pool.remove(index).2)
        });
        let layer_texture = if let Some(texture) = reused {
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                &layer.pixels,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(layer.width * 4),
                    rows_per_image: Some(layer.height),
                },
                layer_size,
            );
            texture
        } else {
            self.device.create_texture_with_data(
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
            )
        };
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
        layer_texture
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

pub struct GpuPreviewFrame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

enum GpuPreviewItem {
    Layer(GpuLayer),
    Adjustment(Box<Clip>, f64),
}

/// Render a decoded project frame through the experimental GPU compositor.
///
/// This is a pragmatic hybrid: FFmpeg decodes media and evaluates pixel-filter
/// chains, while wgpu owns canvas-space transforms, blending and layer ordering.
/// Adjustment layers are applied between GPU compositing segments.
pub fn render_project_gpu_preview(
    project: &Project,
    time: f64,
    preview_scale: f64,
) -> Result<GpuPreviewFrame, String> {
    let compositor = shared_gpu_compositor()?;
    render_project_gpu_preview_depth(project, time, preview_scale, 0, compositor)
}

/// Composite non-primary project layers over an already rendered primary base.
///
/// The base is treated as the bottom-most layer, preserving adjustment-layer
/// ordering while allowing playback to reuse the persistent primary decoder.
pub fn composite_project_gpu_over_base(
    project: &Project,
    time: f64,
    preview_scale: f64,
    base_rgba: &[u8],
    base_width: u32,
    base_height: u32,
) -> Result<GpuPreviewFrame, String> {
    let compositor = shared_gpu_compositor()?;
    composite_project_gpu_over_base_depth(
        project,
        time,
        preview_scale,
        base_rgba,
        base_width,
        base_height,
        0,
        compositor,
    )
}

fn shared_gpu_compositor() -> Result<&'static GpuCompositor, String> {
    static COMPOSITOR: OnceLock<Result<GpuCompositor, String>> = OnceLock::new();
    COMPOSITOR
        .get_or_init(GpuCompositor::new)
        .as_ref()
        .map_err(Clone::clone)
}

fn gpu_canvas_size(project: &Project, preview_scale: f64) -> (u32, u32) {
    let scale_factor = preview_scale.clamp(0.1, 1.0);
    (
        ((project.canvas.width as f64) * scale_factor)
            .round()
            .max(2.0) as u32,
        ((project.canvas.height as f64) * scale_factor)
            .round()
            .max(2.0) as u32,
    )
}

fn render_project_gpu_preview_depth(
    project: &Project,
    time: f64,
    preview_scale: f64,
    depth: usize,
    compositor: &GpuCompositor,
) -> Result<GpuPreviewFrame, String> {
    if depth >= 5 {
        return Err("compound GPU preview nesting exceeds five levels".into());
    }
    let scale_factor = preview_scale.clamp(0.1, 1.0);
    let (canvas_width, canvas_height) = gpu_canvas_size(project, preview_scale);
    let items = collect_gpu_items(
        project,
        time,
        canvas_width,
        canvas_height,
        scale_factor,
        depth,
        compositor,
        true,
        true,
    )?;
    let rgba = composite_gpu_items(
        compositor,
        canvas_width,
        canvas_height,
        items,
        project.frame_rate,
    )?;
    Ok(GpuPreviewFrame {
        width: canvas_width,
        height: canvas_height,
        rgba,
    })
}

fn prefetch_gpu_overlay_frames(
    project: &Project,
    time: f64,
    canvas_width: u32,
    canvas_height: u32,
    scale_factor: f64,
) {
    static ACTIVE_PREFETCHES: AtomicUsize = AtomicUsize::new(0);
    if ACTIVE_PREFETCHES.load(AtomicOrdering::Relaxed) >= 2 {
        return;
    }
    let project = project.clone();
    let next_time = time + 1.0 / project.frame_rate.clamp(1.0, 120.0);
    ACTIVE_PREFETCHES.fetch_add(1, AtomicOrdering::Relaxed);
    std::thread::spawn(move || {
        struct PrefetchGuard;
        impl Drop for PrefetchGuard {
            fn drop(&mut self) {
                ACTIVE_PREFETCHES.fetch_sub(1, AtomicOrdering::Relaxed);
            }
        }
        let _guard = PrefetchGuard;
        let Some(primary_track) = project.primary_video_track() else {
            return;
        };
        for track in &project.tracks {
            if track.id == primary_track.id || track.muted {
                continue;
            }
            for clip in &track.clips {
                if !clip.enabled
                    || !(clip.timeline_start <= next_time && next_time < clip.end())
                    || !matches!(clip.asset.media_type, AssetType::Video | AssetType::Image)
                {
                    continue;
                }
                let _ = decode_overlay_layer(
                    clip,
                    next_time,
                    canvas_width,
                    canvas_height,
                    scale_factor,
                    project.frame_rate,
                );
            }
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn composite_project_gpu_over_base_depth(
    project: &Project,
    time: f64,
    preview_scale: f64,
    base_rgba: &[u8],
    base_width: u32,
    base_height: u32,
    depth: usize,
    compositor: &GpuCompositor,
) -> Result<GpuPreviewFrame, String> {
    if depth >= 5 {
        return Err("compound GPU preview nesting exceeds five levels".into());
    }
    let scale_factor = preview_scale.clamp(0.1, 1.0);
    let (canvas_width, canvas_height) = gpu_canvas_size(project, preview_scale);
    if base_width != canvas_width
        || base_height != canvas_height
        || base_rgba.len() != base_width as usize * base_height as usize * 4
    {
        return Err("primary base frame dimensions do not match the GPU canvas".into());
    }
    let mut items = vec![GpuPreviewItem::Layer(GpuLayer {
        width: base_width,
        height: base_height,
        pixels: base_rgba.to_vec(),
        x: 0.0,
        y: 0.0,
        scale_x: 1.0,
        scale_y: 1.0,
        anchor_x: 0.5,
        anchor_y: 0.5,
        rotation_degrees: 0.0,
        opacity: 1.0,
        blend_mode: crate::model::BlendMode::Normal,
    })];
    items.extend(collect_gpu_items(
        project,
        time,
        canvas_width,
        canvas_height,
        scale_factor,
        depth,
        compositor,
        false,
        false,
    )?);
    let rgba = composite_gpu_items(
        compositor,
        canvas_width,
        canvas_height,
        items,
        project.frame_rate,
    )?;
    prefetch_gpu_overlay_frames(project, time, canvas_width, canvas_height, scale_factor);
    Ok(GpuPreviewFrame {
        width: canvas_width,
        height: canvas_height,
        rgba,
    })
}

#[allow(clippy::too_many_arguments)]
/// Walks the timeline at one instant and produces the GPU layer list:
/// which clips are visible, in what z-order, with what transforms and
/// per-layer effects. Transition overlap regions emit both participants
/// with their progress-matched opacities; adjustment layers expand into
/// the effect list of everything beneath them. This is the GPU mirror of
/// the FFmpeg graph's layer assembly — the two must agree exactly or the
/// preview/export comparison tests catch it.
fn collect_gpu_items(
    project: &Project,
    time: f64,
    canvas_width: u32,
    canvas_height: u32,
    scale_factor: f64,
    depth: usize,
    compositor: &GpuCompositor,
    include_primary: bool,
    include_background: bool,
) -> Result<Vec<GpuPreviewItem>, String> {
    let mut items = Vec::new();
    if include_background {
        items.push(GpuPreviewItem::Layer(background_layer(
            canvas_width,
            canvas_height,
            &project.canvas.background,
        )));
    }
    let Some(primary_track) = project.primary_video_track() else {
        return Err("GPU preview requires a primary video track".into());
    };
    if include_primary {
        let ordered_primary = primary_track.ordered_clips();
        let mut transition_rendered = false;
        for (index, outgoing_clip) in ordered_primary.iter().enumerate() {
            let Some(transition) = &outgoing_clip.transition_out else {
                continue;
            };
            let Some(incoming_clip) = ordered_primary.get(index + 1).copied() else {
                continue;
            };
            if !outgoing_clip.enabled || !incoming_clip.enabled {
                continue;
            }
            let cut = incoming_clip.timeline_start;
            let start = cut - transition.incoming_handle();
            let end = start + transition.duration;
            if time < start || time >= end {
                continue;
            }
            let progress = ((time - start) / transition.duration).clamp(0.0, 1.0);
            if matches!(
                transition.kind,
                crate::model::TransitionKind::FadeBlack | crate::model::TransitionKind::FadeWhite
            ) {
                items.push(GpuPreviewItem::Layer(background_layer(
                    canvas_width,
                    canvas_height,
                    if transition.kind == crate::model::TransitionKind::FadeWhite {
                        "white"
                    } else {
                        "black"
                    },
                )));
            }
            let mut outgoing = decode_primary_layer(
                project,
                outgoing_clip,
                time,
                canvas_width,
                canvas_height,
                scale_factor,
            )?;
            let mut incoming = decode_primary_layer(
                project,
                incoming_clip,
                time,
                canvas_width,
                canvas_height,
                scale_factor,
            )?;
            if let Some(blended) = composite_masked_gpu_transition(
                compositor,
                outgoing.clone(),
                incoming.clone(),
                transition,
                progress,
                canvas_width,
                canvas_height,
            )? {
                items.push(GpuPreviewItem::Layer(blended));
            } else if let Some(blended) = composite_positional_gpu_transition(
                compositor,
                outgoing.clone(),
                incoming.clone(),
                transition,
                progress,
                canvas_width,
                canvas_height,
            )? {
                items.push(GpuPreviewItem::Layer(blended));
            } else {
                apply_gpu_transition(
                    &mut outgoing,
                    &mut incoming,
                    transition,
                    progress,
                    canvas_width,
                    canvas_height,
                );
                items.push(GpuPreviewItem::Layer(outgoing));
                items.push(GpuPreviewItem::Layer(incoming));
            }
            transition_rendered = true;
            break;
        }
        if !transition_rendered
            && let Some(clip) = primary_track
                .clips
                .iter()
                .find(|clip| clip.enabled && clip.timeline_start <= time && time < clip.end())
        {
            let layer = if clip.asset.media_type == AssetType::Text {
                decode_text_layer(
                    clip,
                    time,
                    canvas_width,
                    canvas_height,
                    scale_factor,
                    project.frame_rate,
                )?
            } else {
                decode_primary_layer(
                    project,
                    clip,
                    time,
                    canvas_width,
                    canvas_height,
                    scale_factor,
                )?
            };
            items.push(GpuPreviewItem::Layer(layer));
        }
    }
    for track in &project.tracks {
        if track.id == primary_track.id || track.muted {
            continue;
        }
        for clip in &track.clips {
            if !clip.enabled {
                continue;
            }
            let envelope = overlay_transition_envelope(track, clip);
            let (window_start, window_end) = match envelope {
                Some((start, end, outgoing)) => (
                    if outgoing {
                        clip.timeline_start
                    } else {
                        clip.timeline_start.min(start)
                    },
                    if outgoing { clip.end().max(end) } else { clip.end() },
                ),
                None => (clip.timeline_start, clip.end()),
            };
            if !(window_start <= time && time < window_end) {
                continue;
            }
            if clip.asset.media_type == AssetType::Audio {
                continue;
            }
            let envelope_opacity = overlay_envelope_opacity(envelope, time) as f32;
            let scale_layer_opacity = |layer: &mut GpuLayer| {
                layer.opacity *= envelope_opacity;
            };
            match clip.asset.media_type {
                AssetType::Video | AssetType::Image => {
                    let mut layer = decode_overlay_layer(
                        clip,
                        time,
                        canvas_width,
                        canvas_height,
                        scale_factor,
                        project.frame_rate,
                    )?;
                    scale_layer_opacity(&mut layer);
                    items.push(GpuPreviewItem::Layer(layer));
                }
                AssetType::Text => {
                    let mut layer = decode_text_layer(
                        clip,
                        time,
                        canvas_width,
                        canvas_height,
                        scale_factor,
                        project.frame_rate,
                    )?;
                    scale_layer_opacity(&mut layer);
                    items.push(GpuPreviewItem::Layer(layer));
                }
                AssetType::Generated => {
                    let local_time = (time - clip.timeline_start).clamp(0.0, clip.duration);
                    items.push(GpuPreviewItem::Adjustment(
                        Box::new(clip.clone()),
                        -local_time,
                    ));
                }
                AssetType::Compound => items.push(GpuPreviewItem::Layer(decode_compound_layer(
                    clip,
                    time,
                    scale_factor,
                    depth,
                    compositor,
                )?)),
                _ => {
                    return Err(
                        "experimental GPU preview does not support this layer type; use FFmpeg preview"
                            .into(),
                    );
                }
            }
        }
    }
    Ok(items)
}

fn gpu_color(value: &str) -> [u8; 4] {
    let value = value.trim();
    if let Some(hex) = value.strip_prefix('#')
        && hex.len() == 6
        && let Ok(red) = u8::from_str_radix(&hex[0..2], 16)
        && let Ok(green) = u8::from_str_radix(&hex[2..4], 16)
        && let Ok(blue) = u8::from_str_radix(&hex[4..6], 16)
    {
        return [red, green, blue, 255];
    }
    match value.to_ascii_lowercase().as_str() {
        "white" => [255, 255, 255, 255],
        "red" => [255, 0, 0, 255],
        "green" => [0, 128, 0, 255],
        "blue" => [0, 0, 255, 255],
        "transparent" => [0, 0, 0, 0],
        _ => [0, 0, 0, 255],
    }
}

fn background_layer(width: u32, height: u32, color: &str) -> GpuLayer {
    let color = gpu_color(color);
    let mut pixels = vec![0; width as usize * height as usize * 4];
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel.copy_from_slice(&color);
    }
    GpuLayer {
        width,
        height,
        pixels,
        x: 0.0,
        y: 0.0,
        scale_x: 1.0,
        scale_y: 1.0,
        anchor_x: 0.5,
        anchor_y: 0.5,
        rotation_degrees: 0.0,
        opacity: 1.0,
        blend_mode: crate::model::BlendMode::Normal,
    }
}

fn smooth_mask(edge: f64, position: f64, feather: f64) -> f64 {
    ((position - edge + feather) / (feather * 2.0)).clamp(0.0, 1.0)
}

fn geometric_transition_mask(
    kind: crate::model::TransitionKind,
    progress: f64,
    x: f64,
    y: f64,
) -> Option<f64> {
    use crate::model::TransitionKind as Kind;
    let progress = progress.clamp(0.0, 1.0);
    let feather = 0.004;
    let center_x = x - 0.5;
    let center_y = y - 0.5;
    let mask = match kind {
        Kind::WipeLeft => smooth_mask(progress, x, feather),
        Kind::WipeRight => smooth_mask(progress, 1.0 - x, feather),
        Kind::WipeUp => smooth_mask(progress, y, feather),
        Kind::WipeDown => smooth_mask(progress, 1.0 - y, feather),
        Kind::WipeTl => smooth_mask(progress * 2.0, x + y, feather),
        Kind::WipeTr => smooth_mask(progress * 2.0, (1.0 - x) + y, feather),
        Kind::WipeBl => smooth_mask(progress * 2.0, x + (1.0 - y), feather),
        Kind::WipeBr => smooth_mask(progress * 2.0, (1.0 - x) + (1.0 - y), feather),
        Kind::DiagTl => smooth_mask(progress * 2.0, x + y, feather),
        Kind::DiagTr => smooth_mask(progress * 2.0, (1.0 - x) + y, feather),
        Kind::DiagBl => smooth_mask(progress * 2.0, x + (1.0 - y), feather),
        Kind::DiagBr => smooth_mask(progress * 2.0, (1.0 - x) + (1.0 - y), feather),
        Kind::CircleOpen | Kind::CircleCrop | Kind::Distance => {
            let distance = (center_x * center_x + center_y * center_y).sqrt()
                / std::f64::consts::FRAC_1_SQRT_2;
            smooth_mask(progress, 1.0 - distance, feather)
        }
        Kind::CircleClose => {
            let distance = (center_x * center_x + center_y * center_y).sqrt()
                / std::f64::consts::FRAC_1_SQRT_2;
            1.0 - smooth_mask(progress, distance, feather)
        }
        Kind::RectCrop => {
            let distance = center_x.abs().max(center_y.abs()) * 2.0;
            smooth_mask(progress, 1.0 - distance, feather)
        }
        Kind::Radial => {
            let mut angle = center_y.atan2(center_x) / (std::f64::consts::PI * 2.0);
            if angle < 0.0 {
                angle += 1.0;
            }
            smooth_mask(progress, angle, feather)
        }
        Kind::VertOpen => smooth_mask(progress, center_x.abs() * 2.0, feather),
        Kind::VertClose => smooth_mask(progress, 1.0 - center_x.abs() * 2.0, feather),
        Kind::HorzOpen => smooth_mask(progress, center_y.abs() * 2.0, feather),
        Kind::HorzClose => smooth_mask(progress, 1.0 - center_y.abs() * 2.0, feather),
        _ => return None,
    };
    Some(mask.clamp(0.0, 1.0))
}

fn composite_masked_gpu_transition(
    compositor: &GpuCompositor,
    outgoing: GpuLayer,
    incoming: GpuLayer,
    transition: &crate::model::Transition,
    progress: f64,
    width: u32,
    height: u32,
) -> Result<Option<GpuLayer>, String> {
    if geometric_transition_mask(transition.kind, progress, 0.5, 0.5).is_none() {
        return Ok(None);
    }
    let outgoing_rgba = compositor.composite(width, height, &[outgoing])?;
    let incoming_rgba = compositor.composite(width, height, &[incoming])?;
    let mut rgba = vec![0; width as usize * height as usize * 4];
    for y in 0..height {
        for x in 0..width {
            let index = (y as usize * width as usize + x as usize) * 4;
            let mask = geometric_transition_mask(
                transition.kind,
                progress,
                (x as f64 + 0.5) / width as f64,
                (y as f64 + 0.5) / height as f64,
            )
            .unwrap_or(progress);
            for channel in 0..4 {
                let outgoing_value = outgoing_rgba[index + channel] as f64;
                let incoming_value = incoming_rgba[index + channel] as f64;
                rgba[index + channel] =
                    (outgoing_value * (1.0 - mask) + incoming_value * mask).round() as u8;
            }
        }
    }
    Ok(Some(GpuLayer {
        width,
        height,
        pixels: rgba,
        x: 0.0,
        y: 0.0,
        scale_x: 1.0,
        scale_y: 1.0,
        anchor_x: 0.5,
        anchor_y: 0.5,
        rotation_degrees: 0.0,
        opacity: 1.0,
        blend_mode: crate::model::BlendMode::Normal,
    }))
}

fn box_blur_rgba(frame: &[u8], width: u32, height: u32, radius: u32) -> Vec<u8> {
    if radius == 0 {
        return frame.to_vec();
    }
    let width = width as usize;
    let height = height as usize;
    let radius = radius as usize;
    let mut horizontal = vec![0_u8; frame.len()];
    for y in 0..height {
        let mut sums = [0_u32; 4];
        let mut count = 0_u32;
        for x in 0..width + radius {
            if x < width {
                let add_index = (y * width + x) * 4;
                for channel in 0..4 {
                    sums[channel] += u32::from(frame[add_index + channel]);
                }
                count += 1;
            }
            if x > radius {
                let remove_x = x - radius - 1;
                if remove_x < width {
                    let remove_index = (y * width + remove_x) * 4;
                    for channel in 0..4 {
                        sums[channel] =
                            sums[channel].saturating_sub(u32::from(frame[remove_index + channel]));
                    }
                    count = count.saturating_sub(1);
                }
            }
            let out_x = x as i64 - radius as i64;
            if out_x >= 0 && (out_x as usize) < width && count > 0 {
                let out_index = (y * width + out_x as usize) * 4;
                for channel in 0..4 {
                    horizontal[out_index + channel] = (sums[channel] / count) as u8;
                }
            }
        }
    }
    let mut output = vec![0_u8; frame.len()];
    for x in 0..width {
        let mut sums = [0_u32; 4];
        let mut count = 0_u32;
        for y in 0..height + radius {
            if y < height {
                let add_index = (y * width + x) * 4;
                for channel in 0..4 {
                    sums[channel] += u32::from(horizontal[add_index + channel]);
                }
                count += 1;
            }
            if y > radius {
                let remove_y = y - radius - 1;
                if remove_y < height {
                    let remove_index = (remove_y * width + x) * 4;
                    for channel in 0..4 {
                        sums[channel] = sums[channel]
                            .saturating_sub(u32::from(horizontal[remove_index + channel]));
                    }
                    count = count.saturating_sub(1);
                }
            }
            let out_y = y as i64 - radius as i64;
            if out_y >= 0 && (out_y as usize) < height && count > 0 {
                let out_index = (out_y as usize * width + x) * 4;
                for channel in 0..4 {
                    output[out_index + channel] = (sums[channel] / count) as u8;
                }
            }
        }
    }
    output
}

fn sample_rgba(frame: &[u8], width: u32, height: u32, x: i64, y: i64) -> [u8; 4] {
    if x < 0 || y < 0 || x >= width as i64 || y >= height as i64 {
        return [0, 0, 0, 0];
    }
    let index = (y as usize * width as usize + x as usize) * 4;
    [
        frame[index],
        frame[index + 1],
        frame[index + 2],
        frame[index + 3],
    ]
}

fn composite_positional_gpu_transition(
    compositor: &GpuCompositor,
    outgoing: GpuLayer,
    incoming: GpuLayer,
    transition: &crate::model::Transition,
    progress: f64,
    width: u32,
    height: u32,
) -> Result<Option<GpuLayer>, String> {
    use crate::model::TransitionKind as Kind;
    if !matches!(
        transition.kind,
        Kind::HlSlice
            | Kind::HrSlice
            | Kind::VuSlice
            | Kind::VdSlice
            | Kind::SqueezeH
            | Kind::SqueezeV
            | Kind::Pixelize
            | Kind::HBlur
            | Kind::FadeGrays
    ) {
        return Ok(None);
    }
    let outgoing_rgba = compositor.composite(width, height, &[outgoing])?;
    let incoming_rgba = compositor.composite(width, height, &[incoming])?;
    let progress = progress.clamp(0.0, 1.0);
    if transition.kind == Kind::FadeGrays {
        let desaturate = (progress * std::f64::consts::PI).sin();
        let mut rgba = vec![0_u8; width as usize * height as usize * 4];
        for pixel in 0..(width as usize * height as usize) {
            let index = pixel * 4;
            for channel in 0..3 {
                let outgoing_color = outgoing_rgba[index + channel] as f64;
                let incoming_color = incoming_rgba[index + channel] as f64;
                let outgoing_gray = u32::from(outgoing_rgba[index]) as f64 * 0.2126
                    + u32::from(outgoing_rgba[index + 1]) as f64 * 0.7152
                    + u32::from(outgoing_rgba[index + 2]) as f64 * 0.0722;
                let incoming_gray = u32::from(incoming_rgba[index]) as f64 * 0.2126
                    + u32::from(incoming_rgba[index + 1]) as f64 * 0.7152
                    + u32::from(incoming_rgba[index + 2]) as f64 * 0.0722;
                let outgoing_value =
                    outgoing_color * (1.0 - desaturate) + outgoing_gray * desaturate;
                let incoming_value =
                    incoming_color * (1.0 - desaturate) + incoming_gray * desaturate;
                rgba[index + channel] =
                    (outgoing_value * (1.0 - progress) + incoming_value * progress).round() as u8;
            }
            rgba[index + 3] = (outgoing_rgba[index + 3] as f64 * (1.0 - progress)
                + incoming_rgba[index + 3] as f64 * progress)
                .round() as u8;
        }
        return Ok(Some(GpuLayer {
            width,
            height,
            pixels: rgba,
            x: 0.0,
            y: 0.0,
            scale_x: 1.0,
            scale_y: 1.0,
            anchor_x: 0.5,
            anchor_y: 0.5,
            rotation_degrees: 0.0,
            opacity: 1.0,
            blend_mode: crate::model::BlendMode::Normal,
        }));
    }
    if transition.kind == Kind::HBlur {
        let mut blended = vec![0_u8; width as usize * height as usize * 4];
        for index in 0..blended.len() {
            blended[index] = (outgoing_rgba[index] as f64 * (1.0 - progress)
                + incoming_rgba[index] as f64 * progress)
                .round() as u8;
        }
        let radius = ((progress * std::f64::consts::PI).sin() * 8.0).round() as u32;
        let rgba = box_blur_rgba(&blended, width, height, radius);
        return Ok(Some(GpuLayer {
            width,
            height,
            pixels: rgba,
            x: 0.0,
            y: 0.0,
            scale_x: 1.0,
            scale_y: 1.0,
            anchor_x: 0.5,
            anchor_y: 0.5,
            rotation_degrees: 0.0,
            opacity: 1.0,
            blend_mode: crate::model::BlendMode::Normal,
        }));
    }
    let mut rgba = vec![0; width as usize * height as usize * 4];
    let strips = 12_i64;
    for y in 0..height as i64 {
        for x in 0..width as i64 {
            let index = (y as usize * width as usize + x as usize) * 4;
            let pixel = match transition.kind {
                Kind::HlSlice | Kind::HrSlice => {
                    let strip = (y * strips / height as i64).clamp(0, strips - 1);
                    let alternate = if strip % 2 == 0 { 1.0 } else { -1.0 };
                    let direction = if transition.kind == Kind::HlSlice {
                        -1.0
                    } else {
                        1.0
                    };
                    let sign = direction * alternate;
                    let incoming_x = x as f64 + sign * width as f64 * (1.0 - progress);
                    let outgoing_x = x as f64 - sign * width as f64 * progress;
                    if incoming_x >= 0.0 && incoming_x < width as f64 {
                        sample_rgba(&incoming_rgba, width, height, incoming_x as i64, y)
                    } else {
                        sample_rgba(&outgoing_rgba, width, height, outgoing_x as i64, y)
                    }
                }
                Kind::VuSlice | Kind::VdSlice => {
                    let strip = (x * strips / width as i64).clamp(0, strips - 1);
                    let alternate = if strip % 2 == 0 { 1.0 } else { -1.0 };
                    let direction = if transition.kind == Kind::VuSlice {
                        -1.0
                    } else {
                        1.0
                    };
                    let sign = direction * alternate;
                    let incoming_y = y as f64 + sign * height as f64 * (1.0 - progress);
                    let outgoing_y = y as f64 - sign * height as f64 * progress;
                    if incoming_y >= 0.0 && incoming_y < height as f64 {
                        sample_rgba(&incoming_rgba, width, height, x, incoming_y as i64)
                    } else {
                        sample_rgba(&outgoing_rgba, width, height, x, outgoing_y as i64)
                    }
                }
                Kind::SqueezeH => {
                    let center_distance = ((x as f64 + 0.5) / width as f64 - 0.5).abs() * 2.0;
                    if center_distance < progress {
                        sample_rgba(&incoming_rgba, width, height, x, y)
                    } else {
                        sample_rgba(&outgoing_rgba, width, height, x, y)
                    }
                }
                Kind::SqueezeV => {
                    let center_distance = ((y as f64 + 0.5) / height as f64 - 0.5).abs() * 2.0;
                    if center_distance < progress {
                        sample_rgba(&incoming_rgba, width, height, x, y)
                    } else {
                        sample_rgba(&outgoing_rgba, width, height, x, y)
                    }
                }
                Kind::Pixelize => {
                    let block = (1.0 + (progress * std::f64::consts::PI).sin() * 23.0) as i64;
                    let block_x = (x / block) * block + block / 2;
                    let block_y = (y / block) * block + block / 2;
                    let outgoing_pixel =
                        sample_rgba(&outgoing_rgba, width, height, block_x, block_y);
                    let incoming_pixel =
                        sample_rgba(&incoming_rgba, width, height, block_x, block_y);
                    let mut blended = [0_u8; 4];
                    for channel in 0..4 {
                        blended[channel] = (outgoing_pixel[channel] as f64 * (1.0 - progress)
                            + incoming_pixel[channel] as f64 * progress)
                            .round() as u8;
                    }
                    blended
                }
                _ => unreachable!(),
            };
            rgba[index..index + 4].copy_from_slice(&pixel);
        }
    }
    Ok(Some(GpuLayer {
        width,
        height,
        pixels: rgba,
        x: 0.0,
        y: 0.0,
        scale_x: 1.0,
        scale_y: 1.0,
        anchor_x: 0.5,
        anchor_y: 0.5,
        rotation_degrees: 0.0,
        opacity: 1.0,
        blend_mode: crate::model::BlendMode::Normal,
    }))
}

fn apply_gpu_transition(
    outgoing: &mut GpuLayer,
    incoming: &mut GpuLayer,
    transition: &crate::model::Transition,
    progress: f64,
    canvas_width: u32,
    canvas_height: u32,
) {
    let progress = progress.clamp(0.0, 1.0) as f32;
    match transition.kind {
        crate::model::TransitionKind::FadeBlack | crate::model::TransitionKind::FadeWhite => {
            if progress < 0.2 {
                let amount = (progress / 0.2).clamp(0.0, 1.0);
                outgoing.opacity *= 1.0 - amount * amount;
                incoming.opacity = 0.0;
            } else {
                let amount = ((progress - 0.2) / 0.8).clamp(0.0, 1.0);
                outgoing.opacity = 0.0;
                incoming.opacity *= amount * amount * (3.0 - 2.0 * amount);
            }
        }
        crate::model::TransitionKind::SlideLeft | crate::model::TransitionKind::SmoothLeft => {
            outgoing.x -= canvas_width as f32 * progress;
            incoming.x += canvas_width as f32 * (1.0 - progress);
            incoming.opacity = incoming.opacity.max(0.01);
        }
        crate::model::TransitionKind::SlideRight | crate::model::TransitionKind::SmoothRight => {
            outgoing.x += canvas_width as f32 * progress;
            incoming.x -= canvas_width as f32 * (1.0 - progress);
            incoming.opacity = incoming.opacity.max(0.01);
        }
        crate::model::TransitionKind::SlideUp | crate::model::TransitionKind::SmoothUp => {
            outgoing.y -= canvas_height as f32 * progress;
            incoming.y += canvas_height as f32 * (1.0 - progress);
            incoming.opacity = incoming.opacity.max(0.01);
        }
        crate::model::TransitionKind::SlideDown | crate::model::TransitionKind::SmoothDown => {
            outgoing.y += canvas_height as f32 * progress;
            incoming.y -= canvas_height as f32 * (1.0 - progress);
            incoming.opacity = incoming.opacity.max(0.01);
        }
        _ => {
            incoming.opacity *= progress;
        }
    }
}

fn composite_gpu_items(
    compositor: &GpuCompositor,
    width: u32,
    height: u32,
    items: Vec<GpuPreviewItem>,
    frame_rate: f64,
) -> Result<Vec<u8>, String> {
    let mut base_layer: Option<GpuLayer> = None;
    let mut pending = Vec::new();
    for item in items {
        match item {
            GpuPreviewItem::Layer(layer) => pending.push(layer),
            GpuPreviewItem::Adjustment(clip, time_origin) => {
                let rgba = composite_current(compositor, width, height, base_layer, &mut pending)?;
                let filtered =
                    apply_adjustment_frame(rgba, width, height, &clip, time_origin, frame_rate)?;
                base_layer = Some(GpuLayer {
                    width,
                    height,
                    pixels: filtered,
                    x: 0.0,
                    y: 0.0,
                    scale_x: 1.0,
                    scale_y: 1.0,
                    anchor_x: 0.5,
                    anchor_y: 0.5,
                    rotation_degrees: 0.0,
                    opacity: 1.0,
                    blend_mode: crate::model::BlendMode::Normal,
                });
            }
        }
    }
    composite_current(compositor, width, height, base_layer, &mut pending)
}

fn composite_current(
    compositor: &GpuCompositor,
    width: u32,
    height: u32,
    base_layer: Option<GpuLayer>,
    pending: &mut Vec<GpuLayer>,
) -> Result<Vec<u8>, String> {
    let mut layers = Vec::new();
    if let Some(base) = base_layer {
        layers.push(base);
    }
    layers.append(pending);
    if layers.is_empty() {
        return Ok(vec![0; width as usize * height as usize * 4]);
    }
    compositor.composite(width, height, &layers)
}

fn apply_adjustment_frame(
    rgba: Vec<u8>,
    width: u32,
    height: u32,
    clip: &Clip,
    time_origin: f64,
    frame_rate: f64,
) -> Result<Vec<u8>, String> {
    let filters = adjustment_effect_filters(clip, time_origin, frame_rate);
    if filters.is_empty() {
        return Ok(rgba);
    }
    let input_path = std::env::temp_dir().join(format!(
        "rustcut-adjustment-input-{}-{}.rgba",
        std::process::id(),
        clip.id
    ));
    std::fs::write(&input_path, &rgba).map_err(|error| error.to_string())?;
    let output = Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgba",
            "-s",
            &format!("{width}x{height}"),
            "-i",
            &input_path.to_string_lossy(),
            "-frames:v",
            "1",
            "-vf",
            &filters.join(","),
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgba",
            "pipe:1",
        ])
        .output()
        .map_err(|error| error.to_string())?;
    let _ = std::fs::remove_file(&input_path);
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
    }
    if output.stdout.len() != rgba.len() {
        return Err("adjusted frame size mismatch".into());
    }
    let mix = clip.opacity.clamp(0.0, 1.0);
    if mix >= 0.999_999 {
        return Ok(output.stdout);
    }
    let mut blended = rgba;
    for index in 0..blended.len() {
        blended[index] = (blended[index] as f64 * (1.0 - mix) + output.stdout[index] as f64 * mix)
            .round()
            .clamp(0.0, 255.0) as u8;
    }
    Ok(blended)
}

fn clip_source_time(clip: &Clip, time: f64) -> f64 {
    let local = (time - clip.timeline_start).max(0.0);
    let elapsed = speed_ramp_source_offset(clip, local);
    if clip.reverse {
        clip.source_out() - elapsed
    } else {
        clip.source_in + elapsed
    }
}

fn animated_transform(clip: &Clip, time: f64) -> (f64, f64, f64, f64, f64, f64) {
    let local = (time - clip.timeline_start).clamp(0.0, clip.duration);
    (
        animated_property(clip, "transform.x", local, clip.transform.x),
        animated_property(clip, "transform.y", local, clip.transform.y),
        animated_property(clip, "transform.scale_x", local, clip.transform.scale_x),
        animated_property(clip, "transform.scale_y", local, clip.transform.scale_y),
        animated_property(
            clip,
            "transform.rotation_degrees",
            local,
            clip.transform.rotation_degrees,
        ),
        animated_property(clip, "opacity", local, clip.opacity),
    )
}

fn gpu_input_path(clip: &Clip) -> &str {
    clip.asset
        .proxy_path
        .as_deref()
        .filter(|path| std::path::Path::new(path).exists())
        .unwrap_or(&clip.asset.path)
}

fn effect_key(kind: &crate::model::EffectKind) -> Option<&'static str> {
    match kind {
        crate::model::EffectKind::Brightness => Some("brightness"),
        crate::model::EffectKind::Contrast => Some("contrast"),
        crate::model::EffectKind::Saturation => Some("saturation"),
        crate::model::EffectKind::Gamma => Some("gamma"),
        crate::model::EffectKind::HueRotate => Some("hue_rotate"),
        crate::model::EffectKind::Curves => Some("curves"),
        crate::model::EffectKind::LensDistortion => Some("lens_distortion"),
        crate::model::EffectKind::Amplify => Some("amplify"),
        crate::model::EffectKind::VideoDenoise => Some("video_denoise"),
        crate::model::EffectKind::ChromaticAberration => Some("chromatic_aberration"),
        crate::model::EffectKind::ColorBalance => Some("color_balance"),
        crate::model::EffectKind::Temperature => Some("temperature"),
        crate::model::EffectKind::Blur => Some("blur"),
        crate::model::EffectKind::Vignette => Some("vignette"),
        crate::model::EffectKind::Pixelate => Some("pixelate"),
        crate::model::EffectKind::CornerPin => Some("corner_pin"),
        crate::model::EffectKind::ChromaKey => Some("chroma_key"),
        _ => None,
    }
}

fn bake_animated_gpu_filters(clip: &Clip, local_time: f64) -> Clip {
    let mut baked = clip.clone();
    for track in &clip.keyframes {
        let Some(value) = sample_keyframes(&track.points, local_time) else {
            continue;
        };
        if let Some(property) = track.property.strip_prefix("effect.") {
            let mut parts = property.split('.');
            let effect_name = parts.next().unwrap_or("");
            let parameter = parts.next().unwrap_or("amount");
            for effect in &mut baked.effects {
                if effect_key(&effect.kind) == Some(effect_name) {
                    if !effect.params.is_object() {
                        effect.params = serde_json::json!({});
                    }
                    if let Some(params) = effect.params.as_object_mut() {
                        params.insert(parameter.to_string(), serde_json::json!(value));
                    }
                }
            }
        } else if let Some(property) = track.property.strip_prefix("crop.") {
            match property {
                "left" => baked.crop.left = value,
                "right" => baked.crop.right = value,
                "top" => baked.crop.top = value,
                "bottom" => baked.crop.bottom = value,
                _ => {}
            }
        } else if let Some(property) = track.property.strip_prefix("mask.")
            && let Some(mask) = &mut baked.mask
        {
            match property {
                "x" => mask.x = value,
                "y" => mask.y = value,
                "width" => mask.width = value,
                "height" => mask.height = value,
                "feather" => mask.feather = value,
                "rotation" => mask.rotation_degrees = value,
                _ => {
                    if let Some(point_property) = property.strip_prefix("point.")
                        && let Some((index, axis)) = point_property.split_once('.')
                        && let Ok(index) = index.parse::<usize>()
                        && let Some(point) = mask.points.get_mut(index)
                    {
                        match axis {
                            "x" => point[0] = value,
                            "y" => point[1] = value,
                            _ => {}
                        }
                    }
                }
            }
        }
    }
    baked.keyframes.retain(|track| {
        !track.property.starts_with("effect.")
            && !track.property.starts_with("mask.")
            && !track.property.starts_with("crop.")
    });
    baked
}

fn static_gpu_visual_filters(
    clip: &Clip,
    time_origin: f64,
    time: f64,
    frame_rate: f64,
) -> (Vec<String>, f64) {
    let local_time = (time - clip.timeline_start).clamp(0.0, clip.duration);
    let mut baked = bake_animated_gpu_filters(clip, local_time);
    // the temporal filter chain below owns fades in the GPU path — leaving
    // them in the prefilters double-applied them and anchored fade st at
    // the negative time_origin, which ffmpeg rejects outright
    baked.effects.retain(|effect| {
        !matches!(
            effect.kind,
            crate::model::EffectKind::FadeIn | crate::model::EffectKind::FadeOut
        )
    });
    let mut filters = Vec::new();
    if let Some(color) = crate::render::ffmpeg::input_color_normalize_filter(
        &baked,
        &crate::render::ExportConfig::default(),
    ) {
        filters.push(color);
    }
    filters.extend(clip_visual_prefilters(&baked, time_origin, frame_rate));
    let mut temporal_filters = Vec::new();
    let mut opacity = 1.0;
    for effect in clip.effects.iter().filter(|effect| effect.enabled) {
        match effect.kind {
            crate::model::EffectKind::FadeIn => {
                let duration = effect
                    .params
                    .get("duration")
                    .and_then(|value| value.as_f64())
                    .unwrap_or(0.5)
                    .clamp(0.01, clip.duration);
                temporal_filters.push(format!("fade=t=in:st=0:d={duration}"));
                opacity *= (local_time / duration).clamp(0.0, 1.0);
            }
            crate::model::EffectKind::FadeOut => {
                let duration = effect
                    .params
                    .get("duration")
                    .and_then(|value| value.as_f64())
                    .unwrap_or(0.5)
                    .clamp(0.01, clip.duration);
                let start = (clip.duration - duration).max(0.0);
                temporal_filters.push(format!("fade=t=out:st={start}:d={duration}"));
                opacity *= if local_time <= start {
                    1.0
                } else {
                    (1.0 - (local_time - start) / duration).clamp(0.0, 1.0)
                };
            }
            _ => {}
        }
    }
    (
        filters
            .into_iter()
            .filter(|filter| !temporal_filters.iter().any(|temporal| filter == temporal))
            .collect(),
        opacity,
    )
}

fn decode_primary_layer(
    project: &Project,
    clip: &Clip,
    time: f64,
    canvas_width: u32,
    canvas_height: u32,
    scale_factor: f64,
) -> Result<GpuLayer, String> {
    let local_time = (time - clip.timeline_start).clamp(0.0, clip.duration);
    let (mut prefilters, temporal_opacity) =
        static_gpu_visual_filters(clip, (-local_time).max(0.0), time, project.frame_rate);
    let mut layer_width = canvas_width;
    let mut layer_height = canvas_height;
    let mut fit_x = 0.0;
    let mut fit_y = 0.0;
    if clip.fit_mode == FitMode::BlurFill {
        prefilters.push(format!(
            "split[blurbg][blurfg];[blurbg]scale={canvas_width}x{canvas_height}:force_original_aspect_ratio=increase,crop={canvas_width}:{canvas_height},gblur=sigma=28[blurbackground];[blurfg]scale={canvas_width}x{canvas_height}:force_original_aspect_ratio=decrease[blurforeground];[blurbackground][blurforeground]overlay=(W-w)/2:(H-h)/2"
        ));
    } else {
        let info = if matches!(clip.asset.media_type, AssetType::Image) {
            probe_media_lenient(gpu_input_path(clip)).map_err(|error| error.to_string())?
        } else {
            probe_media(gpu_input_path(clip)).map_err(|error| error.to_string())?
        };
        let source_width = info.width.ok_or("primary width unavailable")? as f64
            * (1.0 - clip.crop.left - clip.crop.right).clamp(0.01, 1.0);
        let source_height = info.height.ok_or("primary height unavailable")? as f64
            * (1.0 - clip.crop.top - clip.crop.bottom).clamp(0.01, 1.0);
        let decode_scale = match clip.fit_mode {
            FitMode::Fit => {
                (canvas_width as f64 / source_width).min(canvas_height as f64 / source_height)
            }
            FitMode::Fill => {
                (canvas_width as f64 / source_width).max(canvas_height as f64 / source_height)
            }
            FitMode::Stretch => 1.0,
            FitMode::BlurFill => unreachable!(),
        };
        layer_width = if clip.fit_mode == FitMode::Stretch {
            canvas_width
        } else {
            (source_width * decode_scale).round().max(2.0) as u32
        };
        layer_height = if clip.fit_mode == FitMode::Stretch {
            canvas_height
        } else {
            (source_height * decode_scale).round().max(2.0) as u32
        };
        fit_x = (canvas_width as f64 - layer_width as f64) / 2.0;
        fit_y = (canvas_height as f64 - layer_height as f64) / 2.0;
        prefilters.push(format!("scale={layer_width}x{layer_height}"));
    }
    let has_speed_ramp = clip
        .keyframes
        .iter()
        .any(|track| track.property == "speed" && track.points.len() > 1);
    let stream_fps = ((clip.speed - 1.0).abs() <= 0.000_001 && !clip.reverse && !has_speed_ramp)
        .then_some(project.frame_rate);
    let pixels = decode_rgba_frame(
        gpu_input_path(clip),
        (clip.asset.media_type == AssetType::Video).then(|| clip_source_time(clip, time)),
        &prefilters.join(","),
        layer_width,
        layer_height,
        stream_fps,
    )?;
    let (x, y, scale_x, scale_y, rotation, opacity) = animated_transform(clip, time);
    let _project_canvas = project.canvas.width;
    Ok(GpuLayer {
        width: layer_width,
        height: layer_height,
        pixels,
        x: (x * scale_factor + fit_x) as f32,
        y: (y * scale_factor + fit_y) as f32,
        scale_x: scale_x as f32,
        scale_y: scale_y as f32,
        anchor_x: clip.transform.anchor_x as f32,
        anchor_y: clip.transform.anchor_y as f32,
        rotation_degrees: rotation as f32,
        opacity: (opacity * temporal_opacity) as f32,
        blend_mode: clip.blend_mode,
    })
}

fn decode_compound_layer(
    clip: &Clip,
    time: f64,
    preview_scale: f64,
    depth: usize,
    compositor: &GpuCompositor,
) -> Result<GpuLayer, String> {
    let nested = Project::load_json(&clip.asset.path)
        .map_err(|error| format!("compound project load failed: {error}"))?;
    let local = (time - clip.timeline_start).max(0.0);
    let elapsed = speed_ramp_source_offset(clip, local);
    let nested_time = if clip.reverse {
        clip.source_out() - elapsed
    } else {
        clip.source_in + elapsed
    }
    .clamp(0.0, nested.duration().max(0.0));
    let frame = render_project_gpu_preview_depth(
        &nested,
        nested_time,
        preview_scale,
        depth + 1,
        compositor,
    )?;
    let (x, y, scale_x, scale_y, rotation, opacity) = animated_transform(clip, time);
    Ok(GpuLayer {
        width: frame.width,
        height: frame.height,
        pixels: frame.rgba,
        x: (x * preview_scale) as f32,
        y: (y * preview_scale) as f32,
        scale_x: scale_x as f32,
        scale_y: scale_y as f32,
        anchor_x: clip.transform.anchor_x as f32,
        anchor_y: clip.transform.anchor_y as f32,
        rotation_degrees: rotation as f32,
        opacity: opacity as f32,
        blend_mode: clip.blend_mode,
    })
}

fn decode_text_layer(
    clip: &Clip,
    time: f64,
    canvas_width: u32,
    canvas_height: u32,
    scale_factor: f64,
    frame_rate: f64,
) -> Result<GpuLayer, String> {
    let style = clip.text_style.clone().unwrap_or_default();
    let content = clip
        .text_content
        .as_deref()
        .unwrap_or(clip.asset.path.as_str());
    let font_file = style
        .font_file
        .as_deref()
        .unwrap_or("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf");
    let font_size = (style.font_size * scale_factor).clamp(6.0, 400.0);
    let filter = format!(
        "color=c=black@0:s={}x{},format=rgba,drawtext=fontfile='{}':text='{}':fontsize={}:fontcolor={}:borderw={}:bordercolor={}:shadowx={}:shadowy={}:shadowcolor={}:box={}:boxcolor={}:boxborderw={}:line_spacing={}:x={}:y=(h-text_h)/2",
        canvas_width,
        canvas_height,
        escape_gpu_drawtext(font_file),
        escape_gpu_drawtext(content),
        font_size,
        style.color,
        style.border_width,
        style.border_color,
        style.shadow_x * scale_factor,
        style.shadow_y * scale_factor,
        style.shadow_color,
        if style.box_padding > 0.0 { 1 } else { 0 },
        if style.background_color.is_empty() {
            "black@0".to_string()
        } else {
            style.background_color.clone()
        },
        style.box_padding * scale_factor,
        style.line_spacing,
        crate::render::ffmpeg::text_align_x_base(style.align)
    );
    let local_time = (time - clip.timeline_start).clamp(0.0, clip.duration);
    let (visual_filters, temporal_opacity) =
        static_gpu_visual_filters(clip, (-local_time).max(0.0), time, frame_rate);
    let filter = if visual_filters.is_empty() {
        filter
    } else {
        format!("{},{}", filter, visual_filters.join(","))
    };
    let pixels = decode_generated_rgba_frame(&filter, canvas_width, canvas_height)?;
    let (x, y, scale_x, scale_y, rotation, opacity) = animated_transform(clip, time);
    Ok(GpuLayer {
        width: canvas_width,
        height: canvas_height,
        pixels,
        x: (x * scale_factor) as f32,
        y: (y * scale_factor) as f32,
        scale_x: scale_x as f32,
        scale_y: scale_y as f32,
        anchor_x: clip.transform.anchor_x as f32,
        anchor_y: clip.transform.anchor_y as f32,
        rotation_degrees: rotation as f32,
        opacity: (opacity * temporal_opacity) as f32,
        blend_mode: clip.blend_mode,
    })
}

fn decode_generated_rgba_frame(filter: &str, width: u32, height: u32) -> Result<Vec<u8>, String> {
    let output = Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            filter,
            "-frames:v",
            "1",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgba",
            "pipe:1",
        ])
        .output()
        .map_err(|error| format!("ffmpeg generated frame decode failed: {error}"))?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
    }
    let expected = width as usize * height as usize * 4;
    if output.stdout.len() != expected {
        return Err(format!(
            "generated frame size mismatch: got {}, expected {expected}",
            output.stdout.len()
        ));
    }
    Ok(output.stdout)
}

fn escape_gpu_drawtext(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace(':', "\\:")
        .replace('\'', "\\'")
        .replace('%', "\\%")
        .replace('[', "\\[")
        .replace(']', "\\]")
        .replace(',', "\\,")
        .replace(';', "\\;")
}


/// Crossfade factor for overlay-track transitions at a timeline position,
/// mirroring the FFmpeg composite path: windows extend into the transition
/// handles and opacity ramps linearly across them.
fn overlay_transition_envelope(
    track: &crate::model::Track,
    clip: &crate::model::Clip,
) -> Option<(f64, f64, bool)> {
    let ordered = track.ordered_clips();
    for pair in ordered.windows(2) {
        let outgoing = pair[0];
        let incoming = pair[1];
        let Some(transition) = outgoing.transition_out.as_ref() else {
            continue;
        };
        if !outgoing.enabled || !incoming.enabled {
            continue;
        }
        let cut = incoming.timeline_start;
        let start = cut - transition.incoming_handle();
        let end = start + transition.duration.max(0.000_001);
        if outgoing.id == clip.id {
            return Some((start, end, true));
        }
        if incoming.id == clip.id {
            return Some((start, end, false));
        }
    }
    None
}

fn overlay_envelope_opacity(envelope: Option<(f64, f64, bool)>, time: f64) -> f64 {
    let Some((start, end, outgoing)) = envelope else {
        return 1.0;
    };
    let progress = ((time - start) / (end - start).max(0.000_001)).clamp(0.0, 1.0);
    if outgoing { 1.0 - progress } else { progress }
}

fn decode_overlay_layer(
    clip: &Clip,
    time: f64,
    canvas_width: u32,
    canvas_height: u32,
    preview_scale: f64,
    frame_rate: f64,
) -> Result<GpuLayer, String> {
    let info = if matches!(clip.asset.media_type, AssetType::Image) {
        probe_media_lenient(&clip.asset.path).map_err(|error| error.to_string())?
    } else {
        probe_media(&clip.asset.path).map_err(|error| error.to_string())?
    };
    let source_width = info.width.ok_or("overlay width unavailable")? as f64
        * (1.0 - clip.crop.left - clip.crop.right).clamp(0.01, 1.0);
    let source_height = info.height.ok_or("overlay height unavailable")? as f64
        * (1.0 - clip.crop.top - clip.crop.bottom).clamp(0.01, 1.0);
    let decode_scale = (canvas_width as f64 / source_width)
        .min(canvas_height as f64 / source_height)
        .clamp(0.01, 1.0);
    let decode_width = (source_width * decode_scale).round().max(2.0) as u32;
    let decode_height = (source_height * decode_scale).round().max(2.0) as u32;
    let local_time = (time - clip.timeline_start).clamp(0.0, clip.duration);
    let (mut prefilters, temporal_opacity) =
        static_gpu_visual_filters(clip, -local_time, time, frame_rate);
    prefilters.push(format!("scale={decode_width}x{decode_height}"));
    let has_speed_ramp = clip
        .keyframes
        .iter()
        .any(|track| track.property == "speed" && track.points.len() > 1);
    let stream_fps = ((clip.speed - 1.0).abs() <= 0.000_001 && !clip.reverse && !has_speed_ramp)
        .then_some(frame_rate);
    let pixels = decode_rgba_frame(
        gpu_input_path(clip),
        (clip.asset.media_type == AssetType::Video).then(|| clip_source_time(clip, time)),
        &prefilters.join(","),
        decode_width,
        decode_height,
        stream_fps,
    )?;
    let (x, y, scale_x, scale_y, rotation, opacity) = animated_transform(clip, time);
    let effective_scale_x = scale_x * preview_scale / decode_scale;
    let effective_scale_y = scale_y * preview_scale / decode_scale;
    Ok(GpuLayer {
        width: decode_width,
        height: decode_height,
        pixels,
        x: (x * preview_scale) as f32,
        y: (y * preview_scale) as f32,
        scale_x: effective_scale_x as f32,
        scale_y: effective_scale_y as f32,
        anchor_x: clip.transform.anchor_x as f32,
        anchor_y: clip.transform.anchor_y as f32,
        rotation_degrees: rotation as f32,
        opacity: (opacity * temporal_opacity) as f32,
        blend_mode: clip.blend_mode,
    })
}

type GpuFrameCache = Mutex<HashMap<String, (Vec<u8>, u64)>>;

fn gpu_frame_cache() -> &'static GpuFrameCache {
    static CACHE: OnceLock<GpuFrameCache> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn gpu_frame_cache_key(
    path: &str,
    source_time: Option<f64>,
    filter: &str,
    width: u32,
    height: u32,
) -> String {
    let mut key = format!(
        "{path}|{:?}|{filter}|{width}x{height}",
        source_time.map(|time| (time * 1000.0).round() as u64)
    );
    if let Ok(metadata) = std::fs::metadata(path) {
        key.push_str(&format!("|{}", metadata.len()));
        if let Ok(modified) = metadata.modified()
            && let Ok(duration) = modified.duration_since(std::time::UNIX_EPOCH)
        {
            key.push_str(&format!("|{}", duration.as_nanos()));
        }
    }
    key
}

struct GpuStreamDecoder {
    child: Child,
    reader: BufReader<ChildStdout>,
    next_source_time: f64,
    frame_bytes: usize,
    frame_step: f64,
}

impl GpuStreamDecoder {
    fn spawn(
        path: &str,
        source_time: f64,
        filter: &str,
        width: u32,
        height: u32,
        frame_rate: f64,
    ) -> Result<Self, String> {
        let filter = if filter.trim().is_empty() {
            format!("fps={frame_rate}")
        } else {
            format!("{filter},fps={frame_rate}")
        };
        let mut child = Command::new("ffmpeg")
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-ss",
                &format!("{source_time:.6}"),
                "-i",
                path,
                "-vf",
                &filter,
                "-f",
                "rawvideo",
                "-pix_fmt",
                "rgba",
                "pipe:1",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(if std::env::var_os("RUSTCUT_GPU_DEBUG").is_some() {
                eprintln!("gpu stream filter: {filter}");
                Stdio::inherit()
            } else {
                Stdio::null()
            })
            .spawn()
            .map_err(|error| format!("ffmpeg stream decode failed: {error}"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "ffmpeg stream stdout unavailable".to_string())?;
        Ok(Self {
            child,
            reader: BufReader::with_capacity(width as usize * height as usize * 4, stdout),
            next_source_time: source_time,
            frame_bytes: width as usize * height as usize * 4,
            frame_step: 1.0 / frame_rate.max(1.0),
        })
    }

    fn read_frame(&mut self) -> Result<Vec<u8>, String> {
        let mut pixels = vec![0; self.frame_bytes];
        self.reader
            .read_exact(&mut pixels)
            .map_err(|error| format!("ffmpeg stream frame read failed: {error}"))?;
        self.next_source_time += self.frame_step;
        Ok(pixels)
    }
}

impl Drop for GpuStreamDecoder {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn gpu_stream_key(path: &str, filter: &str, width: u32, height: u32) -> String {
    gpu_frame_cache_key(path, None, filter, width, height)
}

fn decode_streamed_rgba_frame(
    path: &str,
    source_time: f64,
    filter: &str,
    width: u32,
    height: u32,
    frame_rate: f64,
) -> Option<Result<Vec<u8>, String>> {
    thread_local! {
        static STREAM_DECODERS: RefCell<HashMap<String, GpuStreamDecoder>> =
            RefCell::new(HashMap::new());
    }
    let key = gpu_stream_key(path, filter, width, height);
    STREAM_DECODERS.with(|decoders| {
        let mut decoders = decoders.borrow_mut();
        let tolerance = 0.35 / frame_rate.max(1.0);
        if let Some(decoder) = decoders.get(&key)
            && (source_time - decoder.next_source_time).abs() <= tolerance
        {
            let result = {
                let decoder = decoders.get_mut(&key)?;
                decoder.read_frame()
            };
            if result.is_err() {
                decoders.remove(&key);
                return None;
            }
            return Some(result);
        }
        decoders.remove(&key);
        match GpuStreamDecoder::spawn(path, source_time, filter, width, height, frame_rate) {
            Ok(mut decoder) => {
                let result = decoder.read_frame();
                if result.is_err() {
                    return None;
                }
                decoders.insert(key, decoder);
                Some(result)
            }
            Err(_) => None,
        }
    })
}

fn decode_rgba_frame(
    path: &str,
    source_time: Option<f64>,
    filter: &str,
    width: u32,
    height: u32,
    stream_fps: Option<f64>,
) -> Result<Vec<u8>, String> {
    let cache_key = gpu_frame_cache_key(path, source_time, filter, width, height);
    if let Ok(cache) = gpu_frame_cache().lock()
        && let Some(pixels) = cache.get(&cache_key)
    {
        return Ok(pixels.0.clone());
    }
    if let (Some(time), Some(frame_rate)) = (source_time, stream_fps)
        && let Some(result) =
            decode_streamed_rgba_frame(path, time, filter, width, height, frame_rate)
    {
        let pixels = result?;
        if pixels.len() == width as usize * height as usize * 4
            && let Ok(mut cache) = gpu_frame_cache().lock()
        {
            static CACHE_TICK: AtomicU64 = AtomicU64::new(0);
            if cache.len() >= 12
                && let Some(oldest) = cache
                    .iter()
                    .min_by_key(|(_, (_, tick))| *tick)
                    .map(|(key, _)| key.clone())
            {
                cache.remove(&oldest);
            }
            let tick = CACHE_TICK.fetch_add(1, AtomicOrdering::Relaxed);
            cache.insert(cache_key, (pixels.clone(), tick));
        }
        return Ok(pixels);
    }
    let run_decode = |source_time: Option<f64>| {
        let mut args = vec![
            "-hide_banner".to_string(),
            "-loglevel".to_string(),
            "error".to_string(),
        ];
        if let Some(time) = source_time {
            args.extend(["-ss".to_string(), format!("{time:.6}")]);
        }
        args.extend([
            "-i".to_string(),
            path.to_string(),
            "-frames:v".to_string(),
            "1".to_string(),
            "-vf".to_string(),
            filter.to_string(),
            "-f".to_string(),
            "rawvideo".to_string(),
            "-pix_fmt".to_string(),
            "rgba".to_string(),
            "pipe:1".to_string(),
        ]);
        Command::new("ffmpeg")
            .args(args)
            .output()
            .map_err(|error| format!("ffmpeg frame decode failed: {error}"))
    };
    let mut output = run_decode(source_time)?;
    // Temporal filters (amplify/hqdn3d) can crash or starve when a seek lands
    // past the last input frame, so retry tail misses from the last real frame.
    if output.stdout.is_empty()
        && let Some(time) = source_time
        && let Ok(info) = probe_media(path)
        && let Some(frame_rate) = info.frame_rate.filter(|rate| *rate > 0.0)
    {
        let latest_frame_start = (info.duration - 1.5 / frame_rate).max(0.0);
        if time > latest_frame_start {
            output = run_decode(Some(latest_frame_start))?;
        }
    }
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
    }
    let expected = width as usize * height as usize * 4;
    if output.stdout.len() != expected {
        return Err(format!(
            "decoded frame size mismatch: got {}, expected {expected}",
            output.stdout.len()
        ));
    }
    if let Ok(mut cache) = gpu_frame_cache().lock() {
        static CACHE_TICK: AtomicU64 = AtomicU64::new(0);
        // The cache is tiny, so scanning for the oldest stamp is cheaper than
        // maintaining a second ordered structure.
        if cache.len() >= 12
            && let Some(oldest) = cache
                .iter()
                .min_by_key(|(_, (_, tick))| *tick)
                .map(|(key, _)| key.clone())
        {
            cache.remove(&oldest);
        }
        let tick = CACHE_TICK.fetch_add(1, AtomicOrdering::Relaxed);
        cache.insert(cache_key, (output.stdout.clone(), tick));
    }
    Ok(output.stdout)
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

fn compositor_params(layer: &GpuLayer, canvas_width: u32, canvas_height: u32) -> [u8; 64] {
    let values = [
        canvas_width as f32,
        canvas_height as f32,
        layer.width as f32,
        layer.height as f32,
        layer.x,
        layer.y,
        layer.scale_x.max(0.001),
        layer.scale_y.max(0.001),
        layer.anchor_x.clamp(0.0, 1.0),
        layer.anchor_y.clamp(0.0, 1.0),
        layer.rotation_degrees.to_radians(),
        layer.opacity.clamp(0.0, 1.0),
        blend_mode_number(layer.blend_mode) as f32,
        0.0,
    ];
    let mut bytes = [0u8; 64];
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
    anchor: vec2<f32>,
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
    var centered = pixel - params.canvas * 0.5 - params.translation;
    let cosine = cos(-params.rotation);
    let sine = sin(-params.rotation);
    centered = vec2<f32>(
        centered.x * cosine - centered.y * sine,
        centered.x * sine + centered.y * cosine
    ) / params.scale;
    let layer_uv = centered / params.layer + params.anchor;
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
            anchor_x: 0.5,
            anchor_y: 0.5,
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
    fn params_are_64_bytes() {
        let layer = GpuLayer {
            width: 1,
            height: 1,
            pixels: vec![255, 0, 0, 255],
            x: 0.0,
            y: 0.0,
            scale_x: 1.0,
            scale_y: 1.0,
            anchor_x: 0.5,
            anchor_y: 0.5,
            rotation_degrees: 0.0,
            opacity: 1.0,
            blend_mode: crate::model::BlendMode::Normal,
        };
        assert_eq!(compositor_params(&layer, 16, 16).len(), 64);
    }
}
