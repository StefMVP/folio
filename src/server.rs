use crate::base::evaluate_base;
use crate::board::{
    canonical_card_wikilink, normalize_card_raw_for_index, parse_board, serialize_board,
};
use crate::config::Config;
use crate::index::VaultIndex;
use crate::lint::run_lints;
use crate::mods::{run_mod_action, PublicModAction, PublicModView};
use crate::report_media::{
    clean_share_filename, extract_report_videos, is_video_path, ReportMediaCache,
};
use crate::reports::{
    discover_reports, enrich_report_state, load_report_state, now_unix_secs, save_report_state,
    set_pin, set_saved, sync_pins, ReportEntry, ReportKeepState, ReportState,
};
use crate::vault::{
    atomic_write, extract_note_title, move_to_trash, resolve_vault_path,
    rewrite_wikilinks_with_mode, sanitize_filename, sanitize_filename_opt, sha256_str,
    sync_frontmatter_description, write_note_safe, AliasRewriteMode, NoteTitle, WriteOutcome,
};
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{DefaultBodyLimit, Multipart, Path as AxumPath, Query, State};
use axum::http::{header, HeaderMap, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::Local;
use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};
use rust_embed::Embed;
use tower_http::compression::predicate::{DefaultPredicate, NotForContentType, Predicate};
use tower_http::compression::CompressionLayer;
use serde::{Deserialize, Serialize};
use std::fs;
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio::sync::{broadcast, RwLock};
use tokio_util::io::ReaderStream;

#[derive(Embed)]
#[folder = "web/dist"]
struct WebAssets;

#[derive(Clone)]
pub struct AppState {
    pub config: Arc<Config>,
    pub index: Arc<RwLock<VaultIndex>>,
    pub reports: Arc<RwLock<Vec<ReportEntry>>>,
    pub report_state: Arc<RwLock<ReportState>>,
    pub report_media: Arc<ReportMediaCache>,
    pub events: broadcast::Sender<String>,
}

impl AppState {
    pub fn new(config: Config) -> Self {
        let index = VaultIndex::build(&config.vault);
        let reports = discover_reports(
            &config.vault,
            &config.effective_report_roots(),
            &config.effective_report_ignore(),
        );
        let pins_path = config.resolved_pinned_reports_path();
        let mut report_state = load_report_state(&pins_path);
        if enrich_report_state(&mut report_state, &reports) {
            let _ = save_report_state(&pins_path, &report_state);
        }
        let (events, _) = broadcast::channel(128);
        Self {
            config: Arc::new(config),
            index: Arc::new(RwLock::new(index)),
            reports: Arc::new(RwLock::new(reports)),
            report_state: Arc::new(RwLock::new(report_state)),
            report_media: Arc::new(ReportMediaCache::from_env()),
            events,
        }
    }

    pub async fn refresh_reports(&self) -> Vec<ReportEntry> {
        let vault = self.config.vault.clone();
        let extra = self.config.effective_report_roots();
        let ignore = self.config.effective_report_ignore();
        let reps = tokio::task::spawn_blocking(move || discover_reports(&vault, &extra, &ignore))
            .await
            .unwrap_or_default();
        *self.reports.write().await = reps.clone();
        reps
    }

    pub async fn refresh(&self, reason: &str) {
        let vault = self.config.vault.clone();
        let extra = self.config.effective_report_roots();
        let ignore = self.config.effective_report_ignore();
        let (idx, reps) = tokio::task::spawn_blocking(move || {
            (
                VaultIndex::build(&vault),
                discover_reports(&vault, &extra, &ignore),
            )
        })
        .await
        .unwrap_or_default();

        *self.index.write().await = idx;
        *self.reports.write().await = reps;
        let payload = serde_json::json!({ "type": "vault_changed", "reason": reason }).to_string();
        let _ = self.events.send(payload);
    }
}

pub fn build_router(state: AppState) -> Router {
    let api = Router::new()
        .route("/health", get(health))
        .route("/config", get(public_config))
        .route("/index", get(get_index))
        .route("/read", post(batch_read))
        .route("/search", get(search_notes))
        .route(
            "/notes/{*path}",
            get(get_note).put(put_note).delete(delete_note),
        )
        .route("/move", post(move_note))
        .route("/capture", post(capture_note))
        .route("/board", get(get_board))
        .route("/board/add", post(board_add))
        .route("/board/promote", post(board_promote))
        .route("/board/move", post(board_move))
        .route("/board/remove", post(board_remove))
        .route("/base/{*path}", get(get_base))
        .route("/lints", get(get_lints))
        .route("/mods", get(get_mods))
        .route("/mods/{id}/run", post(post_run_mod))
        .route("/reports", get(get_reports))
        .route("/reports/pins", get(get_report_pins))
        .route("/reports/saved", get(get_report_saved))
        .route("/reports/pins/sync", post(post_sync_report_pins))
        .route("/reports/_media/{filename}", get(get_report_media))
        .route("/reports/{id}/pin", post(post_pin_report))
        .route("/reports/{id}/save", post(post_save_report))
        .route("/reports/{id}/raw", get(get_report_raw))
        .route("/reports/{id}/videos", get(get_report_videos))
        .route("/reports/{id}/{*asset}", get(get_report_asset))
        .route("/attachments", post(upload_attachment))
        .route("/attachments/{*path}", get(get_attachment))
        .route("/ws", get(ws_handler))
        .layer(DefaultBodyLimit::max(64 * 1024 * 1024))
        .layer(middleware::from_fn(etag_middleware))
        .layer(middleware::from_fn_with_state(state.clone(), security_middleware));

    // Media and fonts are already compressed.
    let compress = DefaultPredicate::new()
        .and(NotForContentType::const_new("video/"))
        .and(NotForContentType::const_new("audio/"))
        .and(NotForContentType::const_new("image/"))
        .and(NotForContentType::const_new("font/"));
    Router::new()
        .nest("/api", api)
        .fallback(get(static_handler))
        .with_state(state)
        .layer(CompressionLayer::new().compress_when(compress))
}

/// API GET responses get a content ETag and `no-cache`: the browser revalidates every time,
/// and an unchanged response costs one round trip and no body (304).
async fn etag_middleware(req: axum::http::Request<axum::body::Body>, next: Next) -> Response {
    let path = req.uri().path();
    if req.method() != Method::GET
        || path.starts_with("/api/ws")
        || path.starts_with("/api/attachments")
        || path.starts_with("/api/reports/")
    {
        return next.run(req).await;
    }
    let if_none_match = req.headers().get(header::IF_NONE_MATCH).cloned();
    let res = next.run(req).await;
    let is_json = res
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with("application/json"));
    if res.status() != StatusCode::OK || !is_json {
        return res;
    }
    let (mut parts, body) = res.into_parts();
    let Ok(bytes) = axum::body::to_bytes(body, usize::MAX).await else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let tag = format!("\"{}\"", &sha256_str_bytes(&bytes)[..20]);
    parts.headers.insert(header::CACHE_CONTROL, header::HeaderValue::from_static("no-cache"));
    if let Ok(v) = header::HeaderValue::from_str(&tag) {
        parts.headers.insert(header::ETAG, v);
    }
    if if_none_match.is_some_and(|v| v.as_bytes() == tag.as_bytes()) {
        parts.status = StatusCode::NOT_MODIFIED;
        parts.headers.remove(header::CONTENT_TYPE);
        parts.headers.remove(header::CONTENT_LENGTH);
        return Response::from_parts(parts, axum::body::Body::empty());
    }
    Response::from_parts(parts, axum::body::Body::from(bytes))
}

fn sha256_str_bytes(b: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(b))
}

pub fn spawn_watcher(state: AppState) -> Option<RecommendedWatcher> {
    let (tx, mut rx) = tokio::sync::mpsc::channel::<()>(16);
    let mut watcher = notify::recommended_watcher(move |res: Result<Event, notify::Error>| {
        if let Ok(ev) = res {
            // Only react to actual mutations (never Access/Open/Close read events,
            // which would otherwise loop when the indexer reads files).
            let is_mutation = matches!(
                ev.kind,
                notify::EventKind::Create(_)
                    | notify::EventKind::Modify(notify::event::ModifyKind::Data(_))
                    | notify::EventKind::Modify(notify::event::ModifyKind::Name(_))
                    | notify::EventKind::Modify(notify::event::ModifyKind::Any)
                    | notify::EventKind::Remove(_)
            );
            if !is_mutation {
                return;
            }
            let ignored = ev.paths.iter().all(|p| {
                p.components()
                    .any(|c| c.as_os_str().to_string_lossy().starts_with('.'))
            });
            if !ignored {
                let _ = tx.try_send(());
            }
        }
    })
    .ok()?;

    let _ = watcher.watch(&state.config.vault, RecursiveMode::Recursive);
    for root in state.config.effective_report_roots() {
        if root.exists() {
            let _ = watcher.watch(&root, RecursiveMode::Recursive);
        }
    }

    tokio::spawn(async move {
        while rx.recv().await.is_some() {
            tokio::time::sleep(std::time::Duration::from_millis(120)).await;
            while rx.try_recv().is_ok() {}
            state.refresh("fs_watch").await;
        }
    });

    Some(watcher)
}

async fn security_middleware(
    State(state): State<AppState>,
    req: axum::http::Request<axum::body::Body>,
    next: Next,
) -> Response {
    let headers = req.headers();

    // If accessed through Tailscale Serve, verify login + device allowlist
    if let Some(login) = headers
        .get("tailscale-user-login")
        .and_then(|v| v.to_str().ok())
    {
        if !state.config.allowed_logins.is_empty()
            && !state
                .config
                .allowed_logins
                .iter()
                .any(|a| a.eq_ignore_ascii_case(login))
        {
            return (StatusCode::FORBIDDEN, "tailscale login not allowed").into_response();
        }
        if !state.config.allowed_devices.is_empty()
            && let Some(remote_ip) = headers
                .get("x-forwarded-for")
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.split(',').next())
                .map(str::trim)
                && !verify_tailscale_device(remote_ip, login, &state.config.allowed_devices).await {
                    return (StatusCode::FORBIDDEN, "tailscale device not allowed").into_response();
                }
    }

    // CSRF guard on mutating requests
    let method = req.method();
    if !matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS) {
        let ok = headers
            .get("x-folio")
            .and_then(|v| v.to_str().ok())
            .map(|v| v == "1")
            .unwrap_or(false);
        if !ok {
            return (StatusCode::FORBIDDEN, "missing X-Folio: 1 header").into_response();
        }
    }

    next.run(req).await
}

async fn verify_tailscale_device(ip: &str, expected_login: &str, allowed_devices: &[String]) -> bool {
    let Ok(out) = tokio::process::Command::new("tailscale")
        .args(["whois", "--json", ip])
        .output()
        .await
    else {
        return false;
    };
    if !out.status.success() {
        return false;
    }
    let Ok(val) = serde_json::from_slice::<serde_json::Value>(&out.stdout) else {
        return false;
    };
    let login = val
        .pointer("/UserProfile/LoginName")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    if !login.eq_ignore_ascii_case(expected_login) {
        return false;
    }
    let host = val
        .pointer("/Node/ComputedName")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    allowed_devices
        .iter()
        .any(|d| d.eq_ignore_ascii_case(host))
}

async fn health(State(state): State<AppState>) -> impl IntoResponse {
    let idx = state.index.read().await;
    Json(serde_json::json!({
        "ok": true,
        "notes": idx.notes.len(),
        "built_ms": idx.built_ms,
    }))
}

async fn public_config(State(state): State<AppState>) -> impl IntoResponse {
    let mods: Vec<PublicModAction> = state.config.actions.iter().map(Into::into).collect();
    let mut views: Vec<PublicModView> = state.config.views.iter().map(Into::into).collect();
    if !state.config.report_roots.is_empty() && !views.iter().any(|v| v.kind == "html-reports") {
        views.push(PublicModView {
            id: "reports".into(),
            label: "Reports".into(),
            kind: "html-reports".into(),
            url: None,
        });
    }
    Json(serde_json::json!({
        "inbox_folder": state.config.inbox_folder,
        "board_path": state.config.board_path,
        "attachments_folder": state.config.attachments_folder,
        "time_format": state.config.time_format,
        "right_sidebar": state.config.right_sidebar,
        "hidden_paths": state.config.hidden_paths,
        "pinned_paths": state.config.pinned_paths,
        "capture_default": state.config.capture_default,
        "mods": mods,
        "views": views,
    }))
}

#[derive(Deserialize)]
struct IndexQuery {
    view: Option<String>,
}

/// `?view=list` returns only the fields the note list needs (about 3x smaller).
/// The full metadata of one note comes with `GET /api/notes/{path}`.
async fn get_index(State(state): State<AppState>, Query(q): Query<IndexQuery>) -> Response {
    let idx = state.index.read().await;
    if q.view.as_deref() != Some("list") {
        return Json(serde_json::json!({
            "notes": idx.notes,
            "bases": idx.bases,
            "built_ms": idx.built_ms,
        }))
        .into_response();
    }
    let is_media = |l: &str| {
        let l = l.split(['|', '#']).next().unwrap_or("").trim().to_ascii_lowercase();
        [".png", ".jpg", ".jpeg", ".gif", ".webp", ".svg", ".avif", ".bmp", ".mp4", ".webm", ".mov", ".m4v", ".ogv"]
            .iter()
            .any(|e| l.ends_with(e))
    };
    let notes: Vec<_> = idx
        .notes
        .iter()
        .map(|n| {
            let mut fm = serde_json::Map::new();
            if let Some(v) = n.frontmatter.get("source_url") {
                fm.insert("source_url".into(), v.clone());
            }
            serde_json::json!({
                "path": n.path,
                "title": n.title,
                "folder": n.folder,
                "frontmatter": fm,
                "tags": n.tags,
                "outgoing_links": n.outgoing_links.iter().filter(|l| is_media(l)).collect::<Vec<_>>(),
                "excerpt": n.excerpt,
                "mtime": n.mtime,
                "sha256": n.sha256,
                "is_base": n.is_base,
                "is_board": n.is_board,
            })
        })
        .collect();
    Json(serde_json::json!({ "notes": notes, "bases": idx.bases })).into_response()
}

#[derive(Deserialize)]
struct BatchReadReq {
    paths: Vec<String>,
}

#[derive(Serialize)]
struct BatchReadItem {
    path: String,
    content: Option<String>,
    sha256: Option<String>,
    error: Option<String>,
}

async fn batch_read(
    State(state): State<AppState>,
    Json(req): Json<BatchReadReq>,
) -> impl IntoResponse {
    let mut items = Vec::with_capacity(req.paths.len());
    for raw in req.paths {
        match resolve_vault_path(&state.config.vault, &raw) {
            Ok((clean, full)) => match fs::read_to_string(&full) {
                Ok(content) => {
                    let sha = sha256_str(&content);
                    items.push(BatchReadItem {
                        path: clean,
                        content: Some(content),
                        sha256: Some(sha),
                        error: None,
                    });
                }
                Err(e) => items.push(BatchReadItem {
                    path: clean,
                    content: None,
                    sha256: None,
                    error: Some(e.to_string()),
                }),
            },
            Err(e) => items.push(BatchReadItem {
                path: raw,
                content: None,
                sha256: None,
                error: Some(e),
            }),
        }
    }
    Json(serde_json::json!({ "notes": items }))
}

#[derive(Deserialize)]
struct SearchQuery {
    #[serde(default)]
    q: String,
    tag: Option<String>,
    folder: Option<String>,
    limit: Option<usize>,
}

async fn search_notes(
    State(state): State<AppState>,
    Query(q): Query<SearchQuery>,
) -> impl IntoResponse {
    let idx = state.index.read().await;
    let hits = idx.search(
        &q.q,
        q.tag.as_deref(),
        q.folder.as_deref(),
        q.limit.unwrap_or(50).min(200),
    );
    Json(serde_json::json!({ "total": hits.len(), "results": hits }))
}

async fn get_note(
    State(state): State<AppState>,
    AxumPath(path): AxumPath<String>,
) -> Response {
    let (clean, full) = match resolve_vault_path(&state.config.vault, &path) {
        Ok(v) => v,
        Err(e) => return (StatusCode::BAD_REQUEST, e).into_response(),
    };
    let Ok(content) = fs::read_to_string(&full) else {
        return (StatusCode::NOT_FOUND, format!("not found: {clean}")).into_response();
    };
    let sha = sha256_str(&content);
    let idx = state.index.read().await;
    let meta = idx.by_path.get(&clean).map(|&i| &idx.notes[i]);
    Json(serde_json::json!({
        "path": clean,
        "content": content,
        "sha256": sha,
        "meta": meta,
    }))
    .into_response()
}

#[derive(Deserialize)]
struct PutNoteReq {
    content: String,
    base_sha256: Option<String>,
    base_content: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RenameEligibility {
    Eligible,
    ProtectedBoard,
    ProtectedNonMarkdown,
    ProtectedPinned,
    ProtectedHidden,
}

fn rename_eligibility(cfg: &Config, rel: &str) -> RenameEligibility {
    if !rel.ends_with(".md") {
        return RenameEligibility::ProtectedNonMarkdown;
    }
    if rel.eq_ignore_ascii_case(&cfg.board_path) {
        return RenameEligibility::ProtectedBoard;
    }
    for pinned in &cfg.pinned_paths {
        let p = pinned.trim().trim_start_matches('/');
        if p.is_empty() {
            continue;
        }
        if rel.eq_ignore_ascii_case(p)
            || (!p.ends_with(".md") && rel.eq_ignore_ascii_case(&format!("{p}.md")))
        {
            return RenameEligibility::ProtectedPinned;
        }
    }
    for hidden in &cfg.hidden_paths {
        let h = hidden.trim().trim_matches('/');
        if h.is_empty() {
            continue;
        }
        if rel.eq_ignore_ascii_case(h)
            || rel
                .to_ascii_lowercase()
                .starts_with(&format!("{}/", h.to_ascii_lowercase()))
        {
            return RenameEligibility::ProtectedHidden;
        }
    }
    RenameEligibility::Eligible
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum FileRenameDecision {
    SkippedProtected,
    SkippedNoLeadingH1,
    SkippedUnsanitizableTitle,
    AlreadyMatchesFilename,
    SkippedCollision { desired_path: String },
    Rename { from: String, to: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum RenameOutcome {
    Unchanged,
    Renamed { from: String, to: String },
    BlockedCollision { desired_path: String },
    BlockedProtected,
    BlockedInvalidFilename,
}

fn plan_file_rename(
    vault: &std::path::Path,
    clean: &str,
    full: &std::path::Path,
    eligibility: RenameEligibility,
    new_title: &NoteTitle,
) -> FileRenameDecision {
    match eligibility {
        RenameEligibility::ProtectedBoard
        | RenameEligibility::ProtectedNonMarkdown
        | RenameEligibility::ProtectedPinned
        | RenameEligibility::ProtectedHidden => return FileRenameDecision::SkippedProtected,
        RenameEligibility::Eligible => {}
    }
    let NoteTitle::LeadingH1(new_h1) = new_title else {
        return FileRenameDecision::SkippedNoLeadingH1;
    };
    let Some(new_stem) = sanitize_filename_opt(new_h1) else {
        return FileRenameDecision::SkippedUnsanitizableTitle;
    };
    let target_rel = match clean.rsplit_once('/') {
        Some((dir, _)) => format!("{dir}/{new_stem}.md"),
        None => format!("{new_stem}.md"),
    };
    if target_rel == clean {
        return FileRenameDecision::AlreadyMatchesFilename;
    }
    let target_full = vault.join(&target_rel);
    let same_file = target_full.exists()
        && fs::canonicalize(full).ok() == fs::canonicalize(&target_full).ok();
    if target_full.exists() && !same_file {
        return FileRenameDecision::SkippedCollision {
            desired_path: target_rel,
        };
    }
    FileRenameDecision::Rename {
        from: clean.to_string(),
        to: target_rel,
    }
}

/// Unconditionally synchronize any card in `TODO.md` pointing to `from_clean` (or `to_clean`)
/// so both target path and display alias match the note's canonical title.
fn sync_board_wikilinks(
    state: &AppState,
    from_clean: &str,
    to_clean: &str,
    canonical_title: &str,
) -> usize {
    let board_full = state.config.vault.join(&state.config.board_path);
    let Ok(content) = fs::read_to_string(&board_full) else {
        return 0;
    };
    let (after_old, n1) = rewrite_wikilinks_with_mode(
        &content,
        from_clean,
        to_clean,
        None,
        Some(canonical_title),
        AliasRewriteMode::ForceCanonicalTitle,
    );
    let (final_board, n2) = if to_clean != from_clean {
        rewrite_wikilinks_with_mode(
            &after_old,
            to_clean,
            to_clean,
            None,
            Some(canonical_title),
            AliasRewriteMode::ForceCanonicalTitle,
        )
    } else {
        (after_old, 0)
    };
    let total = n1 + n2;
    if total > 0 && atomic_write(&board_full, final_board.as_bytes()).is_ok() {
        total
    } else {
        0
    }
}

/// Rewrite incoming wikilinks in non-board Markdown notes, preserving custom prose aliases.
async fn rewrite_non_board_wikilinks(
    state: &AppState,
    from_clean: &str,
    to_clean: &str,
    old_title: Option<&str>,
    new_title: Option<&str>,
) -> (usize, usize) {
    let mut rewritten_files = 0usize;
    let mut rewritten_links = 0usize;
    let mut idx_paths: Vec<String> = {
        let idx = state.index.read().await;
        idx.notes
            .iter()
            .filter(|n| {
                !n.is_base
                    && n.path != from_clean
                    && !n.path.eq_ignore_ascii_case(&state.config.board_path)
            })
            .map(|n| n.path.clone())
            .collect()
    };
    if !to_clean.eq_ignore_ascii_case(&state.config.board_path)
        && !idx_paths.iter().any(|p| p == to_clean)
    {
        idx_paths.push(to_clean.to_string());
    }
    for rel in idx_paths {
        let p = state.config.vault.join(&rel);
        if let Ok(content) = fs::read_to_string(&p) {
            let (updated, n) = rewrite_wikilinks_with_mode(
                &content,
                from_clean,
                to_clean,
                old_title,
                new_title,
                AliasRewriteMode::PreserveCustomProseAliases,
            );
            if n > 0 && atomic_write(&p, updated.as_bytes()).is_ok() {
                rewritten_files += 1;
                rewritten_links += n;
            }
        }
    }
    (rewritten_files, rewritten_links)
}

async fn put_note(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(path): AxumPath<String>,
    Json(req): Json<PutNoteReq>,
) -> Response {
    let (clean, full) = match resolve_vault_path(&state.config.vault, &path) {
        Ok(v) => v,
        Err(e) => return (StatusCode::BAD_REQUEST, e).into_response(),
    };
    let prev_content = fs::read_to_string(&full).ok();
    let old_title = prev_content
        .as_deref()
        .map(|c| extract_note_title(&clean, c));
    let old_stem = std::path::Path::new(&clean)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_string();
    let is_board_file = clean.eq_ignore_ascii_case(&state.config.board_path);
    let prev_board_alias = if is_board_file {
        None
    } else {
        fs::read_to_string(state.config.vault.join(&state.config.board_path))
            .ok()
            .and_then(|c| parse_board(&c).find_card_alias_for(&clean))
    };

    let header_sha = headers
        .get(header::IF_MATCH)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim_matches('"').to_string());
    let base_sha = req.base_sha256.or(header_sha);

    match write_note_safe(
        &full,
        &req.content,
        base_sha.as_deref(),
        req.base_content.as_deref(),
    ) {
        Ok(WriteOutcome::Written { mut sha256, merged }) => {
            let mut final_content = if merged {
                fs::read_to_string(&full).unwrap_or_else(|_| req.content.clone())
            } else {
                req.content.clone()
            };
            let mut final_path = clean.clone();
            let mut content_updated = false;

            let new_title = extract_note_title(&clean, &final_content);
            let eligibility = rename_eligibility(&state.config, &clean);
            let title_changed = old_title
                .as_ref()
                .map(NoteTitle::as_str)
                .is_some_and(|ot| ot != new_title.as_str());

            if eligibility == RenameEligibility::Eligible
                && let NoteTitle::LeadingH1(new_h1) = &new_title
            {
                let mut old_candidates: Vec<&str> = vec![old_stem.as_str()];
                if let Some(ot) = old_title.as_ref() {
                    old_candidates.push(ot.as_str());
                }
                if let Some(ba) = prev_board_alias.as_deref() {
                    old_candidates.push(ba);
                }
                if let Some(updated) =
                    sync_frontmatter_description(&final_content, &old_candidates, new_h1)
                    && atomic_write(&full, updated.as_bytes()).is_ok()
                {
                    sha256 = sha256_str(&updated);
                    final_content = updated;
                    content_updated = true;
                }
            }

            let rename_outcome =
                match plan_file_rename(&state.config.vault, &clean, &full, eligibility, &new_title)
                {
                    FileRenameDecision::SkippedProtected => {
                        if title_changed {
                            RenameOutcome::BlockedProtected
                        } else {
                            RenameOutcome::Unchanged
                        }
                    }
                    FileRenameDecision::SkippedNoLeadingH1
                    | FileRenameDecision::AlreadyMatchesFilename => RenameOutcome::Unchanged,
                    FileRenameDecision::SkippedUnsanitizableTitle => {
                        RenameOutcome::BlockedInvalidFilename
                    }
                    FileRenameDecision::SkippedCollision { desired_path } => {
                        RenameOutcome::BlockedCollision { desired_path }
                    }
                    FileRenameDecision::Rename { from, to } => {
                        let target_full = state.config.vault.join(&to);
                        if fs::rename(&full, &target_full).is_ok() {
                            final_path = to.clone();
                            RenameOutcome::Renamed { from, to }
                        } else {
                            RenameOutcome::BlockedCollision { desired_path: to }
                        }
                    }
                };

            let board_synced = if is_board_file {
                false
            } else {
                let board_links =
                    sync_board_wikilinks(&state, &clean, &final_path, new_title.as_str());
                if final_path != clean || title_changed {
                    rewrite_non_board_wikilinks(
                        &state,
                        &clean,
                        &final_path,
                        old_title.as_ref().map(NoteTitle::as_str),
                        Some(new_title.as_str()),
                    )
                    .await;
                }
                board_links > 0
            };

            state.refresh("put_note").await;
            let mut resp = serde_json::json!({
                "path": final_path,
                "title": new_title.as_str(),
                "title_source": new_title.source(),
                "rename": rename_outcome,
                "board_synced": board_synced,
                "sha256": sha256,
                "merged": merged,
            });
            if let RenameOutcome::Renamed { from, .. } = &rename_outcome {
                resp["renamed_from"] = serde_json::Value::String(from.clone());
            }
            if content_updated {
                resp["content"] = serde_json::Value::String(final_content);
            }
            Json(resp).into_response()
        }
        Ok(WriteOutcome::Conflict {
            current_sha256,
            diff,
        }) => (
            StatusCode::CONFLICT,
            Json(serde_json::json!({
                "error": "conflict",
                "current_sha256": current_sha256,
                "diff": diff,
            })),
        )
            .into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e).into_response(),
    }
}

async fn delete_note(
    State(state): State<AppState>,
    AxumPath(path): AxumPath<String>,
) -> Response {
    match move_to_trash(&state.config.vault, &path) {
        Ok(clean) => {
            state.refresh("delete_note").await;
            Json(serde_json::json!({ "trashed": clean })).into_response()
        }
        Err(e) => (StatusCode::NOT_FOUND, e).into_response(),
    }
}

#[derive(Deserialize)]
struct MoveReq {
    from: String,
    to: String,
}

async fn move_note(State(state): State<AppState>, Json(req): Json<MoveReq>) -> Response {
    let (from_clean, from_full) = match resolve_vault_path(&state.config.vault, &req.from) {
        Ok(v) => v,
        Err(e) => return (StatusCode::BAD_REQUEST, e).into_response(),
    };
    let (to_clean, to_full) = match resolve_vault_path(&state.config.vault, &req.to) {
        Ok(v) => v,
        Err(e) => return (StatusCode::BAD_REQUEST, e).into_response(),
    };
    if !from_full.exists() {
        return (StatusCode::NOT_FOUND, format!("not found: {from_clean}")).into_response();
    }
    if to_full.exists() {
        return (StatusCode::CONFLICT, format!("already exists: {to_clean}")).into_response();
    }
    if let Some(parent) = to_full.parent()
        && let Err(e) = fs::create_dir_all(parent) {
            return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response();
        }
    let moved_content = fs::read_to_string(&from_full).unwrap_or_default();
    let old_title = extract_note_title(&from_clean, &moved_content);
    let new_title = extract_note_title(&to_clean, &moved_content);
    if let Err(e) = fs::rename(&from_full, &to_full) {
        return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response();
    }

    // Rewrite incoming wikilinks across TODO.md (canonical title) and all other .md files
    let board_links = sync_board_wikilinks(&state, &from_clean, &to_clean, new_title.as_str());
    let (mut rewritten_files, mut rewritten_links) = rewrite_non_board_wikilinks(
        &state,
        &from_clean,
        &to_clean,
        Some(old_title.as_str()),
        Some(new_title.as_str()),
    )
    .await;
    if board_links > 0 {
        rewritten_files += 1;
        rewritten_links += board_links;
    }

    state.refresh("move_note").await;
    Json(serde_json::json!({
        "from": from_clean,
        "to": to_clean,
        "rewritten_files": rewritten_files,
        "rewritten_links": rewritten_links,
    }))
    .into_response()
}

#[derive(Deserialize)]
struct CaptureReq {
    title: String,
    #[serde(default)]
    body: String,
    #[serde(default = "default_capture_kind")]
    kind: String, // "note" | "todo"
    #[serde(default)]
    tags: Vec<String>,
    source_url: Option<String>,
    lane: Option<String>,
}

fn default_capture_kind() -> String {
    "note".into()
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum TaskInputKind {
    MarkdownLink { label: String, url: String },
    BareUrl { url: String, derived_title: String },
    TextWithUrl { url: String, derived_title: String },
    PlainText { text: String },
}

fn url_short_label(url: &str) -> String {
    let without_q = url.split(['?', '#']).next().unwrap_or(url);
    let after_scheme = without_q
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(without_q);
    let parts: Vec<&str> = after_scheme
        .split('/')
        .filter(|s| !s.is_empty())
        .collect();
    if parts.len() >= 3 {
        let last = parts[parts.len() - 1];
        let prev = parts[parts.len() - 2];
        let stem = last
            .strip_suffix(".html")
            .or_else(|| last.strip_suffix(".htm"))
            .or_else(|| last.strip_suffix(".md"))
            .unwrap_or(last);
        format!("{prev} {stem}")
    } else if parts.len() == 2 {
        let last = parts[1];
        last.strip_suffix(".html")
            .or_else(|| last.strip_suffix(".htm"))
            .or_else(|| last.strip_suffix(".md"))
            .unwrap_or(last)
            .to_string()
    } else {
        parts.first().copied().unwrap_or("Saved link").to_string()
    }
}

fn classify_task_input(raw: &str) -> TaskInputKind {
    let trimmed = raw.trim();
    if trimmed.starts_with('[')
        && let Some(mid) = trimmed.find("](")
        && trimmed.ends_with(')')
    {
        let label = trimmed[1..mid].trim();
        let url = trimmed[mid + 2..trimmed.len() - 1].trim();
        if !label.is_empty() && !url.is_empty() {
            return TaskInputKind::MarkdownLink {
                label: label.to_string(),
                url: url.to_string(),
            };
        }
    }
    if (trimmed.starts_with("http://") || trimmed.starts_with("https://"))
        && !trimmed.contains(char::is_whitespace)
    {
        return TaskInputKind::BareUrl {
            url: trimmed.to_string(),
            derived_title: url_short_label(trimmed),
        };
    }
    if let Some(url) = extract_first_url(trimmed) {
        let label = url_short_label(&url);
        let combined = trimmed.replacen(&url, &label, 1);
        let clean_title = combined.split_whitespace().collect::<Vec<_>>().join(" ");
        let derived_title = if clean_title.is_empty() { label } else { clean_title };
        return TaskInputKind::TextWithUrl { url, derived_title };
    }
    TaskInputKind::PlainText {
        text: trimmed.to_string(),
    }
}

fn parse_task_input(raw: &str) -> (String, Option<String>, Option<String>) {
    match classify_task_input(raw) {
        TaskInputKind::MarkdownLink { label, url } => {
            let body = format!("[{label}]({url})");
            (label, Some(url), Some(body))
        }
        TaskInputKind::BareUrl { url, derived_title } => (derived_title, Some(url.clone()), Some(url)),
        TaskInputKind::TextWithUrl { url, derived_title } => {
            (derived_title, Some(url.clone()), Some(url))
        }
        TaskInputKind::PlainText { text } => (text, None, None),
    }
}

fn extract_first_url(text: &str) -> Option<String> {
    let mut best: Option<usize> = None;
    for scheme in ["https://", "http://"] {
        if let Some(i) = text.find(scheme) {
            best = Some(best.map_or(i, |b| b.min(i)));
        }
    }
    let start = best?;
    let rest = &text[start..];
    let end = rest
        .find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '\''))
        .unwrap_or(rest.len());
    let mut url = &rest[..end];
    loop {
        let trimmed = match url.chars().last() {
            Some('.' | ',' | ';' | ':' | '!' | '?' | ']') => &url[..url.len() - 1],
            Some(')') if url.matches(')').count() > url.matches('(').count() => {
                &url[..url.len() - 1]
            }
            _ => break,
        };
        url = trimmed;
    }
    if url.len() > "http://".len() && url != "https://" {
        Some(url.to_string())
    } else {
        None
    }
}

fn write_inbox_note(
    state: &AppState,
    raw_title: &str,
    body_in: &str,
    is_todo: bool,
    tags_in: &[String],
    source_url_in: Option<&str>,
) -> Result<(String, String, String), String> {
    let (derived_title, derived_url, derived_body) = if is_todo {
        parse_task_input(raw_title)
    } else {
        (raw_title.trim().to_string(), None, None)
    };
    let fname = sanitize_filename(&derived_title);
    let inbox = state.config.inbox_folder.trim_end_matches('/');
    let mut stem = fname.clone();
    let mut rel = format!("{inbox}/{stem}.md");
    let mut full = state.config.vault.join(&rel);
    if full.exists() {
        let stamp = Local::now().format("%H%M%S");
        stem = format!("{fname} {stamp}");
        rel = format!("{inbox}/{stem}.md");
        full = state.config.vault.join(&rel);
    }

    let today = Local::now().format("%Y-%m-%d").to_string();
    let mut tags = tags_in.to_vec();
    if is_todo && !tags.iter().any(|t| t == "todo") {
        tags.push("todo".into());
    }
    let source_url = source_url_in
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or(derived_url)
        .or_else(|| extract_first_url(body_in))
        .or_else(|| extract_first_url(raw_title));

    let mut fm = String::from("---\n");
    fm.push_str(&format!("type: {}\n", if is_todo { "task" } else { "capture" }));
    if is_todo {
        fm.push_str("status: open\n");
    }
    if !tags.is_empty() {
        fm.push_str("tags:\n");
        for t in &tags {
            fm.push_str(&format!("  - {}\n", t.trim_start_matches('#')));
        }
    }
    fm.push_str(&format!("created: {today}\nupdated: {today}\n"));
    if is_todo {
        fm.push_str(&format!("requested: {today}\n"));
    }
    let desc = stem.replace('"', "'");
    fm.push_str(&format!("description: \"{desc}\"\n"));
    if let Some(u) = &source_url {
        fm.push_str(&format!("source_url: {u}\n"));
    }
    fm.push_str("---\n\n");
    fm.push_str(&format!("# {stem}\n"));
    let body_text = if !body_in.trim().is_empty() {
        Some(body_in.trim().to_string())
    } else {
        derived_body
    };
    if let Some(body) = body_text {
        let trimmed = body.trim();
        if !trimmed.is_empty() {
            fm.push('\n');
            fm.push_str(trimmed);
            fm.push('\n');
        }
    }

    atomic_write(&full, fm.as_bytes())?;
    // Return `stem` as the single canonical title so filename, leading H1, description, and board card match 100%.
    Ok((rel, stem, fm))
}

async fn capture_note(State(state): State<AppState>, Json(req): Json<CaptureReq>) -> Response {
    let is_todo = req.kind.eq_ignore_ascii_case("todo");
    let (rel, canonical_title, fm) = match write_inbox_note(
        &state,
        &req.title,
        &req.body,
        is_todo,
        &req.tags,
        req.source_url.as_deref(),
    ) {
        Ok(v) => v,
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e).into_response(),
    };

    // If TODO, automatically prepend a canonical wikilink card to TODO.md
    if is_todo {
        let board_full = state.config.vault.join(&state.config.board_path);
        let board_text = fs::read_to_string(&board_full).unwrap_or_else(|_| {
            "---\nkanban-plugin: board\n---\n\n## Backlog\n\n## TODO\n\n## Done\n\n## File to note\n"
                .into()
        });
        let mut board = parse_board(&board_text);
        let card_raw = canonical_card_wikilink(&rel, &canonical_title);
        let lane = req.lane.as_deref().unwrap_or("Backlog");
        board.prepend_card(lane, card_raw);
        let _ = atomic_write(&board_full, serialize_board(&board).as_bytes());
    }

    state.refresh("capture").await;
    Json(serde_json::json!({
        "path": rel,
        "sha256": sha256_str(&fm),
        "kind": if is_todo { "todo" } else { "note" },
    }))
    .into_response()
}

async fn get_board(State(state): State<AppState>) -> Response {
    let full = state.config.vault.join(&state.config.board_path);
    let content = match fs::read_to_string(&full) {
        Ok(c) => c,
        Err(_) => {
            return (
                StatusCode::NOT_FOUND,
                format!("board not found: {}", state.config.board_path),
            )
                .into_response()
        }
    };
    let sha = sha256_str(&content);
    let mut board = parse_board(&content);
    {
        let idx = state.index.read().await;
        board.resolve_cards(&idx);
    }
    Json(serde_json::json!({
        "path": state.config.board_path,
        "sha256": sha,
        "lanes": board.lanes,
    }))
    .into_response()
}

#[derive(Deserialize)]
struct BoardAddReq {
    lane: String,
    title: String,
    #[serde(default = "default_true")]
    create_note: bool,
}
fn default_true() -> bool {
    true
}

async fn board_add(State(state): State<AppState>, Json(req): Json<BoardAddReq>) -> Response {
    let raw_in = req.title.trim();
    let mut created_path: Option<String> = None;
    let mut created_content: Option<String> = None;
    let card_raw = if req.create_note && !raw_in.starts_with("[[") {
        match write_inbox_note(&state, raw_in, "", true, &[], None) {
            Ok((rel, canonical_title, content)) => {
                created_path = Some(rel.clone());
                created_content = Some(content);
                canonical_card_wikilink(&rel, &canonical_title)
            }
            Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e).into_response(),
        }
    } else {
        let idx = state.index.read().await;
        normalize_card_raw_for_index(raw_in, &idx)
    };
    let full = state.config.vault.join(&state.config.board_path);
    let content = fs::read_to_string(&full).unwrap_or_default();
    let mut board = parse_board(&content);
    board.prepend_card(&req.lane, card_raw);
    let serialized = serialize_board(&board);
    if let Err(e) = atomic_write(&full, serialized.as_bytes()) {
        return (StatusCode::INTERNAL_SERVER_ERROR, e).into_response();
    }
    state.refresh("board_add").await;
    {
        let idx = state.index.read().await;
        board.resolve_cards(&idx);
    }
    let note_sha256 = created_content.as_deref().map(sha256_str);
    Json(serde_json::json!({
        "lanes": board.lanes,
        "sha256": sha256_str(&serialized),
        "path": created_path,
        "content": created_content,
        "note_sha256": note_sha256,
    }))
    .into_response()
}

#[derive(Deserialize)]
struct BoardPromoteReq {
    lane: String,
    card_index: usize,
}

async fn board_promote(
    State(state): State<AppState>,
    Json(req): Json<BoardPromoteReq>,
) -> Response {
    let full = state.config.vault.join(&state.config.board_path);
    let content = match fs::read_to_string(&full) {
        Ok(c) => c,
        Err(_) => return (StatusCode::NOT_FOUND, "board not found").into_response(),
    };
    let mut board = parse_board(&content);
    let raw_in = match board
        .lanes
        .iter()
        .find(|l| l.name.eq_ignore_ascii_case(&req.lane))
        .and_then(|l| l.cards.get(req.card_index))
    {
        Some(c) => c.raw.clone(),
        None => return (StatusCode::BAD_REQUEST, "card not found").into_response(),
    };
    let (rel, canonical_title, note_content) =
        match write_inbox_note(&state, &raw_in, "", true, &[], None) {
            Ok(v) => v,
            Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e).into_response(),
        };
    let card_raw = canonical_card_wikilink(&rel, &canonical_title);
    if let Err(e) = board.replace_card_raw(&req.lane, req.card_index, card_raw) {
        return (StatusCode::BAD_REQUEST, e).into_response();
    }
    let serialized = serialize_board(&board);
    if let Err(e) = atomic_write(&full, serialized.as_bytes()) {
        return (StatusCode::INTERNAL_SERVER_ERROR, e).into_response();
    }
    state.refresh("board_promote").await;
    {
        let idx = state.index.read().await;
        board.resolve_cards(&idx);
    }
    let note_sha256 = sha256_str(&note_content);
    Json(serde_json::json!({
        "lanes": board.lanes,
        "sha256": sha256_str(&serialized),
        "path": rel,
        "content": note_content,
        "note_sha256": note_sha256,
    }))
    .into_response()
}

#[derive(Deserialize)]
struct BoardMoveReq {
    from_lane: String,
    card_index: usize,
    to_lane: String,
    to_index: Option<usize>,
}

async fn board_move(State(state): State<AppState>, Json(req): Json<BoardMoveReq>) -> Response {
    let full = state.config.vault.join(&state.config.board_path);
    let Ok(content) = fs::read_to_string(&full) else {
        return (StatusCode::NOT_FOUND, "board not found").into_response();
    };
    let mut board = parse_board(&content);
    if let Err(e) = board.move_card(&req.from_lane, req.card_index, &req.to_lane, req.to_index) {
        return (StatusCode::BAD_REQUEST, e).into_response();
    }
    let serialized = serialize_board(&board);
    if let Err(e) = atomic_write(&full, serialized.as_bytes()) {
        return (StatusCode::INTERNAL_SERVER_ERROR, e).into_response();
    }
    state.refresh("board_move").await;
    {
        let idx = state.index.read().await;
        board.resolve_cards(&idx);
    }
    Json(serde_json::json!({ "lanes": board.lanes, "sha256": sha256_str(&serialized) }))
        .into_response()
}

#[derive(Deserialize)]
struct BoardRemoveReq {
    lane: String,
    card_index: usize,
}

async fn board_remove(State(state): State<AppState>, Json(req): Json<BoardRemoveReq>) -> Response {
    let full = state.config.vault.join(&state.config.board_path);
    let Ok(content) = fs::read_to_string(&full) else {
        return (StatusCode::NOT_FOUND, "board not found").into_response();
    };
    let mut board = parse_board(&content);
    if let Err(e) = board.remove_card(&req.lane, req.card_index) {
        return (StatusCode::BAD_REQUEST, e).into_response();
    }
    let serialized = serialize_board(&board);
    if let Err(e) = atomic_write(&full, serialized.as_bytes()) {
        return (StatusCode::INTERNAL_SERVER_ERROR, e).into_response();
    }
    state.refresh("board_remove").await;
    {
        let idx = state.index.read().await;
        board.resolve_cards(&idx);
    }
    Json(serde_json::json!({ "lanes": board.lanes, "sha256": sha256_str(&serialized) }))
        .into_response()
}

async fn get_base(
    State(state): State<AppState>,
    AxumPath(path): AxumPath<String>,
) -> Response {
    let (clean, full) = match resolve_vault_path(&state.config.vault, &path) {
        Ok(v) => v,
        Err(e) => return (StatusCode::BAD_REQUEST, e).into_response(),
    };
    let Ok(yaml) = fs::read_to_string(&full) else {
        return (StatusCode::NOT_FOUND, format!("not found: {clean}")).into_response();
    };
    let idx = state.index.read().await;
    match evaluate_base(&clean, &yaml, &idx.notes) {
        Ok(eval) => Json(eval).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, e).into_response(),
    }
}

async fn get_lints(State(state): State<AppState>) -> impl IntoResponse {
    let idx = state.index.read().await;
    let items = run_lints(&state.config, &idx);
    Json(serde_json::json!({ "items": items }))
}

async fn get_mods(State(state): State<AppState>) -> impl IntoResponse {
    let mods: Vec<PublicModAction> = state.config.actions.iter().map(Into::into).collect();
    let views: Vec<PublicModView> = state.config.views.iter().map(Into::into).collect();
    Json(serde_json::json!({ "actions": mods, "views": views }))
}

async fn post_run_mod(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    let Some(action) = state.config.actions.iter().find(|a| a.id == id) else {
        return (StatusCode::NOT_FOUND, format!("mod not found: {id}")).into_response();
    };
    match run_mod_action(&state.config, action).await {
        Ok(res) => {
            state.refresh("mod_run").await;
            Json(res).into_response()
        }
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e).into_response(),
    }
}

async fn get_reports(State(state): State<AppState>) -> impl IntoResponse {
    let mut reps = state.refresh_reports().await;
    let report_state = {
        let mut guard = state.report_state.write().await;
        if enrich_report_state(&mut guard, &reps) {
            let pins_path = state.config.resolved_pinned_reports_path();
            let _ = save_report_state(&pins_path, &guard);
        }
        guard.clone()
    };
    let pinned_ids: std::collections::HashSet<&str> =
        report_state.pins.iter().map(|p| p.id.as_str()).collect();
    let saved_ids: std::collections::HashSet<&str> =
        report_state.saved.iter().map(|s| s.id.as_str()).collect();
    for r in &mut reps {
        let keep_state = ReportKeepState::from_flags(
            pinned_ids.contains(r.id.as_str()),
            saved_ids.contains(r.id.as_str()),
        );
        r.pinned = keep_state.is_pinned();
        r.saved = keep_state.is_saved();
        r.keep_state = keep_state;
    }
    Json(serde_json::json!({ "reports": reps }))
}

async fn get_report_pins(State(state): State<AppState>) -> impl IntoResponse {
    let report_state = state.report_state.read().await.clone();
    Json(serde_json::json!({
        "pins": report_state.pins,
        "saved": report_state.saved,
    }))
}

async fn get_report_saved(State(state): State<AppState>) -> impl IntoResponse {
    let saved = state.report_state.read().await.saved.clone();
    Json(serde_json::json!({ "saved": saved }))
}

#[derive(Deserialize)]
struct PinReportReq {
    pinned: bool,
}

async fn post_pin_report(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<PinReportReq>,
) -> Response {
    let mut reps = state.reports.read().await.clone();
    if req.pinned && !reps.iter().any(|r| r.id == id) {
        reps = state.refresh_reports().await;
    }
    let pins_path = state.config.resolved_pinned_reports_path();
    let mut guard = state.report_state.write().await;
    let mut next_state = guard.clone();
    set_pin(&mut next_state.pins, &id, req.pinned, &reps, now_unix_secs());
    if let Err(e) = save_report_state(&pins_path, &next_state) {
        return (StatusCode::INTERNAL_SERVER_ERROR, e).into_response();
    }
    *guard = next_state.clone();
    Json(serde_json::json!({
        "id": id,
        "pinned": req.pinned,
        "pins": next_state.pins,
    }))
    .into_response()
}

#[derive(Deserialize)]
struct SaveReportReq {
    saved: bool,
}

async fn post_save_report(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<SaveReportReq>,
) -> Response {
    let mut reps = state.reports.read().await.clone();
    if req.saved && !reps.iter().any(|r| r.id == id) {
        reps = state.refresh_reports().await;
    }
    let pins_path = state.config.resolved_pinned_reports_path();
    let mut guard = state.report_state.write().await;
    let mut next_state = guard.clone();
    set_saved(&mut next_state.saved, &id, req.saved, &reps, now_unix_secs());
    if let Err(e) = save_report_state(&pins_path, &next_state) {
        return (StatusCode::INTERNAL_SERVER_ERROR, e).into_response();
    }
    *guard = next_state.clone();
    Json(serde_json::json!({
        "id": id,
        "saved": req.saved,
        "saved_reports": next_state.saved,
    }))
    .into_response()
}

#[derive(Deserialize)]
struct SyncReportPinsReq {
    #[serde(default)]
    ids: Vec<String>,
}

async fn post_sync_report_pins(
    State(state): State<AppState>,
    Json(req): Json<SyncReportPinsReq>,
) -> Response {
    let reps = state.reports.read().await.clone();
    let pins_path = state.config.resolved_pinned_reports_path();
    let mut guard = state.report_state.write().await;
    let mut next_state = guard.clone();
    let changed = sync_pins(&mut next_state.pins, &req.ids, &reps, now_unix_secs());
    if changed {
        if let Err(e) = save_report_state(&pins_path, &next_state) {
            return (StatusCode::INTERNAL_SERVER_ERROR, e).into_response();
        }
        *guard = next_state.clone();
    }
    Json(serde_json::json!({
        "pins": next_state.pins,
        "saved": next_state.saved,
    }))
    .into_response()
}

#[derive(Deserialize)]
struct RawReportQuery {
    original: Option<u8>,
}

#[derive(Deserialize)]
struct MediaQuery {
    share: Option<u8>,
}

async fn get_report_media(
    State(state): State<AppState>,
    AxumPath(filename): AxumPath<String>,
    Query(q): Query<MediaQuery>,
    method: Method,
    headers: HeaderMap,
) -> Response {
    let Some(path) = state.report_media.resolve_cached_media(&filename) else {
        return (StatusCode::NOT_FOUND, "media not found").into_response();
    };
    if q.share == Some(1) && is_video_path(&path) {
        let share_path = match state.report_media.prepare_share_video(&path).await {
            Ok(p) => p,
            Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
        };
        let clean = clean_share_filename(&filename);
        let disp = format!("inline; filename=\"{clean}\"");
        return serve_file_range(
            &share_path,
            &method,
            &headers,
            Some("private, max-age=86400, immutable"),
            Some(&disp),
        )
        .await;
    }
    serve_file_range(
        &path,
        &method,
        &headers,
        Some("private, max-age=86400, immutable"),
        None,
    )
    .await
}

async fn get_report_videos(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    let mut path = {
        let reps = state.reports.read().await;
        reps.iter().find(|r| r.id == id).map(|r| r.abs_path.clone())
    };
    if path.is_none() {
        let reps = state.refresh_reports().await;
        path = reps.into_iter().find(|r| r.id == id).map(|r| r.abs_path);
    }
    let Some(abs) = path else {
        return (StatusCode::NOT_FOUND, "report not found").into_response();
    };
    let bytes = match state.report_media.read_and_prepare(&abs).await {
        Ok(b) => b,
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    };
    let html = String::from_utf8_lossy(&bytes);
    let videos = extract_report_videos(&html, &id, abs.parent(), &state.report_media);
    Json(serde_json::json!({ "videos": videos })).into_response()
}

async fn get_report_raw(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    Query(q): Query<RawReportQuery>,
) -> Response {
    let mut path = {
        let reps = state.reports.read().await;
        reps.iter().find(|r| r.id == id).map(|r| r.abs_path.clone())
    };
    if path.is_none() {
        let reps = state.refresh_reports().await;
        path = reps.into_iter().find(|r| r.id == id).map(|r| r.abs_path);
    }
    let Some(abs) = path else {
        return (StatusCode::NOT_FOUND, "report not found").into_response();
    };
    let bytes_res = if q.original == Some(1) {
        tokio::fs::read(&abs).await
    } else {
        state.report_media.read_and_prepare(&abs).await
    };
    match bytes_res {
        Ok(bytes) => (
            [
                (header::CONTENT_TYPE, "text/html; charset=utf-8"),
                (header::CACHE_CONTROL, "no-cache"),
                (
                    header::CONTENT_SECURITY_POLICY,
                    "sandbox allow-scripts allow-downloads allow-popups",
                ),
            ],
            bytes,
        )
            .into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

fn parse_byte_range(range_header: &str, total: u64) -> Option<(u64, u64)> {
    let spec = range_header.trim().strip_prefix("bytes=")?.trim();
    if spec.is_empty() || spec.contains(',') {
        return None;
    }
    let (start_str, end_str) = spec.split_once('-')?;
    let start_str = start_str.trim();
    let end_str = end_str.trim();
    if start_str.is_empty() {
        let suffix: u64 = end_str.parse().ok()?;
        if suffix == 0 || total == 0 {
            return None;
        }
        let len = suffix.min(total);
        Some((total - len, total - 1))
    } else if end_str.is_empty() {
        let start: u64 = start_str.parse().ok()?;
        if start >= total {
            return None;
        }
        Some((start, total - 1))
    } else {
        let start: u64 = start_str.parse().ok()?;
        let end: u64 = end_str.parse().ok()?;
        if start >= total || start > end {
            return None;
        }
        Some((start, end.min(total - 1)))
    }
}

async fn serve_file_range(
    abs: &std::path::Path,
    method: &Method,
    headers: &HeaderMap,
    cache_control: Option<&str>,
    content_disposition: Option<&str>,
) -> Response {
    let Ok(meta) = tokio::fs::metadata(abs).await else {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    };
    if !meta.is_file() {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    }
    let total = meta.len();
    let mime = mime_guess::from_path(abs)
        .first_or_octet_stream()
        .as_ref()
        .to_string();

    if let Some(range_hdr) = headers.get(header::RANGE).and_then(|v| v.to_str().ok()) {
        let Some((start, end)) = parse_byte_range(range_hdr, total) else {
            let mut builder = Response::builder()
                .status(StatusCode::RANGE_NOT_SATISFIABLE)
                .header(header::ACCEPT_RANGES, "bytes")
                .header(header::CONTENT_RANGE, format!("bytes */{total}"));
            if let Some(cc) = cache_control {
                builder = builder.header(header::CACHE_CONTROL, cc);
            }
            return builder
                .body(axum::body::Body::empty())
                .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
        };
        let len = end - start + 1;
        let mut builder = Response::builder()
            .status(StatusCode::PARTIAL_CONTENT)
            .header(header::CONTENT_TYPE, mime)
            .header(header::ACCEPT_RANGES, "bytes")
            .header(header::CONTENT_RANGE, format!("bytes {start}-{end}/{total}"))
            .header(header::CONTENT_LENGTH, len.to_string());
        if let Some(cc) = cache_control {
            builder = builder.header(header::CACHE_CONTROL, cc);
        }
        if let Some(cd) = content_disposition {
            builder = builder.header(header::CONTENT_DISPOSITION, cd);
        }
        if *method == Method::HEAD {
            return builder
                .body(axum::body::Body::empty())
                .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
        }
        let Ok(mut file) = tokio::fs::File::open(abs).await else {
            return (StatusCode::INTERNAL_SERVER_ERROR, "failed to open file").into_response();
        };
        if let Err(e) = file.seek(std::io::SeekFrom::Start(start)).await {
            return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response();
        }
        let stream = ReaderStream::new(file.take(len));
        return builder
            .body(axum::body::Body::from_stream(stream))
            .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
    }

    let mut builder = Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, mime)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_LENGTH, total.to_string());
    if let Some(cc) = cache_control {
        builder = builder.header(header::CACHE_CONTROL, cc);
    }
    if let Some(cd) = content_disposition {
        builder = builder.header(header::CONTENT_DISPOSITION, cd);
    }
    if *method == Method::HEAD {
        return builder
            .body(axum::body::Body::empty())
            .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
    }
    let Ok(file) = tokio::fs::File::open(abs).await else {
        return (StatusCode::INTERNAL_SERVER_ERROR, "failed to open file").into_response();
    };
    let stream = ReaderStream::new(file);
    builder
        .body(axum::body::Body::from_stream(stream))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

async fn get_report_asset(
    State(state): State<AppState>,
    AxumPath((id, asset)): AxumPath<(String, String)>,
    Query(q): Query<MediaQuery>,
    method: Method,
    headers: HeaderMap,
) -> Response {
    let rel = percent_decode_path(asset.trim_start_matches('/'));
    if rel.is_empty() || has_unsafe_path_component(&rel) {
        return (StatusCode::BAD_REQUEST, "invalid asset path").into_response();
    }
    let mut path = {
        let reps = state.reports.read().await;
        reps.iter().find(|r| r.id == id).map(|r| r.abs_path.clone())
    };
    if path.is_none() {
        let reps = state.refresh_reports().await;
        path = reps.into_iter().find(|r| r.id == id).map(|r| r.abs_path);
    }
    let Some(abs) = path else {
        return (StatusCode::NOT_FOUND, "report not found").into_response();
    };
    let Some(rep_dir) = abs.parent() else {
        return (StatusCode::NOT_FOUND, "asset not found").into_response();
    };
    let Ok(canon_dir) = fs::canonicalize(rep_dir) else {
        return (StatusCode::NOT_FOUND, "asset not found").into_response();
    };
    let Ok(canon_target) = fs::canonicalize(rep_dir.join(&rel)) else {
        return (StatusCode::NOT_FOUND, "asset not found").into_response();
    };
    if !canon_target.starts_with(&canon_dir) || !canon_target.is_file() {
        return (StatusCode::NOT_FOUND, "asset not found").into_response();
    }
    if q.share == Some(1) && is_video_path(&canon_target) {
        let share_path = match state.report_media.prepare_share_video(&canon_target).await {
            Ok(p) => p,
            Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
        };
        let orig_name = canon_target
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("video.mp4");
        let clean = clean_share_filename(orig_name);
        let disp = format!("inline; filename=\"{clean}\"");
        return serve_file_range(
            &share_path,
            &method,
            &headers,
            Some("no-cache"),
            Some(&disp),
        )
        .await;
    }
    serve_file_range(&canon_target, &method, &headers, Some("no-cache"), None).await
}

async fn get_attachment(
    State(state): State<AppState>,
    AxumPath(path): AxumPath<String>,
) -> Response {
    let (clean, full) = match resolve_vault_path(&state.config.vault, &path) {
        Ok(v) => v,
        Err(e) => return (StatusCode::BAD_REQUEST, e).into_response(),
    };
    let target = if full.exists() {
        full
    } else {
        state
            .config
            .vault
            .join(&state.config.attachments_folder)
            .join(&clean)
    };
    match fs::read(&target) {
        Ok(bytes) => {
            let mime = mime_guess::from_path(&target).first_or_octet_stream();
            ([(header::CONTENT_TYPE, mime.as_ref().to_string())], bytes).into_response()
        }
        Err(_) => (StatusCode::NOT_FOUND, format!("attachment not found: {clean}")).into_response(),
    }
}

async fn upload_attachment(
    State(state): State<AppState>,
    mut multipart: Multipart,
) -> Response {
    if let Ok(Some(field)) = multipart.next_field().await {
        let orig = field.file_name().unwrap_or("upload.bin").to_string();
        let safe_name = sanitize_filename(&orig);
        let Ok(bytes) = field.bytes().await else {
            return (StatusCode::BAD_REQUEST, "failed reading upload").into_response();
        };
        let rel = format!(
            "{}/{}",
            state.config.attachments_folder.trim_end_matches('/'),
            safe_name
        );
        let Ok((clean, full)) = resolve_vault_path(&state.config.vault, &rel) else {
            return (StatusCode::BAD_REQUEST, "invalid filename").into_response();
        };
        if let Err(e) = atomic_write(&full, &bytes) {
            return (StatusCode::INTERNAL_SERVER_ERROR, e).into_response();
        }
        return Json(serde_json::json!({ "path": clean, "size": bytes.len() })).into_response();
    }
    (StatusCode::BAD_REQUEST, "no file field").into_response()
}

async fn ws_handler(
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
) -> impl IntoResponse {
    ws.on_upgrade(move |socket| handle_ws(socket, state))
}

async fn handle_ws(mut socket: WebSocket, state: AppState) {
    let mut rx = state.events.subscribe();
    while let Ok(msg) = rx.recv().await {
        if socket.send(Message::Text(msg.into())).await.is_err() {
            break;
        }
    }
}

fn percent_decode_path(raw: &str) -> String {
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

fn is_spa_route(path: &str) -> bool {
    let trimmed = path.trim_end_matches('/');
    matches!(trimmed, "" | "inbox" | "todo" | "base" | "reports")
        || path.starts_with("note/")
        || path.starts_with("base/")
        || path.starts_with("reports/")
}

fn has_unsafe_path_component(path: &str) -> bool {
    path.contains('\\')
        || path.split('/').any(|seg| seg == ".." || seg == ".")
}

fn find_report_or_asset(reports: &[ReportEntry], rel: &str) -> Option<(std::path::PathBuf, bool)> {
    if let Some(rep) = reports.iter().find(|r| r.rel_path == rel) {
        return Some((rep.abs_path.clone(), true));
    }
    let trimmed = rel.trim_end_matches('/');
    if !trimmed.is_empty() && (rel.ends_with('/') || !trimmed.contains('.')) {
        for index_name in ["report.html", "index.html"] {
            let candidate = format!("{trimmed}/{index_name}");
            if let Some(rep) = reports.iter().find(|r| r.rel_path == candidate) {
                return Some((rep.abs_path.clone(), true));
            }
        }
    }
    if rel.contains('/') {
        for rep in reports {
            let Some((dir_rel, _)) = rep.rel_path.rsplit_once('/') else {
                continue;
            };
            let prefix = format!("{dir_rel}/");
            let Some(rest) = rel.strip_prefix(&prefix) else {
                continue;
            };
            if rest.is_empty() {
                continue;
            }
            let Some(rep_dir) = rep.abs_path.parent() else {
                continue;
            };
            let Ok(canon_dir) = fs::canonicalize(rep_dir) else {
                continue;
            };
            let Ok(canon_target) = fs::canonicalize(rep_dir.join(rest)) else {
                continue;
            };
            if canon_target.starts_with(&canon_dir) && canon_target.is_file() {
                return Some((canon_target, false));
            }
        }
    }
    None
}

async fn try_serve_direct_report(
    state: &AppState,
    raw_path: &str,
    method: &Method,
    headers: &HeaderMap,
) -> Option<Response> {
    if is_spa_route(raw_path) {
        return None;
    }
    let rel = percent_decode_path(raw_path);
    if rel.is_empty() || has_unsafe_path_component(&rel) {
        return None;
    }
    let mut found = {
        let reps = state.reports.read().await;
        find_report_or_asset(&reps, &rel)
    };
    if found.is_none()
        && (rel.ends_with(".html") || rel.ends_with(".htm") || rel.ends_with('/') || !rel.contains('.'))
    {
        let reps = state.refresh_reports().await;
        found = find_report_or_asset(&reps, &rel);
    }
    let (abs, is_html) = found?;
    if !is_html {
        return Some(serve_file_range(&abs, method, headers, Some("no-cache"), None).await);
    }
    match state.report_media.read_and_prepare(&abs).await {
        Ok(bytes) => Some(
            (
                [
                    (header::CONTENT_TYPE, "text/html; charset=utf-8"),
                    (header::CACHE_CONTROL, "no-cache"),
                    (
                        header::CONTENT_SECURITY_POLICY,
                        "sandbox allow-scripts allow-downloads allow-popups",
                    ),
                ],
                bytes,
            )
                .into_response(),
        ),
        Err(e) => Some((StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response()),
    }
}

async fn static_handler(
    State(state): State<AppState>,
    method: Method,
    headers: HeaderMap,
    uri: axum::http::Uri,
) -> Response {
    let path = uri.path().trim_start_matches('/');
    let lookup = if path.is_empty() { "index.html" } else { path };
    if let Some(asset) = WebAssets::get(lookup) {
        let ct = if lookup == "index.html" {
            "text/html; charset=utf-8".to_string()
        } else {
            mime_guess::from_path(lookup).first_or_octet_stream().as_ref().to_string()
        };
        // Hashed bundles never change; other files can change with a deploy.
        let cache = if lookup.starts_with("assets/") {
            "public, max-age=31536000, immutable"
        } else if lookup == "index.html" {
            "no-cache"
        } else {
            "public, max-age=86400"
        };
        let etag = format!("\"{}\"", hex::encode(&asset.metadata.sha256_hash()[..10]));
        return ([(header::CONTENT_TYPE, ct), (header::CACHE_CONTROL, cache.to_string()), (header::ETAG, etag)], asset.data).into_response();
    }
    // A missing bundle (old HTML after a deploy) must fail as a 404, not load the app HTML as a script.
    if path.starts_with("assets/") || path.starts_with("api/") {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    }
    if let Some(res) = try_serve_direct_report(&state, path, &method, &headers).await {
        return res;
    }
    match WebAssets::get("index.html") {
        Some(asset) => (
            [(header::CONTENT_TYPE, "text/html; charset=utf-8"), (header::CACHE_CONTROL, "no-cache")],
            asset.data,
        )
            .into_response(),
        None => (StatusCode::NOT_FOUND, "not found").into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::{extract_first_url, parse_task_input};

    #[test]
    fn extracts_first_url_from_description_text() {
        assert_eq!(
            extract_first_url("Check https://example.com/post, very cool!").as_deref(),
            Some("https://example.com/post")
        );
        assert_eq!(
            extract_first_url("See [article](https://example.com/a(1)/b).").as_deref(),
            Some("https://example.com/a(1)/b")
        );
        assert_eq!(
            extract_first_url("https://en.wikipedia.org/wiki/Rust_(programming_language).").as_deref(),
            Some("https://en.wikipedia.org/wiki/Rust_(programming_language)")
        );
        assert!(extract_first_url("No links here").is_none());
        assert!(extract_first_url("https://").is_none());
    }

    #[test]
    fn parses_url_and_markdown_link_task_inputs() {
        let (title, url, body) = parse_task_input(
            "https://example.com/reports/weekly/2026-04-06-summary.html",
        );
        assert_eq!(title, "weekly 2026-04-06-summary");
        assert_eq!(
            url.as_deref(),
            Some("https://example.com/reports/weekly/2026-04-06-summary.html")
        );
        assert_eq!(
            body.as_deref(),
            Some("https://example.com/reports/weekly/2026-04-06-summary.html")
        );

        let (t2, u2, b2) = parse_task_input("[Weekly summary](https://example.com/a.html)");
        assert_eq!(t2, "Weekly summary");
        assert_eq!(u2.as_deref(), Some("https://example.com/a.html"));
        assert_eq!(b2.as_deref(), Some("[Weekly summary](https://example.com/a.html)"));

        let (t3, u3, b3) = parse_task_input("Fix tailscale ACL");
        assert_eq!(t3, "Fix tailscale ACL");
        assert!(u3.is_none());
        assert!(b3.is_none());
    }
}
