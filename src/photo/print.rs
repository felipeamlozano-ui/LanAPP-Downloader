use std::path::Path;

use anyhow::Context;
use serde::{Deserialize, Serialize};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PrinterInfo {
    pub name: String,
    pub is_default: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PrintOptions {
    #[serde(default)]
    pub printer: Option<String>,
    #[serde(default = "default_copies")]
    pub copies: u32,
    #[serde(default = "default_quality")]
    pub quality: String, // "draft" | "normal" | "high" | "max"
    #[serde(default = "default_paper")]
    pub paper: String, // "photo" | "plain" | "glossy"
    #[serde(default = "default_total_slots")]
    pub total_slots: usize, // default 6 (single top row on A4!)
    #[serde(default)]
    pub gap_mm: f32,
    #[serde(default = "default_true")]
    pub cut_lines: bool,
}

fn default_copies() -> u32 {
    1
}
fn default_quality() -> String {
    "high".to_string()
}
fn default_paper() -> String {
    "photo".to_string()
}
fn default_total_slots() -> usize {
    6
}
fn default_true() -> bool {
    true
}

/// Lists installed OS printers with the default printer marked (`is_default: true`).
pub fn list_printers() -> Vec<PrinterInfo> {
    #[cfg(windows)]
    {
        list_printers_windows()
    }
    #[cfg(not(windows))]
    {
        list_printers_unix()
    }
}

#[cfg(windows)]
fn list_printers_windows() -> Vec<PrinterInfo> {
    use std::os::windows::process::CommandExt;
    let script = r#"
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
Add-Type -AssemblyName System.Drawing
$ps = New-Object System.Drawing.Printing.PrinterSettings
$def = [string]$ps.PrinterName
$list = @()
foreach ($p in [System.Drawing.Printing.PrinterSettings]::InstalledPrinters) {
  $list += [PSCustomObject]@{ name = [string]$p; is_default = ([string]$p -eq $def) }
}
$list | ConvertTo-Json -Compress
"#;
    let out = std::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .creation_flags(CREATE_NO_WINDOW)
        .output();

    let Ok(out) = out else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    let txt = String::from_utf8_lossy(&out.stdout);
    let trimmed = txt.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    if let Ok(list) = serde_json::from_str::<Vec<PrinterInfo>>(trimmed) {
        return list;
    }
    if let Ok(single) = serde_json::from_str::<PrinterInfo>(trimmed) {
        return vec![single];
    }
    Vec::new()
}

#[cfg(not(windows))]
fn list_printers_unix() -> Vec<PrinterInfo> {
    let default_name = std::process::Command::new("lpstat")
        .arg("-d")
        .output()
        .ok()
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .split(':')
                .last()
                .map(|s| s.trim().to_string())
                .unwrap_or_default()
        })
        .unwrap_or_default();

    let Ok(out) = std::process::Command::new("lpstat").arg("-p").output() else {
        return Vec::new();
    };
    let mut result = Vec::new();
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        if let Some(rest) = line.strip_prefix("printer ") {
            if let Some(name) = rest.split_whitespace().next() {
                result.push(PrinterInfo {
                    name: name.to_string(),
                    is_default: name == default_name,
                });
            }
        }
    }
    result
}

/// Prints an A4 image (`210 × 297 mm` exact scale) directly to the selected OS printer.
pub fn print_a4_document(
    file_path: &Path,
    printer: Option<&str>,
    copies: u32,
    quality: &str,
    paper: &str,
) -> anyhow::Result<()> {
    anyhow::ensure!(file_path.is_file(), "Arquivo para impressão não encontrado.");
    let copies = copies.clamp(1, 20);

    #[cfg(windows)]
    {
        print_a4_windows(file_path, printer, copies, quality, paper)
    }
    #[cfg(not(windows))]
    {
        print_a4_unix(file_path, printer, copies, quality, paper)
    }
}

#[cfg(windows)]
fn print_a4_windows(
    image_path: &Path,
    printer: Option<&str>,
    copies: u32,
    quality: &str,
    paper: &str,
) -> anyhow::Result<()> {
    use std::os::windows::process::CommandExt;

    // All dynamic values passed through env vars (zero escaping/injection risks).
    let script = r#"
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
$imgPath = $env:LANAPP_PRINT_FILE
$printerName = $env:LANAPP_PRINT_PRINTER
$copies = [int]$env:LANAPP_PRINT_COPIES
$qual = $env:LANAPP_PRINT_QUALITY

$img = [System.Drawing.Image]::FromFile($imgPath)
try {
    $pd = New-Object System.Drawing.Printing.PrintDocument
    if (-not [string]::IsNullOrWhiteSpace($printerName)) {
        $pd.PrinterSettings.PrinterName = $printerName
    }
    if (-not $pd.PrinterSettings.IsValid) {
        throw "Impressora inválida: $($pd.PrinterSettings.PrinterName)"
    }
    $pd.PrinterSettings.Copies = [Math]::Max(1, [Math]::Min(20, $copies))
    $pd.OriginAtMargins = $false
    $pd.DocumentName = 'LanAPP Foto 3x4'

    # Force A4 paper size (exact physical scale for 30x40 mm photos)
    foreach ($ps in $pd.PrinterSettings.PaperSizes) {
        if ($ps.Kind -eq [System.Drawing.Printing.PaperKind]::A4) {
            $pd.DefaultPageSettings.PaperSize = $ps
            break
        }
    }
    $pd.DefaultPageSettings.Landscape = $false

    # Apply requested print quality
    foreach ($res in $pd.PrinterSettings.PrinterResolutions) {
        if ($qual -eq 'draft' -and $res.Kind -eq [System.Drawing.Printing.PrinterResolutionKind]::Draft) {
            $pd.DefaultPageSettings.PrinterResolution = $res; break
        }
        if ($qual -eq 'normal' -and $res.Kind -eq [System.Drawing.Printing.PrinterResolutionKind]::Medium) {
            $pd.DefaultPageSettings.PrinterResolution = $res; break
        }
        if (($qual -eq 'high' -or $qual -eq 'max') -and $res.Kind -eq [System.Drawing.Printing.PrinterResolutionKind]::High) {
            $pd.DefaultPageSettings.PrinterResolution = $res; break
        }
    }

    $pd.add_PrintPage({
        param($sender, $e)
        $g = $e.Graphics
        $g.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
        $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::HighQuality
        $g.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
        $g.CompositingQuality = [System.Drawing.Drawing2D.CompositingQuality]::HighQuality
        # Draw full A4 image onto full A4 page bounds (100% real scale: 210x297 mm)
        $rect = New-Object System.Drawing.RectangleF(0, 0, $e.PageBounds.Width, $e.PageBounds.Height)
        $g.DrawImage($img, $rect)
        $e.HasMorePages = $false
    })
    $pd.Print()
} finally {
    $img.Dispose()
}
"#;

    let mut cmd = std::process::Command::new("powershell");
    cmd.args(["-NoProfile", "-NonInteractive", "-Command", script])
        .env("LANAPP_PRINT_FILE", image_path)
        .env("LANAPP_PRINT_PRINTER", printer.unwrap_or("").trim())
        .env("LANAPP_PRINT_COPIES", copies.to_string())
        .env("LANAPP_PRINT_QUALITY", quality.trim().to_ascii_lowercase())
        .env("LANAPP_PRINT_PAPER", paper.trim().to_ascii_lowercase())
        .creation_flags(CREATE_NO_WINDOW);

    let out = cmd.output().context("Falha ao enviar trabalho para a impressora")?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        anyhow::bail!("Erro na impressão: {}", err.trim());
    }
    Ok(())
}

#[cfg(not(windows))]
fn print_a4_unix(
    file_path: &Path,
    printer: Option<&str>,
    copies: u32,
    quality: &str,
    paper: &str,
) -> anyhow::Result<()> {
    let mut cmd = std::process::Command::new("lp");
    if let Some(p) = printer.map(str::trim).filter(|s| !s.is_empty()) {
        cmd.args(["-d", p]);
    }
    cmd.args(["-n", &copies.to_string(), "-o", "media=A4", "-o", "fit-to-page=false"]);
    let q_val = match quality.trim().to_ascii_lowercase().as_str() {
        "draft" => "3",
        "normal" => "4",
        _ => "5",
    };
    cmd.args(["-o", &format!("print-quality={q_val}")]);
    let media_type = match paper.trim().to_ascii_lowercase().as_str() {
        "photo" | "glossy" => "photographic-glossy",
        _ => "stationery",
    };
    cmd.args(["-o", &format!("MediaType={media_type}")]);
    cmd.arg(file_path);

    let out = cmd.output().context("Falha ao executar comando lp")?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        anyhow::bail!("Erro na impressão: {}", err.trim());
    }
    Ok(())
}

/// Opens the native OS printer preferences dialog for driver-specific tweaks (Windows).
pub fn open_printer_preferences(printer: &str) -> anyhow::Result<()> {
    #[cfg(windows)]
    {
        let p = printer.trim();
        anyhow::ensure!(!p.is_empty(), "Selecione uma impressora.");
        std::process::Command::new("rundll32.exe")
            .arg("printui.dll,PrintUIEntry")
            .arg("/e")
            .arg("/n")
            .arg(p)
            .spawn()
            .context("Falha ao abrir preferências da impressora")?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = printer;
        anyhow::bail!("Preferências avançadas disponíveis no diálogo nativo do sistema.");
    }
}
