use base64::Engine;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::sync::{Mutex, RwLock};

pub const DEFAULT_MEDIA_CACHE_MAX_BYTES: u64 = 2 * 1024 * 1024 * 1024;
pub const DEFAULT_INLINE_IMAGE_THRESHOLD_BYTES: usize = 64 * 1024;
pub const DEFAULT_SHARE_MAX_BYTES: u64 = 25 * 1024 * 1024;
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
    share_max_bytes: Option<u64>,
    html_cache: RwLock<PreparedHtmlCache>,
    share_locks: Mutex<HashMap<String, Arc<Mutex<()>>>>,
}

impl ReportMediaCache {
    pub fn new(cache_dir: PathBuf, max_disk_bytes: u64, image_threshold_bytes: usize) -> Self {
        Self {
            cache_dir,
            max_disk_bytes,
            image_threshold_bytes,
            share_max_bytes: None,
            html_cache: RwLock::new(PreparedHtmlCache::new()),
            share_locks: Mutex::new(HashMap::new()),
        }
    }

    pub fn with_share_max_bytes(mut self, max_bytes: u64) -> Self {
        self.share_max_bytes = Some(max_bytes);
        self
    }

    pub fn effective_share_max_bytes(&self) -> u64 {
        if let Some(v) = self.share_max_bytes {
            return v;
        }
        std::env::var("FOLIO_SHARE_MAX_BYTES")
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok())
            .filter(|&v| v > 0)
            .unwrap_or(DEFAULT_SHARE_MAX_BYTES)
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

    pub async fn prepare_share_video(&self, src: &Path) -> Result<PathBuf, std::io::Error> {
        let meta = tokio::fs::metadata(src).await?;
        if !meta.is_file() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "video file not found",
            ));
        }
        let size = meta.len();
        let mtime_nanos = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_nanos())
            .unwrap_or(0);

        let max_bytes = self.effective_share_max_bytes();
        let is_mp4 = src
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("mp4"));
        if is_mp4 && size <= max_bytes && is_ios_safe_mp4(src).await {
            return Ok(src.to_path_buf());
        }

        let key_input = format!("{}\0{}\0{}", src.to_string_lossy(), size, mtime_nanos);
        let digest = hex::encode(Sha256::digest(key_input.as_bytes()));
        let key = digest[..24].to_string();
        let share_dir = self.cache_dir.join("share");
        let target = share_dir.join(format!("{key}.mp4"));

        if tokio::fs::metadata(&target)
            .await
            .is_ok_and(|m| m.is_file() && m.len() > 0)
        {
            return Ok(target);
        }

        let key_lock = {
            let mut map = self.share_locks.lock().await;
            map.entry(key)
                .or_insert_with(|| Arc::new(Mutex::new(())))
                .clone()
        };
        let _guard = key_lock.lock().await;

        if tokio::fs::metadata(&target)
            .await
            .is_ok_and(|m| m.is_file() && m.len() > 0)
        {
            return Ok(target);
        }

        tokio::fs::create_dir_all(&share_dir).await?;
        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp = share_dir.join(format!(".tmp-{}-{seq}.mp4", std::process::id()));

        let output = tokio::process::Command::new("ffmpeg")
            .args(["-y", "-loglevel", "error", "-i"])
            .arg(src)
            .args([
                "-map",
                "0:v:0",
                "-map",
                "0:a:0?",
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
                "-profile:v",
                "high",
                "-level",
                "4.1",
                "-preset",
                "veryfast",
                "-crf",
                "24",
                "-maxrate",
                "2500k",
                "-bufsize",
                "5000k",
                "-vf",
                "scale='min(1920,iw)':-2",
                "-c:a",
                "aac",
                "-b:a",
                "128k",
                "-ac",
                "2",
                "-movflags",
                "+faststart",
            ])
            .arg(&tmp)
            .output()
            .await?;

        if !output.status.success() {
            let _ = tokio::fs::remove_file(&tmp).await;
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(std::io::Error::other(format!(
                "ffmpeg transcode failed: {}",
                stderr.trim()
            )));
        }

        tokio::fs::rename(&tmp, &target).await?;

        let cache_dir = self.cache_dir.clone();
        let max_disk_bytes = self.max_disk_bytes;
        let _ = tokio::task::spawn_blocking(move || prune_media_cache(&cache_dir, max_disk_bytes))
            .await;

        Ok(target)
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

fn collect_cache_entries(dir: &Path, entries: &mut Vec<(PathBuf, u64, SystemTime)>, total: &mut u64) {
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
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
        *total = total.saturating_add(meta.len());
        entries.push((path, meta.len(), mtime));
    }
}

fn prune_media_cache(cache_dir: &Path, max_bytes: u64) {
    let mut entries: Vec<(PathBuf, u64, SystemTime)> = Vec::new();
    let mut total: u64 = 0;
    collect_cache_entries(cache_dir, &mut entries, &mut total);
    collect_cache_entries(&cache_dir.join("share"), &mut entries, &mut total);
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

pub fn is_video_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| {
            e.eq_ignore_ascii_case("mp4")
                || e.eq_ignore_ascii_case("mov")
                || e.eq_ignore_ascii_case("m4v")
                || e.eq_ignore_ascii_case("webm")
        })
}

pub fn clean_share_filename(raw_stem: &str) -> String {
    let decoded = html_escape::decode_html_entities(raw_stem);
    let trimmed = decoded.trim();
    let stem = trimmed
        .rsplit_once('.')
        .filter(|(_, ext)| {
            ext.eq_ignore_ascii_case("mp4")
                || ext.eq_ignore_ascii_case("mov")
                || ext.eq_ignore_ascii_case("m4v")
                || ext.eq_ignore_ascii_case("webm")
                || ext.eq_ignore_ascii_case("ogv")
        })
        .map(|(s, _)| s)
        .unwrap_or(trimmed);

    let mut out = String::with_capacity(stem.len().min(80) + 4);
    let mut prev_dash = false;
    for ch in stem.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '.' {
            out.push(ch);
            prev_dash = false;
        } else if (ch == '-' || ch.is_whitespace() || ch == '/') && !out.is_empty() && !prev_dash {
            out.push('-');
            prev_dash = true;
        }
        if out.len() >= 80 {
            break;
        }
    }
    let clean = out.trim_matches(|c| c == '-' || c == '.' || c == '_');
    if clean.is_empty() {
        "video.mp4".to_string()
    } else {
        format!("{clean}.mp4")
    }
}

pub fn mp4_is_faststart(path: &Path) -> bool {
    let Ok(mut f) = fs::File::open(path) else {
        return false;
    };
    let Ok(file_len) = f.metadata().map(|m| m.len()) else {
        return false;
    };
    let mut offset: u64 = 0;
    let mut moov_pos: Option<u64> = None;
    let mut mdat_pos: Option<u64> = None;
    let mut hdr = [0u8; 8];
    let mut ext = [0u8; 8];

    for _ in 0..1024 {
        if offset + 8 > file_len {
            break;
        }
        if f.seek(SeekFrom::Start(offset)).is_err() || f.read_exact(&mut hdr).is_err() {
            return false;
        }
        let size32 = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]) as u64;
        let box_type = &hdr[4..8];

        let box_size = if size32 == 1 {
            if offset + 16 > file_len || f.read_exact(&mut ext).is_err() {
                return false;
            }
            let sz = u64::from_be_bytes(ext);
            if sz < 16 {
                return false;
            }
            sz
        } else if size32 == 0 {
            file_len.saturating_sub(offset)
        } else if size32 < 8 {
            return false;
        } else {
            size32
        };

        if box_type == b"moov" && moov_pos.is_none() {
            moov_pos = Some(offset);
        } else if box_type == b"mdat" && mdat_pos.is_none() {
            mdat_pos = Some(offset);
            if moov_pos.is_none() {
                return false;
            }
        }
        if moov_pos.is_some() && mdat_pos.is_some() {
            break;
        }
        let Some(next) = offset.checked_add(box_size) else {
            return false;
        };
        if next <= offset || next > file_len {
            break;
        }
        offset = next;
    }

    matches!((moov_pos, mdat_pos), (Some(moov), Some(mdat)) if moov < mdat)
}

async fn is_ios_safe_mp4(path: &Path) -> bool {
    let p = path.to_path_buf();
    let faststart = tokio::task::spawn_blocking(move || mp4_is_faststart(&p))
        .await
        .unwrap_or(false);
    if !faststart {
        return false;
    }

    let Ok(output) = tokio::process::Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "stream=codec_type,codec_name,codec_tag_string,pix_fmt",
            "-of",
            "json",
        ])
        .arg(path)
        .output()
        .await
    else {
        return false;
    };
    if !output.status.success() {
        return false;
    }
    let Ok(val) = serde_json::from_slice::<serde_json::Value>(&output.stdout) else {
        return false;
    };
    let Some(streams) = val.get("streams").and_then(|v| v.as_array()) else {
        return false;
    };

    let mut video_ok = false;
    for s in streams {
        let kind = s.get("codec_type").and_then(|v| v.as_str()).unwrap_or("");
        let codec = s.get("codec_name").and_then(|v| v.as_str()).unwrap_or("");
        if kind == "video" && !video_ok {
            let pix_fmt = s.get("pix_fmt").and_then(|v| v.as_str()).unwrap_or("");
            let tag = s
                .get("codec_tag_string")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let is_h264_yuv420p = codec == "h264" && pix_fmt == "yuv420p";
            let is_hevc_hvc1 = codec == "hevc" && tag.eq_ignore_ascii_case("hvc1");
            if is_h264_yuv420p || is_hevc_hvc1 {
                video_ok = true;
            } else {
                return false;
            }
        } else if kind == "audio" && codec != "aac" {
            return false;
        }
    }
    video_ok
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ReportVideo {
    pub url: String,
    pub share_url: String,
    pub filename: String,
    pub label: String,
    pub size_bytes: Option<u64>,
}

fn is_hex24(s: &str) -> bool {
    s.len() == 24 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn extract_html_attr(attrs: &str, name: &str) -> Option<String> {
    let bytes = attrs.as_bytes();
    let name_lower = name.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let key_start = i;
        while i < bytes.len()
            && !bytes[i].is_ascii_whitespace()
            && bytes[i] != b'='
            && bytes[i] != b'/'
            && bytes[i] != b'>'
        {
            i += 1;
        }
        let key = &bytes[key_start..i];
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let mut val_opt: Option<&str> = None;
        if i < bytes.len() && bytes[i] == b'=' {
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < bytes.len() {
                if matches!(bytes[i], b'"' | b'\'') {
                    let quote = bytes[i];
                    i += 1;
                    let vstart = i;
                    while i < bytes.len() && bytes[i] != quote {
                        i += 1;
                    }
                    val_opt = Some(&attrs[vstart..i]);
                    if i < bytes.len() {
                        i += 1;
                    }
                } else {
                    let vstart = i;
                    while i < bytes.len()
                        && !bytes[i].is_ascii_whitespace()
                        && bytes[i] != b'>'
                    {
                        i += 1;
                    }
                    val_opt = Some(&attrs[vstart..i]);
                }
            }
        }
        if key.len() == name_lower.len()
            && key
                .iter()
                .zip(name_lower.iter())
                .all(|(a, b)| a.to_ascii_lowercase() == *b)
        {
            return val_opt.map(|v| html_escape::decode_html_entities(v).trim().to_string());
        }
        if i == key_start {
            i += 1;
        }
    }
    None
}

fn strip_html_tags_and_collapse(raw: &str) -> String {
    let mut text = String::with_capacity(raw.len());
    let mut in_tag = false;
    for ch in raw.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => text.push(ch),
            _ => {}
        }
    }
    let decoded = html_escape::decode_html_entities(&text);
    decoded
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn find_enclosing_figcaption(html: &str, video_start: usize, video_end: usize) -> Option<String> {
    let bytes = html.as_bytes();
    let before = &bytes[..video_start];
    let mut fig_open: Option<usize> = None;
    let mut scan = 0usize;
    while let Some(pos) = find_ascii_ci(before, b"<figure", scan) {
        let after = pos + 7;
        if matches!(before.get(after), Some(b'>' | b' ' | b'\t' | b'\n' | b'\r')) {
            fig_open = Some(pos);
        }
        scan = after;
    }
    let open = fig_open?;
    if find_ascii_ci(&bytes[open..video_start], b"</figure", 0).is_some() {
        return None;
    }
    let fig_close_rel = find_ascii_ci(&bytes[video_end..], b"</figure", 0)?;
    let fig_slice = &html[open..video_end + fig_close_rel];
    let fig_bytes = fig_slice.as_bytes();
    let cap_start = find_ascii_ci(fig_bytes, b"<figcaption", 0)?;
    let cap_gt_rel = fig_bytes[cap_start..].iter().position(|&b| b == b'>')?;
    let cap_body_start = cap_start + cap_gt_rel + 1;
    let cap_end_rel = find_ascii_ci(&fig_bytes[cap_body_start..], b"</figcaption", 0)?;
    let cleaned = strip_html_tags_and_collapse(&fig_slice[cap_body_start..cap_body_start + cap_end_rel]);
    if cleaned.is_empty() {
        None
    } else {
        Some(cleaned)
    }
}

fn percent_decode_simple(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (
                (bytes[i + 1] as char).to_digit(16),
                (bytes[i + 2] as char).to_digit(16),
            )
        {
            out.push(((hi << 4) | lo) as u8);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn extract_report_videos(
    html: &str,
    report_id: &str,
    report_dir: Option<&Path>,
    media_cache: &ReportMediaCache,
) -> Vec<ReportVideo> {
    let bytes = html.as_bytes();
    if find_ascii_ci(bytes, b"<video", 0).is_none() {
        return Vec::new();
    }

    let canon_dir = report_dir.and_then(|d| fs::canonicalize(d).ok());
    let mut videos = Vec::new();
    let mut seen_urls = HashSet::new();
    let mut search = 0usize;

    while let Some(pos) = find_ascii_ci(bytes, b"<video", search) {
        let after = pos + 6;
        let valid_boundary = matches!(
            bytes.get(after),
            Some(b'>' | b' ' | b'\t' | b'\n' | b'\r' | b'/')
        );
        if !valid_boundary {
            search = after;
            continue;
        }
        let Some(gt_rel) = bytes[after..].iter().position(|&b| b == b'>') else {
            break;
        };
        let tag_end = after + gt_rel;
        let attrs = &html[after..tag_end];
        let body_start = tag_end + 1;
        let close_end = if let Some(rel_close) = find_ascii_ci(&bytes[body_start..], b"</video", 0) {
            body_start + rel_close
        } else {
            bytes.len()
        };
        let body = &html[body_start..close_end];
        search = close_end.min(bytes.len());

        let mut src = extract_html_attr(attrs, "src").filter(|s| !s.is_empty());
        if src.is_none() {
            let body_bytes = body.as_bytes();
            let mut sscan = 0usize;
            while let Some(spos) = find_ascii_ci(body_bytes, b"<source", sscan) {
                let safter = spos + 7;
                if !matches!(
                    body_bytes.get(safter),
                    Some(b'>' | b' ' | b'\t' | b'\n' | b'\r' | b'/')
                ) {
                    sscan = safter;
                    continue;
                }
                let Some(sgt) = body_bytes[safter..].iter().position(|&b| b == b'>') else {
                    break;
                };
                let sattrs = &body[safter..safter + sgt];
                if let Some(s) = extract_html_attr(sattrs, "src").filter(|s| !s.is_empty()) {
                    src = Some(s);
                    break;
                }
                sscan = safter + sgt + 1;
            }
        }

        let Some(raw_src) = src else {
            continue;
        };
        let lower_src = raw_src.to_ascii_lowercase();
        if lower_src.starts_with("data:")
            || lower_src.starts_with("blob:")
            || lower_src.starts_with("javascript:")
            || lower_src.starts_with("http://")
            || lower_src.starts_with("https://")
            || lower_src.starts_with("//")
        {
            continue;
        }

        let without_frag = raw_src.split('#').next().unwrap_or(&raw_src).trim();
        if without_frag.is_empty() {
            continue;
        }
        let (path_part, query_part) = match without_frag.split_once('?') {
            Some((p, q)) => (p, Some(q)),
            None => (without_frag, None),
        };

        let (url, size_bytes, raw_stem_opt) = if let Some(media_file) =
            path_part.strip_prefix("/api/reports/_media/")
        {
            let size = media_cache
                .resolve_cached_media(media_file)
                .and_then(|p| fs::metadata(p).ok())
                .map(|m| m.len());
            let stem = media_file.split_once('.').map(|(s, _)| s.to_string());
            (without_frag.to_string(), size, stem)
        } else if path_part.starts_with('/') {
            let fname = path_part.rsplit('/').next().unwrap_or("");
            let stem = fname.rsplit_once('.').map(|(s, _)| s.to_string());
            (without_frag.to_string(), None, stem)
        } else {
            let mut clean_rel = path_part;
            while let Some(stripped) = clean_rel.strip_prefix("./") {
                clean_rel = stripped;
            }
            if clean_rel.is_empty()
                || clean_rel.contains('\\')
                || clean_rel.split('/').any(|seg| seg == ".." || seg == ".")
            {
                continue;
            }
            let resolved_url = match query_part {
                Some(q) if !q.is_empty() => format!("/api/reports/{report_id}/{clean_rel}?{q}"),
                _ => format!("/api/reports/{report_id}/{clean_rel}"),
            };
            let decoded_rel = percent_decode_simple(clean_rel);
            let size = canon_dir.as_ref().and_then(|cdir| {
                let target = fs::canonicalize(cdir.join(&decoded_rel)).ok()?;
                if target.starts_with(cdir) && target.is_file() {
                    fs::metadata(target).ok().map(|m| m.len())
                } else {
                    None
                }
            });
            let fname = decoded_rel.rsplit('/').next().unwrap_or("");
            let stem = fname
                .rsplit_once('.')
                .map(|(s, _)| s.to_string())
                .or_else(|| (!fname.is_empty()).then(|| fname.to_string()));
            (resolved_url, size, stem)
        };

        if !seen_urls.insert(url.clone()) {
            continue;
        }

        let index = videos.len() + 1;
        let share_url = if url.contains('?') {
            format!("{url}&share=1")
        } else {
            format!("{url}?share=1")
        };

        let non_hash_stem = raw_stem_opt
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty() && !is_hex24(s));

        let label = find_enclosing_figcaption(html, pos, close_end)
            .or_else(|| extract_html_attr(attrs, "title").filter(|s| !s.is_empty()))
            .or_else(|| extract_html_attr(attrs, "aria-label").filter(|s| !s.is_empty()))
            .or_else(|| extract_html_attr(attrs, "data-title").filter(|s| !s.is_empty()))
            .or_else(|| non_hash_stem.map(ToString::to_string))
            .unwrap_or_else(|| format!("Video {index}"));

        let filename = if let Some(s) = non_hash_stem {
            clean_share_filename(s)
        } else {
            let candidate = clean_share_filename(&label);
            if candidate == "video.mp4" {
                format!("video-{index}.mp4")
            } else {
                candidate
            }
        };

        videos.push(ReportVideo {
            url,
            share_url,
            filename,
            label,
            size_bytes,
        });
    }

    videos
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

    #[test]
    fn mp4_faststart_detects_moov_order() {
        let tmp = TempDir::new().unwrap();
        let fast = tmp.path().join("fast.mp4");
        let slow = tmp.path().join("slow.mp4");

        let mut fast_bytes = Vec::new();
        fast_bytes.extend_from_slice(&16u32.to_be_bytes());
        fast_bytes.extend_from_slice(b"ftypisom\x00\x00\x00\x00");
        fast_bytes.extend_from_slice(&8u32.to_be_bytes());
        fast_bytes.extend_from_slice(b"moov");
        fast_bytes.extend_from_slice(&8u32.to_be_bytes());
        fast_bytes.extend_from_slice(b"mdat");
        fs::write(&fast, &fast_bytes).unwrap();

        let mut slow_bytes = Vec::new();
        slow_bytes.extend_from_slice(&16u32.to_be_bytes());
        slow_bytes.extend_from_slice(b"ftypisom\x00\x00\x00\x00");
        slow_bytes.extend_from_slice(&8u32.to_be_bytes());
        slow_bytes.extend_from_slice(b"mdat");
        slow_bytes.extend_from_slice(&8u32.to_be_bytes());
        slow_bytes.extend_from_slice(b"moov");
        fs::write(&slow, &slow_bytes).unwrap();

        assert!(mp4_is_faststart(&fast));
        assert!(!mp4_is_faststart(&slow));
    }

    #[test]
    fn extracts_report_videos_from_inline_and_sidecar_with_labels() {
        let rep_dir = TempDir::new().unwrap();
        let cache_dir = TempDir::new().unwrap();
        fs::create_dir_all(rep_dir.path().join("media")).unwrap();
        fs::write(rep_dir.path().join("media/demo_clip.mov"), vec![1u8; 321]).unwrap();
        fs::write(
            cache_dir.path().join("0123456789abcdef01234567.mp4"),
            vec![2u8; 456],
        )
        .unwrap();
        fs::write(
            cache_dir.path().join("abcdef0123456789abcdef01.mp4"),
            vec![3u8; 789],
        )
        .unwrap();

        let cache = ReportMediaCache::new(
            cache_dir.path().to_path_buf(),
            DEFAULT_MEDIA_CACHE_MAX_BYTES,
            DEFAULT_INLINE_IMAGE_THRESHOLD_BYTES,
        );
        let html = r#"
            <figure>
              <video controls src="/api/reports/_media/0123456789abcdef01234567.mp4"></video>
              <figcaption>Hero <b>Walkthrough</b> &amp; Demo</figcaption>
            </figure>
            <video title="Sidecar Clip"><source src="media/demo_clip.mov" type="video/quicktime"></video>
            <video src="/api/reports/_media/abcdef0123456789abcdef01.mp4"></video>
        "#;

        let vids = extract_report_videos(html, "rep123", Some(rep_dir.path()), &cache);
        assert_eq!(vids.len(), 3);

        assert_eq!(vids[0].url, "/api/reports/_media/0123456789abcdef01234567.mp4");
        assert_eq!(vids[0].share_url, "/api/reports/_media/0123456789abcdef01234567.mp4?share=1");
        assert_eq!(vids[0].label, "Hero Walkthrough & Demo");
        assert_eq!(vids[0].filename, "Hero-Walkthrough-Demo.mp4");
        assert_eq!(vids[0].size_bytes, Some(456));

        assert_eq!(vids[1].url, "/api/reports/rep123/media/demo_clip.mov");
        assert_eq!(vids[1].share_url, "/api/reports/rep123/media/demo_clip.mov?share=1");
        assert_eq!(vids[1].label, "Sidecar Clip");
        assert_eq!(vids[1].filename, "demo_clip.mp4");
        assert_eq!(vids[1].size_bytes, Some(321));

        assert_eq!(vids[2].label, "Video 3");
        assert_eq!(vids[2].filename, "Video-3.mp4");
        assert_eq!(vids[2].size_bytes, Some(789));
    }

    #[test]
    fn prune_media_cache_includes_share_dir() {
        let cache_dir = TempDir::new().unwrap();
        let share_dir = cache_dir.path().join("share");
        fs::create_dir_all(&share_dir).unwrap();
        let old_share = share_dir.join("0123456789abcdef01234567.mp4");
        fs::write(&old_share, vec![0u8; 500]).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        let new_media = cache_dir.path().join("abcdef0123456789abcdef01.mp4");
        fs::write(&new_media, vec![0u8; 500]).unwrap();

        prune_media_cache(cache_dir.path(), 600);
        assert!(!old_share.exists(), "oldest share file should be evicted");
        assert!(new_media.exists(), "newer media file should remain");
    }
}
