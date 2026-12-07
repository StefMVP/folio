use chrono::Local;
use regex::Regex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Heading {
    pub level: u8,
    pub text: String,
    pub line: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParsedNote {
    pub title: String,
    pub frontmatter: BTreeMap<String, serde_json::Value>,
    pub tags: Vec<String>,
    pub outgoing_links: Vec<String>,
    pub headings: Vec<Heading>,
    pub word_count: usize,
    pub excerpt: String,
}

pub fn sha256_bytes(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    hex::encode(h.finalize())
}

pub fn sha256_str(s: &str) -> String {
    sha256_bytes(s.as_bytes())
}

/// Normalize and validate a vault-relative path. Rejects traversal, absolute paths, and dotfiles.
pub fn clean_rel_path(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim().trim_start_matches('/');
    if trimmed.is_empty() {
        return Err("empty path".into());
    }
    let mut parts: Vec<String> = Vec::new();
    for comp in Path::new(trimmed).components() {
        match comp {
            Component::Normal(os) => {
                let s = os.to_string_lossy();
                if s.starts_with('.') {
                    return Err(format!("hidden path not allowed: {trimmed}"));
                }
                parts.push(s.into_owned());
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(format!("invalid path: {trimmed}"));
            }
        }
    }
    if parts.is_empty() {
        return Err("empty path".into());
    }
    Ok(parts.join("/"))
}

pub fn resolve_vault_path(vault: &Path, rel: &str) -> Result<(String, PathBuf), String> {
    let clean = clean_rel_path(rel)?;
    let full = vault.join(&clean);
    Ok((clean, full))
}

pub fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("mkdir {}: {e}", parent.display()))?;
    }
    let tmp = path.with_extension(format!(
        "folio-tmp-{}",
        std::process::id()
    ));
    fs::write(&tmp, bytes).map_err(|e| format!("write tmp: {e}"))?;
    fs::rename(&tmp, path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("rename tmp: {e}")
    })
}

#[derive(Debug)]
pub enum WriteOutcome {
    Written { sha256: String, merged: bool },
    Conflict { current_sha256: String, diff: String },
}

/// Write with optional optimistic concurrency (`base_sha256`) and automatic 3-way merge.
pub fn write_note_safe(
    path: &Path,
    new_content: &str,
    base_sha256: Option<&str>,
    base_content: Option<&str>,
) -> Result<WriteOutcome, String> {
    if let Some(expected) = base_sha256
        && path.exists() {
            let current = fs::read_to_string(path).map_err(|e| format!("read current: {e}"))?;
            let current_sha = sha256_str(&current);
            if current_sha != expected {
                if let Some(orig) = base_content {
                    match diffy::merge(orig, &current, new_content) {
                        Ok(merged) => {
                            atomic_write(path, merged.as_bytes())?;
                            return Ok(WriteOutcome::Written {
                                sha256: sha256_str(&merged),
                                merged: true,
                            });
                        }
                        Err(conflict) => {
                            return Ok(WriteOutcome::Conflict {
                                current_sha256: current_sha,
                                diff: conflict,
                            });
                        }
                    }
                }
                let patch = diffy::create_patch(&current, new_content);
                return Ok(WriteOutcome::Conflict {
                    current_sha256: current_sha,
                    diff: patch.to_string(),
                });
            }
        }
    atomic_write(path, new_content.as_bytes())?;
    Ok(WriteOutcome::Written {
        sha256: sha256_str(new_content),
        merged: false,
    })
}

pub fn move_to_trash(vault: &Path, rel: &str) -> Result<String, String> {
    let (clean, full) = resolve_vault_path(vault, rel)?;
    if !full.exists() {
        return Err(format!("not found: {clean}"));
    }
    let trash_root = vault.join(".trash");
    let mut dest = trash_root.join(&clean);
    if dest.exists() {
        let stamp = Local::now().format("%Y%m%d-%H%M%S");
        let stem = dest
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("note");
        let ext = dest.extension().and_then(|s| s.to_str()).unwrap_or("md");
        dest = dest.with_file_name(format!("{stem}-{stamp}.{ext}"));
    }
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("mkdir trash: {e}"))?;
    }
    fs::rename(&full, &dest).map_err(|e| format!("trash rename: {e}"))?;
    Ok(clean)
}

pub fn split_frontmatter(content: &str) -> (BTreeMap<String, serde_json::Value>, &str) {
    let normalized = content.strip_prefix('\u{feff}').unwrap_or(content);
    let Some(rest) = normalized
        .strip_prefix("---\n")
        .or_else(|| normalized.strip_prefix("---\r\n"))
    else {
        return (BTreeMap::new(), content);
    };

    if let Some(idx) = rest.find("\n---") {
        let yaml_str = &rest[..idx];
        let after = &rest[idx + 4..];
        let body = after
            .strip_prefix("\r\n")
            .or_else(|| after.strip_prefix('\n'))
            .unwrap_or(after);
        let map = serde_yaml::from_str::<BTreeMap<String, serde_json::Value>>(yaml_str)
            .unwrap_or_default();
        return (map, body);
    }
    (BTreeMap::new(), content)
}

fn wikilink_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"!?\[\[([^\[\]\n]+)\]\]").unwrap())
}

fn inline_tag_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?:^|[\s(])#([A-Za-z][A-Za-z0-9_/-]*)").unwrap())
}

pub fn parse_markdown(rel_path: &str, content: &str) -> ParsedNote {
    let (frontmatter, body) = split_frontmatter(content);

    let mut headings = Vec::new();
    let mut h1_title: Option<String> = None;
    let mut in_code = false;
    let mut excerpt_lines = Vec::new();

    for (idx, line) in body.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            in_code = !in_code;
            continue;
        }
        if in_code {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix('#') {
            let hashes = 1 + rest.chars().take_while(|c| *c == '#').count();
            if hashes <= 6 {
                let text = trimmed[hashes..].trim().to_string();
                if !text.is_empty() {
                    if hashes == 1 && h1_title.is_none() {
                        h1_title = Some(text.clone());
                    }
                    headings.push(Heading {
                        level: hashes as u8,
                        text,
                        line: idx + 1,
                    });
                }
            }
        } else if !trimmed.is_empty()
            && !trimmed.starts_with("%%")
            && excerpt_lines.len() < 2
        {
            excerpt_lines.push(trimmed.to_string());
        }
    }

    let file_stem = Path::new(rel_path)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(rel_path)
        .to_string();
    let title = h1_title.unwrap_or(file_stem);

    // Tags from frontmatter + inline #tags
    let mut tags: Vec<String> = Vec::new();
    if let Some(v) = frontmatter.get("tags") {
        match v {
            serde_json::Value::Array(arr) => {
                for item in arr {
                    if let Some(s) = item.as_str() {
                        let t = s.trim().trim_start_matches('#').to_string();
                        if !t.is_empty() && !tags.contains(&t) {
                            tags.push(t);
                        }
                    }
                }
            }
            serde_json::Value::String(s) => {
                for part in s.split([',', ' ']) {
                    let t = part.trim().trim_start_matches('#').to_string();
                    if !t.is_empty() && !tags.contains(&t) {
                        tags.push(t);
                    }
                }
            }
            _ => {}
        }
    }
    for cap in inline_tag_re().captures_iter(body) {
        let t = cap[1].to_string();
        if !tags.contains(&t) {
            tags.push(t);
        }
    }

    // Outgoing wikilinks (strip alias `|...` or table-escaped `\|...` and heading `#...`)
    let mut outgoing_links = Vec::new();
    for cap in wikilink_re().captures_iter(body) {
        let raw = &cap[1];
        let target = raw.split('|').next().unwrap_or(raw).trim_end_matches('\\');
        let target = target.split('#').next().unwrap_or(target).trim_end_matches('\\').trim();
        if !target.is_empty() && !outgoing_links.iter().any(|x| x == target) {
            outgoing_links.push(target.to_string());
        }
    }

    let word_count = body.split_whitespace().count();
    let excerpt = excerpt_lines.join(" ").chars().take(180).collect();

    ParsedNote {
        title,
        frontmatter,
        tags,
        outgoing_links,
        headings,
        word_count,
        excerpt,
    }
}

/// Rewrite incoming wikilinks pointing to `old_rel` so they point to `new_rel`.
pub fn rewrite_wikilinks(content: &str, old_rel: &str, new_rel: &str) -> (String, usize) {
    let old_no_ext = old_rel.strip_suffix(".md").unwrap_or(old_rel);
    let new_no_ext = new_rel.strip_suffix(".md").unwrap_or(new_rel);
    let old_base = Path::new(old_no_ext)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(old_no_ext);

    let mut count = 0usize;
    let out = wikilink_re()
        .replace_all(content, |caps: &regex::Captures| {
            let full = &caps[0];
            let bang = if full.starts_with('!') { "!" } else { "" };
            let inner = &caps[1];
            let (target_and_head, pipe_sep, alias) = match inner.split_once('|') {
                Some((l, r)) => {
                    if let Some(stripped) = l.strip_suffix('\\') {
                        (stripped, "\\|", Some(r))
                    } else {
                        (l, "|", Some(r))
                    }
                }
                None => (inner, "|", None),
            };
            let (target, head) = match target_and_head.split_once('#') {
                Some((l, r)) => (l.trim(), Some(r)),
                None => (target_and_head.trim(), None),
            };
            let target_no_ext = target.strip_suffix(".md").unwrap_or(target);
            if target_no_ext.eq_ignore_ascii_case(old_no_ext)
                || target_no_ext.eq_ignore_ascii_case(old_base)
            {
                count += 1;
                let mut rebuilt = String::from(new_no_ext);
                if let Some(h) = head {
                    rebuilt.push('#');
                    rebuilt.push_str(h);
                }
                if let Some(a) = alias {
                    rebuilt.push_str(pipe_sep);
                    rebuilt.push_str(a);
                }
                format!("{bang}[[{rebuilt}]]")
            } else {
                full.to_string()
            }
        })
        .into_owned();
    (out, count)
}

pub fn sanitize_filename(title: &str) -> String {
    let cleaned: String = title
        .trim()
        .chars()
        .map(|c| match c {
            '/' | '\\' | '\0' | '?' | '*' | '"' | '<' | '>' | '|' => '-',
            _ => c,
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.');
    if trimmed.is_empty() {
        format!("Note {}", Local::now().format("%Y-%m-%d %H%M%S"))
    } else {
        trimmed.chars().take(120).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_rewrites_table_escaped_wikilinks() {
        let parsed = parse_markdown(
            "Reference/Test.md",
            "---\ntags: [agents]\n---\n# Test\n\n| Col |\n| --- |\n| [[Projects/Foo\\|Foo label]] |\n",
        );
        assert_eq!(parsed.outgoing_links, vec!["Projects/Foo".to_string()]);

        let (rewritten, n) = rewrite_wikilinks(
            "| [[Projects/Foo\\|Foo label]] |",
            "Projects/Foo.md",
            "Reference/Foo.md",
        );
        assert_eq!(n, 1);
        assert_eq!(rewritten, "| [[Reference/Foo\\|Foo label]] |");
    }
}
