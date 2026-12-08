use crate::vault::{atomic_write, sha256_str};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};
use walkdir::WalkDir;

#[derive(Debug, Clone, Serialize)]
pub struct ReportEntry {
    pub id: String,
    pub title: String,
    pub rel_path: String,
    pub root_label: String,
    pub mtime: i64,
    pub size: u64,
    pub pinned: bool,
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

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct PinnedReportsFile {
    #[serde(default)]
    pins: Vec<PinnedReport>,
}

pub fn now_unix_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn load_pinned_reports(path: &Path) -> Vec<PinnedReport> {
    let Ok(raw) = fs::read_to_string(path) else {
        return Vec::new();
    };
    if let Ok(file) = serde_json::from_str::<PinnedReportsFile>(&raw) {
        return file.pins;
    }
    serde_json::from_str::<Vec<PinnedReport>>(&raw).unwrap_or_default()
}

pub fn save_pinned_reports(path: &Path, pins: &[PinnedReport]) -> Result<(), String> {
    let payload = PinnedReportsFile {
        pins: pins.to_vec(),
    };
    let mut json = serde_json::to_string_pretty(&payload)
        .map_err(|e| format!("serialize pins: {e}"))?;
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
    use super::extract_html_title_from_html;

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
}
