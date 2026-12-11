use crate::vault::{atomic_write, sha256_str};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};
use walkdir::WalkDir;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum ReportKeepState {
    #[default]
    Unmarked,
    Saved,
    Pinned,
    PinnedAndSaved,
}

impl ReportKeepState {
    pub fn from_flags(pinned: bool, saved: bool) -> Self {
        match (pinned, saved) {
            (false, false) => Self::Unmarked,
            (false, true) => Self::Saved,
            (true, false) => Self::Pinned,
            (true, true) => Self::PinnedAndSaved,
        }
    }

    pub fn is_pinned(self) -> bool {
        matches!(self, Self::Pinned | Self::PinnedAndSaved)
    }

    pub fn is_saved(self) -> bool {
        matches!(self, Self::Saved | Self::PinnedAndSaved)
    }

    pub fn is_protected(self) -> bool {
        !matches!(self, Self::Unmarked)
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ReportEntry {
    pub id: String,
    pub title: String,
    pub rel_path: String,
    pub root_label: String,
    pub mtime: i64,
    pub size: u64,
    pub pinned: bool,
    pub saved: bool,
    pub keep_state: ReportKeepState,
    #[serde(skip)]
    pub abs_path: PathBuf,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PinnedReport {
    pub id: String,
    #[serde(default)]
    pub abs_path: String,
    #[serde(default)]
    pub rel_path: String,
    pub pinned_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SavedReport {
    pub id: String,
    #[serde(default)]
    pub abs_path: String,
    #[serde(default)]
    pub rel_path: String,
    pub saved_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct ReportState {
    #[serde(default)]
    pub pins: Vec<PinnedReport>,
    #[serde(default)]
    pub saved: Vec<SavedReport>,
}

pub fn now_unix_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn load_report_state(path: &Path) -> ReportState {
    let Ok(raw) = fs::read_to_string(path) else {
        return ReportState::default();
    };
    if let Ok(state) = serde_json::from_str::<ReportState>(&raw) {
        return state;
    }
    let pins = serde_json::from_str::<Vec<PinnedReport>>(&raw).unwrap_or_default();
    ReportState {
        pins,
        saved: Vec::new(),
    }
}

pub fn save_report_state(path: &Path, state: &ReportState) -> Result<(), String> {
    let mut json = serde_json::to_string_pretty(state)
        .map_err(|e| format!("serialize report state: {e}"))?;
    json.push('\n');
    atomic_write(path, json.as_bytes())
}

/// Enrich pin entries with `abs_path` and `rel_path` when their ID matches a discovered report.
/// Preserves unknown IDs untouched. Returns `true` if any entry was updated.
pub fn enrich_pins(pins: &mut [PinnedReport], reports: &[ReportEntry]) -> bool {
    let mut changed = false;
    for pin in pins.iter_mut() {
        if let Some(rep) = reports.iter().find(|r| r.id == pin.id) {
            let abs = rep.abs_path.to_string_lossy();
            if pin.abs_path != abs.as_ref() {
                pin.abs_path = abs.into_owned();
                changed = true;
            }
            if pin.rel_path != rep.rel_path {
                pin.rel_path = rep.rel_path.clone();
                changed = true;
            }
        }
    }
    changed
}

/// Enrich saved report entries with `abs_path` and `rel_path` when their ID matches a discovered report.
/// Preserves unknown IDs untouched. Returns `true` if any entry was updated.
pub fn enrich_saved(saved: &mut [SavedReport], reports: &[ReportEntry]) -> bool {
    let mut changed = false;
    for item in saved.iter_mut() {
        if let Some(rep) = reports.iter().find(|r| r.id == item.id) {
            let abs = rep.abs_path.to_string_lossy();
            if item.abs_path != abs.as_ref() {
                item.abs_path = abs.into_owned();
                changed = true;
            }
            if item.rel_path != rep.rel_path {
                item.rel_path = rep.rel_path.clone();
                changed = true;
            }
        }
    }
    changed
}

pub fn enrich_report_state(state: &mut ReportState, reports: &[ReportEntry]) -> bool {
    let pins_changed = enrich_pins(&mut state.pins, reports);
    let saved_changed = enrich_saved(&mut state.saved, reports);
    pins_changed || saved_changed
}

/// Set or unset a report pin in-place, enriching path metadata if the report is discovered.
pub fn set_pin(
    pins: &mut Vec<PinnedReport>,
    id: &str,
    pinned: bool,
    reports: &[ReportEntry],
    now: i64,
) {
    let id = id.trim();
    if id.is_empty() {
        return;
    }
    if pinned {
        if let Some(existing) = pins.iter_mut().find(|p| p.id == id) {
            if let Some(rep) = reports.iter().find(|r| r.id == id) {
                existing.abs_path = rep.abs_path.to_string_lossy().into_owned();
                existing.rel_path = rep.rel_path.clone();
            }
        } else {
            let (abs_path, rel_path) = reports
                .iter()
                .find(|r| r.id == id)
                .map(|r| (r.abs_path.to_string_lossy().into_owned(), r.rel_path.clone()))
                .unwrap_or_default();
            pins.push(PinnedReport {
                id: id.to_string(),
                abs_path,
                rel_path,
                pinned_at: now,
            });
        }
    } else {
        pins.retain(|p| p.id != id);
    }
}

/// Set or unset a saved report entry in-place, enriching path metadata if the report is discovered.
pub fn set_saved(
    saved: &mut Vec<SavedReport>,
    id: &str,
    is_saved: bool,
    reports: &[ReportEntry],
    now: i64,
) {
    let id = id.trim();
    if id.is_empty() {
        return;
    }
    if is_saved {
        if let Some(existing) = saved.iter_mut().find(|s| s.id == id) {
            if let Some(rep) = reports.iter().find(|r| r.id == id) {
                existing.abs_path = rep.abs_path.to_string_lossy().into_owned();
                existing.rel_path = rep.rel_path.clone();
            }
        } else {
            let (abs_path, rel_path) = reports
                .iter()
                .find(|r| r.id == id)
                .map(|r| (r.abs_path.to_string_lossy().into_owned(), r.rel_path.clone()))
                .unwrap_or_default();
            saved.push(SavedReport {
                id: id.to_string(),
                abs_path,
                rel_path,
                saved_at: now,
            });
        }
    } else {
        saved.retain(|s| s.id != id);
    }
}

/// Merge legacy client pin IDs into server pins without removing existing server pins.
/// Returns `true` if any pin was added or enriched.
pub fn sync_pins(
    pins: &mut Vec<PinnedReport>,
    ids: &[String],
    reports: &[ReportEntry],
    now: i64,
) -> bool {
    let mut changed = false;
    for raw in ids {
        let id = raw.trim();
        if id.is_empty() || pins.iter().any(|p| p.id == id) {
            continue;
        }
        let (abs_path, rel_path) = reports
            .iter()
            .find(|r| r.id == id)
            .map(|r| (r.abs_path.to_string_lossy().into_owned(), r.rel_path.clone()))
            .unwrap_or_default();
        pins.push(PinnedReport {
            id: id.to_string(),
            abs_path,
            rel_path,
            pinned_at: now,
        });
        changed = true;
    }
    if enrich_pins(pins, reports) {
        changed = true;
    }
    changed
}

fn title_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?is)<title[^>]*>(.*?)</title>").unwrap())
}

fn expand_root_glob(root: &Path) -> Vec<(String, PathBuf)> {
    let s = root.to_string_lossy();
    if let Some((prefix, suffix)) = s.split_once("/*/") {
        let base = Path::new(prefix);
        let mut matched = Vec::new();
        if let Ok(entries) = fs::read_dir(base) {
            for e in entries.flatten() {
                if !e.path().is_dir() {
                    continue;
                }
                let name = e.file_name().to_string_lossy().to_string();
                if name.starts_with('.') {
                    continue;
                }
                let candidate = e.path().join(suffix);
                if candidate.is_dir() {
                    matched.push((name, candidate));
                }
            }
        }
        return matched;
    }
    if root.exists() {
        let label = root
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("reports")
            .to_string();
        return vec![(label, root.to_path_buf())];
    }
    vec![]
}

pub fn discover_reports(vault: &Path, extra_roots: &[PathBuf], ignore: &[String]) -> Vec<ReportEntry> {
    let mut roots: Vec<(String, PathBuf)> = Vec::new();
    roots.push(("vault".into(), vault.to_path_buf()));
    for r in extra_roots {
        roots.extend(expand_root_glob(r));
    }

    let mut out = Vec::new();
    for (label, root) in roots {
        for entry in WalkDir::new(&root)
            .max_depth(4)
            .follow_links(false)
            .into_iter()
            .filter_entry(|e| {
                if e.depth() == 0 {
                    return true;
                }
                let name = e.file_name().to_string_lossy();
                !name.starts_with('.') && name != "node_modules" && name != "target"
            })
            .flatten()
        {
            if !entry.file_type().is_file() {
                continue;
            }
            let ext = entry
                .path()
                .extension()
                .and_then(|s| s.to_str())
                .unwrap_or("");
            if !ext.eq_ignore_ascii_case("html") {
                continue;
            }
            let Ok(rel_os) = entry.path().strip_prefix(&root) else {
                continue;
            };
            let rel = rel_os.to_string_lossy().replace('\\', "/");
            if ignore.iter().any(|pat| rel.contains(pat)) {
                continue;
            }
            let Ok(meta) = fs::metadata(entry.path()) else {
                continue;
            };
            let mtime = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            let title = extract_html_title(entry.path()).unwrap_or_else(|| {
                entry
                    .path()
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or(&rel)
                    .to_string()
            });
            let id = sha256_str(&entry.path().to_string_lossy())[..12].to_string();
            out.push(ReportEntry {
                id,
                title,
                rel_path: rel,
                root_label: label.clone(),
                mtime,
                size: meta.len(),
                pinned: false,
                saved: false,
                keep_state: ReportKeepState::Unmarked,
                abs_path: entry.path().to_path_buf(),
            });
        }
    }

    out.sort_by(|a, b| b.mtime.cmp(&a.mtime).then_with(|| a.rel_path.cmp(&b.rel_path)));
    out
}

fn extract_html_title(path: &Path) -> Option<String> {
    let mut f = File::open(path).ok()?;
    let mut buf = Vec::with_capacity(4096);
    f.by_ref().take(4096).read_to_end(&mut buf).ok()?;
    let head = String::from_utf8_lossy(&buf);
    extract_html_title_from_html(&head)
}

fn extract_html_title_from_html(head: &str) -> Option<String> {
    let cap = title_re().captures(head)?;
    let decoded = html_escape::decode_html_entities(&cap[1]);
    let t = decoded.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.is_empty() { None } else { Some(t) }
}

#[cfg(test)]
mod tests {
    use super::{
        enrich_report_state, extract_html_title_from_html, load_report_state, save_report_state,
        set_pin, set_saved, ReportEntry, ReportKeepState, ReportState,
    };
    use std::path::PathBuf;
    use tempfile::TempDir;

    #[test]
    fn decodes_named_and_numeric_html_entities() {
        assert_eq!(
            extract_html_title_from_html(
                "<title>Tier 1 Customer UI &mdash; Live Visual &amp; Interactive Review</title>"
            )
            .as_deref(),
            Some("Tier 1 Customer UI — Live Visual & Interactive Review")
        );
        assert_eq!(
            extract_html_title_from_html(
                "<title>Acts 1&ndash;10 &middot; DON&#x27;T-SHIP &#8212; &#X2014; &quot;OK&quot; &lt;a&gt; &rarr;</title>"
            )
            .as_deref(),
            Some("Acts 1–10 · DON'T-SHIP — — \"OK\" <a> →")
        );
    }

    #[test]
    fn decodes_once_and_preserves_bare_ampersands() {
        assert_eq!(
            extract_html_title_from_html("<title>R&D & Analysis &amp;mdash; &#999999999;</title>")
                .as_deref(),
            Some("R&D & Analysis &mdash; &#999999999;")
        );
    }

    #[test]
    fn collapses_decoded_whitespace_and_rejects_blank_titles() {
        assert_eq!(
            extract_html_title_from_html("<title>&nbsp;  A&nbsp;&nbsp;B&#10;C  </title>")
                .as_deref(),
            Some("A B C")
        );
        assert_eq!(
            extract_html_title_from_html("<title>&nbsp;  &#160;\n</title>"),
            None
        );
    }

    #[test]
    fn loads_legacy_pins_and_persists_pins_and_saved_independently() {
        let dir = TempDir::new().unwrap();
        let state_path = dir.path().join("pinned-reports.json");

        // Legacy object without "saved" key loads cleanly with empty saved list
        std::fs::write(
            &state_path,
            r#"{"pins":[{"id":"aaa111222333","abs_path":"","rel_path":"","pinned_at":100}]}"#,
        )
        .unwrap();
        let mut state = load_report_state(&state_path);
        assert_eq!(state.pins.len(), 1);
        assert!(state.saved.is_empty());

        let rep_a = ReportEntry {
            id: "aaa111222333".into(),
            title: "Alpha".into(),
            rel_path: "alpha/report.html".into(),
            root_label: "reports".into(),
            mtime: 200,
            size: 10,
            pinned: false,
            saved: false,
            keep_state: ReportKeepState::Unmarked,
            abs_path: PathBuf::from("/tmp/alpha/report.html"),
        };
        let rep_b = ReportEntry {
            id: "bbb444555666".into(),
            title: "Beta".into(),
            rel_path: "beta/report.html".into(),
            root_label: "reports".into(),
            mtime: 300,
            size: 20,
            pinned: false,
            saved: false,
            keep_state: ReportKeepState::Unmarked,
            abs_path: PathBuf::from("/tmp/beta/report.html"),
        };
        let reports = vec![rep_a, rep_b];

        // Save beta without pinning it, enrich both
        set_saved(&mut state.saved, "bbb444555666", true, &reports, 500);
        assert!(enrich_report_state(&mut state, &reports));
        assert_eq!(state.pins[0].abs_path, "/tmp/alpha/report.html");
        assert_eq!(state.saved.len(), 1);
        assert_eq!(state.saved[0].abs_path, "/tmp/beta/report.html");
        assert_eq!(state.saved[0].rel_path, "beta/report.html");
        assert_eq!(state.saved[0].saved_at, 500);

        // Save and reload round-trip
        save_report_state(&state_path, &state).unwrap();
        let reloaded = load_report_state(&state_path);
        assert_eq!(reloaded, state);

        // Unpinning alpha leaves saved beta untouched, and unsaving beta leaves pins untouched
        let mut next: ReportState = reloaded;
        set_pin(&mut next.pins, "aaa111222333", false, &reports, 600);
        assert!(next.pins.is_empty());
        assert_eq!(next.saved.len(), 1);
        set_saved(&mut next.saved, "bbb444555666", false, &reports, 601);
        assert!(next.saved.is_empty());

        assert_eq!(ReportKeepState::from_flags(false, false), ReportKeepState::Unmarked);
        assert!(!ReportKeepState::Unmarked.is_protected());
        assert_eq!(ReportKeepState::from_flags(false, true), ReportKeepState::Saved);
        assert!(ReportKeepState::Saved.is_saved() && !ReportKeepState::Saved.is_pinned() && ReportKeepState::Saved.is_protected());
        assert_eq!(ReportKeepState::from_flags(true, false), ReportKeepState::Pinned);
        assert!(ReportKeepState::Pinned.is_pinned() && !ReportKeepState::Pinned.is_saved() && ReportKeepState::Pinned.is_protected());
        assert_eq!(ReportKeepState::from_flags(true, true), ReportKeepState::PinnedAndSaved);
        assert!(ReportKeepState::PinnedAndSaved.is_pinned() && ReportKeepState::PinnedAndSaved.is_saved());
    }
}
