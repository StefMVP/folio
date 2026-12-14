use base64::Engine;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::sync::RwLock;

pub const DEFAULT_MEDIA_CACHE_MAX_BYTES: u64 = 2 * 1024 * 1024 * 1024;
pub const DEFAULT_INLINE_IMAGE_THRESHOLD_BYTES: usize = 64 * 1024;
const PREPARED_HTML_MAX_ENTRIES: usize = 32;
const PREPARED_HTML_MAX_BYTES: usize = 16 * 1024 * 1024;

static TMP_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, PartialEq, Eq, Hash)]
struct HtmlCacheKey {
    path: PathBuf,
    size: u64,
    mtime_nanos: u128,
}

struct PreparedHtmlCache {
    map: HashMap<HtmlCacheKey, Vec<u8>>,
    order: VecDeque<HtmlCacheKey>,
    total_bytes: usize,
}

impl PreparedHtmlCache {
    fn new() -> Self {
        Self {
            map: HashMap::new(),
            order: VecDeque::new(),
            total_bytes: 0,
        }
    }

    fn get(&mut self, key: &HtmlCacheKey) -> Option<Vec<u8>> {
        let val = self.map.get(key)?.clone();
        if let Some(pos) = self.order.iter().position(|k| k == key) {
            self.order.remove(pos);
        }
        self.order.push_back(key.clone());
        Some(val)
    }

    fn insert(&mut self, key: HtmlCacheKey, html: Vec<u8>) {
        if html.len() > PREPARED_HTML_MAX_BYTES {
            return;
        }
        if let Some(prev) = self.map.remove(&key) {
            self.total_bytes = self.total_bytes.saturating_sub(prev.len());
            if let Some(pos) = self.order.iter().position(|k| k == &key) {
                self.order.remove(pos);
            }
        }
        self.total_bytes += html.len();
        self.map.insert(key.clone(), html);
        self.order.push_back(key);
        while self.map.len() > PREPARED_HTML_MAX_ENTRIES
            || self.total_bytes > PREPARED_HTML_MAX_BYTES
        {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            if let Some(removed) = self.map.remove(&oldest) {
                self.total_bytes = self.total_bytes.saturating_sub(removed.len());
            }
        }
    }
}

pub struct ReportMediaCache {
    cache_dir: PathBuf,
    max_disk_bytes: u64,
    image_threshold_bytes: usize,
    html_cache: RwLock<PreparedHtmlCache>,
}

impl ReportMediaCache {
    pub fn new(cache_dir: PathBuf, max_disk_bytes: u64, image_threshold_bytes: usize) -> Self {
        Self {
            cache_dir,
            max_disk_bytes,
            image_threshold_bytes,
            html_cache: RwLock::new(PreparedHtmlCache::new()),
        }
    }

    pub fn from_env() -> Self {
        let dir = std::env::var("FOLIO_MEDIA_CACHE_DIR")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".to_string());
                PathBuf::from(home).join(".cache/folio/report-media")
            });
        Self::new(
            dir,
            DEFAULT_MEDIA_CACHE_MAX_BYTES,
            DEFAULT_INLINE_IMAGE_THRESHOLD_BYTES,
        )
    }

    pub fn resolve_cached_media(&self, filename: &str) -> Option<PathBuf> {
        if !is_valid_media_filename(filename) {
            return None;
        }
        let full = self.cache_dir.join(filename);
        if full.is_file() {
            Some(full)
        } else {
            None
        }
    }

    pub async fn read_and_prepare(&self, abs_path: &Path) -> Result<Vec<u8>, std::io::Error> {
        let meta = tokio::fs::metadata(abs_path).await?;
        let mtime_nanos = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let key = HtmlCacheKey {
            path: abs_path.to_path_buf(),
            size: meta.len(),
            mtime_nanos,
        };

        if let Some(hit) = self.html_cache.write().await.get(&key) {
            return Ok(hit);
        }

        let path = abs_path.to_path_buf();
        let cache_dir = self.cache_dir.clone();
        let max_disk_bytes = self.max_disk_bytes;
        let image_threshold_bytes = self.image_threshold_bytes;

        let prepared = tokio::task::spawn_blocking(move || -> Result<Vec<u8>, std::io::Error> {
            let raw = fs::read(&path)?;
            let html = String::from_utf8_lossy(&raw);
            let extracted = extract_inline_media(
                &html,
                &cache_dir,
                "/api/reports/_media",
                max_disk_bytes,
                image_threshold_bytes,
            )?;
            let with_playsinline = inject_video_playsinline(&extracted);
            Ok(with_playsinline.into_bytes())
        })
        .await
        .map_err(std::io::Error::other)??;

        self.html_cache.write().await.insert(key, prepared.clone());
        Ok(prepared)
    }
}

pub fn is_valid_media_filename(name: &str) -> bool {
    let Some((stem, ext)) = name.split_once('.') else {
        return false;
    };
    stem.len() == 24
        && stem
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        && matches!(
            ext,
            "mp4" | "webm" | "mov" | "ogv" | "png" | "jpg" | "webp" | "gif" | "avif"
        )
}

fn extension_for_mime(kind: &str, subtype: &str) -> Option<&'static str> {
    if kind.eq_ignore_ascii_case("video") {
        if subtype.eq_ignore_ascii_case("mp4") {
            Some("mp4")
        } else if subtype.eq_ignore_ascii_case("webm") {
            Some("webm")
        } else if subtype.eq_ignore_ascii_case("quicktime") {
            Some("mov")
        } else if subtype.eq_ignore_ascii_case("ogg") {
            Some("ogv")
        } else {
            None
        }
    } else if kind.eq_ignore_ascii_case("image") {
        if subtype.eq_ignore_ascii_case("png") {
            Some("png")
        } else if subtype.eq_ignore_ascii_case("jpeg") || subtype.eq_ignore_ascii_case("jpg") {
            Some("jpg")
        } else if subtype.eq_ignore_ascii_case("webp") {
            Some("webp")
        } else if subtype.eq_ignore_ascii_case("gif") {
            Some("gif")
        } else if subtype.eq_ignore_ascii_case("avif") {
            Some("avif")
        } else {
            None
        }
    } else {
        None
    }
}

fn find_ascii_ci(haystack: &[u8], needle_lower: &[u8], start: usize) -> Option<usize> {
    if needle_lower.is_empty() || start + needle_lower.len() > haystack.len() {
        return None;
    }
    let first = needle_lower[0];
    let mut i = start;
    let limit = haystack.len() - needle_lower.len();
    while i <= limit {
        if haystack[i].to_ascii_lowercase() == first {
            let mut matched = true;
            for j in 1..needle_lower.len() {
                if haystack[i + j].to_ascii_lowercase() != needle_lower[j] {
                    matched = false;
                    break;
                }
            }
            if matched {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}

fn find_uri_end(bytes: &[u8], uri_start: usize, payload_start: usize) -> usize {
    if uri_start > 0 && matches!(bytes[uri_start - 1], b'"' | b'\'') {
        let quote = bytes[uri_start - 1];
        if let Some(offset) = bytes[payload_start..].iter().position(|&b| b == quote) {
            return payload_start + offset;
        }
        return bytes.len();
    }
    for (idx, &b) in bytes[payload_start..].iter().enumerate() {
        if matches!(
            b,
            b'"' | b'\'' | b')' | b'>' | b' ' | b'\t' | b'\n' | b'\r'
        ) {
            return payload_start + idx;
        }
    }
    bytes.len()
}

fn decode_base64_payload(slice: &str) -> Option<Vec<u8>> {
    if !slice.bytes().any(|b| b.is_ascii_whitespace()) {
        return base64::engine::general_purpose::STANDARD.decode(slice).ok();
    }
    let cleaned: String = slice
        .chars()
        .filter(|c| !c.is_ascii_whitespace())
        .collect();
    base64::engine::general_purpose::STANDARD.decode(&cleaned).ok()
}

fn prune_media_cache(cache_dir: &Path, max_bytes: u64) {
    let Ok(rd) = fs::read_dir(cache_dir) else {
        return;
    };
    let mut entries: Vec<(PathBuf, u64, SystemTime)> = Vec::new();
    let mut total: u64 = 0;
    for ent in rd.flatten() {
        let name = ent.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if !is_valid_media_filename(name_str) {
            continue;
        }
        let path = ent.path();
        let Ok(meta) = ent.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let mtime = meta.modified().unwrap_or(UNIX_EPOCH);
        total = total.saturating_add(meta.len());
        entries.push((path, meta.len(), mtime));
    }
    if total <= max_bytes {
        return;
    }
    entries.sort_by_key(|(_, _, mtime)| *mtime);
    for (path, size, _) in entries {
        if total <= max_bytes {
            break;
        }
        if fs::remove_file(&path).is_ok() {
            total = total.saturating_sub(size);
        }
    }
}

/// Linearly scan HTML for `data:video/*;base64,...` (always) and large `data:image/*;base64,...`
/// (>= `image_threshold_bytes`), persist each decoded file atomically into `cache_dir` keyed by
/// SHA-256 prefix, and rewrite URIs to `{url_prefix}/<hash>.<ext>`.
pub fn extract_inline_media(
    html: &str,
    cache_dir: &Path,
    url_prefix: &str,
    max_disk_bytes: u64,
    image_threshold_bytes: usize,
) -> Result<String, std::io::Error> {
    let bytes = html.as_bytes();
    if find_ascii_ci(bytes, b"data:video/", 0).is_none()
        && find_ascii_ci(bytes, b"data:image/", 0).is_none()
    {
        return Ok(html.to_string());
    }

    let mut out = String::new();
    let mut cursor = 0usize;
    let mut search_from = 0usize;
    let mut dir_ensured = false;
    let mut wrote_new = false;
    let mut replaced_any = false;

    while let Some(pos) = find_ascii_ci(bytes, b"data:", search_from) {
        let after_data = pos + 5;
        let Some(comma_rel) = bytes[after_data..]
            .iter()
            .take(80)
            .position(|&b| b == b',')
        else {
            search_from = after_data;
            continue;
        };
        let header = &html[after_data..after_data + comma_rel];
        let payload_start = after_data + comma_rel + 1;

        let mut parts = header.split(';');
        let Some(mime) = parts.next() else {
            search_from = payload_start;
            continue;
        };
        let is_base64 = parts.any(|p| p.trim().eq_ignore_ascii_case("base64"));
        let Some((kind, subtype)) = mime.trim().split_once('/') else {
            search_from = payload_start;
            continue;
        };
        let Some(ext) = extension_for_mime(kind, subtype) else {
            search_from = payload_start;
            continue;
        };
        if !is_base64 {
            search_from = payload_start;
            continue;
        }

        let end = find_uri_end(bytes, pos, payload_start);
        let b64_len = end.saturating_sub(payload_start);
        let is_image = kind.eq_ignore_ascii_case("image");
        if b64_len == 0 || (is_image && b64_len < image_threshold_bytes) {
            search_from = end;
            continue;
        }

        let Some(decoded) = decode_base64_payload(&html[payload_start..end]) else {
            search_from = end;
            continue;
        };
        if decoded.is_empty() {
            search_from = end;
            continue;
        }

        let digest = hex::encode(Sha256::digest(&decoded));
        let filename = format!("{}.{ext}", &digest[..24]);
        let target = cache_dir.join(&filename);

        if !dir_ensured {
            fs::create_dir_all(cache_dir)?;
            dir_ensured = true;
        }
        let already_valid = fs::metadata(&target)
            .map(|m| m.is_file() && m.len() == decoded.len() as u64)
            .unwrap_or(false);
        if !already_valid {
            let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let tmp = cache_dir.join(format!(".tmp-{}-{seq}.{ext}", std::process::id()));
            fs::write(&tmp, &decoded)?;
            fs::rename(&tmp, &target)?;
            wrote_new = true;
        }

        out.push_str(&html[cursor..pos]);
        out.push_str(url_prefix);
        out.push('/');
        out.push_str(&filename);
        cursor = end;
        search_from = end;
        replaced_any = true;
    }

    if !replaced_any {
        return Ok(html.to_string());
    }
    out.push_str(&html[cursor..]);
    if wrote_new {
        prune_media_cache(cache_dir, max_disk_bytes);
    }
    Ok(out)
}

/// Add `playsinline` to every `<video ...>` opening tag that lacks it (required for inline iOS playback).
pub fn inject_video_playsinline(html: &str) -> String {
    let bytes = html.as_bytes();
    if find_ascii_ci(bytes, b"<video", 0).is_none() {
        return html.to_string();
    }
    let mut out = String::with_capacity(html.len() + 64);
    let mut cursor = 0usize;
    let mut search = 0usize;
    while let Some(pos) = find_ascii_ci(bytes, b"<video", search) {
        let after = pos + 6;
        let next_b = bytes.get(after).copied();
        let valid_boundary = matches!(next_b, Some(b'>' | b' ' | b'\t' | b'\n' | b'\r' | b'/'));
        if !valid_boundary {
            search = after;
            continue;
        }
        let Some(gt_rel) = bytes[after..].iter().position(|&b| b == b'>') else {
            break;
        };
        let tag_end = after + gt_rel;
        let attrs = &html[after..tag_end];
        let has_playsinline = attrs.to_ascii_lowercase().contains("playsinline");
        if !has_playsinline {
            out.push_str(&html[cursor..after]);
            out.push_str(" playsinline");
            cursor = after;
        }
        search = tag_end + 1;
    }
    out.push_str(&html[cursor..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn extracts_video_and_large_image_keeps_tiny_image_and_injects_playsinline() {
        let tmp = TempDir::new().unwrap();
        let mp4_bytes = b"\x00\x00\x00\x18ftypisom\x00\x00\x02\x00isommp41";
        let mp4_b64 = base64::engine::general_purpose::STANDARD.encode(mp4_bytes);
        let big_png = vec![0xABu8; 70_000];
        let big_png_b64 = base64::engine::general_purpose::STANDARD.encode(&big_png);
        let html = format!(
            r#"<img class="tiny" src="data:image/png;base64,iVBORw0KGgo="><img class="big" src="data:image/png;base64,{big_png_b64}"><video id="v1" controls src="data:video/mp4;base64,{mp4_b64}"></video><video id="v2" controls playsinline src="data:video/mp4;base64,{mp4_b64}"></video>"#
        );

        let rewritten = extract_inline_media(
            &html,
            tmp.path(),
            "/api/reports/_media",
            DEFAULT_MEDIA_CACHE_MAX_BYTES,
            DEFAULT_INLINE_IMAGE_THRESHOLD_BYTES,
        )
        .unwrap();
        let final_html = inject_video_playsinline(&rewritten);

        assert!(!final_html.contains("data:video/mp4"));
        assert!(final_html.contains(r#"class="tiny" src="data:image/png;base64,iVBORw0KGgo=""#));
        assert!(final_html.contains(r#"<video playsinline id="v1" controls src="/api/reports/_media/"#));
        assert_eq!(final_html.matches("playsinline").count(), 2);
        assert!(final_html.contains(".mp4"));
        assert!(final_html.contains(".png"));
    }

    #[test]
    fn validates_media_filenames_strictly() {
        assert!(is_valid_media_filename("0123456789abcdef01234567.mp4"));
        assert!(is_valid_media_filename("0123456789abcdef01234567.png"));
        assert!(!is_valid_media_filename("../etc/passwd"));
        assert!(!is_valid_media_filename("0123456789abcdef01234567.html"));
        assert!(!is_valid_media_filename("0123456789abcdef01234567.svg"));
        assert!(!is_valid_media_filename("short.mp4"));
    }
}
