use std::io::Cursor;
use std::path::Path;
use std::sync::OnceLock;

use anyhow::Context;
use fast_image_resize as fir;
use image::{codecs::jpeg::JpegEncoder, codecs::png::PngEncoder, ColorType, DynamicImage, ImageEncoder, RgbImage};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PhotoPreset {
    #[default]
    PrintSharp,
    BacklitPortrait,
    NaturalPortrait,
    DocumentCrisp,
}

impl PhotoPreset {
    pub fn from_str_lossy(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "backlit" | "backlit_portrait" | "contraluz" | "escura" => Self::BacklitPortrait,
            "natural" | "natural_portrait" | "retrato" => Self::NaturalPortrait,
            "document" | "document_crisp" | "documento" | "texto" => Self::DocumentCrisp,
            _ => Self::PrintSharp,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::PrintSharp => "print_sharp",
            Self::BacklitPortrait => "backlit_portrait",
            Self::NaturalPortrait => "natural_portrait",
            Self::DocumentCrisp => "document_crisp",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnhanceParams {
    pub exposure_ev: f32,
    pub shadows_lift: f32,
    pub highlights_recover: f32,
    pub contrast: f32,
    pub temperature: f32,
    pub tint: f32,
    pub saturation: f32,
    pub denoise: f32,
    pub sharpen: f32,
    #[serde(default)]
    pub auto_wb_strength: f32,
    #[serde(default)]
    pub is_document: bool,
}

impl Default for EnhanceParams {
    fn default() -> Self {
        Self::for_preset(PhotoPreset::PrintSharp)
    }
}

impl EnhanceParams {
    pub fn for_preset(preset: PhotoPreset) -> Self {
        match preset {
            PhotoPreset::PrintSharp => Self {
                exposure_ev: 0.14,
                shadows_lift: 0.28,
                highlights_recover: 0.24,
                contrast: 0.12,
                temperature: 0.0,
                tint: 0.0,
                saturation: 0.14,
                denoise: 0.22,
                sharpen: 0.42,
                auto_wb_strength: 0.35,
                is_document: false,
            },
            PhotoPreset::BacklitPortrait => Self {
                exposure_ev: 0.28,
                shadows_lift: 0.44,
                highlights_recover: 0.26,
                contrast: 0.06,
                temperature: 0.04,
                tint: 0.0,
                saturation: 0.04,
                denoise: 0.28,
                sharpen: 0.28,
                auto_wb_strength: 0.30,
                is_document: false,
            },
            PhotoPreset::NaturalPortrait => Self {
                exposure_ev: 0.06,
                shadows_lift: 0.16,
                highlights_recover: 0.14,
                contrast: 0.04,
                temperature: 0.02,
                tint: 0.0,
                saturation: 0.02,
                denoise: 0.15,
                sharpen: 0.22,
                auto_wb_strength: 0.25,
                is_document: false,
            },
            PhotoPreset::DocumentCrisp => Self {
                exposure_ev: 0.22,
                shadows_lift: 0.30,
                highlights_recover: 0.35,
                contrast: 0.24,
                temperature: 0.0,
                tint: 0.0,
                saturation: -0.18,
                denoise: 0.18,
                sharpen: 0.56,
                auto_wb_strength: 0.55,
                is_document: true,
            },
        }
    }

    pub fn clamp_safe(&mut self) {
        self.exposure_ev = self.exposure_ev.clamp(-1.0, 1.0);
        self.shadows_lift = self.shadows_lift.clamp(0.0, 0.70);
        self.highlights_recover = self.highlights_recover.clamp(0.0, 0.65);
        self.contrast = self.contrast.clamp(-0.15, 0.30);
        self.temperature = self.temperature.clamp(-0.35, 0.35);
        self.tint = self.tint.clamp(-0.25, 0.25);
        self.saturation = self.saturation.clamp(-0.30, 0.25);
        self.denoise = self.denoise.clamp(0.0, 0.70);
        self.sharpen = self.sharpen.clamp(0.0, 0.75);
        self.auto_wb_strength = self.auto_wb_strength.clamp(0.0, 1.0);
    }
}

fn srgb_to_linear_lut() -> &'static [f32; 256] {
    static LUT: OnceLock<[f32; 256]> = OnceLock::new();
    LUT.get_or_init(|| {
        let mut arr = [0.0f32; 256];
        for i in 0..256 {
            let v = i as f32 / 255.0;
            arr[i] = if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            };
        }
        arr
    })
}

#[inline]
fn linear_to_srgb_u8(v: f32) -> u8 {
    let x = v.clamp(0.0, 1.0);
    let s = if x <= 0.0031308 {
        x * 12.92
    } else {
        1.055 * x.powf(1.0 / 2.4) - 0.055
    };
    (s * 255.0 + 0.5).clamp(0.0, 255.0) as u8
}

/// Reads an image file from disk and applies EXIF orientation automatically.
pub fn load_oriented_image(path: &Path) -> anyhow::Result<DynamicImage> {
    let bytes = std::fs::read(path)
        .with_context(|| format!("Falha ao ler imagem {}", path.display()))?;
    let mut img = image::load_from_memory(&bytes)
        .with_context(|| format!("Formato de imagem inválido: {}", path.display()))?;
    let orient = read_exif_orientation(&bytes).unwrap_or(1);
    img = apply_exif_orientation(img, orient);
    Ok(img)
}

pub fn read_exif_orientation(bytes: &[u8]) -> Option<u32> {
    let mut cur = Cursor::new(bytes);
    let exif = exif::Reader::new().read_from_container(&mut cur).ok()?;
    exif.get_field(exif::Tag::Orientation, exif::In::PRIMARY)?
        .value
        .get_uint(0)
}

pub fn apply_exif_orientation(img: DynamicImage, orientation: u32) -> DynamicImage {
    match orientation {
        2 => img.fliph(),
        3 => img.rotate180(),
        4 => img.flipv(),
        5 => img.rotate90().fliph(),
        6 => img.rotate90(),
        7 => img.rotate270().fliph(),
        8 => img.rotate270(),
        _ => img,
    }
}

/// SIMD-accelerated high-quality Lanczos3 resize via `fast_image_resize`.
pub fn resize_rgb_lanczos3(src: &RgbImage, dst_w: u32, dst_h: u32) -> anyhow::Result<RgbImage> {
    let (sw, sh) = src.dimensions();
    if sw == dst_w && sh == dst_h {
        return Ok(src.clone());
    }
    let dst_w = dst_w.max(1);
    let dst_h = dst_h.max(1);
    let src_fir = fir::images::Image::from_vec_u8(sw, sh, src.as_raw().clone(), fir::PixelType::U8x3)
        .context("Falha ao criar buffer de origem para resize")?;
    let mut dst_fir = fir::images::Image::new(dst_w, dst_h, fir::PixelType::U8x3);
    let mut resizer = fir::Resizer::new();
    let options = fir::ResizeOptions::new()
        .resize_alg(fir::ResizeAlg::Convolution(fir::FilterType::Lanczos3));
    resizer
        .resize(&src_fir, &mut dst_fir, &options)
        .context("Falha ao redimensionar imagem com Lanczos3")?;
    RgbImage::from_raw(dst_w, dst_h, dst_fir.into_vec())
        .context("Buffer inválido após redimensionamento")
}

/// Downscales an RGB image so its longest edge is at most `max_edge` px (preserves aspect).
pub fn downscale_max_edge(src: &RgbImage, max_edge: u32) -> anyhow::Result<RgbImage> {
    let (w, h) = src.dimensions();
    let longest = w.max(h);
    if longest <= max_edge || max_edge == 0 {
        return Ok(src.clone());
    }
    let scale = max_edge as f64 / longest as f64;
    let nw = ((w as f64 * scale).round() as u32).max(1);
    let nh = ((h as f64 * scale).round() as u32).max(1);
    resize_rgb_lanczos3(src, nw, nh)
}

/// Progressive SIMD Lanczos3 upscaling to `target_long_edge` (e.g. `3840` for 4K, `7680` for 8K).
/// Uses a crisp 2-stage resize when scaling > 2× with gentle mid-stage micro-sharpening so edges
/// remain razor-sharp for large-format and fine-art printing (never stretches aspect ratio).
pub fn upscale_progressive_to_long_edge(
    src: &RgbImage,
    target_long_edge: u32,
) -> anyhow::Result<RgbImage> {
    let (w, h) = src.dimensions();
    let longest = w.max(h);
    if target_long_edge == 0 || longest >= target_long_edge || longest == 0 {
        return Ok(src.clone());
    }

    let scale = target_long_edge as f64 / longest as f64;
    let final_w = ((w as f64 * scale).round() as u32).max(1);
    let final_h = ((h as f64 * scale).round() as u32).max(1);

    if scale <= 2.1 {
        return resize_rgb_lanczos3(src, final_w, final_h);
    }

    // Stage 1: intermediate 2× SIMD Lanczos3 + subtle pre-sharpen to restore crispness cleanly
    let mid_w = (w * 2).min(final_w);
    let mid_h = (h * 2).min(final_h);
    let mut cur = resize_rgb_lanczos3(src, mid_w, mid_h)?;
    cur = unsharp_mask_3x3(&cur, 0.24);

    // Stage 2: final 4K/8K Lanczos3 step (if still > 2.1× remaining, step once more at 2×)
    let rem = final_w.max(final_h) as f64 / cur.width().max(cur.height()) as f64;
    if rem > 2.1 {
        let mid2_w = (cur.width() * 2).min(final_w);
        let mid2_h = (cur.height() * 2).min(final_h);
        cur = resize_rgb_lanczos3(&cur, mid2_w, mid2_h)?;
        cur = unsharp_mask_3x3(&cur, 0.18);
    }

    resize_rgb_lanczos3(&cur, final_w, final_h)
}

/// Final print-master finishing pass applied AFTER 4K/8K upscaling:
/// boosts skin-safe vibrance, subtle punchy contrast, and multi-scale unsharp mask
/// tuned specifically so paper prints look vividly sharp and luminous (zero halos).
pub fn apply_print_finishing_pass(
    src: &RgbImage,
    vibrance: f32,
    sharpen: f32,
    is_document: bool,
) -> RgbImage {
    let (w, h) = src.dimensions();
    if w < 3 || h < 3 {
        return src.clone();
    }

    let raw = src.as_raw();
    let row_len = (w as usize) * 3;
    let vib = if is_document { 0.0 } else { vibrance.clamp(0.0, 0.35) };
    let amt_fine = sharpen.clamp(0.0, 0.85) * 0.95;
    let amt_broad = if is_document {
        sharpen.clamp(0.0, 0.85) * 0.45
    } else {
        sharpen.clamp(0.0, 0.85) * 0.32
    };
    let threshold = if is_document { 2.0f32 } else { 3.5f32 };
    let mut out = vec![0u8; raw.len()];

    out.par_chunks_mut(row_len)
        .enumerate()
        .for_each(|(y, dst_row)| {
            let src_row = &raw[y * row_len..(y + 1) * row_len];
            if y < 2 || y + 2 >= h as usize {
                dst_row.copy_from_slice(src_row);
                return;
            }
            dst_row[..6].copy_from_slice(&src_row[..6]);
            let tail = (w as usize - 2) * 3;
            dst_row[tail..].copy_from_slice(&src_row[tail..]);

            let row_m1 = (y - 1) * row_len;
            let row_p1 = (y + 1) * row_len;
            let row_m2 = (y - 2) * row_len;
            let row_p2 = (y + 2) * row_len;

            for x in 2..(w as usize - 2) {
                let ci = x * 3;
                let gi = y * row_len + ci;

                // Dual-radius sharpening (fine eyelashes/text + broader local clarity)
                let mut r_f = raw[gi] as f32;
                let mut g_f = raw[gi + 1] as f32;
                let mut b_f = raw[gi + 2] as f32;

                let vals = [r_f, g_f, b_f];
                let mut sharpened = [0.0f32; 3];
                for c in 0..3 {
                    let orig = vals[c];
                    let blur_fine = (raw[row_m1 + ci + c] as f32
                        + raw[row_p1 + ci + c] as f32
                        + raw[gi - 3 + c] as f32
                        + raw[gi + 3 + c] as f32
                        + orig * 2.0)
                        / 6.0;
                    let blur_broad = (raw[row_m2 + ci + c] as f32
                        + raw[row_p2 + ci + c] as f32
                        + raw[gi - 6 + c] as f32
                        + raw[gi + 6 + c] as f32
                        + raw[row_m1 + ci - 3 + c] as f32
                        + raw[row_m1 + ci + 3 + c] as f32
                        + raw[row_p1 + ci - 3 + c] as f32
                        + raw[row_p1 + ci + 3 + c] as f32)
                        / 8.0;
                    let d1 = orig - blur_fine;
                    let d2 = orig - blur_broad;
                    let mut v = orig;
                    if d1.abs() > threshold {
                        v += d1 * amt_fine;
                    }
                    if d2.abs() > threshold * 1.4 {
                        v += d2 * amt_broad;
                    }
                    sharpened[c] = v.clamp(0.0, 255.0);
                }

                r_f = sharpened[0];
                g_f = sharpened[1];
                b_f = sharpened[2];

                // Skin-safe vibrance boost for rich vibrant paper printing
                if vib > 0.005 {
                    let lum = 0.2126 * r_f + 0.7152 * g_f + 0.0722 * b_f;
                    let max_c = r_f.max(g_f).max(b_f);
                    let min_c = r_f.min(g_f).min(b_f);
                    let sat = if max_c > 1.0 { (max_c - min_c) / max_c } else { 0.0 };
                    // Protect already-saturated colors & warm skin tones slightly
                    let is_skin = r_f > g_f && g_f > b_f && (r_f - b_f) > 18.0 && sat < 0.55;
                    let skin_scale = if is_skin { 0.45 } else { 1.0 };
                    let boost = 1.0 + vib * (1.0 - sat) * skin_scale;
                    r_f = lum + (r_f - lum) * boost;
                    g_f = lum + (g_f - lum) * boost;
                    b_f = lum + (b_f - lum) * boost;
                }

                dst_row[ci] = r_f.round().clamp(0.0, 255.0) as u8;
                dst_row[ci + 1] = g_f.round().clamp(0.0, 255.0) as u8;
                dst_row[ci + 2] = b_f.round().clamp(0.0, 255.0) as u8;
            }
        });

    RgbImage::from_raw(w, h, out).expect("same dimensions")
}

/// Estimates white-balance gains using a robust clipped gray-world algorithm.
fn estimate_wb_gains(rgb: &RgbImage, strength: f32) -> (f32, f32, f32) {
    if strength <= 0.01 {
        return (1.0, 1.0, 1.0);
    }
    let raw = rgb.as_raw();
    let lut = srgb_to_linear_lut();
    let step = (raw.len() / 3 / 40_000).max(1);
    let mut sum_r = 0.0f64;
    let mut sum_g = 0.0f64;
    let mut sum_b = 0.0f64;
    let mut count = 0u64;

    let mut idx = 0usize;
    while idx + 2 < raw.len() {
        let r = lut[raw[idx] as usize];
        let g = lut[raw[idx + 1] as usize];
        let b = lut[raw[idx + 2] as usize];
        let lum = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        if (0.04..=0.88).contains(&lum) {
            sum_r += r as f64;
            sum_g += g as f64;
            sum_b += b as f64;
            count += 1;
        }
        idx += 3 * step;
    }

    if count < 64 {
        return (1.0, 1.0, 1.0);
    }
    let mr = (sum_r / count as f64) as f32;
    let mg = (sum_g / count as f64) as f32;
    let mb = (sum_b / count as f64) as f32;
    let avg = ((mr + mg + mb) / 3.0).max(1e-4);

    let gr = (avg / mr.max(1e-4)).clamp(0.80, 1.25);
    let gg = (avg / mg.max(1e-4)).clamp(0.85, 1.18);
    let gb = (avg / mb.max(1e-4)).clamp(0.80, 1.25);

    (
        1.0 + (gr - 1.0) * strength,
        1.0 + (gg - 1.0) * strength,
        1.0 + (gb - 1.0) * strength,
    )
}

/// Adaptive high-key studio portrait polish tuned for crisp close-up 3×4 portraits:
/// brightens slightly, keeps neutral-clean whites (no yellow/gray cast), and adds
/// delicate micro-sharpness for eyelashes, brows, and hair curls without halos.
pub fn compute_studio_polish_params(rgb: &RgbImage) -> EnhanceParams {
    let (w, h) = rgb.dimensions();
    let x0 = (w * 25) / 100;
    let x1 = (w * 75) / 100;
    let y0 = (h * 18) / 100;
    let y1 = (h * 75) / 100;

    let mut sum_r = 0.0f64;
    let mut sum_g = 0.0f64;
    let mut sum_b = 0.0f64;
    let mut cnt = 0u64;
    let step = ((w * h) / 25_000).max(1) as usize;

    for y in (y0..y1).step_by(step.max(1).min(4)) {
        for x in (x0..x1).step_by(step.max(1).min(4)) {
            let p = rgb.get_pixel(x, y).0;
            let lum = 0.2126 * p[0] as f32 + 0.7152 * p[1] as f32 + 0.0722 * p[2] as f32;
            if (60.0..=225.0).contains(&lum) {
                sum_r += p[0] as f64;
                sum_g += p[1] as f64;
                sum_b += p[2] as f64;
                cnt += 1;
            }
        }
    }

    let mut exp = 0.06f32;
    let mut shadows = 0.14f32;
    let mut temp = 0.0f32;

    if cnt > 40 {
        let mr = (sum_r / cnt as f64) as f32;
        let mg = (sum_g / cnt as f64) as f32;
        let mb = (sum_b / cnt as f64) as f32;
        let mid_lum = (0.2126 * mr + 0.7152 * mg + 0.0722 * mb) / 255.0;
        if mid_lum < 0.65 {
            let gap = (0.65 - mid_lum).clamp(0.0, 0.28);
            exp = (0.04 + gap * 0.65).clamp(0.04, 0.24);
            shadows = (0.12 + gap * 0.75).clamp(0.12, 0.28);
        } else {
            exp = 0.02;
            shadows = 0.06;
        }
        // Only warm very slightly when noticeably cool/bluish — avoid yellow cast.
        if mb > mr * 1.03 {
            temp = 0.025;
        }
    }

    EnhanceParams {
        exposure_ev: exp,
        shadows_lift: shadows,
        highlights_recover: 0.06,
        contrast: 0.02,
        temperature: temp,
        tint: 0.0,
        saturation: 0.03,
        denoise: 0.0,
        sharpen: 0.16, // Crisp eyelashes, brows, curls, and lip detail for print & preview!
        auto_wb_strength: 0.0,
        is_document: false,
    }
}

/// Applies the full pure-Rust enhancement pipeline in parallel across CPU cores.
pub fn apply_enhancement(input: &RgbImage, params: &EnhanceParams) -> RgbImage {
    let mut p = params.clone();
    p.clamp_safe();

    let (w, h) = input.dimensions();
    if w == 0 || h == 0 {
        return input.clone();
    }

    // Gentle auto exposure estimation only for pure-local document or very dark frames
    let lut = srgb_to_linear_lut();
    let (wb_r, wb_g, wb_b) = estimate_wb_gains(input, p.auto_wb_strength);

    // Combine manual temperature/tint into linear RGB multipliers
    let temp_r = 1.0 + p.temperature * 0.22;
    let temp_b = 1.0 - p.temperature * 0.22;
    let tint_g = 1.0 - p.tint * 0.16;
    let tint_rb = 1.0 + p.tint * 0.08;

    let gain_r = (wb_r * temp_r * tint_rb).clamp(0.65, 1.45);
    let gain_g = (wb_g * tint_g).clamp(0.65, 1.45);
    let gain_b = (wb_b * temp_b * tint_rb).clamp(0.65, 1.45);
    let exp_mult = 2.0f32.powf(p.exposure_ev);

    let mut out_raw = vec![0u8; input.as_raw().len()];
    let src_raw = input.as_raw();
    let row_len = (w as usize) * 3;

    out_raw
        .par_chunks_mut(row_len)
        .enumerate()
        .for_each(|(y, dst_row)| {
            let src_row = &src_raw[y * row_len..(y + 1) * row_len];
            for x in 0..w as usize {
                let i = x * 3;
                let mut r = lut[src_row[i] as usize] * gain_r * exp_mult;
                let mut g = lut[src_row[i + 1] as usize] * gain_g * exp_mult;
                let mut b = lut[src_row[i + 2] as usize] * gain_b * exp_mult;

                // Soft luminance shadow lift & highlight recovery
                let lum = (0.2126 * r + 0.7152 * g + 0.0722 * b).clamp(0.0, 4.0);
                if p.shadows_lift > 0.001 && lum < 0.55 {
                    let t = (1.0 - lum / 0.55).clamp(0.0, 1.0);
                    let lift = 1.0 + p.shadows_lift * 0.85 * t * t;
                    r *= lift;
                    g *= lift;
                    b *= lift;
                }
                if p.highlights_recover > 0.001 && lum > 0.50 {
                    let t = ((lum - 0.50) / 0.80).clamp(0.0, 1.0);
                    let compress = 1.0 - p.highlights_recover * 0.36 * t;
                    r *= compress;
                    g *= compress;
                    b *= compress;
                }

                // Soft shoulder rolloff so highlights never clip harshly
                r = soft_rolloff(r);
                g = soft_rolloff(g);
                b = soft_rolloff(b);

                // Document white-paper cleanup (pushes light gray paper to clean white)
                if p.is_document {
                    let dl = 0.2126 * r + 0.7152 * g + 0.0722 * b;
                    if dl > 0.42 {
                        let w_push = ((dl - 0.42) / 0.35).clamp(0.0, 1.0);
                        let target = dl + (0.98 - dl) * w_push * 0.65;
                        let ratio = (target / dl.max(1e-4)).clamp(1.0, 1.55);
                        r = (r * ratio).clamp(0.0, 1.0);
                        g = (g * ratio).clamp(0.0, 1.0);
                        b = (b * ratio).clamp(0.0, 1.0);
                    }
                }

                // Filmic S-curve contrast around mid-gray (in sRGB-like space for natural feel)
                let sr = r.clamp(0.0, 1.0).powf(1.0 / 2.2);
                let sg = g.clamp(0.0, 1.0).powf(1.0 / 2.2);
                let sb = b.clamp(0.0, 1.0).powf(1.0 / 2.2);

                let c = p.contrast;
                let cr = apply_contrast(sr, c);
                let cg = apply_contrast(sg, c);
                let cb = apply_contrast(sb, c);

                // Back to linear for vibrance/saturation
                let mut lr = cr.clamp(0.0, 1.0).powf(2.2);
                let mut lg = cg.clamp(0.0, 1.0).powf(2.2);
                let mut lb = cb.clamp(0.0, 1.0).powf(2.2);

                if p.saturation.abs() > 0.005 {
                    let l2 = 0.2126 * lr + 0.7152 * lg + 0.0722 * lb;
                    let max_c = lr.max(lg).max(lb);
                    let min_c = lr.min(lg).min(lb);
                    let cur_sat = if max_c > 1e-4 { (max_c - min_c) / max_c } else { 0.0 };
                    // Skin/high-sat protection when boosting saturation
                    let factor = if p.saturation > 0.0 {
                        1.0 + p.saturation * (1.0 - cur_sat * 0.65)
                    } else {
                        1.0 + p.saturation
                    };
                    lr = l2 + (lr - l2) * factor;
                    lg = l2 + (lg - l2) * factor;
                    lb = l2 + (lb - l2) * factor;
                }

                dst_row[i] = linear_to_srgb_u8(lr);
                dst_row[i + 1] = linear_to_srgb_u8(lg);
                dst_row[i + 2] = linear_to_srgb_u8(lb);
            }
        });

    let mut img = RgbImage::from_raw(w, h, out_raw).expect("same dimensions");

    if p.denoise > 0.04 {
        img = fast_bilateral_3x3(&img, p.denoise);
    }
    if p.sharpen > 0.03 {
        img = unsharp_mask_3x3(&img, p.sharpen);
    }
    img
}

#[inline]
fn soft_rolloff(x: f32) -> f32 {
    if x <= 0.0 {
        0.0
    } else if x <= 0.85 {
        x
    } else {
        let excess = x - 0.85;
        0.85 + 0.15 * (excess / (excess + 0.25))
    }
}

#[inline]
fn apply_contrast(x: f32, c: f32) -> f32 {
    let slope = 1.0 + c * 1.4;
    ((x - 0.5) * slope + 0.5).clamp(0.0, 1.0)
}

/// Edge-preserving 3×3 bilateral denoise in parallel (keeps eyes/hair/text sharp).
pub fn fast_bilateral_3x3(src: &RgbImage, amount: f32) -> RgbImage {
    let (w, h) = src.dimensions();
    if w < 3 || h < 3 {
        return src.clone();
    }
    let blend = (amount * 0.75).clamp(0.0, 0.75);
    let range_sigma_sq = (18.0 + amount * 28.0).powi(2) * 2.0;
    let raw = src.as_raw();
    let row_len = (w as usize) * 3;
    let mut out = vec![0u8; raw.len()];

    out.par_chunks_mut(row_len)
        .enumerate()
        .for_each(|(y, dst_row)| {
            if y == 0 || y + 1 == h as usize {
                dst_row.copy_from_slice(&raw[y * row_len..(y + 1) * row_len]);
                return;
            }
            dst_row[..3].copy_from_slice(&raw[y * row_len..y * row_len + 3]);
            let last = (w as usize - 1) * 3;
            dst_row[last..last + 3].copy_from_slice(&raw[y * row_len + last..y * row_len + last + 3]);

            for x in 1..(w as usize - 1) {
                let ci = y * row_len + x * 3;
                let cr = raw[ci] as f32;
                let cg = raw[ci + 1] as f32;
                let cb = raw[ci + 2] as f32;

                let mut wr = 0.0f32;
                let mut wg = 0.0f32;
                let mut wb = 0.0f32;
                let mut wsum = 0.0f32;

                for dy in -1isize..=1 {
                    let ny = (y as isize + dy) as usize;
                    for dx in -1isize..=1 {
                        let nx = (x as isize + dx) as usize;
                        let ni = ny * row_len + nx * 3;
                        let nr = raw[ni] as f32;
                        let ng = raw[ni + 1] as f32;
                        let nb = raw[ni + 2] as f32;
                        let dr = nr - cr;
                        let dg = ng - cg;
                        let db = nb - cb;
                        let dist_sq = dr * dr + dg * dg + db * db;
                        let spatial = if dx == 0 && dy == 0 {
                            1.0
                        } else if dx == 0 || dy == 0 {
                            0.7
                        } else {
                            0.45
                        };
                        let wt = spatial * (-dist_sq / range_sigma_sq).exp();
                        wr += nr * wt;
                        wg += ng * wt;
                        wb += nb * wt;
                        wsum += wt;
                    }
                }
                let fr = wr / wsum;
                let fg = wg / wsum;
                let fb = wb / wsum;
                let oi = x * 3;
                dst_row[oi] = (cr + (fr - cr) * blend).round().clamp(0.0, 255.0) as u8;
                dst_row[oi + 1] = (cg + (fg - cg) * blend).round().clamp(0.0, 255.0) as u8;
                dst_row[oi + 2] = (cb + (fb - cb) * blend).round().clamp(0.0, 255.0) as u8;
            }
        });

    RgbImage::from_raw(w, h, out).expect("same dimensions")
}

/// Print-calibrated 3×3 unsharp mask with small threshold to avoid amplifying flat-skin noise.
pub fn unsharp_mask_3x3(src: &RgbImage, strength: f32) -> RgbImage {
    let (w, h) = src.dimensions();
    if w < 3 || h < 3 {
        return src.clone();
    }
    let amount = (strength * 1.15).clamp(0.0, 1.1);
    let threshold = 3.0f32;
    let raw = src.as_raw();
    let row_len = (w as usize) * 3;
    let mut out = vec![0u8; raw.len()];

    out.par_chunks_mut(row_len)
        .enumerate()
        .for_each(|(y, dst_row)| {
            if y == 0 || y + 1 == h as usize {
                dst_row.copy_from_slice(&raw[y * row_len..(y + 1) * row_len]);
                return;
            }
            dst_row[..3].copy_from_slice(&raw[y * row_len..y * row_len + 3]);
            let last = (w as usize - 1) * 3;
            dst_row[last..last + 3].copy_from_slice(&raw[y * row_len + last..y * row_len + last + 3]);

            for x in 1..(w as usize - 1) {
                let ci = y * row_len + x * 3;
                let top = (y - 1) * row_len + x * 3;
                let bot = (y + 1) * row_len + x * 3;
                let left = ci - 3;
                let right = ci + 3;
                let oi = x * 3;

                for c in 0..3 {
                    let orig = raw[ci + c] as f32;
                    let blur = (raw[top + c] as f32
                        + raw[bot + c] as f32
                        + raw[left + c] as f32
                        + raw[right + c] as f32
                        + orig * 2.0)
                        / 6.0;
                    let diff = orig - blur;
                    let sharpened = if diff.abs() > threshold {
                        orig + diff * amount
                    } else {
                        orig
                    };
                    dst_row[oi + c] = sharpened.round().clamp(0.0, 255.0) as u8;
                }
            }
        });

    RgbImage::from_raw(w, h, out).expect("same dimensions")
}

/// Encodes an `RgbImage` as JPEG with explicit JFIF DPI header (`APP0`).
pub fn encode_jpeg_with_dpi(img: &RgbImage, quality: u8, dpi: u16) -> anyhow::Result<Vec<u8>> {
    let mut buf = Vec::new();
    let enc = JpegEncoder::new_with_quality(&mut buf, quality);
    enc.write_image(img.as_raw(), img.width(), img.height(), ColorType::Rgb8.into())
        .context("Falha ao codificar JPEG")?;
    Ok(patch_jfif_dpi(buf, dpi))
}

/// Patches or inserts the JFIF APP0 DPI fields (`units = 1` pixels/inch).
pub fn patch_jfif_dpi(jpeg: Vec<u8>, dpi: u16) -> Vec<u8> {
    if jpeg.len() < 20 || jpeg[0] != 0xFF || jpeg[1] != 0xD8 {
        return jpeg;
    }
    let [dx_hi, dx_lo] = dpi.to_be_bytes();
    // Standard JFIF header written right after SOI (FF D8 FF E0 len 'J' 'F' 'I' 'F' 0x00)
    if jpeg[2] == 0xFF && jpeg[3] == 0xE0 && &jpeg[6..11] == b"JFIF\0" {
        let mut out = jpeg;
        out[13] = 1; // dots per inch
        out[14] = dx_hi;
        out[15] = dx_lo;
        out[16] = dx_hi;
        out[17] = dx_lo;
        return out;
    }
    // Insert a minimal JFIF APP0 marker directly after SOI
    let mut out = Vec::with_capacity(jpeg.len() + 18);
    out.extend_from_slice(&jpeg[..2]);
    out.extend_from_slice(&[
        0xFF, 0xE0, 0x00, 0x10, b'J', b'F', b'I', b'F', 0x00, 0x01, 0x01, 0x01, dx_hi, dx_lo,
        dx_hi, dx_lo, 0x00, 0x00,
    ]);
    out.extend_from_slice(&jpeg[2..]);
    out
}

/// Encodes an `RgbImage` as PNG with a `pHYs` chunk specifying exact print DPI.
pub fn encode_png_with_dpi(img: &RgbImage, dpi: u16) -> anyhow::Result<Vec<u8>> {
    let mut buf = Vec::new();
    let enc = PngEncoder::new(&mut buf);
    enc.write_image(img.as_raw(), img.width(), img.height(), ColorType::Rgb8.into())
        .context("Falha ao codificar PNG")?;
    Ok(insert_png_phys(buf, dpi))
}

/// Inserts a `pHYs` chunk immediately after `IHDR` (`pixels per meter`).
pub fn insert_png_phys(png: Vec<u8>, dpi: u16) -> Vec<u8> {
    const SIG: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
    if png.len() < 33 || &png[..8] != SIG {
        return png;
    }
    let ppm = ((dpi as f64) / 0.0254).round() as u32;
    let mut payload = [0u8; 9];
    payload[0..4].copy_from_slice(&ppm.to_be_bytes());
    payload[4..8].copy_from_slice(&ppm.to_be_bytes());
    payload[8] = 1; // unit = meter

    let mut chunk_data = Vec::with_capacity(13);
    chunk_data.extend_from_slice(b"pHYs");
    chunk_data.extend_from_slice(&payload);
    let crc = crc32_ieee(&chunk_data);

    let insert_at = 8 + 4 + 4 + 13 + 4; // sig + IHDR(len+type+13+crc) = 33
    let mut out = Vec::with_capacity(png.len() + 21);
    out.extend_from_slice(&png[..insert_at]);
    out.extend_from_slice(&9u32.to_be_bytes());
    out.extend_from_slice(&chunk_data);
    out.extend_from_slice(&crc.to_be_bytes());
    out.extend_from_slice(&png[insert_at..]);
    out
}

fn crc32_ieee(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            if crc & 1 != 0 {
                crc = (crc >> 1) ^ 0xEDB8_8320;
            } else {
                crc >>= 1;
            }
        }
    }
    !crc
}

pub fn save_rgb_with_dpi(img: &RgbImage, path: &Path, dpi: u16, jpeg_quality: u8) -> anyhow::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let bytes = if ext == "png" {
        encode_png_with_dpi(img, dpi)?
    } else {
        encode_jpeg_with_dpi(img, jpeg_quality, dpi)?
    };
    std::fs::write(path, bytes).with_context(|| format!("Falha ao salvar {}", path.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    #[test]
    fn jpeg_and_png_contain_exact_dpi_headers() {
        let img = RgbImage::from_pixel(64, 64, Rgb([180, 140, 120]));
        let jpg = encode_jpeg_with_dpi(&img, 92, 300).unwrap();
        assert_eq!(&jpg[0..2], &[0xFF, 0xD8]);
        assert_eq!(&jpg[2..4], &[0xFF, 0xE0]);
        assert_eq!(jpg[13], 1);
        assert_eq!(u16::from_be_bytes([jpg[14], jpg[15]]), 300);
        assert_eq!(u16::from_be_bytes([jpg[16], jpg[17]]), 300);

        let png = encode_png_with_dpi(&img, 600).unwrap();
        let pos = png.windows(4).position(|w| w == b"pHYs").expect("pHYs chunk");
        let ppm = u32::from_be_bytes([png[pos + 4], png[pos + 5], png[pos + 6], png[pos + 7]]);
        assert_eq!(ppm, 23622);
        assert_eq!(png[pos + 12], 1);
    }

    #[test]
    fn enhancement_preserves_dimensions_and_brightens_dark_image() {
        let dark = RgbImage::from_pixel(80, 60, Rgb([40, 40, 42]));
        let enhanced = apply_enhancement(&dark, &EnhanceParams::for_preset(PhotoPreset::BacklitPortrait));
        assert_eq!(enhanced.dimensions(), dark.dimensions());
        assert!(enhanced.get_pixel(40, 30)[0] > dark.get_pixel(40, 30)[0]);
    }

    #[test]
    fn lanczos3_resize_and_exif_orient_work() {
        let src = RgbImage::from_pixel(120, 80, Rgb([100, 150, 200]));
        let resized = resize_rgb_lanczos3(&src, 60, 40).unwrap();
        assert_eq!(resized.dimensions(), (60, 40));

        let rotated = apply_exif_orientation(DynamicImage::ImageRgb8(src), 6);
        assert_eq!(rotated.width(), 80);
        assert_eq!(rotated.height(), 120);
    }

    #[test]
    fn studio_polish_adds_delicate_clarity_and_opens_shadows() {
        let cool_dark = RgbImage::from_pixel(100, 120, Rgb([110, 115, 125]));
        let p = compute_studio_polish_params(&cool_dark);
        assert!(p.sharpen > 0.10 && p.sharpen <= 0.22);
        assert!(p.shadows_lift > 0.12);
        assert!(p.temperature >= 0.0 && p.temperature <= 0.05);
    }

    #[test]
    fn progressive_upscale_reaches_8k_and_preserves_aspect() {
        let src = RgbImage::from_pixel(400, 300, Rgb([120, 150, 180]));
        let up4k = upscale_progressive_to_long_edge(&src, 3840).unwrap();
        assert_eq!(up4k.dimensions(), (3840, 2880));
        let finished = apply_print_finishing_pass(&up4k, 0.16, 0.36, false);
        assert_eq!(finished.dimensions(), (3840, 2880));
        // Smaller test verifying 8K exact math on 4:3 input without allocating giant debug buffer twice
        let up8k = upscale_progressive_to_long_edge(&src, 7680).unwrap();
        assert_eq!(up8k.dimensions(), (7680, 5760));
    }
}
