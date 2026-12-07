use axum::body::Body;
use axum::http::{Request, StatusCode};
use folio::config::{Config, ModAction};
use folio::server::{build_router, AppState};
use std::fs;
use tempfile::TempDir;
use tower::ServiceExt;

fn setup_vault() -> (TempDir, AppState) {
    let dir = TempDir::new().unwrap();
    let v = dir.path();
    fs::create_dir_all(v.join("Inbox")).unwrap();
    fs::create_dir_all(v.join("Ideas")).unwrap();
    fs::create_dir_all(v.join("Reference")).unwrap();
    fs::create_dir_all(v.join(".obsidian")).unwrap();
    fs::write(v.join(".obsidian/secret.json"), r#"{"token":"nope"}"#).unwrap();

    fs::write(
        v.join("Reference/Alpha.md"),
        "---\ntype: reference\ntags:\n  - tools\n---\n# Alpha\n\nSee [[Inbox/Task One]].\n",
    )
    .unwrap();
    fs::write(
        v.join("Inbox/Task One.md"),
        "---\ntype: task\ntags:\n  - tools\n---\n# Task One\n\nCheck [[Alpha]].\n",
    )
    .unwrap();
    fs::write(
        v.join("Ideas/Fast Notes.md"),
        "---\ntype: idea\nstatus: active\ndescription: Local rust server\ncreated: 2026-11-01\nupdated: 2026-11-29\n---\n# Fast Notes\n",
    )
    .unwrap();
    fs::write(
        v.join("IDEAS.base"),
        "filters:\n  and:\n    - file.inFolder(\"Ideas\")\n    - type == \"idea\"\nproperties:\n  file.name:\n    displayName: Idea\nviews:\n  - type: table\n    name: Ideas\n    order:\n      - file.name\n      - status\n      - description\n",
    )
    .unwrap();
    fs::write(
        v.join("TODO.md"),
        "---\nkanban-plugin: board\n---\n\n## Backlog\n\n- [ ] [[Inbox/Task One|Task One]]\n\n## TODO\n\n## Done\n\n## File to note\n",
    )
    .unwrap();
    fs::write(
        v.join("report.html"),
        "<!doctype html><title>Sample Report</title><h1>Hi</h1>",
    )
    .unwrap();

    let cfg = Config {
        vault: v.to_path_buf(),
        actions: vec![ModAction {
        id: "echo-mod".into(),
        label: "Echo".into(),
        placement: vec!["sidebar-footer".into()],
        command: vec!["echo".into(), "mod-ran-ok".into()],
        timeout_secs: 10,
        cwd: None,
        }],
        ..Config::default()
    };
    let state = AppState::new(cfg);
    (dir, state)
}

async fn json_body(resp: axum::response::Response) -> serde_json::Value {
    let bytes = axum::body::to_bytes(resp.into_body(), 2 * 1024 * 1024)
        .await
        .unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

#[tokio::test]
async fn security_blocks_traversal_dotfiles_and_missing_csrf() {
    let (_dir, state) = setup_vault();
    let app = build_router(state);

    // Dotfile rejected
    let r = app
        .clone()
        .oneshot(Request::get("/api/notes/.obsidian/secret.json").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::BAD_REQUEST);

    // Path traversal rejected
    let r = app
        .clone()
        .oneshot(Request::get("/api/notes/../../etc/passwd").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::BAD_REQUEST);

    // Missing X-Folio header on POST rejected
    let r = app
        .clone()
        .oneshot(
            Request::post("/api/capture")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"title":"No CSRF"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn batch_read_search_base_board_move_and_mod_work() {
    let (_dir, state) = setup_vault();
    let app = build_router(state);

    // Batch read 2 notes in 1 request
    let r = app
        .clone()
        .oneshot(
            Request::post("/api/read")
                .header("X-Folio", "1")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"paths":["Reference/Alpha.md","Inbox/Task One.md"]}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let body = json_body(r).await;
    assert_eq!(body["notes"].as_array().unwrap().len(), 2);
    assert!(body["notes"][0]["sha256"].as_str().unwrap().len() == 64);

    // Search
    let r = app
        .clone()
        .oneshot(Request::get("/api/search?q=Alpha").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let body = json_body(r).await;
    assert!(body["total"].as_u64().unwrap() >= 2);

    // Capture TODO -> automatically prepends to Backlog on TODO.md
    let r = app
        .clone()
        .oneshot(
            Request::post("/api/capture")
                .header("X-Folio", "1")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"title":"Ship Rust core","kind":"todo","tags":["tools"]}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);

    let r = app
        .clone()
        .oneshot(Request::get("/api/board").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let b = json_body(r).await;
    assert_eq!(b["lanes"][0]["cards"][0]["title"], "Ship Rust core");

    // Move note and verify incoming wikilink rewrite in Alpha.md & TODO.md
    let r = app
        .clone()
        .oneshot(
            Request::post("/api/move")
                .header("X-Folio", "1")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"from":"Inbox/Task One.md","to":"Reference/Task One.md"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let mv = json_body(r).await;
    assert!(mv["rewritten_links"].as_u64().unwrap() >= 2);

    // Evaluate IDEAS.base
    let r = app
        .clone()
        .oneshot(Request::get("/api/base/IDEAS.base").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let base = json_body(r).await;
    assert_eq!(base["views"][0]["rows"].as_array().unwrap().len(), 1);
    assert_eq!(base["views"][0]["rows"][0]["file.name"], "Fast Notes");

    // Run declarative mod
    let r = app
        .clone()
        .oneshot(
            Request::post("/api/mods/echo-mod/run")
                .header("X-Folio", "1")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let m = json_body(r).await;
    assert_eq!(m["ok"], true);
    assert_eq!(m["stdout"], "mod-ran-ok");

    // Reports discovery
    let r = app
        .oneshot(Request::get("/api/reports").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let reps = json_body(r).await;
    assert_eq!(reps["reports"][0]["title"], "Sample Report");
}

/* ---------- load-speed contracts (see web/test/perf.mjs for the measured effect) ---------- */

async fn get(app: &axum::Router, uri: &str, headers: &[(&str, &str)]) -> axum::response::Response {
    let mut b = Request::get(uri);
    for (k, v) in headers {
        b = b.header(*k, *v);
    }
    app.clone().oneshot(b.body(Body::empty()).unwrap()).await.unwrap()
}
fn header<'a>(r: &'a axum::response::Response, k: &str) -> &'a str {
    r.headers().get(k).and_then(|v| v.to_str().ok()).unwrap_or("")
}

#[tokio::test]
async fn list_index_is_slim_and_keeps_media_links() {
    let (dir, state) = setup_vault();
    fs::write(dir.path().join("Inbox/Pic.md"), "# Pic\n\n![[chart.png]]\n\nSee [[Alpha]].\n").unwrap();
    state.refresh("test").await;
    let app = build_router(state);
    let full = json_body(get(&app, "/api/index", &[]).await).await;
    assert!(full["notes"][0].get("headings").is_some(), "full index keeps all fields for the CLI");
    let list = json_body(get(&app, "/api/index?view=list", &[]).await).await;
    let pic = list["notes"].as_array().unwrap().iter().find(|n| n["path"] == "Inbox/Pic.md").unwrap();
    for gone in ["headings", "backlinks", "word_count", "size"] {
        assert!(pic.get(gone).is_none(), "list index must not send {gone}: the open note brings it");
    }
    assert_eq!(pic["outgoing_links"], serde_json::json!(["chart.png"]), "list keeps media links only");
}

#[tokio::test]
async fn api_get_has_etag_and_revalidates_to_304() {
    let (_dir, state) = setup_vault();
    let app = build_router(state);
    let r = get(&app, "/api/index?view=list", &[]).await;
    assert_eq!(header(&r, "cache-control"), "no-cache");
    let tag = header(&r, "etag").to_string();
    assert!(tag.starts_with('"'), "API GET needs an ETag");
    let r = get(&app, "/api/index?view=list", &[("if-none-match", &tag)]).await;
    assert_eq!(r.status(), StatusCode::NOT_MODIFIED);
    let body = axum::body::to_bytes(r.into_body(), 1024).await.unwrap();
    assert!(body.is_empty());
}

#[tokio::test]
async fn text_is_compressed_and_fonts_are_not() {
    let (_dir, state) = setup_vault();
    let app = build_router(state);
    let br = [("accept-encoding", "br")];
    assert_eq!(header(&get(&app, "/api/index?view=list", &br).await, "content-encoding"), "br");
    assert_eq!(header(&get(&app, "/inbox", &br).await, "content-encoding"), "br");
    assert_eq!(header(&get(&app, "/Inter.woff2", &br).await, "content-encoding"), "", "woff2 is already compressed");
}

#[tokio::test]
async fn static_cache_headers_and_missing_bundle_404() {
    let (_dir, state) = setup_vault();
    let app = build_router(state);
    let r = get(&app, "/inbox", &[]).await;
    assert_eq!(r.status(), StatusCode::OK);
    assert_eq!(header(&r, "cache-control"), "no-cache", "HTML must revalidate so a deploy shows at once");
    let html = String::from_utf8(axum::body::to_bytes(r.into_body(), 1 << 20).await.unwrap().to_vec()).unwrap();
    let js = html.split('"').find(|s| s.starts_with("/assets/") && s.ends_with(".js")).expect("bundle link");
    assert!(header(&get(&app, js, &[]).await, "cache-control").contains("immutable"));
    let r = get(&app, "/assets/main-0ld0ld0l.js", &[]).await;
    assert_eq!(r.status(), StatusCode::NOT_FOUND, "an old bundle name must not get the app HTML");
}

#[tokio::test]
async fn config_exposes_pinned_paths() {
    let (dir, _) = setup_vault();
    let cfg = Config {
        vault: dir.path().to_path_buf(),
        pinned_paths: vec!["PROMPTS.md".into(), "SCRATCH.md".into()],
        capture_default: Some("Backlog".into()),
        ..Config::default()
    };
    let app = build_router(AppState::new(cfg));
    let body = json_body(get(&app, "/api/config", &[]).await).await;
    assert_eq!(body["pinned_paths"], serde_json::json!(["PROMPTS.md", "SCRATCH.md"]));
    assert_eq!(body["capture_default"], "Backlog");
}

#[tokio::test]
async fn capture_infers_source_url_from_body_and_adds_to_selected_lane() {
    let (_dir, state) = setup_vault();
    let app = build_router(state);

    let r = app
        .clone()
        .oneshot(
            Request::post("/api/capture")
                .header("X-Folio", "1")
                .header("content-type", "application/json")
                .body(Body::from(
                    r#"{"title":"Interesting paper","body":"Read https://arxiv.org/abs/2501.00001 tomorrow.","kind":"todo","lane":"TODO"}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let cap = json_body(r).await;
    let path = cap["path"].as_str().unwrap();

    let note = json_body(get(&app, &format!("/api/notes/{}", path.replace(' ', "%20")), &[]).await).await;
    assert_eq!(note["meta"]["frontmatter"]["source_url"], "https://arxiv.org/abs/2501.00001");

    let board = json_body(get(&app, "/api/board", &[]).await).await;
    let todo_lane = board["lanes"].as_array().unwrap().iter().find(|l| l["name"] == "TODO").unwrap();
    assert!(todo_lane["cards"].as_array().unwrap().iter().any(|c| c["title"] == "Interesting paper"));
}

#[tokio::test]
async fn reports_discover_newly_written_files_in_extra_roots_live() {
    let (vault_dir, _) = setup_vault();
    let extra_dir = TempDir::new().unwrap();
    let cfg = Config {
        vault: vault_dir.path().to_path_buf(),
        report_roots: vec![extra_dir.path().to_path_buf()],
        ..Config::default()
    };
    let app = build_router(AppState::new(cfg));

    // Write a new report outside the vault AFTER server startup
    let report_path = extra_dir.path().join("fresh.html");
    fs::write(&report_path, "<!doctype html><title>Fresh Live Report</title><h1>Hi</h1>").unwrap();

    let list = json_body(get(&app, "/api/reports", &[]).await).await;
    let entry = list["reports"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["title"] == "Fresh Live Report")
        .expect("newly written report should be discovered without restart");
    let id = entry["id"].as_str().unwrap();

    let raw = get(&app, &format!("/api/reports/{id}/raw"), &[]).await;
    assert_eq!(raw.status(), StatusCode::OK);
    let body = String::from_utf8(axum::body::to_bytes(raw.into_body(), 1024 * 1024).await.unwrap().to_vec()).unwrap();
    assert!(body.contains("Fresh Live Report"));
}

#[tokio::test]
async fn reports_decode_html_entities_in_titles() {
    let (vault_dir, _) = setup_vault();
    let extra_dir = TempDir::new().unwrap();
    fs::write(
        extra_dir.path().join("entities.html"),
        "<!doctype html><head><title>Tier 1 UI &mdash; Visual &amp; Interactive Review (DON&#x27;T-SHIP) &#8212; &lt;v2&gt; &quot;OK&quot;&nbsp;&rarr; &middot; &amp;mdash;</title></head><h1>Hi</h1>",
    )
    .unwrap();
    fs::write(
        extra_dir.path().join("bare-amp.html"),
        "<!doctype html><head><title>R&D & Analysis — Regions & World</title></head>",
    )
    .unwrap();
    let cfg = Config {
        vault: vault_dir.path().to_path_buf(),
        report_roots: vec![extra_dir.path().to_path_buf()],
        ..Config::default()
    };
    let app = build_router(AppState::new(cfg));

    let list = json_body(get(&app, "/api/reports", &[]).await).await;
    let reports = list["reports"].as_array().unwrap();

    let entities = reports
        .iter()
        .find(|r| r["rel_path"] == "entities.html")
        .expect("entities.html discovered");
    assert_eq!(
        entities["title"],
        "Tier 1 UI — Visual & Interactive Review (DON'T-SHIP) — <v2> \"OK\" → · &mdash;"
    );

    let bare = reports
        .iter()
        .find(|r| r["rel_path"] == "bare-amp.html")
        .expect("bare-amp.html discovered");
    assert_eq!(bare["title"], "R&D & Analysis — Regions & World");
}
