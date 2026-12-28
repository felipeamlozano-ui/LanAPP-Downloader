use std::path::{Path, PathBuf};

use anyhow::Context;
use sha2::{Digest, Sha256};

pub const SKILL_3X4_NAME: &str = "lanapp-foto-3x4";
pub const SKILL_ENHANCE_NAME: &str = "lanapp-melhoria-impressao";

pub const SKILL_3X4_MD: &str = include_str!("../../.agents/skills/lanapp-foto-3x4/SKILL.md");
pub const SKILL_ENHANCE_MD: &str =
    include_str!("../../.agents/skills/lanapp-melhoria-impressao/SKILL.md");

/// Bump when skill prompt rules or schema semantics change so SQLite cache refreshes cleanly.
pub const SKILLS_VERSION: &str = "v1";

pub const ANALYSIS_SCHEMA_JSON: &str = r#"{
  "type": "object",
  "properties": {
    "head_box": {
      "type": "object",
      "properties": {
        "x": { "type": "number" },
        "y": { "type": "number" },
        "w": { "type": "number" },
        "h": { "type": "number" }
      },
      "required": ["x", "y", "w", "h"]
    },
    "eye_line_y": { "type": "number" },
    "roll_deg": { "type": "number" },
    "is_document": { "type": "boolean" },
    "exposure_ev": { "type": "number" },
    "shadows_lift": { "type": "number" },
    "highlights_recover": { "type": "number" },
    "contrast": { "type": "number" },
    "temperature": { "type": "number" },
    "tint": { "type": "number" },
    "saturation": { "type": "number" },
    "denoise": { "type": "number" },
    "sharpen": { "type": "number" },
    "background_uniform": { "type": "boolean" },
    "needs_generative_bg": { "type": "boolean" },
    "warnings": {
      "type": "array",
      "items": { "type": "string" }
    }
  },
  "required": [
    "exposure_ev",
    "shadows_lift",
    "highlights_recover",
    "contrast",
    "temperature",
    "tint",
    "saturation",
    "denoise",
    "sharpen",
    "warnings"
  ]
}"#;

pub const GEN_RESULT_SCHEMA_JSON: &str = r#"{
  "type": "object",
  "properties": {
    "ok": { "type": "boolean" },
    "saved_path": { "type": "string" },
    "message": { "type": "string" }
  },
  "required": ["ok", "message"]
}"#;

pub fn studio_dir(base_dir: &Path) -> PathBuf {
    base_dir.join("agy_studio")
}

/// Materializes embedded skills & JSON schemas into `<base_dir>/agy_studio/`
/// idempotently (writes only when content changes to spare SSD writes).
pub fn ensure_studio_skills(base_dir: &Path) -> anyhow::Result<PathBuf> {
    let root = studio_dir(base_dir);
    let skill_3x4 = root
        .join(".agents")
        .join("skills")
        .join(SKILL_3X4_NAME)
        .join("SKILL.md");
    let skill_enh = root
        .join(".agents")
        .join("skills")
        .join(SKILL_ENHANCE_NAME)
        .join("SKILL.md");
    let schemas_dir = root.join("schemas");

    write_if_changed(&skill_3x4, SKILL_3X4_MD)?;
    write_if_changed(&skill_enh, SKILL_ENHANCE_MD)?;
    write_if_changed(&schemas_dir.join("analysis.schema.json"), ANALYSIS_SCHEMA_JSON)?;
    write_if_changed(&schemas_dir.join("gen_result.schema.json"), GEN_RESULT_SCHEMA_JSON)?;

    Ok(root)
}

pub fn analysis_schema_path(base_dir: &Path) -> PathBuf {
    studio_dir(base_dir)
        .join("schemas")
        .join("analysis.schema.json")
}

pub fn gen_result_schema_path(base_dir: &Path) -> PathBuf {
    studio_dir(base_dir)
        .join("schemas")
        .join("gen_result.schema.json")
}

pub fn skills_are_ready(base_dir: &Path) -> bool {
    let root = studio_dir(base_dir);
    root.join(".agents")
        .join("skills")
        .join(SKILL_3X4_NAME)
        .join("SKILL.md")
        .is_file()
        && root
            .join(".agents")
            .join("skills")
            .join(SKILL_ENHANCE_NAME)
            .join("SKILL.md")
            .is_file()
        && analysis_schema_path(base_dir).is_file()
}

pub fn write_if_changed(path: &Path, content: &str) -> anyhow::Result<bool> {
    if let Ok(existing) = std::fs::read_to_string(path) {
        if hash_bytes(existing.as_bytes()) == hash_bytes(content.as_bytes()) {
            return Ok(false);
        }
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("Falha ao criar pasta {}", parent.display()))?;
    }
    // UTF-8 without BOM (required by agy --json-schema on Windows).
    std::fs::write(path, content.as_bytes())
        .with_context(|| format!("Falha ao gravar arquivo {}", path.display()))?;
    Ok(true)
}

fn hash_bytes(bytes: &[u8]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(bytes);
    h.finalize().into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ensure_studio_skills_is_idempotent_and_bom_free() {
        let dir = std::env::temp_dir().join(format!("lanapp_skills_test_{}", uuid::Uuid::new_v4().simple()));
        let root = ensure_studio_skills(&dir).unwrap();
        assert!(skills_are_ready(&dir));

        let schema_bytes = std::fs::read(analysis_schema_path(&dir)).unwrap();
        assert!(!schema_bytes.starts_with(&[0xEF, 0xBB, 0xBF]));
        let _: serde_json::Value = serde_json::from_slice(&schema_bytes).unwrap();

        let skill_path = root
            .join(".agents")
            .join("skills")
            .join(SKILL_3X4_NAME)
            .join("SKILL.md");
        assert!(!write_if_changed(&skill_path, SKILL_3X4_MD).unwrap());
        assert!(write_if_changed(&skill_path, "changed").unwrap());
        assert!(ensure_studio_skills(&dir).is_ok());
        assert_eq!(std::fs::read_to_string(&skill_path).unwrap(), SKILL_3X4_MD);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
