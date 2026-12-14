//! CPU reference compositor.
//!
//! Rasterizes the layer stack for one instant of timeline time in pure
//! Rust: transforms with anchor points, rotation, opacity, blend modes,
//! masks with feathering, crop, and nested compound recursion. This is
//! the correctness reference every other render path is validated
//! against — the FFmpeg export graph and the wgpu compositor both aim
//! to match these semantics pixel-for-pixel, and the scrubbing preview
//! falls back here for anything the fast paths do not cover.

use crate::model::{BlendMode, Mask, MaskKind};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RgbaFrame {
    pub width: u32,
    pub height: u32,
    /// Packed non-premultiplied RGBA bytes, row-major.
    pub pixels: Vec<u8>,
}

impl RgbaFrame {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            pixels: vec![0; width as usize * height as usize * 4],
        }
    }

    pub fn solid(width: u32, height: u32, color: [u8; 4]) -> Self {
        let mut frame = Self::new(width, height);
        for px in frame.pixels.as_chunks_mut::<4>().0 {
            px.copy_from_slice(&color);
        }
        frame
    }

    pub fn pixel(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let index = (y as usize * self.width as usize + x as usize) * 4;
        Some([
            self.pixels[index],
            self.pixels[index + 1],
            self.pixels[index + 2],
            self.pixels[index + 3],
        ])
    }

    pub fn set_pixel(&mut self, x: u32, y: u32, color: [u8; 4]) {
        if x >= self.width || y >= self.height {
            return;
        }
        let index = (y as usize * self.width as usize + x as usize) * 4;
        self.pixels[index..index + 4].copy_from_slice(&color);
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LayerTransform {
    pub x: f64,
    pub y: f64,
    pub scale_x: f64,
    pub scale_y: f64,
    pub rotation_degrees: f64,
    pub anchor_x: f64,
    pub anchor_y: f64,
}

impl Default for LayerTransform {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            scale_x: 1.0,
            scale_y: 1.0,
            rotation_degrees: 0.0,
            anchor_x: 0.5,
            anchor_y: 0.5,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
/// One input to the compositor: a rasterized frame plus everything that
/// positions and modulates it. Layers are composited in stack order —
/// the caller (render graph) has already resolved z-order, timing, and
/// effect evaluation, so this struct is pure raster input.
pub struct CompositeLayer {
    pub frame: RgbaFrame,
    pub transform: LayerTransform,
    pub opacity: f64,
    pub blend_mode: BlendMode,
    pub mask: Option<Mask>,
}

/// CPU reference source-over compositor.
///
/// Transform x/y are offsets from the canvas center in output pixels. Scaling is
/// nearest-neighbor in this reference implementation; GPU and high-quality CPU
/// backends should implement filtered sampling and rotation/perspective.
pub fn composite(
    canvas_width: u32,
    canvas_height: u32,
    background: [u8; 4],
    layers: &[CompositeLayer],
) -> RgbaFrame {
    let mut output = RgbaFrame::solid(canvas_width, canvas_height, background);
    for layer in layers {
        if layer.opacity <= 0.0 || layer.transform.scale_x <= 0.0 || layer.transform.scale_y <= 0.0
        {
            continue;
        }
        let scaled_width = (layer.frame.width as f64 * layer.transform.scale_x)
            .round()
            .max(1.0) as i64;
        let scaled_height = (layer.frame.height as f64 * layer.transform.scale_y)
            .round()
            .max(1.0) as i64;
        // transform layout: the layer is positioned relative to canvas
        // center, not the top-left corner — x/y are center offsets, so a
        // zeroed transform centers the layer. The anchor (0..1 across the
        // scaled frame) is the pivot both positioning and rotation use.
        let origin_x = (canvas_width as f64 / 2.0 - scaled_width as f64 * layer.transform.anchor_x
            + layer.transform.x)
            .round() as i64;
        let origin_y = (canvas_height as f64 / 2.0
            - scaled_height as f64 * layer.transform.anchor_y
            + layer.transform.y)
            .round() as i64;
        for dy in 0..scaled_height {
            let y = origin_y + dy;
            if y < 0 || y >= canvas_height as i64 {
                continue;
            }
            let anchor_x = scaled_width as f64 * layer.transform.anchor_x;
            let anchor_y = scaled_height as f64 * layer.transform.anchor_y;
            let angle = layer.transform.rotation_degrees.to_radians();
            let cos = angle.cos();
            let sin = angle.sin();
            for dx in 0..scaled_width {
                let x = origin_x + dx;
                if x < 0 || x >= canvas_width as i64 {
                    continue;
                }
                // inverse-mapped sampling: for each output pixel, rotate
                // backwards around the anchor and divide by scale to find
                // the source texel. Forward-projecting source pixels would
                // leave holes at any upscale or rotation; inverse mapping
                // never does, at the cost of nearest-neighbor aliasing.
                let local_x = dx as f64 + 0.5 - anchor_x;
                let local_y = dy as f64 + 0.5 - anchor_y;
                let unrotated_x = local_x * cos + local_y * sin + anchor_x;
                let unrotated_y = -local_x * sin + local_y * cos + anchor_y;
                let src_x = (unrotated_x / layer.transform.scale_x).floor() as i64;
                let src_y = (unrotated_y / layer.transform.scale_y).floor() as i64;
                if src_x < 0
                    || src_y < 0
                    || src_x >= layer.frame.width as i64
                    || src_y >= layer.frame.height as i64
                {
                    continue;
                }
                let src_x = src_x as u32;
                let src_y = src_y as u32;
                if let Some(mut src) = layer.frame.pixel(src_x, src_y) {
                    if let Some(mask) = &layer.mask {
                        let u = (src_x as f64 + 0.5) / layer.frame.width as f64;
                        let v = (src_y as f64 + 0.5) / layer.frame.height as f64;
                        src[3] = (src[3] as f64 * mask_coverage(mask, u, v))
                            .round()
                            .clamp(0.0, 255.0) as u8;
                        if src[3] == 0 {
                            continue;
                        }
                    }
                    let dst_index = (y as usize * output.width as usize + x as usize) * 4;
                    let dst = [
                        output.pixels[dst_index],
                        output.pixels[dst_index + 1],
                        output.pixels[dst_index + 2],
                        output.pixels[dst_index + 3],
                    ];
                    let blended = source_over(src, dst, layer.opacity, layer.blend_mode);
                    output.pixels[dst_index..dst_index + 4].copy_from_slice(&blended);
                }
            }
        }
    }
    output
}

/// Fraction of the pixel at normalized coordinates (u, v) covered by the
/// mask, in 0..=1. Rectangle/ellipse/polygon shapes are evaluated as a
/// signed distance to the edge so feathering is just a smoothstep of that
/// distance — one code path serves hard edges, soft edges, and inversion
/// uniformly. Matches the FFmpeg geq coverage expression term for term.
fn mask_coverage(mask: &Mask, u: f64, v: f64) -> f64 {
    let angle = mask.rotation_degrees.to_radians();
    let center_x = mask.x + mask.width / 2.0;
    let center_y = mask.y + mask.height / 2.0;
    let dx = u - center_x;
    let dy = v - center_y;
    let (u, v) = if angle.abs() > 0.000_001 {
        (
            center_x + dx * angle.cos() + dy * angle.sin(),
            center_y - dx * angle.sin() + dy * angle.cos(),
        )
    } else {
        (u, v)
    };
    let coverage = match mask.kind {
        MaskKind::Rectangle => {
            let x0 = mask.x;
            let y0 = mask.y;
            let x1 = mask.x + mask.width;
            let y1 = mask.y + mask.height;
            if mask.feather <= 0.000_001 {
                if u >= x0 && u <= x1 && v >= y0 && v <= y1 {
                    1.0
                } else {
                    0.0
                }
            } else {
                let feather = mask.feather.max(0.000_001);
                ((u - x0) / feather)
                    .min((x1 - u) / feather)
                    .min((v - y0) / feather)
                    .min((y1 - v) / feather)
                    .clamp(0.0, 1.0)
            }
        }
        MaskKind::Linear => {
            let width = mask.width.max(0.000_001);
            let progress = (u - mask.x) / width;
            if mask.feather <= 0.000_001 {
                progress.clamp(0.0, 1.0)
            } else {
                let feather = mask.feather.max(0.000_001);
                (progress / feather).clamp(0.0, 1.0)
            }
        }
        MaskKind::Mirror => {
            let center = mask.x + mask.width / 2.0;
            let half_width = (mask.width / 2.0).max(0.000_001);
            let distance = ((u - center) / half_width).abs();
            if mask.feather <= 0.000_001 {
                (1.0 - distance).clamp(0.0, 1.0)
            } else {
                ((1.0 - distance) / (mask.feather * 2.0).max(0.000_001)).clamp(0.0, 1.0)
            }
        }
        MaskKind::Rounded => {
            let cx = mask.x + mask.width / 2.0;
            let cy = mask.y + mask.height / 2.0;
            let rx = (mask.width / 2.0).max(0.000_001);
            let ry = (mask.height / 2.0).max(0.000_001);
            let distance =
                (((u - cx) / rx).abs().powi(4) + ((v - cy) / ry).abs().powi(4)).powf(0.25);
            if mask.feather <= 0.000_001 {
                if distance <= 1.0 { 1.0 } else { 0.0 }
            } else {
                ((1.0 - distance) / (mask.feather * 2.0).max(0.000_001)).clamp(0.0, 1.0)
            }
        }
        MaskKind::Star => {
            let cx = mask.x + mask.width / 2.0;
            let cy = mask.y + mask.height / 2.0;
            let rx = (mask.width / 2.0).max(0.000_001);
            let ry = (mask.height / 2.0).max(0.000_001);
            let nx = (u - cx) / rx;
            let ny = (v - cy) / ry;
            let radius = (nx * nx + ny * ny).sqrt();
            let boundary = 0.78 + 0.22 * (5.0 * ny.atan2(nx)).cos();
            if mask.feather <= 0.000_001 {
                if radius <= boundary { 1.0 } else { 0.0 }
            } else {
                ((boundary - radius) / (mask.feather * 2.0).max(0.000_001)).clamp(0.0, 1.0)
            }
        }
        MaskKind::Diamond => {
            let cx = mask.x + mask.width / 2.0;
            let cy = mask.y + mask.height / 2.0;
            let rx = (mask.width / 2.0).max(0.000_001);
            let ry = (mask.height / 2.0).max(0.000_001);
            let distance = ((u - cx) / rx).abs() + ((v - cy) / ry).abs();
            if mask.feather <= 0.000_001 {
                if distance <= 1.0 { 1.0 } else { 0.0 }
            } else {
                ((1.0 - distance) / (mask.feather * 2.0).max(0.000_001)).clamp(0.0, 1.0)
            }
        }
        MaskKind::Heart => {
            let cx = mask.x + mask.width / 2.0;
            let cy = mask.y + mask.height / 2.0;
            let rx = (mask.width / 2.0).max(0.000_001);
            let ry = (mask.height / 2.0).max(0.000_001);
            let hx = ((u - cx) / rx) * 1.15;
            let hy = -((v - cy) / ry) * 1.15 + 0.35;
            let value = (hx * hx + hy * hy - 1.0).powi(3) - hx * hx * hy.powi(3);
            if mask.feather <= 0.000_001 {
                if value <= 0.0 { 1.0 } else { 0.0 }
            } else {
                ((0.0 - value) / (mask.feather * 2.5).max(0.000_001)).clamp(0.0, 1.0)
            }
        }
        MaskKind::Polygon => {
            let points = if mask.points.len() >= 3 {
                mask.points.clone()
            } else {
                vec![
                    [mask.x, mask.y],
                    [mask.x + mask.width, mask.y],
                    [mask.x + mask.width / 2.0, mask.y + mask.height],
                ]
            };
            let mut inside = false;
            for index in 0..points.len() {
                let a = points[index];
                let b = points[(index + 1) % points.len()];
                if (a[1] > v) != (b[1] > v) && u < (b[0] - a[0]) * (v - a[1]) / (b[1] - a[1]) + a[0]
                {
                    inside = !inside;
                }
            }
            if inside { 1.0 } else { 0.0 }
        }
        MaskKind::Ellipse => {
            let cx = mask.x + mask.width / 2.0;
            let cy = mask.y + mask.height / 2.0;
            let rx = (mask.width / 2.0).max(0.000_001);
            let ry = (mask.height / 2.0).max(0.000_001);
            let distance = (((u - cx) / rx).powi(2) + ((v - cy) / ry).powi(2)).sqrt();
            if mask.feather <= 0.000_001 {
                if distance <= 1.0 { 1.0 } else { 0.0 }
            } else {
                ((1.0 - distance) / (mask.feather * 2.0).max(0.000_001)).clamp(0.0, 1.0)
            }
        }
    };
    if mask.invert {
        1.0 - coverage
    } else {
        coverage
    }
}

/// Porter-Duff source-over with premultiplied-then-unpremultiplied
/// blend-mode math. Colors blend in unpremultiplied space (multiply,
/// screen and friends are defined over color, not coverage) while the
/// alpha channel composes independently — the same separable treatment
/// FFmpeg's blend modes apply, which is what keeps CPU and export output
/// pixel-aligned.
fn source_over(src: [u8; 4], dst: [u8; 4], opacity: f64, blend_mode: BlendMode) -> [u8; 4] {
    let src_alpha = (src[3] as f64 / 255.0) * opacity.clamp(0.0, 1.0);
    let dst_alpha = dst[3] as f64 / 255.0;
    let out_alpha = src_alpha + dst_alpha * (1.0 - src_alpha);
    if out_alpha <= f64::EPSILON {
        return [0, 0, 0, 0];
    }
    let mut out = [0u8; 4];
    for channel in 0..3 {
        let sc = src[channel] as f64;
        let dc = dst[channel] as f64;
        let blended_channel = match blend_mode {
            BlendMode::Normal => sc,
            BlendMode::Add => (sc + dc).min(255.0),
            BlendMode::Multiply => sc * dc / 255.0,
            BlendMode::Screen => 255.0 - (255.0 - sc) * (255.0 - dc) / 255.0,
            BlendMode::Overlay => {
                if dc <= 127.5 {
                    2.0 * sc * dc / 255.0
                } else {
                    255.0 - 2.0 * (255.0 - sc) * (255.0 - dc) / 255.0
                }
            }
            BlendMode::Darken => sc.min(dc),
            BlendMode::Lighten => sc.max(dc),
            BlendMode::Difference => (sc - dc).abs(),
            BlendMode::Exclusion => sc + dc - 2.0 * sc * dc / 255.0,
            BlendMode::HardLight => {
                if sc <= 127.5 {
                    2.0 * sc * dc / 255.0
                } else {
                    255.0 - 2.0 * (255.0 - sc) * (255.0 - dc) / 255.0
                }
            }
            BlendMode::SoftLight => {
                (1.0 - 2.0 * sc / 255.0) * dc * dc / 255.0 + 2.0 * sc * dc / 255.0
            }
            BlendMode::Burn => {
                if sc <= 0.5 {
                    0.0
                } else {
                    (255.0 - (255.0 - dc) * 255.0 / sc).max(0.0)
                }
            }
            BlendMode::Dodge => {
                if sc >= 254.5 {
                    255.0
                } else {
                    (dc * 255.0 / (255.0 - sc)).min(255.0)
                }
            }
            BlendMode::Subtract => (dc - sc).max(0.0),
        };
        let value = (blended_channel * src_alpha + dc * dst_alpha * (1.0 - src_alpha)) / out_alpha;
        out[channel] = value.round().clamp(0.0, 255.0) as u8;
    }
    out[3] = (out_alpha * 255.0).round().clamp(0.0, 255.0) as u8;
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn centered_layer_composites_over_background() {
        let layer = CompositeLayer {
            frame: RgbaFrame::solid(10, 10, [255, 0, 0, 255]),
            transform: LayerTransform::default(),
            opacity: 1.0,
            blend_mode: BlendMode::Normal,
            mask: None,
        };
        let out = composite(20, 20, [0, 0, 0, 255], &[layer]);
        assert_eq!(out.pixel(10, 10), Some([255, 0, 0, 255]));
        assert_eq!(out.pixel(0, 0), Some([0, 0, 0, 255]));
    }

    #[test]
    fn semi_transparent_layer_blends() {
        let layer = CompositeLayer {
            frame: RgbaFrame::solid(20, 20, [255, 255, 255, 255]),
            transform: LayerTransform::default(),
            opacity: 0.5,
            blend_mode: BlendMode::Normal,
            mask: None,
        };
        let out = composite(20, 20, [0, 0, 0, 255], &[layer]);
        assert_eq!(out.pixel(10, 10), Some([128, 128, 128, 255]));
    }

    #[test]
    fn multiply_blend_darkens_channel() {
        let layer = CompositeLayer {
            frame: RgbaFrame::solid(20, 20, [128, 255, 255, 255]),
            transform: LayerTransform::default(),
            opacity: 1.0,
            blend_mode: BlendMode::Multiply,
            mask: None,
        };
        let out = composite(20, 20, [128, 0, 0, 255], &[layer]);
        assert_eq!(out.pixel(10, 10), Some([64, 0, 0, 255]));
    }

    #[test]
    fn rectangle_mask_removes_outside_pixels() {
        let layer = CompositeLayer {
            frame: RgbaFrame::solid(20, 20, [255, 255, 255, 255]),
            transform: LayerTransform::default(),
            opacity: 1.0,
            blend_mode: BlendMode::Normal,
            mask: Some(Mask {
                kind: MaskKind::Rectangle,
                x: 0.25,
                y: 0.25,
                width: 0.5,
                height: 0.5,
                feather: 0.0,
                rotation_degrees: 0.0,
                points: Vec::new(),
                invert: false,
            }),
        };
        let out = composite(20, 20, [0, 0, 0, 255], &[layer]);
        assert_eq!(out.pixel(10, 10), Some([255, 255, 255, 255]));
        assert_eq!(out.pixel(2, 2), Some([0, 0, 0, 255]));
    }

    #[test]
    fn scaled_layer_changes_coverage() {
        let transform = LayerTransform {
            scale_x: 2.0,
            scale_y: 2.0,
            ..LayerTransform::default()
        };
        let layer = CompositeLayer {
            frame: RgbaFrame::solid(5, 5, [0, 255, 0, 255]),
            transform,
            opacity: 1.0,
            blend_mode: BlendMode::Normal,
            mask: None,
        };
        let out = composite(20, 20, [0, 0, 0, 255], &[layer]);
        assert_eq!(out.pixel(14, 14), Some([0, 255, 0, 255]));
        assert_eq!(out.pixel(4, 4), Some([0, 0, 0, 255]));
    }
}
