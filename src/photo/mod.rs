pub mod agy_vision;
pub mod enhance;
pub mod passport;
pub mod print;
pub mod skills;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Instant;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::{broadcast, Mutex};
use uuid::Uuid;

use crate::config::EnvConfig;
use crate::db::Database;
use crate::photo::agy_vision::PhotoAnalysis;
use crate::photo::enhance::{EnhanceParams, PhotoPreset};
use crate::photo::passport::{HeadBox, PhotoBackground, SheetPreset};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PhotoMode {
    #[default]
    #[serde(rename = "passport_3x4", alias = "passport3x4")]
    Passport3x4,
    EnhanceBatch,
}

impl PhotoMode {
    pub fn from_str_lossy(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "enhance" | "enhance_batch" | "melhoria" | "lote" => Self::EnhanceBatch,
            _ => Self::Passport3x4,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PhotoAiMode {
    #[default]
    Hybrid,
    AgyGenerative,
    LocalFast,
}

impl PhotoAiMode {
    pub fn from_str_lossy(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "agy_generative" | "generative" | "studio" | "ia_estudio" => Self::AgyGenerative,
            "local_fast" | "local" | "fast" | "rust" => Self::LocalFast,
            _ => Self::Hybrid,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Hybrid => "hybrid",
            Self::AgyGenerative => "agy_generative",
            Self::LocalFast => "local_fast",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PhotoJobStatus {
    Queued,
    Processing,
    Done,
    Error,
    Cancelled,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PhotoBatchOptions {
    #[serde(default)]
    pub mode: PhotoMode,
    #[serde(default)]
    pub ai_mode: PhotoAiMode,
    #[serde(default)]
    pub preset: PhotoPreset,
    #[serde(default)]
    pub background: PhotoBackground,
    #[serde(default = "default_dpi")]
    pub dpi: u32,
    #[serde(default)]
    pub output_dir: Option<String>,
    #[serde(default)]
    pub output_format: Option<String>, // "jpg" (default) | "png"
    #[serde(default)]
    pub upscale_if_small: bool,
    #[serde(default)]
    pub clothing: String, // "original" | "white_tshirt" | "shirt" | "blazer"
    #[serde(default = "default_target_res")]
    pub target_resolution: String, // "8k" | "4k" | "original"
}

fn default_target_res() -> String {
    "8k".to_string()
}

fn default_dpi() -> u32 {
    300
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PhotoJobSnapshot {
    pub id: String,
    pub file_name: String,
    pub input_path: String,
    pub output_path: Option<String>,
    pub mode: PhotoMode,
    pub ai_mode: PhotoAiMode,
    pub preset: PhotoPreset,
    pub background: PhotoBackground,
    pub dpi: u32,
    pub status: PhotoJobStatus,
    pub progress: f32,
    pub message: String,
    pub elapsed_ms: Option<u64>,
    pub orig_w: u32,
    pub orig_h: u32,
    pub out_w: u32,
    pub out_h: u32,
    pub low_res_warning: bool,
    pub warnings: Vec<String>,
    pub head_box: Option<HeadBox>,
    pub roll_deg: f32,
    pub used_engine: String,
    #[serde(default)]
    pub clothing: String,
    #[serde(default)]
    pub target_resolution: String,
}

#[derive(Debug, Clone)]
pub enum PhotoEvent {
    Updated(PhotoJobSnapshot),
    Removed(String),
}

struct PhotoJobInternal {
    snap: PhotoJobSnapshot,
    cancel: Arc<AtomicBool>,
    output_format: String,
    last_params: Option<EnhanceParams>,
    source_for_crop: PathBuf,
    uniform_bg_hint: bool,
    last_opts: PhotoBatchOptions,
}

pub struct PhotoEngine {
    base_dir: PathBuf,
    env: EnvConfig,
    db: Option<Database>,
    jobs: Mutex<HashMap<String, PhotoJobInternal>>,
    order: Mutex<Vec<String>>,
    tx: broadcast::Sender<PhotoEvent>,
    agy_model: Mutex<String>,
}

static RAYON_THREADS: OnceLock<usize> = OnceLock::new();
static EIGHT_K_SEM: OnceLock<Arc<tokio::sync::Semaphore>> = OnceLock::new();

fn eight_k_semaphore() -> &'static Arc<tokio::sync::Semaphore> {
    // Limit simultaneous 8K pixel buffers to keep RAM calm on Lan House PCs.
    EIGHT_K_SEM.get_or_init(|| Arc::new(tokio::sync::Semaphore::new(2)))
}

pub fn normalize_target_res(s: &str) -> &'static str {
    match s.trim().to_ascii_lowercase().as_str() {
        "4k" | "3840" => "4k",
        "original" | "orig" | "native" => "original",
        _ => "8k",
    }
}

pub fn recommended_photo_threads(configured: usize) -> usize {
    if configured > 0 {
        return configured.clamp(1, 8);
    }
    let cpus = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(2);
    cpus.saturating_sub(1).clamp(1, 6)
}

pub fn init_rayon_pool(configured: usize) -> usize {
    *RAYON_THREADS.get_or_init(|| {
        let n = recommended_photo_threads(configured);
        let _ = rayon::ThreadPoolBuilder::new().num_threads(n).build_global();
        n
    })
}

pub fn active_rayon_threads() -> usize {
    *RAYON_THREADS.get().unwrap_or(&rayon::current_num_threads())
}

pub fn is_supported_image(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .as_deref(),
        Some("jpg" | "jpeg" | "png" | "webp" | "bmp" | "tif" | "tiff")
    )
}

pub fn collect_images_in_folder(dir: &Path, limit: usize) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_file() && is_supported_image(&p) {
            out.push(p);
            if out.len() >= limit {
                break;
            }
        }
    }
    out.sort();
    out
}

impl PhotoEngine {
    pub fn new(base_dir: PathBuf, env: EnvConfig, db: Option<Database>, threads: usize) -> Arc<Self> {
        let _ = init_rayon_pool(threads);
        let _ = skills::ensure_studio_skills(&base_dir);
        let (tx, _) = broadcast::channel(256);
        Arc::new(Self {
            base_dir,
            env,
            db,
            jobs: Mutex::new(HashMap::new()),
            order: Mutex::new(Vec::new()),
            tx,
            agy_model: Mutex::new(String::new()),
        })
    }

    pub fn subscribe(&self) -> broadcast::Receiver<PhotoEvent> {
        self.tx.subscribe()
    }

    pub async fn set_agy_model(&self, model: &str) {
        *self.agy_model.lock().await = model.trim().to_string();
    }

    pub async fn list_jobs(&self) -> Vec<PhotoJobSnapshot> {
        let order = self.order.lock().await;
        let jobs = self.jobs.lock().await;
        order
            .iter()
            .filter_map(|id| jobs.get(id).map(|j| j.snap.clone()))
            .collect()
    }

    pub async fn cancel_job(&self, id: &str) -> bool {
        let mut jobs = self.jobs.lock().await;
        if let Some(j) = jobs.get_mut(id) {
            j.cancel.store(true, Ordering::Relaxed);
            if matches!(j.snap.status, PhotoJobStatus::Queued | PhotoJobStatus::Processing) {
                j.snap.status = PhotoJobStatus::Cancelled;
                j.snap.message = "Cancelado.".to_string();
                let _ = self.tx.send(PhotoEvent::Updated(j.snap.clone()));
            }
            return true;
        }
        false
    }

    pub async fn remove_job(&self, id: &str) -> bool {
        let removed = {
            let mut jobs = self.jobs.lock().await;
            jobs.remove(id)
        };
        if let Some(j) = removed {
            j.cancel.store(true, Ordering::Relaxed);
            self.order.lock().await.retain(|x| x != id);
            let _ = std::fs::remove_dir_all(self.preview_dir(id));
            let _ = self.tx.send(PhotoEvent::Removed(id.to_string()));
            return true;
        }
        false
    }

    pub async fn clear_done(&self) {
        let to_remove: Vec<String> = {
            let jobs = self.jobs.lock().await;
            jobs.values()
                .filter(|j| {
                    matches!(
                        j.snap.status,
                        PhotoJobStatus::Done | PhotoJobStatus::Error | PhotoJobStatus::Cancelled
                    )
                })
                .map(|j| j.snap.id.clone())
                .collect()
        };
        for id in to_remove {
            self.remove_job(&id).await;
        }
    }

    pub fn preview_dir(&self, job_id: &str) -> PathBuf {
        self.base_dir.join("_temp").join("photo_preview").join(job_id)
    }

    pub fn preview_file(&self, job_id: &str, kind: &str) -> PathBuf {
        let name = if kind == "out" { "out.jpg" } else { "orig.jpg" };
        self.preview_dir(job_id).join(name)
    }

    pub async fn enqueue_batch(
        self: &Arc<Self>,
        paths: Vec<PathBuf>,
        opts: PhotoBatchOptions,
    ) -> Vec<PhotoJobSnapshot> {
        let dpi = if opts.dpi >= 600 { 600 } else { 300 };
        let fmt = match opts.output_format.as_deref() {
            Some(f) if f.eq_ignore_ascii_case("png") => "png".to_string(),
            _ => "jpg".to_string(),
        };
        let out_dir = opts
            .output_dir
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| self.base_dir.join("fotos_studio"));
        let _ = std::fs::create_dir_all(&out_dir);

        let mut added = Vec::new();
        for path in paths {
            if !path.is_file() || !is_supported_image(&path) {
                continue;
            }
            let id = Uuid::new_v4().simple().to_string();
            let file_name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "foto.jpg".to_string());
            let cancel = Arc::new(AtomicBool::new(false));
            let snap = PhotoJobSnapshot {
                id: id.clone(),
                file_name,
                input_path: path.to_string_lossy().into_owned(),
                output_path: None,
                mode: opts.mode,
                ai_mode: opts.ai_mode,
                preset: opts.preset,
                background: opts.background,
                dpi,
                status: PhotoJobStatus::Queued,
                progress: 0.05,
                message: "Na fila...".to_string(),
                elapsed_ms: None,
                orig_w: 0,
                orig_h: 0,
                out_w: 0,
                out_h: 0,
                low_res_warning: false,
                warnings: Vec::new(),
                head_box: None,
                roll_deg: 0.0,
                used_engine: "rust".to_string(),
                clothing: opts.clothing.clone(),
                target_resolution: if opts.mode == PhotoMode::EnhanceBatch {
                    normalize_target_res(&opts.target_resolution).to_string()
                } else {
                    String::new()
                },
            };
            let internal = PhotoJobInternal {
                snap: snap.clone(),
                cancel: Arc::clone(&cancel),
                output_format: fmt.clone(),
                last_params: None,
                source_for_crop: path.clone(),
                uniform_bg_hint: false,
                last_opts: opts.clone(),
            };
            {
                self.jobs.lock().await.insert(id.clone(), internal);
                self.order.lock().await.insert(0, id.clone());
            }
            let _ = self.tx.send(PhotoEvent::Updated(snap.clone()));
            added.push(snap);

            let engine = Arc::clone(self);
            let out_dir_c = out_dir.clone();
            let opts_c = opts.clone();
            let fmt_c = fmt.clone();
            tokio::spawn(async move {
                engine
                    .process_job(id, path, out_dir_c, opts_c, dpi, fmt_c, cancel, false)
                    .await;
            });
        }
        added
    }

    /// Re-generates an existing photo job bypassing the SHA-256 studio cache (`Refazer`).
    pub async fn regenerate_job(self: &Arc<Self>, id: &str) -> anyhow::Result<()> {
        let (path, opts, dpi, fmt, out_dir, cancel) = {
            let mut jobs = self.jobs.lock().await;
            let j = jobs
                .get_mut(id)
                .ok_or_else(|| anyhow::anyhow!("Trabalho de foto não encontrado."))?;
            j.cancel.store(true, Ordering::Relaxed);
            let new_cancel = Arc::new(AtomicBool::new(false));
            j.cancel = Arc::clone(&new_cancel);
            j.snap.status = PhotoJobStatus::Queued;
            j.snap.progress = 0.05;
            j.snap.message = "Refazendo foto em estúdio...".to_string();
            j.snap.elapsed_ms = None;
            let _ = self.tx.send(PhotoEvent::Updated(j.snap.clone()));
            let out_dir = j
                .last_opts
                .output_dir
                .as_deref()
                .map(PathBuf::from)
                .unwrap_or_else(|| self.base_dir.join("fotos_studio"));
            (
                PathBuf::from(&j.snap.input_path),
                j.last_opts.clone(),
                j.snap.dpi,
                j.output_format.clone(),
                out_dir,
                new_cancel,
            )
        };
        let engine = Arc::clone(self);
        let id_owned = id.to_string();
        tokio::spawn(async move {
            engine
                .process_job(id_owned, path, out_dir, opts, dpi, fmt, cancel, true)
                .await;
        });
        Ok(())
    }

    async fn update_job<F: FnOnce(&mut PhotoJobSnapshot)>(&self, id: &str, f: F) {
        let mut jobs = self.jobs.lock().await;
        if let Some(j) = jobs.get_mut(id) {
            f(&mut j.snap);
            let _ = self.tx.send(PhotoEvent::Updated(j.snap.clone()));
        }
    }

    async fn process_job(
        &self,
        id: String,
        input_path: PathBuf,
        out_dir: PathBuf,
        opts: PhotoBatchOptions,
        dpi: u32,
        fmt: String,
        cancel: Arc<AtomicBool>,
        bypass_cache: bool,
    ) {
        let started = Instant::now();
        self.update_job(&id, |s| {
            s.status = PhotoJobStatus::Processing;
            s.progress = 0.12;
            s.message = "Lendo imagem...".to_string();
        })
        .await;

        let pdir = self.preview_dir(&id);
        let orig_prev = self.preview_file(&id, "orig");
        let in_clone = input_path.clone();
        let orig_meta = tokio::task::spawn_blocking(move || -> anyhow::Result<(u32, u32, String)> {
            let bytes = std::fs::read(&in_clone)?;
            let mut hasher = Sha256::new();
            hasher.update(&bytes);
            let digest = format!("{:x}", hasher.finalize());

            let dyn_img = enhance::load_oriented_image(&in_clone)?;
            let rgb = dyn_img.to_rgb8();
            let (w, h) = rgb.dimensions();

            std::fs::create_dir_all(&pdir)?;
            let prev = enhance::downscale_max_edge(&rgb, 1280)?;
            let prev_bytes = enhance::encode_jpeg_with_dpi(&prev, 86, 72)?;
            std::fs::write(&orig_prev, prev_bytes)?;
            Ok((w, h, digest))
        })
        .await;

        let (orig_w, orig_h, img_hash) = match orig_meta {
            Ok(Ok(v)) => v,
            Ok(Err(e)) => {
                self.update_job(&id, |s| {
                    s.status = PhotoJobStatus::Error;
                    s.message = format!("Erro ao abrir imagem: {e}");
                })
                .await;
                return;
            }
            Err(_) => {
                self.update_job(&id, |s| {
                    s.status = PhotoJobStatus::Error;
                    s.message = "Falha interna ao decodificar imagem.".to_string();
                })
                .await;
                return;
            }
        };

        if cancel.load(Ordering::Relaxed) {
            return;
        }

        let low_res = match opts.mode {
            PhotoMode::Passport3x4 => orig_w < 300 || orig_h < 400,
            PhotoMode::EnhanceBatch => orig_w.max(orig_h) < 1000,
        };

        self.update_job(&id, |s| {
            s.orig_w = orig_w;
            s.orig_h = orig_h;
            s.low_res_warning = low_res;
            s.progress = 0.25;
        })
        .await;

        let model_opt = {
            let m = self.agy_model.lock().await;
            if m.is_empty() {
                None
            } else {
                Some(m.clone())
            }
        };

        let mut used_engine = "rust".to_string();
        let mut source_for_finish = input_path.clone();
        let mut analysis: Option<PhotoAnalysis> = None;
        let mut warnings = Vec::new();
        if low_res {
            warnings.push("Resolução baixa para impressão nítida".to_string());
        }

        let is_3x4 = opts.mode == PhotoMode::Passport3x4;
        let cache_key = format!(
            "{img_hash}:{}:{}:{}:v2",
            skills::SKILLS_VERSION,
            if is_3x4 { "3x4" } else { "enh" },
            opts.preset.as_str()
        );

        // Step A: Run agy generative studio editing for:
        //  - IA Estúdio mode explicitly (both 3×4 AND EnhanceBatch lighting/shadow recovery!), OR
        //  - Foto 3×4 with a solid background (Branco/Cinza/Azul) in Híbrido IA mode
        let needs_studio_gen = opts.ai_mode == PhotoAiMode::AgyGenerative
            || (opts.ai_mode == PhotoAiMode::Hybrid
                && is_3x4
                && opts.background != PhotoBackground::Original);

        let mut studio_gen_ok = false;

        let clothing_key = if opts.clothing.trim().is_empty() {
            "original"
        } else {
            opts.clothing.trim()
        };
        let studio_cache_dir = self.base_dir.join("_temp").join("photo_studio_cache");
        let studio_cache_file = studio_cache_dir.join(format!(
            "{img_hash}_{}_{}_{}_v3.png",
            if is_3x4 { "3x4" } else { "enh" },
            opts.background.as_str(),
            clothing_key
        ));

        if needs_studio_gen {
            if !bypass_cache && studio_cache_file.is_file() {
                source_for_finish = studio_cache_file.clone();
                used_engine = "agy-cache+rust".to_string();
                studio_gen_ok = true;
            } else {
                self.update_job(&id, |s| {
                    s.progress = 0.30;
                    s.message = if is_3x4 && opts.background != PhotoBackground::Original {
                        format!("Estúdio DSLR ({}) no agy...", opts.background.as_str())
                    } else {
                        "Editando no IA Estúdio (agy)...".to_string()
                    };
                })
                .await;

                match agy_vision::generate_studio_image_with_agy(
                    &self.env,
                    model_opt.as_deref(),
                    &self.base_dir,
                    &input_path,
                    &studio_cache_file,
                    is_3x4,
                    opts.background,
                    clothing_key,
                    &cancel,
                )
                .await
                {
                    Ok(gen_path) => {
                        source_for_finish = gen_path;
                        used_engine = "agy-studio+rust".to_string();
                        studio_gen_ok = true;
                    }
                    Err(e) => {
                        warnings.push(format!("IA Estúdio falhou ({e}); aplicado ajuste local."));
                    }
                }
            }
        }

        // Only run the separate JSON analysis call when generative studio editing was NOT requested
        // (avoids wasting an extra 15-20s second agy cold start if studio generation fails!).
        if !needs_studio_gen && opts.ai_mode == PhotoAiMode::Hybrid {
            // Check SQLite cache first (instant!)
            if let Some(cached_json) = self.db.as_ref().and_then(|d| d.get_photo_cache(&cache_key)) {
                if let Ok(mut parsed) = serde_json::from_str::<PhotoAnalysis>(&cached_json) {
                    parsed.clamp_safe();
                    analysis = Some(parsed);
                    used_engine = "agy-cache+rust".to_string();
                }
            }
            if analysis.is_none() {
                self.update_job(&id, |s| {
                    s.progress = 0.55;
                    s.message = "Analisando iluminação/rosto via agy...".to_string();
                })
                .await;
                if let Some(a) = agy_vision::analyze_image_with_agy(
                    &self.env,
                    model_opt.as_deref(),
                    &self.base_dir,
                    &input_path,
                    is_3x4,
                    &cancel,
                )
                .await
                {
                    if let (Some(db), Ok(json)) = (self.db.as_ref(), serde_json::to_string(&a)) {
                        db.put_photo_cache(&cache_key, &json);
                    }
                    analysis = Some(a);
                    used_engine = "agy+rust".to_string();
                } else {
                    warnings.push("agy indisponível — aplicado ajuste automático Rust.".to_string());
                }
            }
        }

        if cancel.load(Ordering::Relaxed) {
            return;
        }

        self.update_job(&id, |s| {
            s.progress = 0.72;
            s.message = "Finalizando em Rust (300/600 DPI)...".to_string();
        })
        .await;

        let target_res = if is_3x4 {
            "original"
        } else {
            normalize_target_res(&opts.target_resolution)
        };
        let target_edge: u32 = match target_res {
            "8k" => 7680,
            "4k" => 3840,
            _ => 0,
        };

        let stem = input_path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "foto".to_string());
        let suffix = if is_3x4 {
            format!("3x4_{dpi}dpi")
        } else if target_res == "8k" {
            format!("8K_{dpi}dpi")
        } else if target_res == "4k" {
            format!("4K_{dpi}dpi")
        } else {
            format!("melhorada_{dpi}dpi")
        };
        let out_path = out_dir.join(format!("{stem}_{suffix}.{fmt}"));
        let out_prev = self.preview_file(&id, "out");

        let params_opt = if studio_gen_ok {
            None // Computed adaptively from the actual AI studio frame inside spawn_blocking!
        } else {
            Some(match &analysis {
                Some(a) => {
                    for w in &a.warnings {
                        if !warnings.contains(w) {
                            warnings.push(w.clone());
                        }
                    }
                    a.to_enhance_params()
                }
                None => EnhanceParams::for_preset(opts.preset),
            })
        };

        let head_box = if studio_gen_ok {
            None
        } else {
            analysis.as_ref().and_then(|a| a.head_box)
        };
        let roll_deg = if studio_gen_ok {
            0.0
        } else {
            analysis.as_ref().map(|a| a.roll_deg).unwrap_or(0.0)
        };
        let uniform_bg_hint = false;

        let bg = opts.background;
        let upscale_if_small = opts.upscale_if_small;
        let src_fin = source_for_finish.clone();
        let out_path_c = out_path.clone();
        let out_prev_c = out_prev.clone();

        // Acquire semaphore before large 8K buffer allocation to protect RAM in batches
        let _big_permit = if target_edge >= 3840 {
            Some(eight_k_semaphore().acquire().await.ok())
        } else {
            None
        };

        if !is_3x4 && target_edge > 0 {
            self.update_job(&id, |s| {
                s.progress = 0.72;
                s.message = format!(
                    "Upscaling {} nítido e vibrante em Rust...",
                    target_res.to_ascii_uppercase()
                );
            })
            .await;
        }

        let render_res = tokio::task::spawn_blocking(move || -> anyhow::Result<(u32, u32, EnhanceParams)> {
            let dyn_img = enhance::load_oriented_image(&src_fin)?;
            let mut rgb = dyn_img.to_rgb8();

            let effective_params = params_opt
                .unwrap_or_else(|| enhance::compute_studio_polish_params(&rgb));

            // 1. Apply AI/preset lighting, shadow recovery, WB & denoise BEFORE upscaling (cleaner + faster!)
            let mut pre_params = effective_params.clone();
            if !is_3x4 && target_edge > 0 {
                // Defer sharpening to the dedicated multi-scale post-upscale print pass
                pre_params.sharpen = 0.0;
            }
            let mut enhanced = enhance::apply_enhancement(&rgb, &pre_params);

            if is_3x4 {
                enhanced = if studio_gen_ok {
                    passport::render_3x4_auto_fit(&enhanced, dpi, bg)?
                } else {
                    passport::render_3x4(&enhanced, head_box, roll_deg, dpi, bg, uniform_bg_hint)?
                };
            } else if target_edge > 0 {
                // 2. Progressive SIMD Lanczos3 upscale to 4K (3840) / 8K (7680)
                enhanced = enhance::upscale_progressive_to_long_edge(&enhanced, target_edge)?;
                // 3. Print-calibrated skin-safe vibrance & dual-radius sharpening
                let vib = if effective_params.is_document { 0.0 } else { 0.16 };
                let sh = effective_params.sharpen.max(0.36);
                enhanced = enhance::apply_print_finishing_pass(
                    &enhanced,
                    vib,
                    sh,
                    effective_params.is_document,
                );
            } else if upscale_if_small && enhanced.width().max(enhanced.height()) < 1600 {
                rgb = enhance::resize_rgb_lanczos3(&enhanced, enhanced.width() * 2, enhanced.height() * 2)?;
                enhanced = enhance::apply_print_finishing_pass(&rgb, 0.12, 0.30, effective_params.is_document);
            }

            let jpg_q = if target_edge >= 7680 { 92 } else { 94 };
            enhance::save_rgb_with_dpi(&enhanced, &out_path_c, dpi as u16, jpg_q)?;
            let prev = enhance::downscale_max_edge(&enhanced, 1280)?;
            let prev_bytes = enhance::encode_jpeg_with_dpi(&prev, 88, 72)?;
            std::fs::write(&out_prev_c, prev_bytes)?;
            let (ow, oh) = enhanced.dimensions();
            Ok((ow, oh, effective_params))
        })
        .await;

        let elapsed_ms = started.elapsed().as_millis() as u64;

        match render_res {
            Ok(Ok((out_w, out_h, used_params))) => {
                let mut jobs = self.jobs.lock().await;
                if let Some(j) = jobs.get_mut(&id) {
                    j.last_params = Some(used_params);
                    j.source_for_crop = source_for_finish;
                    j.uniform_bg_hint = uniform_bg_hint;
                    j.snap.status = PhotoJobStatus::Done;
                    j.snap.progress = 1.0;
                    j.snap.output_path = Some(out_path.to_string_lossy().into_owned());
                    j.snap.out_w = out_w;
                    j.snap.out_h = out_h;
                    j.snap.elapsed_ms = Some(elapsed_ms);
                    j.snap.warnings = warnings;
                    j.snap.head_box = head_box;
                    j.snap.roll_deg = roll_deg;
                    j.snap.used_engine = used_engine;
                    j.snap.message = format!("Concluído em {elapsed_ms} ms ({out_w}×{out_h} px · {dpi} DPI)");
                    let _ = self.tx.send(PhotoEvent::Updated(j.snap.clone()));
                }
            }
            Ok(Err(e)) => {
                self.update_job(&id, |s| {
                    s.status = PhotoJobStatus::Error;
                    s.message = format!("Erro ao processar: {e}");
                })
                .await;
            }
            Err(_) => {
                self.update_job(&id, |s| {
                    s.status = PhotoJobStatus::Error;
                    s.message = "Falha interna ao renderizar imagem.".to_string();
                })
                .await;
            }
        }
    }

    /// Re-renders an existing 3×4 job instantaneously in Rust after manual crop/roll/bg tweak.
    pub async fn update_crop(
        &self,
        id: &str,
        head_box: Option<HeadBox>,
        roll_deg: f32,
        bg: PhotoBackground,
    ) -> anyhow::Result<PhotoJobSnapshot> {
        let (src_path, out_path, params, dpi, uniform_bg_hint, _fmt) = {
            let jobs = self.jobs.lock().await;
            let j = jobs
                .get(id)
                .ok_or_else(|| anyhow::anyhow!("Trabalho de foto não encontrado."))?;
            let out_p = j
                .snap
                .output_path
                .clone()
                .ok_or_else(|| anyhow::anyhow!("Foto ainda não foi processada."))?;
            (
                j.source_for_crop.clone(),
                PathBuf::from(out_p),
                j.last_params.clone().unwrap_or_default(),
                j.snap.dpi,
                j.uniform_bg_hint,
                j.output_format.clone(),
            )
        };

        let out_prev = self.preview_file(id, "out");
        let started = Instant::now();
        let out_p_c = out_path.clone();
        let (ow, oh) = tokio::task::spawn_blocking(move || -> anyhow::Result<(u32, u32)> {
            let dyn_img = enhance::load_oriented_image(&src_path)?;
            let enhanced = enhance::apply_enhancement(&dyn_img.to_rgb8(), &params);
            let final_3x4 = passport::render_3x4(&enhanced, head_box, roll_deg, dpi, bg, uniform_bg_hint)?;
            enhance::save_rgb_with_dpi(&final_3x4, &out_p_c, dpi as u16, 94)?;
            let prev_bytes = enhance::encode_jpeg_with_dpi(&final_3x4, 90, 72)?;
            std::fs::write(&out_prev, prev_bytes)?;
            Ok(final_3x4.dimensions())
        })
        .await??;

        let ms = started.elapsed().as_millis() as u64;
        let mut jobs = self.jobs.lock().await;
        let j = jobs
            .get_mut(id)
            .ok_or_else(|| anyhow::anyhow!("Trabalho removido."))?;
        j.snap.head_box = head_box;
        j.snap.roll_deg = roll_deg;
        j.snap.background = bg;
        j.snap.out_w = ow;
        j.snap.out_h = oh;
        j.snap.elapsed_ms = Some(ms);
        j.snap.message = format!("Corte atualizado em {ms} ms ({ow}×{oh} px · {dpi} DPI)");
        let snap = j.snap.clone();
        let _ = self.tx.send(PhotoEvent::Updated(snap.clone()));
        Ok(snap)
    }

    /// Exports 1 or more completed 3×4 jobs into a print-ready 10×15 cm or A4 sheet (PDF / JPG / PNG).
    pub async fn export_sheet(
        &self,
        job_ids: &[String],
        sheet_preset_str: &str,
        output_format: &str,
        fill_sheet: bool,
        cut_lines: bool,
        dpi: u32,
        output_dir: Option<&Path>,
    ) -> anyhow::Result<PathBuf> {
        let paths: Vec<PathBuf> = {
            let jobs = self.jobs.lock().await;
            job_ids
                .iter()
                .filter_map(|id| jobs.get(id)?.snap.output_path.as_ref().map(PathBuf::from))
                .filter(|p| p.is_file())
                .collect()
        };
        anyhow::ensure!(!paths.is_empty(), "Selecione ao menos uma foto 3x4 concluída.");

        let preset = SheetPreset::from_str_lossy(sheet_preset_str);
        let sheet_dpi = if dpi >= 600 { 600 } else { 300 };
        let dir = output_dir
            .map(Path::to_path_buf)
            .unwrap_or_else(|| self.base_dir.join("fotos_studio"));
        std::fs::create_dir_all(&dir)?;

        let ts = chrono::Local::now().format("%d-%m-%Y_%H-%M-%S");
        let ext = match output_format.trim().to_ascii_lowercase().as_str() {
            "png" => "png",
            "jpg" | "jpeg" => "jpg",
            _ => "pdf",
        };
        let out_path = dir.join(format!("Folha_3x4_{sheet_preset_str}_{ts}.{ext}"));
        let out_c = out_path.clone();

        tokio::task::spawn_blocking(move || -> anyhow::Result<()> {
            let mut imgs = Vec::with_capacity(paths.len());
            for p in paths {
                let im = enhance::load_oriented_image(&p)?.to_rgb8();
                imgs.push(im);
            }
            let sheet = passport::build_print_sheet(&imgs, preset, sheet_dpi, fill_sheet, cut_lines)?;
            if ext == "pdf" {
                let (pw_mm, ph_mm, _, _) = preset.layout();
                let jpg = enhance::encode_jpeg_with_dpi(&sheet, 94, sheet_dpi as u16)?;
                passport::write_single_jpeg_pdf(&jpg, sheet.width(), sheet.height(), pw_mm, ph_mm, &out_c)?;
            } else {
                enhance::save_rgb_with_dpi(&sheet, &out_c, sheet_dpi as u16, 94)?;
            }
            Ok(())
        })
        .await??;

        Ok(out_path)
    }

    /// Generates the A4 portrait top-row sheet (up to 6 photos 3×4 side-by-side per row,
    /// matching classic Lan House Word print layout) and either prints it directly or saves PDF.
    pub async fn build_and_print_a4(
        &self,
        job_ids: &[String],
        opts: &print::PrintOptions,
        dpi: u32,
        output_dir: Option<&Path>,
        send_to_printer: bool,
    ) -> anyhow::Result<PathBuf> {
        let paths: Vec<PathBuf> = {
            let jobs = self.jobs.lock().await;
            job_ids
                .iter()
                .filter_map(|id| jobs.get(id)?.snap.output_path.as_ref().map(PathBuf::from))
                .filter(|p| p.is_file())
                .collect()
        };
        anyhow::ensure!(!paths.is_empty(), "Selecione ao menos uma foto 3x4 concluída.");

        let sheet_dpi = match opts.quality.trim().to_ascii_lowercase().as_str() {
            "max" => 600,
            "draft" => 200,
            _ => if dpi >= 600 { 600 } else { 300 },
        };
        let total_slots = opts.total_slots.clamp(1, 36);
        let gap_mm = opts.gap_mm.clamp(0.0, 4.0);
        let cut_lines = opts.cut_lines;

        let temp_dir = self.base_dir.join("_temp").join("photo_print");
        std::fs::create_dir_all(&temp_dir)?;
        let ts = chrono::Local::now().format("%d-%m-%Y_%H-%M-%S");

        if send_to_printer {
            let temp_print_file = if cfg!(windows) {
                temp_dir.join(format!("a4_print_{ts}.png"))
            } else {
                temp_dir.join(format!("a4_print_{ts}.pdf"))
            };
            let out_c = temp_print_file.clone();
            let printer = opts.printer.clone();
            let copies = opts.copies;
            let quality = opts.quality.clone();
            let paper = opts.paper.clone();

            tokio::task::spawn_blocking(move || -> anyhow::Result<()> {
                let mut imgs = Vec::with_capacity(paths.len());
                for p in paths {
                    imgs.push(enhance::load_oriented_image(&p)?.to_rgb8());
                }
                let render_dpi = sheet_dpi.max(300);
                let sheet = passport::build_a4_top_row_sheet(&imgs, total_slots, gap_mm, render_dpi, cut_lines)?;
                if cfg!(windows) {
                    enhance::save_rgb_with_dpi(&sheet, &out_c, render_dpi as u16, 96)?;
                } else {
                    let jpg = enhance::encode_jpeg_with_dpi(&sheet, 95, render_dpi as u16)?;
                    passport::write_single_jpeg_pdf(&jpg, sheet.width(), sheet.height(), 210.0, 297.0, &out_c)?;
                }
                print::print_a4_document(&out_c, printer.as_deref(), copies, &quality, &paper)?;
                Ok(())
            })
            .await??;

            Ok(temp_print_file)
        } else {
            let dir = output_dir
                .map(Path::to_path_buf)
                .unwrap_or_else(|| self.base_dir.join("fotos_studio"));
            std::fs::create_dir_all(&dir)?;
            let out_pdf = dir.join(format!("Fotos_3x4_A4_{total_slots}un_{ts}.pdf"));
            let out_c = out_pdf.clone();

            tokio::task::spawn_blocking(move || -> anyhow::Result<()> {
                let mut imgs = Vec::with_capacity(paths.len());
                for p in paths {
                    imgs.push(enhance::load_oriented_image(&p)?.to_rgb8());
                }
                let render_dpi = sheet_dpi.max(300);
                let sheet = passport::build_a4_top_row_sheet(&imgs, total_slots, gap_mm, render_dpi, cut_lines)?;
                let jpg = enhance::encode_jpeg_with_dpi(&sheet, 95, render_dpi as u16)?;
                passport::write_single_jpeg_pdf(&jpg, sheet.width(), sheet.height(), 210.0, 297.0, &out_c)?;
                Ok(())
            })
            .await??;

            Ok(out_pdf)
        }
    }
}
