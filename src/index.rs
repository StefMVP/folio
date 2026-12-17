use crate::vault::{parse_markdown, sha256_str, Heading, NoteTitleSource};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::Path;
use std::time::UNIX_EPOCH;
use walkdir::WalkDir;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NoteMeta {
    pub path: String,
    pub title: String,
    pub title_source: NoteTitleSource,
    pub folder: String,
    pub frontmatter: BTreeMap<String, serde_json::Value>,
    pub tags: Vec<String>,
    pub outgoing_links: Vec<String>,
    pub backlinks: Vec<String>,
    pub headings: Vec<Heading>,
    pub word_count: usize,
    pub excerpt: String,
    pub mtime: i64,
    pub size: u64,
    pub sha256: String,
    pub is_base: bool,
    pub is_board: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct SearchHit {
    pub path: String,
    pub title: String,
    pub folder: String,
    pub tags: Vec<String>,
    pub snippet: String,
    pub sha256: String,
    pub score: i32,
}

#[derive(Debug, Default)]
pub struct VaultIndex {
    pub notes: Vec<NoteMeta>,
    pub by_path: HashMap<String, usize>,
    pub bodies: HashMap<String, String>,
    pub bases: Vec<String>,
    pub built_ms: u128,
}

impl VaultIndex {
    pub fn build(vault: &Path) -> Self {
        let start = std::time::Instant::now();
        let mut notes = Vec::new();
        let mut bodies = HashMap::new();
        let mut bases = Vec::new();

        for entry in WalkDir::new(vault)
            .follow_links(false)
            .into_iter()
            .filter_entry(|e| {
                if e.depth() == 0 {
                    return true;
                }
                !e.file_name().to_string_lossy().starts_with('.')
            })
            .flatten()
        {
            if !entry.file_type().is_file() {
                continue;
            }
            let Ok(rel_os) = entry.path().strip_prefix(vault) else {
                continue;
            };
            let rel = rel_os.to_string_lossy().replace('\\', "/");
            let ext = entry
                .path()
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();

            if ext == "base" {
                bases.push(rel.clone());
                let meta = fs::metadata(entry.path()).ok();
                let mtime = meta
                    .as_ref()
                    .and_then(|m| m.modified().ok())
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_secs() as i64)
                    .unwrap_or(0);
                let content = fs::read_to_string(entry.path()).unwrap_or_default();
                let sha = sha256_str(&content);
                let title = entry
                    .path()
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or(&rel)
                    .to_string();
                let folder = parent_folder(&rel);
                notes.push(NoteMeta {
                    path: rel.clone(),
                    title,
                    title_source: NoteTitleSource::FilenameStem,
                    folder,
                    frontmatter: BTreeMap::new(),
                    tags: vec![],
                    outgoing_links: vec![],
                    backlinks: vec![],
                    headings: vec![],
                    word_count: 0,
                    excerpt: String::new(),
                    mtime,
                    size: content.len() as u64,
                    sha256: sha,
                    is_base: true,
                    is_board: false,
                });
                bodies.insert(rel, content);
                continue;
            }

            if ext != "md" {
                continue;
            }

            let Ok(content) = fs::read_to_string(entry.path()) else {
                continue;
            };
            let meta = fs::metadata(entry.path()).ok();
            let mtime = meta
                .as_ref()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            let parsed = parse_markdown(&rel, &content);
            let is_board = parsed
                .frontmatter
                .get("kanban-plugin")
                .and_then(|v| v.as_str())
                .map(|s| s == "board")
                .unwrap_or(false);
            let sha = sha256_str(&content);
            let folder = parent_folder(&rel);

            notes.push(NoteMeta {
                path: rel.clone(),
                title: parsed.title,
                title_source: parsed.title_source,
                folder,
                frontmatter: parsed.frontmatter,
                tags: parsed.tags,
                outgoing_links: parsed.outgoing_links,
                backlinks: vec![],
                headings: parsed.headings,
                word_count: parsed.word_count,
                excerpt: parsed.excerpt,
                mtime,
                size: content.len() as u64,
                sha256: sha,
                is_base: false,
                is_board,
            });
            bodies.insert(rel, content);
        }

        notes.sort_by(|a, b| b.mtime.cmp(&a.mtime).then_with(|| a.path.cmp(&b.path)));
        bases.sort();

        // Build lookup maps for backlink resolution
        let mut by_path = HashMap::with_capacity(notes.len());
        let mut by_stem: HashMap<String, Vec<String>> = HashMap::new();
        for (idx, n) in notes.iter().enumerate() {
            by_path.insert(n.path.clone(), idx);
            let no_ext = n.path.strip_suffix(".md").unwrap_or(&n.path).to_lowercase();
            by_stem.entry(no_ext).or_default().push(n.path.clone());
            if let Some(stem) = Path::new(&n.path)
                .file_stem()
                .and_then(|s| s.to_str())
                .map(|s| s.to_lowercase())
            {
                by_stem.entry(stem).or_default().push(n.path.clone());
            }
        }

        let mut incoming: HashMap<String, Vec<String>> = HashMap::new();
        for n in &notes {
            for target in &n.outgoing_links {
                let key = target.strip_suffix(".md").unwrap_or(target).to_lowercase();
                if let Some(targets) = by_stem.get(&key)
                    && let Some(resolved) = targets.first()
                        && resolved != &n.path {
                            let list = incoming.entry(resolved.clone()).or_default();
                            if !list.contains(&n.path) {
                                list.push(n.path.clone());
                            }
                        }
            }
        }
        for n in &mut notes {
            if let Some(bl) = incoming.remove(&n.path) {
                n.backlinks = bl;
            }
        }

        Self {
            notes,
            by_path,
            bodies,
            bases,
            built_ms: start.elapsed().as_millis(),
        }
    }

    pub fn resolve_link(&self, target: &str) -> Option<&NoteMeta> {
        let t = target.trim();
        let with_ext = if t.ends_with(".md") {
            t.to_string()
        } else {
            format!("{t}.md")
        };
        if let Some(&idx) = self.by_path.get(&with_ext) {
            return Some(&self.notes[idx]);
        }
        let lower = t.strip_suffix(".md").unwrap_or(t).to_lowercase();
        self.notes.iter().find(|n| {
            let no_ext = n.path.strip_suffix(".md").unwrap_or(&n.path).to_lowercase();
            if no_ext == lower {
                return true;
            }
            Path::new(&n.path)
                .file_stem()
                .and_then(|s| s.to_str())
                .map(|s| s.to_lowercase() == lower)
                .unwrap_or(false)
        })
    }

    pub fn search(
        &self,
        query: &str,
        tag: Option<&str>,
        folder: Option<&str>,
        limit: usize,
    ) -> Vec<SearchHit> {
        let q = query.trim().to_lowercase();
        let terms: Vec<&str> = q.split_whitespace().collect();
        let mut hits = Vec::new();

        for n in &self.notes {
            if let Some(t) = tag
                && !n.tags.iter().any(|x| x.eq_ignore_ascii_case(t)) {
                    continue;
                }
            if let Some(f) = folder {
                let prefix = format!("{}/", f.trim_end_matches('/'));
                if !n.path.starts_with(&prefix) && n.folder != f {
                    continue;
                }
            }

            let body = self.bodies.get(&n.path).map(|s| s.as_str()).unwrap_or("");
            let title_l = n.title.to_lowercase();
            let path_l = n.path.to_lowercase();
            let body_l = body.to_lowercase();

            if terms.is_empty() {
                hits.push(SearchHit {
                    path: n.path.clone(),
                    title: n.title.clone(),
                    folder: n.folder.clone(),
                    tags: n.tags.clone(),
                    snippet: n.excerpt.clone(),
                    sha256: n.sha256.clone(),
                    score: 1,
                });
                continue;
            }

            let mut score = 0i32;
            let mut all_match = true;
            for term in &terms {
                let mut matched_term = false;
                if title_l.contains(term) {
                    score += 40;
                    matched_term = true;
                }
                if path_l.contains(term) {
                    score += 20;
                    matched_term = true;
                }
                if n.tags.iter().any(|t| t.to_lowercase().contains(term)) {
                    score += 15;
                    matched_term = true;
                }
                if body_l.contains(term) {
                    score += 10;
                    matched_term = true;
                }
                if !matched_term {
                    all_match = false;
                    break;
                }
            }
            if !all_match {
                continue;
            }

            let snippet = extract_snippet(body, terms.first().copied().unwrap_or(""))
                .unwrap_or_else(|| n.excerpt.clone());

            hits.push(SearchHit {
                path: n.path.clone(),
                title: n.title.clone(),
                folder: n.folder.clone(),
                tags: n.tags.clone(),
                snippet,
                sha256: n.sha256.clone(),
                score,
            });
        }

        hits.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.path.cmp(&b.path)));
        hits.truncate(limit);
        hits
    }
}

fn parent_folder(rel: &str) -> String {
    match rel.rsplit_once('/') {
        Some((dir, _)) => dir.to_string(),
        None => String::new(),
    }
}

fn extract_snippet(body: &str, term: &str) -> Option<String> {
    if term.is_empty() {
        return None;
    }
    for line in body.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed == "---" {
            continue;
        }
        if trimmed.to_lowercase().contains(term) {
            return Some(trimmed.chars().take(180).collect());
        }
    }
    None
}
