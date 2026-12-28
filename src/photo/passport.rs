use std::path::Path;

use anyhow::Context;
use image::{Rgb, RgbImage};
use serde::{Deserialize, Serialize};

use crate::photo::enhance;

pub const PHOTO_3X4_MM_W: f32 = 30.0;
pub const PHOTO_3X4_MM_H: f32 = 40.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PhotoBackground {
    #[default]
    White,
    Gray,
    Blue,
    Original,
}

impl PhotoBackground {
    pub fn from_str_lossy(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "gray" | "grey" | "cinza" => Self::Gray,
            "blue" | "azul" => Self::Blue,
            "original" | "manter" | "keep" => Self::Original,
            _ => Self::White,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::White => "white",
            Self::Gray => "gray",
            Self::Blue => "blue",
            Self::Original => "original",
        }
    }

    pub fn rgb(&self) -> Option<[u8; 3]> {
        match self {
            Self::White => Some([255, 255, 255]),
            Self::Gray => Some([241, 245, 249]),
            Self::Blue => Some([207, 226, 243]),
            Self::Original => None,
        }
    }

    pub fn label_pt(&self) -> &'static str {
        match self {
            Self::White => "branco puro uniforme (#FFFFFF)",
            Self::Gray => "cinza estúdio claro uniforme (#F1F5F9)",
            Self::Blue => "azul documento suave uniforme (#CFE2F3)",
            Self::Original => "fundo original preservado",
        }
    }
}

/// Normalized bounding box (`0.0..=1.0`).
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct HeadBox {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl HeadBox {
    pub fn clamp_valid(&self) -> Self {
        let w = self.w.clamp(0.10, 1.0);
        let h = self.h.clamp(0.12, 1.0);
        let x = self.x.clamp(0.0, 1.0 - w);
        let y = self.y.clamp(0.0, 1.0 - h);
        Self { x, y, w, h }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SheetPreset {
    Card10x15x6,
    Card10x15x8,
    A4x4,
    A4x8,
    A4x9,
    A4x12,
    A4x16,
    A4x36,
}

impl SheetPreset {
    pub fn from_str_lossy(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "10x15_6" | "card10x15x6" => Self::Card10x15x6,
            "10x15_8" | "card10x15x8" => Self::Card10x15x8,
            "a4_4" | "a4x4" => Self::A4x4,
            "a4_8" | "a4x8" => Self::A4x8,
            "a4_9" | "a4x9" => Self::A4x9,
            "a4_12" | "a4x12" => Self::A4x12,
            "a4_16" | "a4x16" => Self::A4x16,
            "a4_36" | "a4x36" => Self::A4x36,
            _ => Self::Card10x15x8,
        }
    }

    /// Returns `(page_w_mm, page_h_mm, cols, rows)`.
    pub fn layout(&self) -> (f32, f32, u32, u32) {
        match self {
            Self::Card10x15x6 => (150.0, 100.0, 3, 2),
            Self::Card10x15x8 => (150.0, 100.0, 4, 2),
            Self::A4x4 => (210.0, 297.0, 2, 2),
            Self::A4x8 => (210.0, 297.0, 4, 2),
            Self::A4x9 => (210.0, 297.0, 3, 3),
            Self::A4x12 => (210.0, 297.0, 4, 3),
            Self::A4x16 => (210.0, 297.0, 4, 4),
            Self::A4x36 => (210.0, 297.0, 6, 6),
        }
    }

    pub fn slot_count(&self) -> usize {
        let (_, _, c, r) = self.layout();
        (c * r) as usize
    }
}

pub fn passport_dimensions(dpi: u32) -> (u32, u32) {
    let d = if dpi >= 600 { 600.0 } else { 300.0 };
    let w = (PHOTO_3X4_MM_W / 25.4 * d).round() as u32;
    let h = (PHOTO_3X4_MM_H / 25.4 * d).round() as u32;
    (w, h)
}

/// Rotates an RGB image around its center by `deg` degrees (bilinear sampling, edge-replicated).
pub fn rotate_bilinear_clamped(src: &RgbImage, deg: f32) -> RgbImage {
    let deg = deg.clamp(-8.0, 8.0);
    if deg.abs() < 0.05 {
        return src.clone();
    }
    let (w, h) = src.dimensions();
    let rad = deg.to_radians();
    let cos = rad.cos();
    let sin = rad.sin();
    let cx = (w as f32 - 1.0) * 0.5;
    let cy = (h as f32 - 1.0) * 0.5;

    let mut dst = RgbImage::new(w, h);
    for y in 0..h {
        let dy = y as f32 - cy;
        for x in 0..w {
            let dx = x as f32 - cx;
            // Inverse rotation to sample from source
            let sx = (dx * cos + dy * sin + cx).clamp(0.0, (w - 1) as f32);
            let sy = (-dx * sin + dy * cos + cy).clamp(0.0, (h - 1) as f32);
            let x0 = sx.floor() as u32;
            let y0 = sy.floor() as u32;
            let x1 = (x0 + 1).min(w - 1);
            let y1 = (y0 + 1).min(h - 1);
            let fx = sx - x0 as f32;
            let fy = sy - y0 as f32;

            let p00 = src.get_pixel(x0, y0).0;
            let p10 = src.get_pixel(x1, y0).0;
            let p01 = src.get_pixel(x0, y1).0;
            let p11 = src.get_pixel(x1, y1).0;

            let mut out = [0u8; 3];
            for c in 0..3 {
                let top = p00[c] as f32 * (1.0 - fx) + p10[c] as f32 * fx;
                let bot = p01[c] as f32 * (1.0 - fx) + p11[c] as f32 * fx;
                out[c] = (top * (1.0 - fy) + bot * fy).round().clamp(0.0, 255.0) as u8;
            }
            dst.put_pixel(x, y, Rgb(out));
        }
    }
    dst
}

/// Computes pixel crop rectangle `(x, y, crop_w, crop_h)` in `3:4` aspect ratio.
/// Targets Brazilian biometric 3×4 framing: head height ~62–72% of frame + top margin ~10%.
pub fn compute_3x4_crop(
    img_w: u32,
    img_h: u32,
    head_box: Option<HeadBox>,
) -> (u32, u32, u32, u32) {
    let fw = img_w as f32;
    let fh = img_h as f32;
    let aspect = 0.75f32;

    if let Some(hb) = head_box {
        let b = hb.clamp_valid();
        let head_h_px = b.h * fh;
        // Aim for head occupying ~66% of the 3x4 frame height so shoulders fit nicely.
        let mut crop_h = (head_h_px / 0.66).clamp(fh * 0.28, fh);
        let mut crop_w = crop_h * aspect;
        if crop_w > fw {
            crop_w = fw;
            crop_h = crop_w / aspect;
        }
        let head_cx = (b.x + b.w * 0.5) * fw;
        let head_top = b.y * fh;
        let top_margin = crop_h * 0.11;

        let x = (head_cx - crop_w * 0.5).clamp(0.0, (fw - crop_w).max(0.0));
        let y = (head_top - top_margin).clamp(0.0, (fh - crop_h).max(0.0));
        return (
            x.round() as u32,
            y.round() as u32,
            (crop_w.round() as u32).max(1).min(img_w),
            (crop_h.round() as u32).max(1).min(img_h),
        );
    }

    // Fallback: upper-center 3:4 crop (ideal default for portraits).
    let (crop_w, crop_h) = if fw / fh > aspect {
        let ch = fh;
        let cw = (ch * aspect).round();
        (cw, ch)
    } else {
        let cw = fw;
        let ch = (cw / aspect).round();
        (cw, ch)
    };
    let x = ((fw - crop_w) * 0.5).max(0.0);
    let y = ((fh - crop_h) * 0.18).max(0.0);
    (
        x.round() as u32,
        y.round() as u32,
        (crop_w as u32).max(1).min(img_w),
        (crop_h as u32).max(1).min(img_h),
    )
}

/// Crops, straightens, resizes to exact 300/600 DPI 3×4 dimensions, and optionally
/// gently harmonizes already-uniform light backgrounds without risking hair/face artifacts.
pub fn render_3x4(
    src: &RgbImage,
    head_box: Option<HeadBox>,
    roll_deg: f32,
    dpi: u32,
    bg: PhotoBackground,
    safe_uniform_bg_hint: bool,
) -> anyhow::Result<RgbImage> {
    let leveled = rotate_bilinear_clamped(src, roll_deg);
    let (cx, cy, cw, ch) = compute_3x4_crop(leveled.width(), leveled.height(), head_box);
    let cropped = image::imageops::crop_imm(&leveled, cx, cy, cw, ch).to_image();
    let (tw, th) = passport_dimensions(dpi);
    let mut final_img = enhance::resize_rgb_lanczos3(&cropped, tw, th)?;

    if safe_uniform_bg_hint {
        if let Some(target_rgb) = bg.rgb() {
            harmonize_uniform_border_bg(&mut final_img, target_rgb);
        }
    }
    Ok(final_img)
}

/// Gently shifts pixels matching the top-corner background color toward `target_rgb`.
/// Only intended when the background is already uniform (e.g. light wall or AI studio output).
fn harmonize_uniform_border_bg(img: &mut RgbImage, target: [u8; 3]) {
    let (w, h) = img.dimensions();
    if w < 16 || h < 16 {
        return;
    }
    let sample_coords = [
        (4, 4),
        (w - 5, 4),
        (4, 24.min(h - 1)),
        (w - 5, 24.min(h - 1)),
    ];
    let mut avg = [0.0f32; 3];
    for &(sx, sy) in &sample_coords {
        let p = img.get_pixel(sx, sy).0;
        for c in 0..3 {
            avg[c] += p[c] as f32 / sample_coords.len() as f32;
        }
    }
    // Only apply if corner samples agree closely (confirms uniform bg).
    for &(sx, sy) in &sample_coords {
        let p = img.get_pixel(sx, sy).0;
        let diff = (p[0] as f32 - avg[0]).abs()
            + (p[1] as f32 - avg[1]).abs()
            + (p[2] as f32 - avg[2]).abs();
        if diff > 45.0 {
            return;
        }
    }
    // Keep strictly outside central face zone.
    for y in 0..h {
        let ny = y as f32 / h as f32;
        for x in 0..w {
            let nx = x as f32 / w as f32;
            let in_face = nx > 0.23 && nx < 0.77 && ny > 0.12 && ny < 0.88;
            if in_face {
                continue;
            }
            let p = img.get_pixel(x, y).0;
            let d = (p[0] as f32 - avg[0]).powi(2)
                + (p[1] as f32 - avg[1]).powi(2)
                + (p[2] as f32 - avg[2]).powi(2);
            if d < 32.0 * 32.0 {
                let alpha = (1.0 - d.sqrt() / 32.0).clamp(0.0, 1.0) * 0.85;
                let out = [
                    (p[0] as f32 + (target[0] as f32 - p[0] as f32) * alpha)
                        .round()
                        .clamp(0.0, 255.0) as u8,
                    (p[1] as f32 + (target[1] as f32 - p[1] as f32) * alpha)
                        .round()
                        .clamp(0.0, 255.0) as u8,
                    (p[2] as f32 + (target[2] as f32 - p[2] as f32) * alpha)
                        .round()
                        .clamp(0.0, 255.0) as u8,
                ];
                img.put_pixel(x, y, Rgb(out));
            }
        }
    }
}

/// Renders a 3×4 image directly if the source (e.g. AI studio output) is already
/// framed close to 3:4 aspect ratio; otherwise crops/straightens normally.
/// Leaves the studio background completely untouched (no mask, no cutoff line on shirts).
pub fn render_3x4_auto_fit(
    src: &RgbImage,
    dpi: u32,
    _bg: PhotoBackground,
) -> anyhow::Result<RgbImage> {
    let (w, h) = src.dimensions();
    let ratio = w as f32 / (h.max(1) as f32);
    let (tw, th) = passport_dimensions(dpi);
    if (0.68..=0.82).contains(&ratio) {
        enhance::resize_rgb_lanczos3(src, tw, th)
    } else {
        let (cx, cy, cw, ch) = compute_3x4_crop(w, h, None);
        let cropped = image::imageops::crop_imm(src, cx, cy, cw, ch).to_image();
        enhance::resize_rgb_lanczos3(&cropped, tw, th)
    }
}

/// Composes an A4 portrait print sheet (`210 × 297 mm`) placing up to **6 photos 3×4 side-by-side**
/// across the top horizontal row (matching classic Lan House Word print layout), wrapping into
/// additional rows below when `total_slots > 6`.
pub fn build_a4_top_row_sheet(
    images: &[RgbImage],
    total_slots: usize,
    gap_mm: f32,
    dpi: u32,
    cut_lines: bool,
) -> anyhow::Result<RgbImage> {
    anyhow::ensure!(!images.is_empty(), "Nenhuma foto 3x4 selecionada para impressão.");
    let sheet_dpi = if dpi >= 600 { 600 } else { 300 };
    let px_per_mm = sheet_dpi as f32 / 25.4;

    let page_w_mm = 210.0f32;
    let page_h_mm = 297.0f32;
    let cols = 6u32;
    let gap_mm = gap_mm.clamp(0.0, 4.0);
    let count = total_slots.clamp(1, 36);

    let canvas_w = (page_w_mm * px_per_mm).round() as u32;
    let canvas_h = (page_h_mm * px_per_mm).round() as u32;
    let cell_w = (PHOTO_3X4_MM_W * px_per_mm).round() as u32;
    let cell_h = (PHOTO_3X4_MM_H * px_per_mm).round() as u32;
    let gap_px = (gap_mm * px_per_mm).round() as u32;

    // 6 × 30 mm = 180 mm centered inside 210 mm A4 width (15 mm left/right margins when gap=0).
    let full_row_w = cols * cell_w + (cols - 1) * gap_px;
    let start_x = canvas_w.saturating_sub(full_row_w) / 2;
    let start_y = (10.0 * px_per_mm).round() as u32;

    let mut canvas = RgbImage::from_pixel(canvas_w, canvas_h, Rgb([255, 255, 255]));
    let resized_pool: Vec<RgbImage> = images
        .iter()
        .map(|im| enhance::resize_rgb_lanczos3(im, cell_w, cell_h))
        .collect::<anyhow::Result<Vec<_>>>()?;

    let line_color = Rgb([208, 214, 224]);

    for idx in 0..count {
        let r = (idx as u32) / cols;
        let c = (idx as u32) % cols;
        let x0 = start_x + c * (cell_w + gap_px);
        let y0 = start_y + r * (cell_h + gap_px);
        if y0 + cell_h > canvas_h {
            break;
        }
        let photo = &resized_pool[idx % resized_pool.len()];
        for py in 0..cell_h {
            for px in 0..cell_w {
                if x0 + px < canvas_w && y0 + py < canvas_h {
                    canvas.put_pixel(x0 + px, y0 + py, *photo.get_pixel(px, py));
                }
            }
        }
        if cut_lines {
            draw_rect_border(&mut canvas, x0, y0, cell_w, cell_h, line_color);
        }
    }

    Ok(canvas)
}

/// Composes a print sheet (10×15 cm or A4) at exact 300 DPI with subtle cutting guides.
/// Accepts 1 or more 3×4 images; cycles them if `fill_sheet` is true.
pub fn build_print_sheet(
    images: &[RgbImage],
    preset: SheetPreset,
    dpi: u32,
    fill_sheet: bool,
    cut_lines: bool,
) -> anyhow::Result<RgbImage> {
    anyhow::ensure!(!images.is_empty(), "Nenhuma foto 3x4 selecionada para a folha.");
    let sheet_dpi = if dpi >= 600 { 600 } else { 300 };
    let (page_w_mm, page_h_mm, cols, rows) = preset.layout();
    let px_per_mm = sheet_dpi as f32 / 25.4;

    let canvas_w = (page_w_mm * px_per_mm).round() as u32;
    let canvas_h = (page_h_mm * px_per_mm).round() as u32;
    let cell_w = (PHOTO_3X4_MM_W * px_per_mm).round() as u32;
    let cell_h = (PHOTO_3X4_MM_H * px_per_mm).round() as u32;
    let gap = (2.5 * px_per_mm).round() as u32;

    let grid_w = cols * cell_w + (cols - 1) * gap;
    let grid_h = rows * cell_h + (rows - 1) * gap;
    let start_x = canvas_w.saturating_sub(grid_w) / 2;
    let start_y = canvas_h.saturating_sub(grid_h) / 2;

    let mut canvas = RgbImage::from_pixel(canvas_w, canvas_h, Rgb([255, 255, 255]));
    let total_slots = (cols * rows) as usize;
    let count = if fill_sheet {
        total_slots
    } else {
        images.len().min(total_slots)
    };

    // Resize unique inputs once for maximum speed
    let resized_pool: Vec<RgbImage> = images
        .iter()
        .map(|im| enhance::resize_rgb_lanczos3(im, cell_w, cell_h))
        .collect::<anyhow::Result<Vec<_>>>()?;

    let line_color = Rgb([190, 200, 214]);

    for idx in 0..count {
        let r = (idx as u32) / cols;
        let c = (idx as u32) % cols;
        let x0 = start_x + c * (cell_w + gap);
        let y0 = start_y + r * (cell_h + gap);
        let photo = &resized_pool[idx % resized_pool.len()];

        for py in 0..cell_h {
            if y0 + py >= canvas_h {
                break;
            }
            for px in 0..cell_w {
                if x0 + px >= canvas_w {
                    break;
                }
                canvas.put_pixel(x0 + px, y0 + py, *photo.get_pixel(px, py));
            }
        }

        if cut_lines {
            draw_rect_border(&mut canvas, x0, y0, cell_w, cell_h, line_color);
        }
    }

    Ok(canvas)
}

fn draw_rect_border(img: &mut RgbImage, x0: u32, y0: u32, w: u32, h: u32, color: Rgb<u8>) {
    let iw = img.width();
    let ih = img.height();
    let x1 = (x0 + w).min(iw - 1);
    let y1 = (y0 + h).min(ih - 1);
    for x in x0..=x1 {
        img.put_pixel(x, y0.min(ih - 1), color);
        img.put_pixel(x, y1, color);
    }
    for y in y0..=y1 {
        img.put_pixel(x0.min(iw - 1), y, color);
        img.put_pixel(x1, y, color);
    }
}

/// Writes a minimal valid single-page PDF embedding a JPEG stream at exact physical mm size.
/// Zero external PDF crate dependencies.
pub fn write_single_jpeg_pdf(
    jpeg_bytes: &[u8],
    img_w: u32,
    img_h: u32,
    page_w_mm: f32,
    page_h_mm: f32,
    out_path: &Path,
) -> anyhow::Result<()> {
    let page_w_pt = page_w_mm * 72.0 / 25.4;
    let page_h_pt = page_h_mm * 72.0 / 25.4;

    let mut pdf = Vec::with_capacity(jpeg_bytes.len() + 1024);
    pdf.extend_from_slice(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n");

    let mut offsets = Vec::with_capacity(6);
    offsets.push(0usize);

    // 1: Catalog
    offsets.push(pdf.len());
    pdf.extend_from_slice(b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n");

    // 2: Pages
    offsets.push(pdf.len());
    pdf.extend_from_slice(b"2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n");

    // 3: Page
    offsets.push(pdf.len());
    pdf.extend_from_slice(
        format!(
            "3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {page_w_pt:.2} {page_h_pt:.2}] /Resources << /XObject << /Im0 4 0 R >> >> /Contents 5 0 R >>\nendobj\n"
        )
        .as_bytes(),
    );

    // 4: Image XObject (DCTDecode JPEG)
    offsets.push(pdf.len());
    pdf.extend_from_slice(
        format!(
            "4 0 obj\n<< /Type /XObject /Subtype /Image /Width {img_w} /Height {img_h} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode /Length {} >>\nstream\n",
            jpeg_bytes.len()
        )
        .as_bytes(),
    );
    pdf.extend_from_slice(jpeg_bytes);
    pdf.extend_from_slice(b"\nendstream\nendobj\n");

    // 5: Content stream
    let content = format!("q\n{page_w_pt:.2} 0 0 {page_h_pt:.2} 0 0 cm\n/Im0 Do\nQ\n");
    offsets.push(pdf.len());
    pdf.extend_from_slice(
        format!(
            "5 0 obj\n<< /Length {} >>\nstream\n{content}endstream\nendobj\n",
            content.len()
        )
        .as_bytes(),
    );

    // xref
    let xref_pos = pdf.len();
    pdf.extend_from_slice(format!("xref\n0 {}\n", offsets.len()).as_bytes());
    pdf.extend_from_slice(b"0000000000 65535 f \n");
    for off in &offsets[1..] {
        pdf.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    pdf.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref_pos}\n%%EOF\n",
            offsets.len()
        )
        .as_bytes(),
    );

    if let Some(parent) = out_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(out_path, pdf)
        .with_context(|| format!("Falha ao salvar PDF {}", out_path.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passport_dimensions_match_brazilian_standard() {
        assert_eq!(passport_dimensions(300), (354, 472));
        assert_eq!(passport_dimensions(600), (709, 945));
    }

    #[test]
    fn print_sheet_10x15_and_pdf_export_valid() {
        let p1 = RgbImage::from_pixel(354, 472, Rgb([210, 180, 160]));
        let p2 = RgbImage::from_pixel(354, 472, Rgb([180, 200, 220]));
        let sheet = build_print_sheet(&[p1, p2], SheetPreset::Card10x15x8, 300, true, true).unwrap();
        assert_eq!(sheet.dimensions(), (1772, 1181));

        let jpg = enhance::encode_jpeg_with_dpi(&sheet, 92, 300).unwrap();
        let out_pdf = std::env::temp_dir().join(format!("lanapp_sheet_test_{}.pdf", uuid::Uuid::new_v4().simple()));
        write_single_jpeg_pdf(&jpg, sheet.width(), sheet.height(), 150.0, 100.0, &out_pdf).unwrap();
        let pdf_bytes = std::fs::read(&out_pdf).unwrap();
        assert!(pdf_bytes.starts_with(b"%PDF-1.4"));
        assert!(pdf_bytes.ends_with(b"%%EOF\n"));
        let _ = std::fs::remove_file(&out_pdf);
    }

    #[test]
    fn crop_stays_within_bounds_and_keeps_3_4_aspect() {
        let (x, y, w, h) = compute_3x4_crop(
            1200,
            900,
            Some(HeadBox {
                x: 0.35,
                y: 0.12,
                w: 0.25,
                h: 0.45,
            }),
        );
        assert!(x + w <= 1200);
        assert!(y + h <= 900);
        let ratio = w as f32 / h as f32;
        assert!((ratio - 0.75).abs() < 0.02);
    }

    #[test]
    fn a4_top_row_sheet_matches_6_across_a4_portrait() {
        let p = RgbImage::from_pixel(354, 472, Rgb([210, 180, 160]));
        let sheet = build_a4_top_row_sheet(&[p], 6, 0.0, 300, true).unwrap();
        assert_eq!(sheet.dimensions(), (2480, 3508));
        // Top margin area must remain pure white, and bottom area below row 1 must remain white
        assert_eq!(sheet.get_pixel(1240, 20).0, [255, 255, 255]);
        assert_eq!(sheet.get_pixel(1240, 1500).0, [255, 255, 255]);
        // Center of row 1 (photo slot) must contain the photo color (not white)
        assert_ne!(sheet.get_pixel(1240, 300).0, [255, 255, 255]);
    }

    #[test]
    fn render_3x4_auto_fit_leaves_no_rectangular_border_stain() {
        // Uniform near-white studio background (#F7F7F7) with a darker centered subject circle
        let mut src = RgbImage::from_pixel(354, 472, Rgb([247, 247, 247]));
        for y in 160..320 {
            for x in 120..234 {
                src.put_pixel(x, y, Rgb([195, 145, 115]));
            }
        }
        let out = render_3x4_auto_fit(&src, 300, PhotoBackground::White).unwrap();
        // Inside and outside the old 0.23..0.77 box above the head must match identically (no stain!)
        assert_eq!(out.get_pixel(50, 90).0, out.get_pixel(120, 90).0);
        // Skin tone in center must remain untouched
        assert_eq!(out.get_pixel(177, 240).0, [195, 145, 115]);
    }
}
