use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    #[serde(default = "default_vault")]
    pub vault: PathBuf,
    #[serde(default = "default_host")]
    pub host: String,
    #[serde(default = "default_port")]
    pub port: u16,
    #[serde(default = "default_inbox")]
    pub inbox_folder: String,
    #[serde(default = "default_attachments")]
    pub attachments_folder: String,
    #[serde(default = "default_board")]
    pub board_path: String,
    #[serde(default = "default_time_format")]
    pub time_format: String,
    #[serde(default)]
    pub right_sidebar: bool,
    #[serde(default = "default_hidden")]
    pub hidden_paths: Vec<String>,
    #[serde(default)]
    pub pinned_paths: Vec<String>,
    #[serde(default)]
    pub capture_default: Option<String>,
    #[serde(default)]
    pub report_roots: Vec<PathBuf>,
    #[serde(default)]
    pub report_ignore: Vec<String>,
    #[serde(default)]
    pub pinned_reports_path: Option<PathBuf>,
    #[serde(default)]
    pub allowed_logins: Vec<String>,
    #[serde(default)]
    pub allowed_devices: Vec<String>,
    #[serde(default)]
    pub mods_dir: Option<PathBuf>,
    #[serde(default)]
    pub actions: Vec<ModAction>,
    #[serde(default)]
    pub views: Vec<ModView>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModAction {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub placement: Vec<String>,
    pub command: Vec<String>,
    #[serde(default = "default_timeout")]
    pub timeout_secs: u64,
    #[serde(default)]
    pub cwd: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModView {
    pub id: String,
    pub label: String,
    pub kind: String,
    #[serde(default)]
    pub roots: Vec<PathBuf>,
    #[serde(default)]
    pub ignore: Vec<String>,
    #[serde(default)]
    pub url: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
struct ModFile {
    #[serde(default)]
    actions: Vec<ModAction>,
    #[serde(default)]
    views: Vec<ModView>,
}

fn default_vault() -> PathBuf {
    expand_tilde(Path::new("~/Notes"))
}
fn default_host() -> String {
    "127.0.0.1".to_string()
}
fn default_port() -> u16 {
    7795
}
fn default_inbox() -> String {
    "Inbox".to_string()
}
fn default_attachments() -> String {
    "attachments".to_string()
}
fn default_board() -> String {
    "TODO.md".to_string()
}
fn default_time_format() -> String {
    "12h".to_string()
}
fn default_hidden() -> Vec<String> {
    vec![
        "attachments".into(),
        "_system".into(),
        "AGENTS.md".into(),
        "CLAUDE.md".into(),
    ]
}
fn default_timeout() -> u64 {
    60
}

impl Default for Config {
    fn default() -> Self {
        Self {
            vault: default_vault(),
            host: default_host(),
            port: default_port(),
            inbox_folder: default_inbox(),
            attachments_folder: default_attachments(),
            board_path: default_board(),
            time_format: default_time_format(),
            right_sidebar: false,
            hidden_paths: default_hidden(),
            pinned_paths: vec![],
            capture_default: None,
            report_roots: vec![],
            report_ignore: vec![],
            pinned_reports_path: None,
            allowed_logins: vec![],
            allowed_devices: vec![],
            mods_dir: None,
            actions: vec![],
            views: vec![],
        }
    }
}

pub fn expand_tilde(path: &Path) -> PathBuf {
    let s = path.to_string_lossy();
    if let Some(rest) = s.strip_prefix("~/") {
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home).join(rest);
        }
    } else if s == "~"
        && let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home);
        }
    path.to_path_buf()
}

pub fn default_config_path() -> PathBuf {
    if let Ok(p) = std::env::var("FOLIO_CONFIG") {
        return expand_tilde(Path::new(&p));
    }
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        return PathBuf::from(xdg).join("folio/config.toml");
    }
    expand_tilde(Path::new("~/.config/folio/config.toml"))
}

impl Config {
    pub fn load(path: Option<&Path>) -> Result<Self, String> {
        let cfg_path = path
            .map(expand_tilde)
            .unwrap_or_else(default_config_path);

        let mut cfg = if cfg_path.exists() {
            let raw = std::fs::read_to_string(&cfg_path)
                .map_err(|e| format!("read {}: {e}", cfg_path.display()))?;
            toml::from_str::<Config>(&raw)
                .map_err(|e| format!("parse {}: {e}", cfg_path.display()))?
        } else {
            Config::default()
        };

        cfg.vault = expand_tilde(&cfg.vault);
        cfg.report_roots = cfg.report_roots.iter().map(|p| expand_tilde(p)).collect();
        cfg.pinned_reports_path = cfg.pinned_reports_path.as_deref().map(expand_tilde);

        let mods_dir = cfg
            .mods_dir
            .as_deref()
            .map(expand_tilde)
            .or_else(|| cfg_path.parent().map(|p| p.join("mods")));

        if let Some(dir) = mods_dir
            && dir.is_dir()
                && let Ok(entries) = std::fs::read_dir(&dir) {
                    let mut paths: Vec<PathBuf> = entries
                        .flatten()
                        .map(|e| e.path())
                        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("toml"))
                        .collect();
                    paths.sort();
                    for p in paths {
                        if let Ok(raw) = std::fs::read_to_string(&p)
                            && let Ok(mf) = toml::from_str::<ModFile>(&raw) {
                                for mut act in mf.actions {
                                    act.cwd = act.cwd.as_deref().map(expand_tilde);
                                    if !cfg.actions.iter().any(|a| a.id == act.id) {
                                        cfg.actions.push(act);
                                    }
                                }
                                for mut view in mf.views {
                                    view.roots = view.roots.iter().map(|r| expand_tilde(r)).collect();
                                    if !cfg.views.iter().any(|v| v.id == view.id) {
                                        cfg.views.push(view);
                                    }
                                }
                            }
                    }
                }

        for act in &mut cfg.actions {
            act.cwd = act.cwd.as_deref().map(expand_tilde);
        }
        for view in &mut cfg.views {
            view.roots = view.roots.iter().map(|r| expand_tilde(r)).collect();
        }

        Ok(cfg)
    }

    pub fn resolved_mods_dir(config_path: Option<&Path>) -> PathBuf {
        let cfg_path = config_path
            .map(expand_tilde)
            .unwrap_or_else(default_config_path);
        cfg_path
            .parent()
            .map(|p| p.join("mods"))
            .unwrap_or_else(|| expand_tilde(Path::new("~/.config/folio/mods")))
    }

    pub fn effective_report_roots(&self) -> Vec<PathBuf> {
        let mut roots = self.report_roots.clone();
        for v in &self.views {
            if v.kind == "html-reports" {
                for r in &v.roots {
                    if !roots.contains(r) {
                        roots.push(r.clone());
                    }
                }
            }
        }
        roots
    }

    pub fn effective_report_ignore(&self) -> Vec<String> {
        let mut ignore = self.report_ignore.clone();
        for v in &self.views {
            if v.kind == "html-reports" {
                for pat in &v.ignore {
                    if !ignore.contains(pat) {
                        ignore.push(pat.clone());
                    }
                }
            }
        }
        ignore
    }

    pub fn resolved_pinned_reports_path(&self) -> PathBuf {
        if let Some(p) = &self.pinned_reports_path {
            return expand_tilde(p);
        }
        if let Ok(p) = std::env::var("FOLIO_PINS_PATH")
            && !p.trim().is_empty()
        {
            return expand_tilde(Path::new(p.trim()));
        }
        if let Ok(xdg) = std::env::var("XDG_DATA_HOME")
            && !xdg.trim().is_empty()
        {
            return PathBuf::from(xdg.trim()).join("folio/pinned-reports.json");
        }
        expand_tilde(Path::new("~/.local/share/folio/pinned-reports.json"))
    }
}
