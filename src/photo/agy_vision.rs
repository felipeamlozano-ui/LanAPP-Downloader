use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::process::Command;
use tokio::sync::Semaphore;
use tracing::{info, warn};

use crate::config::EnvConfig;
use crate::downloader::{configure_cmd_flags, find_agy_bin};
use crate::photo::enhance::{self, EnhanceParams};
use crate::photo::passport::{HeadBox, PhotoBackground};
use crate::photo::skills;

static AGY_PHOTO_SEM: OnceLock<Arc<Semaphore>> = OnceLock::new();

fn photo_semaphore() -> &'static Arc<Semaphore> {
    AGY_PHOTO_SEM.get_or_init(|| Arc::new(Semaphore::new(2)))
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AgyPhotoCapabilities {
    pub cli_found: bool,
    pub cli_path: Option<String>,
    pub skills_ready: bool,
    pub vision_json_ok: bool,
    pub image_gen_ok: bool,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PhotoAnalysis {
    #[serde(default)]
    pub head_box: Option<HeadBox>,
    #[serde(default)]
    pub eye_line_y: Option<f32>,
    #[serde(default)]
    pub roll_deg: f32,
    #[serde(default)]
    pub is_document: bool,
    #[serde(default)]
    pub exposure_ev: f32,
    #[serde(default)]
    pub shadows_lift: f32,
    #[serde(default)]
    pub highlights_recover: f32,
    #[serde(default)]
    pub contrast: f32,
    #[serde(default)]
    pub temperature: f32,
    #[serde(default)]
    pub tint: f32,
    #[serde(default)]
    pub saturation: f32,
    #[serde(default)]
    pub denoise: f32,
    #[serde(default)]
    pub sharpen: f32,
    #[serde(default)]
    pub background_uniform: bool,
    #[serde(default)]
    pub needs_generative_bg: bool,
    #[serde(default)]
    pub warnings: Vec<String>,
}

impl PhotoAnalysis {
    pub fn clamp_safe(&mut self) {
        self.head_box = self.head_box.map(|b| b.clamp_valid());
        self.eye_line_y = self.eye_line_y.map(|y| y.clamp(0.05, 0.95));
        self.roll_deg = self.roll_deg.clamp(-8.0, 8.0);
        self.exposure_ev = self.exposure_ev.clamp(-1.0, 1.0);
        self.shadows_lift = self.shadows_lift.clamp(0.0, 0.70);
        self.highlights_recover = self.highlights_recover.clamp(0.0, 0.65);
        self.contrast = self.contrast.clamp(-0.15, 0.30);
        self.temperature = self.temperature.clamp(-0.35, 0.35);
        self.tint = self.tint.clamp(-0.25, 0.25);
        self.saturation = self.saturation.clamp(-0.30, 0.25);
        self.denoise = self.denoise.clamp(0.0, 0.70);
        self.sharpen = self.sharpen.clamp(0.0, 0.75);
    }

    pub fn to_enhance_params(&self) -> EnhanceParams {
        let mut p = EnhanceParams {
            exposure_ev: self.exposure_ev,
            shadows_lift: self.shadows_lift,
            highlights_recover: self.highlights_recover,
            contrast: self.contrast,
            temperature: self.temperature,
            tint: self.tint,
            saturation: self.saturation,
            denoise: self.denoise,
            sharpen: self.sharpen,
            auto_wb_strength: if self.is_document { 0.45 } else { 0.18 },
            is_document: self.is_document,
        };
        p.clamp_safe();
        p
    }
}

/// Extracts `structured_output` (preferred) or parses `response` JSON from `agy --output-format json`.
pub fn parse_analysis_envelope(stdout: &str) -> Option<PhotoAnalysis> {
    let trimmed = stdout.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
        if let Some(so) = val.get("structured_output") {
            if let Ok(mut parsed) = serde_json::from_value::<PhotoAnalysis>(so.clone()) {
                parsed.clamp_safe();
                return Some(parsed);
            }
        }
        if let Some(resp) = val.get("response").and_then(|r| r.as_str()) {
            if let Some(mut parsed) = parse_analysis_json_text(resp) {
                parsed.clamp_safe();
                return Some(parsed);
            }
        }
        if let Ok(mut parsed) = serde_json::from_value::<PhotoAnalysis>(val) {
            parsed.clamp_safe();
            return Some(parsed);
        }
    }
    parse_analysis_json_text(trimmed).map(|mut p| {
        p.clamp_safe();
        p
    })
}

fn parse_analysis_json_text(text: &str) -> Option<PhotoAnalysis> {
    if let Ok(p) = serde_json::from_str::<PhotoAnalysis>(text.trim()) {
        return Some(p);
    }
    let start = text.find('{')?;
    let end = text.rfind('}')?;
    if end <= start {
        return None;
    }
    serde_json::from_str::<PhotoAnalysis>(&text[start..=end]).ok()
}

/// Fast non-AI check + skills materialization (instant, safe at startup).
pub fn check_static_capabilities(env: &EnvConfig, base_dir: &Path) -> AgyPhotoCapabilities {
    let skills_ok = skills::ensure_studio_skills(base_dir).is_ok() && skills::skills_are_ready(base_dir);
    match find_agy_bin(env) {
        Some(bin) => AgyPhotoCapabilities {
            cli_found: true,
            cli_path: Some(bin.to_string_lossy().into_owned()),
            skills_ready: skills_ok,
            vision_json_ok: true, // optimistic until live probe runs
            image_gen_ok: true,
            detail: format!("agy pronto ({})", bin.display()),
        },
        None => AgyPhotoCapabilities {
            cli_found: false,
            cli_path: None,
            skills_ready: skills_ok,
            vision_json_ok: false,
            image_gen_ok: false,
            detail: "agy não encontrado — modo Rápido Local (Rust) disponível.".to_string(),
        },
    }
}

/// Calls `agy -p` with our materialized skill and structured JSON schema to analyze lighting,
/// white balance, framing (`head_box`), and background quality without altering pixels.
pub async fn analyze_image_with_agy(
    env: &EnvConfig,
    model_override: Option<&str>,
    base_dir: &Path,
    src_path: &Path,
    is_passport_3x4: bool,
    cancel: &AtomicBool,
) -> Option<PhotoAnalysis> {
    let agy_bin = find_agy_bin(env)?;
    let studio_dir = skills::ensure_studio_skills(base_dir).ok()?;
    let schema_path = skills::analysis_schema_path(base_dir);

    let _permit = photo_semaphore().acquire().await.ok()?;
    if cancel.load(Ordering::Relaxed) {
        return None;
    }

    // Create a lightweight probe JPEG (max 1024px) under _temp/photo_probe/ to reduce latency & tokens
    let probe_dir = base_dir
        .join("_temp")
        .join("photo_probe")
        .join(uuid::Uuid::new_v4().simple().to_string());
    let _ = std::fs::create_dir_all(&probe_dir);
    let probe_img_path = probe_dir.join("input.jpg");

    let src_owned = src_path.to_path_buf();
    let probe_out = probe_img_path.clone();
    let prep_ok = tokio::task::spawn_blocking(move || -> anyhow::Result<()> {
        let dyn_img = enhance::load_oriented_image(&src_owned)?;
        let rgb = dyn_img.to_rgb8();
        let small = enhance::downscale_max_edge(&rgb, 1024)?;
        let bytes = enhance::encode_jpeg_with_dpi(&small, 85, 72)?;
        std::fs::write(&probe_out, bytes)?;
        Ok(())
    })
    .await
    .ok()
    .and_then(Result::ok)
    .is_some();

    if !prep_ok {
        let _ = std::fs::remove_dir_all(&probe_dir);
        return None;
    }

    let skill_name = if is_passport_3x4 {
        skills::SKILL_3X4_NAME
    } else {
        skills::SKILL_ENHANCE_NAME
    };

    let prompt = if is_passport_3x4 {
        format!(
            "Siga rigorosamente a skill `{skill_name}`. Use read_file para inspecionar `{}` \
             e retorne SOMENTE o JSON estruturado conforme o schema com os parâmetros ideais de ajuste \
             (mantendo 100% da fidelidade facial, textura natural e expressão original).",
            probe_img_path.to_string_lossy()
        )
    } else {
        format!(
            "Siga rigorosamente a skill `{skill_name}`. Use read_file para inspecionar `{}` \
             com foco em CORREÇÃO DE ILUMINAÇÃO, SOMBRAS DURAS, CONTRALUZ, BALANÇO DE BRANCO e \
             VIBRAÇÃO DE CORES para impressão profissional vibrante e nítida em 8K. \
             Retorne SOMENTE o JSON estruturado conforme o schema (se for foto escura ou contraluz, \
             aumente `shadows_lift` e `exposure_ev` com segurança sem estourar áreas claras; \
             se for documento/texto, marque `is_document: true`).",
            probe_img_path.to_string_lossy()
        )
    };

    let mut cmd = Command::new(&agy_bin);
    cmd.args([
        "--add-dir",
        &studio_dir.to_string_lossy(),
        "--add-dir",
        &probe_dir.to_string_lossy(),
        "--dangerously-skip-permissions",
        "--effort",
        "low",
        "--output-format",
        "json",
        "--json-schema",
        &schema_path.to_string_lossy(),
        "--print-timeout",
        "45s",
        "-p",
        &prompt,
    ]);
    let chosen_model = model_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or(env.agy_model.as_deref());
    if let Some(model) = chosen_model {
        cmd.args(["--model", model]);
    }
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    configure_cmd_flags(&mut cmd);

    let child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            warn!("[Foto IA: agy] Falha ao iniciar '{}': {e}", agy_bin.display());
            let _ = std::fs::remove_dir_all(&probe_dir);
            return None;
        }
    };

    let res = run_child_with_cancel(child, cancel, Duration::from_secs(60)).await;
    let _ = std::fs::remove_dir_all(&probe_dir);

    match res {
        Some(stdout) => {
            let parsed = parse_analysis_envelope(&stdout);
            if parsed.is_some() {
                info!("[Foto IA: agy] Análise concluída com skill {skill_name}.");
            } else {
                warn!("[Foto IA: agy] Não foi possível interpretar JSON de análise.");
            }
            parsed
        }
        None => None,
    }
}

/// Invokes `agy -p` requesting the `image-generator` subagent to perform strict
/// identity-preserving studio editing (e.g. uniform 3×4 background + studio lighting).
pub async fn generate_studio_image_with_agy(
    env: &EnvConfig,
    model_override: Option<&str>,
    base_dir: &Path,
    src_path: &Path,
    dest_png_path: &Path,
    is_passport_3x4: bool,
    bg: PhotoBackground,
    clothing: &str,
    cancel: &AtomicBool,
) -> anyhow::Result<PathBuf> {
    let agy_bin = find_agy_bin(env)
        .ok_or_else(|| anyhow::anyhow!("Antigravity CLI (agy) não encontrado."))?;
    let studio_dir = skills::ensure_studio_skills(base_dir)?;
    let schema_path = skills::gen_result_schema_path(base_dir);

    let _permit = photo_semaphore()
        .acquire()
        .await
        .map_err(|_| anyhow::anyhow!("Semáforo agy encerrado."))?;
    if cancel.load(Ordering::Relaxed) {
        anyhow::bail!("Cancelado pelo usuário.");
    }

    let work_dir = base_dir
        .join("_temp")
        .join("photo_probe")
        .join(format!("gen_{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&work_dir)?;
    let input_copy = work_dir.join("input.jpg");
    let generated_out = work_dir.join("output.png");
    let _ = &generated_out;

    let src_owned = src_path.to_path_buf();
    let in_copy_owned = input_copy.clone();
    tokio::task::spawn_blocking(move || -> anyhow::Result<()> {
        let dyn_img = enhance::load_oriented_image(&src_owned)?;
        let rgb = enhance::downscale_max_edge(&dyn_img.to_rgb8(), 1024)?;
        let bytes = enhance::encode_jpeg_with_dpi(&rgb, 90, 300)?;
        std::fs::write(&in_copy_owned, bytes)?;
        Ok(())
    })
    .await??;

    // Fast, single-shot prompt: skip reading extra files & skip JSON schema round-trip.
    // Ask agy to return the exact absolute path of the generated image directly so we save
    // multiple LLM tool turns (dramatically faster than 100s!).
    let prompt = if is_passport_3x4 {
        let bg_en = match bg {
            PhotoBackground::White => "pure solid bright snow-white studio backdrop (#FFFFFF) — truly crisp pure white, NOT off-white or light gray",
            PhotoBackground::Gray => "pure solid light neutral studio gray backdrop (#EAEFF5)",
            PhotoBackground::Blue => "pure solid soft document light blue backdrop (#CFE2F3)",
            PhotoBackground::Original => "the original background neatly cleaned up",
        };
        let clothing_en = match clothing.trim().to_ascii_lowercase().as_str() {
            "white_tshirt" | "branca_lisa" => "wearing a clean plain crisp neutral-white cotton crew-neck collar visible only at the bottom edge (NO logos, NO text, smooth soft fabric)",
            "shirt" | "social" => "wearing a clean plain collared button-up dress shirt (only the neat collar and top of shoulders visible at the bottom edge)",
            "blazer" => "wearing a neat dark navy/charcoal blazer over a crisp plain white collared shirt (only collar, lapels top and top of shoulders visible)",
            _ => "keeping the person's exact original collar/top shirt rendered in clean crisp neutral white balance (no bluish or gray cast)",
        };
        // IMPORTANT: Avoid embedded double quotes (`"`) inside `-p` on Windows so CreateProcess
        // never splits or truncates the prompt string.
        format!(
            "FAST SINGLE-STEP TASK (DO NOT read other files, DO NOT run extra commands). \
             Immediately call the image-generator subagent to EDIT {} into a crisp Brazilian 3x4 close-up ID studio portrait. \
             Brief for image-generator: Transform this photo into a crystal-clear, ultra-sharp high-key DSLR studio 3x4 close-up ID photo (85mm f/8 portrait lens, RAW color accuracy). \
             EXACT CLOSE-UP 3x4 FRAMING (CRITICAL): Tight head-and-collar portrait filling the 3:4 vertical frame! Top of hair only 4-6% below the top border. Face and hair fill 74-78% of frame height and 60-68% of frame width. Eyes perfectly level at 42-48% from top. Chin at 80-83% from top. Show ONLY the neck, clean collar, and very top edge of the shoulders in the bottom 17-20% (DO NOT show the full chest, stomach, or lower shirt logos!). \
             IDENTITY LOCK: Keep 100% of the exact same person — identical face shape, eyes, irises, gaze, eyebrows, nose, lips, ears, moles/marks, exact hairstyle and curls, age, and EXACT original facial expression. Do NOT reshape, beautify, or alter any facial feature. \
             HIGH-KEY STUDIO LIGHTING & CLARITY: Bright, even, shadowless frontal beauty/clamshell studio lighting with large softboxes and chin reflector. Open clean luminosity across cheeks, forehead, under eyes, and neck. True-to-life clean warm-neutral skin tones (never muddy, gray, greenish, or overly yellow). Razor-sharp micro-detail in eyelashes, eyebrows, hair curls, natural skin pores, and crisp lip lines (NO blurry look, NO plastic skin smoothing, NO dark cutout outline, NO halo). Clear bright eyes with crisp catchlights. \
             BACKGROUND: Completely replace the original background with a {bg_en}, seamlessly feathered around every single hair strand. \
             CLOTHING: {clothing_en}. \
             When image-generator finishes, reply ONLY with the exact absolute file path of the saved image.",
            input_copy.to_string_lossy()
        )
    } else {
        format!(
            "FAST SINGLE-STEP TASK (DO NOT read other files, DO NOT run extra commands). \
             Immediately call the image-generator subagent to ENHANCE {} for vibrant, razor-sharp 8K printing. \
             Brief for image-generator: Professional photographic lighting and shadow restoration of this exact image for vibrant, crisp large-format print. \
             1. Fix harsh shadows, dark/underexposed subjects, backlit faces, uneven indoor lighting, and blown highlights — create balanced, luminous, natural light across the entire photo. \
             2. Neutralize any yellow, green, or blue color cast for true-to-life clean white balance and vivid, vibrant yet natural colors ideal for glossy photo paper printing. \
             3. Clean up digital noise while keeping crisp natural texture and razor-sharp detail (eyes, hair, fabrics, text). \
             4. STRICT PRESERVATION: Keep 100% identical faces, expressions, skin identity, texts, logos, numbers, objects, and exact framing/composition. Do NOT add, remove, reshape, or invent anything. No HDR halos, no plastic skin. \
             When image-generator finishes, reply ONLY with the exact absolute file path of the saved image.",
            input_copy.to_string_lossy()
        )
    };

    let _ = schema_path; // Kept for analysis mode; generation mode skips schema validation overhead.
    let mut cmd = Command::new(&agy_bin);
    cmd.args([
        "--add-dir",
        &studio_dir.to_string_lossy(),
        "--add-dir",
        &work_dir.to_string_lossy(),
        "--dangerously-skip-permissions",
        "--effort",
        "low",
        "--output-format",
        "json",
        "--print-timeout",
        "90s",
        "-p",
        &prompt,
    ]);
    let chosen_model = model_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or(env.agy_model.as_deref());
    if let Some(model) = chosen_model {
        cmd.args(["--model", model]);
    }
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    configure_cmd_flags(&mut cmd);

    let child = cmd.spawn()?;
    let stdout = run_child_with_cancel(child, cancel, Duration::from_secs(125)).await;

    // Locate the saved output file (exact path, structured_output.saved_path, or path mentioned in response)
    let mut candidate = generated_out.clone();
    // Also inspect `stdout` directly in case `response` is wrapped inside a non-standard envelope
    // or contains a raw Windows path with spaces (e.g. C:\Users\Lan House\...).
    if !candidate.is_file() {
        if let Some(ref s) = stdout {
            if let Ok(val) = serde_json::from_str::<Value>(s.trim()) {
                let reported = val
                    .get("structured_output")
                    .and_then(|o| o.get("saved_path"))
                    .and_then(|p| p.as_str())
                    .or_else(|| val.get("saved_path").and_then(|p| p.as_str()));
                if let Some(rp) = reported {
                    let p = PathBuf::from(rp.trim().replace("%20", " "));
                    if p.is_file() && p != input_copy {
                        candidate = p;
                    }
                }
                if !candidate.is_file() {
                    if let Some(resp) = val.get("response").and_then(|r| r.as_str()) {
                        if let Some(found) = extract_existing_image_path(resp, &input_copy) {
                            candidate = found;
                        }
                    }
                }
            }
            if !candidate.is_file() {
                if let Some(found) = extract_existing_image_path(s, &input_copy) {
                    candidate = found;
                }
            }
        }
    }

    if !candidate.is_file() {
        // Fallback: check if any new image file (other than input.jpg) appeared in work_dir
        if let Ok(entries) = std::fs::read_dir(&work_dir) {
            for e in entries.flatten() {
                let p = e.path();
                if p.is_file() && p != input_copy {
                    if let Some(ext) = p.extension().and_then(|x| x.to_str()) {
                        if matches!(ext.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg" | "webp") {
                            candidate = p;
                            break;
                        }
                    }
                }
            }
        }
    }

    // Fallback 3: scan ~/.gemini/antigravity-cli/brain/<conversation_id>/ (where agy CLI stores
    // image-generator outputs directly) for the newest image file!
    if !candidate.is_file() {
        if let Some(ref s) = stdout {
            if let Ok(val) = serde_json::from_str::<Value>(s.trim()) {
                if let Some(cid) = val.get("conversation_id").and_then(|v| v.as_str()) {
                    if let Some(found) = find_newest_image_in_agy_brain(cid) {
                        candidate = found;
                    }
                }
            }
        }
    }

    if !candidate.is_file() {
        let preview: String = stdout
            .as_deref()
            .unwrap_or("")
            .chars()
            .take(300)
            .collect();
        warn!("[Foto IA: agy] Arquivo gerado não localizado. Saída: {preview}");
        let _ = std::fs::remove_dir_all(&work_dir);
        anyhow::bail!("O agy não gerou o arquivo de imagem esperado.");
    }

    if let Some(parent) = dest_png_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::copy(&candidate, dest_png_path)?;
    let _ = std::fs::remove_dir_all(&work_dir);
    Ok(dest_png_path.to_path_buf())
}

fn find_newest_image_in_agy_brain(conversation_id: &str) -> Option<PathBuf> {
    let cid = conversation_id.trim();
    if cid.is_empty() || !cid.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return None;
    }
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)?;
    let brain_dirs = [
        home.join(".gemini").join("antigravity-cli").join("brain").join(cid),
        home.join(".gemini").join("antigravity").join("brain").join(cid),
    ];
    let mut best: Option<(std::time::SystemTime, PathBuf)> = None;
    for dir in brain_dirs {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in entries.flatten() {
            let p = e.path();
            if !p.is_file() {
                continue;
            }
            let is_img = p
                .extension()
                .and_then(|x| x.to_str())
                .map(|s| matches!(s.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg" | "webp"))
                .unwrap_or(false);
            if !is_img {
                continue;
            }
            if let Ok(mtime) = e.metadata().and_then(|m| m.modified()) {
                if best.as_ref().map(|(t, _)| mtime > *t).unwrap_or(true) {
                    best = Some((mtime, p));
                }
            }
        }
    }
    best.map(|(_, p)| p)
}

fn extract_existing_image_path(text: &str, exclude: &Path) -> Option<PathBuf> {
    // Allow spaces inside Windows/Unix paths (e.g. "C:\Users\Lan House\.gemini\...\img.png")
    // while stopping at quotes, angle brackets, backticks, or newlines.
    let normalized = text.replace("\\\\", "\\");
    let re = regex::Regex::new(
        r#"(?i)(?:file:///)?([a-zA-Z]:[\\/][^"'`<>\r\n|*?]+?\.(?:png|jpe?g|webp)|/[^"'`<>\r\n|*?]+?\.(?:png|jpe?g|webp))"#,
    )
    .ok()?;
    // Check every matching image path and prefer the LAST existing file that isn't input_copy
    // (because prompts/logs often echo the input path first and the output path last).
    let mut found: Option<PathBuf> = None;
    for cap in re.captures_iter(&normalized) {
        if let Some(m) = cap.get(1) {
            let raw = m.as_str().trim().replace("%20", " ");
            let p = PathBuf::from(&raw);
            if p.is_file() && p != exclude {
                found = Some(p);
                continue;
            }
            let trimmed = raw.trim_start_matches(|c: char| matches!(c, '(' | '[' | ':' | ' '));
            let p2 = PathBuf::from(trimmed);
            if p2.is_file() && p2 != exclude {
                found = Some(p2);
            }
        }
    }
    found
}

async fn run_child_with_cancel(
    mut child: tokio::process::Child,
    cancel: &AtomicBool,
    timeout: Duration,
) -> Option<String> {
    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let stdout_task = tokio::spawn(async move {
        use tokio::io::AsyncReadExt;
        let mut buf = Vec::new();
        if let Some(mut r) = stdout_pipe {
            let _ = r.read_to_end(&mut buf).await;
        }
        buf
    });
    let stderr_task = tokio::spawn(async move {
        use tokio::io::AsyncReadExt;
        let mut buf = Vec::new();
        if let Some(mut r) = stderr_pipe {
            let _ = r.read_to_end(&mut buf).await;
        }
        buf
    });

    let wait_res = tokio::select! {
        res = tokio::time::timeout(timeout, child.wait()) => res,
        _ = async {
            while !cancel.load(Ordering::Relaxed) {
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        } => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            return None;
        }
    };

    match wait_res {
        Ok(Ok(status)) if status.success() => {
            let bytes = stdout_task.await.unwrap_or_default();
            Some(String::from_utf8_lossy(&bytes).into_owned())
        }
        Ok(Ok(status)) => {
            let bytes = stderr_task.await.unwrap_or_default();
            let err: String = String::from_utf8_lossy(&bytes).chars().take(200).collect();
            warn!("[Foto IA: agy] Status {:?}: {err}", status.code());
            None
        }
        _ => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            warn!("[Foto IA: agy] Timeout ou erro de execução.");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_image_path_handles_spaces_and_file_uri() {
        let dir = std::env::temp_dir().join(format!("lanapp space test {}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let img = dir.join("result_3x4.png");
        std::fs::write(&img, b"fake").unwrap();
        let other = dir.join("input.jpg");
        std::fs::write(&other, b"in").unwrap();

        let msg = format!("Imagem gerada e salva em `{}` com sucesso.", img.display());
        assert_eq!(extract_existing_image_path(&msg, &other), Some(img.clone()));

        let json_escaped = serde_json::to_string(&img.to_string_lossy()).unwrap();
        assert_eq!(extract_existing_image_path(&json_escaped, &other), Some(img.clone()));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parse_and_clamp_analysis_envelope() {
        let env_json = r#"{
            "status": "SUCCESS",
            "structured_output": {
                "head_box": { "x": 0.2, "y": 0.1, "w": 0.5, "h": 0.6 },
                "eye_line_y": 0.38,
                "roll_deg": 42.0,
                "exposure_ev": 9.9,
                "shadows_lift": 0.3,
                "highlights_recover": 0.2,
                "contrast": 0.1,
                "temperature": -0.05,
                "tint": 0.0,
                "saturation": 0.05,
                "denoise": 0.2,
                "sharpen": 0.35,
                "background_uniform": false,
                "needs_generative_bg": true,
                "warnings": ["fundo doméstico"]
            }
        }"#;

        let parsed = parse_analysis_envelope(env_json).expect("valid analysis");
        assert_eq!(parsed.roll_deg, 8.0);
        assert_eq!(parsed.exposure_ev, 1.0);
        assert!(parsed.needs_generative_bg);
        assert_eq!(parsed.warnings, vec!["fundo doméstico"]);
    }
}
