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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoteTitleSource {
    LeadingH1,
    FilenameStem,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoteTitle {
    LeadingH1(String),
    FilenameStem(String),
}

impl NoteTitle {
    pub fn as_str(&self) -> &str {
        match self {
            Self::LeadingH1(s) | Self::FilenameStem(s) => s,
        }
    }

    pub fn source(&self) -> NoteTitleSource {
        match self {
            Self::LeadingH1(_) => NoteTitleSource::LeadingH1,
            Self::FilenameStem(_) => NoteTitleSource::FilenameStem,
        }
    }

    pub fn into_string(self) -> String {
        match self {
            Self::LeadingH1(s) | Self::FilenameStem(s) => s,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParsedNote {
    pub title: String,
    pub title_source: NoteTitleSource,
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

/// Parse a CommonMark ATX heading line (`# Heading` .. `###### Heading`).
/// Requires whitespace after the leading `#` sequence so inline `#tags` are never misparsed as H1.
pub fn parse_atx_heading(line: &str) -> Option<(u8, String)> {
    let trimmed = line.trim();
    let hashes = trimmed.chars().take_while(|c| *c == '#').count();
    if hashes == 0 || hashes > 6 {
        return None;
    }
    let after = &trimmed[hashes..];
    if !after.starts_with(' ') && !after.starts_with('\t') {
        return None;
    }
    let content = after.trim();
    let stripped = match content.rfind(|c: char| c != '#') {
        Some(last_non_hash) => {
            let tail = &content[last_non_hash + 1..];
            if !tail.is_empty() && content[..=last_non_hash].ends_with(|c: char| c.is_whitespace()) {
                content[..=last_non_hash].trim_end()
            } else {
                content
            }
        }
        None => "",
    };
    if stripped.is_empty() {
        None
    } else {
        Some((hashes as u8, stripped.to_string()))
    }
}

pub fn parse_markdown(rel_path: &str, content: &str) -> ParsedNote {
    let (frontmatter, body) = split_frontmatter(content);

    let mut headings = Vec::new();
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
        if let Some((level, text)) = parse_atx_heading(trimmed) {
            headings.push(Heading {
                level,
                text,
                line: idx + 1,
            });
        } else if !trimmed.is_empty()
            && !trimmed.starts_with("%%")
            && excerpt_lines.len() < 2
        {
            excerpt_lines.push(trimmed.to_string());
        }
    }

    let note_title = extract_note_title(rel_path, content);
    let title_source = note_title.source();
    let title = note_title.into_string();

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
        title_source,
        frontmatter,
        tags,
        outgoing_links,
        headings,
        word_count,
        excerpt,
    }
}

/// First non-blank line of the note body (after frontmatter) if it is an ATX H1 (`# Title`).
pub fn leading_h1(content: &str) -> Option<String> {
    let (_fm, body) = split_frontmatter(content);
    for line in body.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        return match parse_atx_heading(trimmed) {
            Some((1, text)) => Some(text),
            _ => None,
        };
    }
    None
}

/// Canonical note title: leading ATX H1 when present, otherwise filename stem.
pub fn extract_note_title(rel_path: &str, content: &str) -> NoteTitle {
    if let Some(h1) = leading_h1(content) {
        return NoteTitle::LeadingH1(h1);
    }
    let file_stem = Path::new(rel_path)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(rel_path)
        .to_string();
    NoteTitle::FilenameStem(file_stem)
}

/// Make a title safe for use as the display alias in `[[target|alias]]` without mangling `/` or `:`.
pub fn wikilink_alias(title: &str) -> String {
    title
        .trim()
        .chars()
        .map(|c| match c {
            '|' | '[' | ']' => '-',
            '\r' | '\n' => ' ',
            _ => c,
        })
        .collect::<String>()
        .trim()
        .to_string()
}

/// Update `description:` in YAML frontmatter when its current value mirrors one of `old_values`
/// (either directly or after filename sanitization for legacy notes).
pub fn sync_frontmatter_description(
    content: &str,
    old_values: &[&str],
    new_title: &str,
) -> Option<String> {
    let normalized = content.strip_prefix('\u{feff}').unwrap_or(content);
    let prefix_len = content.len() - normalized.len();
    let fm_start = if normalized.starts_with("---\n") {
        4
    } else if normalized.starts_with("---\r\n") {
        5
    } else {
        return None;
    };
    let rest = &normalized[fm_start..];
    let fm_end_rel = rest.find("\n---")?;
    let yaml_block = &rest[..fm_end_rel];
    let escaped_new = new_title.replace('"', "'");

    let mut changed = false;
    let mut out_lines = Vec::new();
    for line in yaml_block.split('\n') {
        let stripped_cr = line.strip_suffix('\r').unwrap_or(line);
        let cr = if line.ends_with('\r') { "\r" } else { "" };
        if let Some(val_part) = stripped_cr.strip_prefix("description:") {
            let val = val_part.trim();
            let unquoted = val
                .strip_prefix('"')
                .and_then(|s| s.strip_suffix('"'))
                .or_else(|| val.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')))
                .unwrap_or(val);
            let unquoted_sanitized = sanitize_filename_opt(unquoted);
            let mirrors_old = old_values.iter().any(|old| {
                let ot = old.trim();
                if ot.is_empty() {
                    return false;
                }
                if unquoted.eq_ignore_ascii_case(ot) {
                    return true;
                }
                match (unquoted_sanitized.as_deref(), sanitize_filename_opt(ot)) {
                    (Some(a), Some(b)) => a.eq_ignore_ascii_case(&b),
                    _ => false,
                }
            });
            if mirrors_old && unquoted != escaped_new {
                out_lines.push(format!("description: \"{escaped_new}\"{cr}"));
                changed = true;
                continue;
            }
        }
        out_lines.push(line.to_string());
    }
    if !changed {
        return None;
    }
    let mut result = String::with_capacity(content.len() + new_title.len());
    result.push_str(&content[..prefix_len + fm_start]);
    result.push_str(&out_lines.join("\n"));
    result.push_str(&normalized[fm_start + fm_end_rel..]);
    Some(result)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AliasRewriteMode {
    /// Prose notes: update alias only when it mirrored the old stem or old title; preserve custom aliases.
    PreserveCustomProseAliases,
    /// Board (`TODO.md`): linked card alias ALWAYS matches the note's canonical title.
    ForceCanonicalTitle,
}

/// Rewrite incoming wikilinks pointing to `old_rel` so they point to `new_rel`.
pub fn rewrite_wikilinks(content: &str, old_rel: &str, new_rel: &str) -> (String, usize) {
    rewrite_wikilinks_with_mode(
        content,
        old_rel,
        new_rel,
        None,
        None,
        AliasRewriteMode::PreserveCustomProseAliases,
    )
}

/// Rewrite incoming wikilinks pointing to `old_rel` so they point to `new_rel`, preserving custom prose aliases.
pub fn rewrite_wikilinks_with_titles(
    content: &str,
    old_rel: &str,
    new_rel: &str,
    old_title: Option<&str>,
    new_title: Option<&str>,
) -> (String, usize) {
    rewrite_wikilinks_with_mode(
        content,
        old_rel,
        new_rel,
        old_title,
        new_title,
        AliasRewriteMode::PreserveCustomProseAliases,
    )
}

/// Rewrite incoming wikilinks pointing to `old_rel` so they point to `new_rel` under an explicit alias policy.
pub fn rewrite_wikilinks_with_mode(
    content: &str,
    old_rel: &str,
    new_rel: &str,
    old_title: Option<&str>,
    new_title: Option<&str>,
    mode: AliasRewriteMode,
) -> (String, usize) {
    let old_no_ext = old_rel.strip_suffix(".md").unwrap_or(old_rel);
    let new_no_ext = new_rel.strip_suffix(".md").unwrap_or(new_rel);
    let old_base = Path::new(old_no_ext)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(old_no_ext);
    let new_base = Path::new(new_no_ext)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(new_no_ext);
    let raw_next_alias = new_title
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(new_base);
    let safe_next_alias = wikilink_alias(raw_next_alias);
    let next_alias = if safe_next_alias.is_empty() {
        new_base
    } else {
        safe_next_alias.as_str()
    };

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
                let updated_alias: Option<&str> = match mode {
                    AliasRewriteMode::ForceCanonicalTitle => Some(next_alias),
                    AliasRewriteMode::PreserveCustomProseAliases => alias.map(|a| {
                        let trimmed = a.trim();
                        let mirrors_old = trimmed.eq_ignore_ascii_case(old_base)
                            || old_title.is_some_and(|ot| trimmed.eq_ignore_ascii_case(ot.trim()));
                        if mirrors_old && trimmed != next_alias {
                            next_alias
                        } else {
                            a
                        }
                    }),
                };
                let target_changed = target_no_ext != new_no_ext;
                let alias_changed = updated_alias != alias;
                if !target_changed && !alias_changed {
                    return full.to_string();
                }
                count += 1;
                let mut rebuilt = String::from(new_no_ext);
                if let Some(h) = head {
                    rebuilt.push('#');
                    rebuilt.push_str(h);
                }
                if let Some(a) = updated_alias {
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

pub fn sanitize_filename_opt(title: &str) -> Option<String> {
    let cleaned: String = title
        .trim()
        .chars()
        .map(|c| match c {
            '/' | '\\' | '\0' | '?' | '*' | '"' | '<' | '>' | '|' | '[' | ']' | '#' | '^' => '-',
            _ => c,
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.').trim();
    if trimmed.is_empty() || trimmed.chars().all(|c| c == '-') {
        None
    } else {
        Some(trimmed.chars().take(120).collect::<String>().trim_end().to_string())
    }
}

pub fn sanitize_filename(title: &str) -> String {
    sanitize_filename_opt(title)
        .unwrap_or_else(|| format!("Note {}", Local::now().format("%Y-%m-%d %H%M%S")))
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

    #[test]
    fn leading_h1_and_description_sync_and_alias_rewrite() {
        let doc = "---\ntype: task\ndescription: \"Cookie\"\n---\n\n# Rory cookie recipe biscoff\nCookie Ingredients\n";
        assert_eq!(leading_h1(doc).as_deref(), Some("Rory cookie recipe biscoff"));
        assert_eq!(leading_h1("---\ntype: note\n---\nIntro\n\n# Section\n"), None);

        let synced = sync_frontmatter_description(doc, &["Cookie"], "Rory cookie recipe biscoff")
            .expect("matching description should update");
        assert!(synced.contains("description: \"Rory cookie recipe biscoff\""));

        let custom = "---\ndescription: \"Keep custom summary\"\n---\n# Cookie\n";
        assert!(sync_frontmatter_description(custom, &["Cookie"], "New Title").is_none());

        let (board_out, n) = rewrite_wikilinks_with_titles(
            "- [ ] [[Inbox/Cookie|Cookie]]\n- [ ] [[Inbox/Cookie|custom label]]\n",
            "Inbox/Cookie.md",
            "Inbox/Rory cookie recipe biscoff.md",
            Some("Cookie"),
            Some("Rory cookie recipe biscoff"),
        );
        assert_eq!(n, 2);
        assert!(board_out.contains("[[Inbox/Rory cookie recipe biscoff|Rory cookie recipe biscoff]]"));
        assert!(board_out.contains("[[Inbox/Rory cookie recipe biscoff|custom label]]"));

        // ForceCanonicalTitle unconditionally updates stale/drifted board aliases and bare links.
        let (forced, fn_count) = rewrite_wikilinks_with_mode(
            "- [ ] [[Inbox/Watch|watch more https://www.youtube.com/@lofi.cinema/videos]]\n- [ ] [[Inbox/Watch]]\n",
            "Inbox/Watch.md",
            "Inbox/Watch.md",
            Some("Watch"),
            Some("watch more youtube loficinemavideos"),
            AliasRewriteMode::ForceCanonicalTitle,
        );
        assert_eq!(fn_count, 2);
        assert!(forced.contains("[[Inbox/Watch|watch more youtube loficinemavideos]]"));
        assert!(!forced.contains("https://www.youtube.com"));

        // Inline #tag at start of line is not misparsed as an H1 heading/title.
        let tagged = parse_markdown("Inbox/Tag Note.md", "---\ntype: note\n---\n#todo\n\nBody text\n");
        assert_eq!(tagged.title, "Tag Note");
        assert_eq!(tagged.title_source, NoteTitleSource::FilenameStem);
        assert!(tagged.headings.is_empty());
        assert!(tagged.tags.contains(&"todo".to_string()));
    }
}
