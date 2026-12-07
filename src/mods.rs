use crate::config::{Config, ModAction, ModView};
use serde::Serialize;
use std::fs;
use std::path::Path;
use std::time::Duration;
use tokio::process::Command;

pub struct BundledMod {
    pub name: &'static str,
    pub kind: &'static str,
    pub description: &'static str,
    pub template: &'static str,
}

pub const BUNDLED_MODS: &[BundledMod] = &[
    BundledMod {
        name: "reports",
        kind: "view",
        description: "Full-width sandboxed HTML report viewer scanning configured directories",
        template: include_str!("../mods/reports.toml"),
    },
    BundledMod {
        name: "agent-hook",
        kind: "action",
        description: "Example sidebar button triggering an external CLI or agent script",
        template: include_str!("../mods/agent-hook.example.toml"),
    },
    BundledMod {
        name: "b2-backup",
        kind: "action",
        description: "Example encrypted off-site vault backup trigger (Backblaze B2 / Restic)",
        template: include_str!("../mods/b2-backup.example.toml"),
    },
];

pub fn enable_mod(mods_dir: &Path, name: &str, force: bool) -> Result<std::path::PathBuf, String> {
    let Some(bundled) = BUNDLED_MODS.iter().find(|m| m.name == name) else {
        let avail = BUNDLED_MODS
            .iter()
            .map(|m| m.name)
            .collect::<Vec<_>>()
            .join(", ");
        return Err(format!("unknown bundled mod '{name}'. Available: {avail}"));
    };
    fs::create_dir_all(mods_dir).map_err(|e| format!("mkdir {}: {e}", mods_dir.display()))?;
    let dest = mods_dir.join(format!("{name}.toml"));
    if dest.exists() && !force {
        return Err(format!(
            "{} already exists (pass --force to overwrite)",
            dest.display()
        ));
    }
    fs::write(&dest, bundled.template).map_err(|e| format!("write {}: {e}", dest.display()))?;
    Ok(dest)
}

pub fn disable_mod(mods_dir: &Path, name: &str) -> Result<std::path::PathBuf, String> {
    let dest = mods_dir.join(format!("{name}.toml"));
    if !dest.exists() {
        return Err(format!("mod not enabled: {}", dest.display()));
    }
    fs::remove_file(&dest).map_err(|e| format!("remove {}: {e}", dest.display()))?;
    Ok(dest)
}

#[derive(Debug, Clone, Serialize)]
pub struct ModRunResult {
    pub id: String,
    pub ok: bool,
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub duration_ms: u128,
}

#[derive(Debug, Clone, Serialize)]
pub struct PublicModAction {
    pub id: String,
    pub label: String,
    pub placement: Vec<String>,
}

impl From<&ModAction> for PublicModAction {
    fn from(a: &ModAction) -> Self {
        Self {
            id: a.id.clone(),
            label: a.label.clone(),
            placement: a.placement.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct PublicModView {
    pub id: String,
    pub label: String,
    pub kind: String,
    pub url: Option<String>,
}

impl From<&ModView> for PublicModView {
    fn from(v: &ModView) -> Self {
        Self {
            id: v.id.clone(),
            label: v.label.clone(),
            kind: v.kind.clone(),
            url: v.url.clone(),
        }
    }
}

pub async fn run_mod_action(cfg: &Config, action: &ModAction) -> Result<ModRunResult, String> {
    let Some((prog, args)) = action.command.split_first() else {
        return Err(format!("mod '{}' has empty command", action.id));
    };
    let cwd = action.cwd.as_deref().unwrap_or(&cfg.vault);
    let start = std::time::Instant::now();

    let mut cmd = Command::new(prog);
    cmd.args(args)
        .current_dir(cwd)
        .env("FOLIO_VAULT", &cfg.vault)
        .env("FOLIO_SERVER_URL", format!("http://{}:{}", cfg.host, cfg.port));

    let out = tokio::time::timeout(Duration::from_secs(action.timeout_secs), cmd.output())
        .await
        .map_err(|_| format!("mod '{}' timed out after {}s", action.id, action.timeout_secs))?
        .map_err(|e| format!("spawn '{}': {e}", prog))?;

    Ok(ModRunResult {
        id: action.id.clone(),
        ok: out.status.success(),
        exit_code: out.status.code(),
        stdout: String::from_utf8_lossy(&out.stdout).trim().chars().take(2000).collect(),
        stderr: String::from_utf8_lossy(&out.stderr).trim().chars().take(2000).collect(),
        duration_ms: start.elapsed().as_millis(),
    })
}
