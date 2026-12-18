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
        pinned_reports_path: Some(v.join(".folio-test-pins.json")),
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
        pinned_reports_path: Some(dir.path().join(".folio-test-pins.json")),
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
        pinned_reports_path: Some(vault_dir.path().join(".folio-test-pins.json")),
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
        pinned_reports_path: Some(vault_dir.path().join(".folio-test-pins.json")),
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

#[tokio::test]
async fn report_pins_persist_toggle_sync_and_enrich_across_restarts() {
    let (vault_dir, _) = setup_vault();
    let extra_dir = TempDir::new().unwrap();
    let pins_path = extra_dir.path().join("pinned-reports.json");
    let r1_path = extra_dir.path().join("alpha.html");
    let r2_path = extra_dir.path().join("beta.html");
    fs::write(&r1_path, "<!doctype html><title>Alpha Report</title>").unwrap();
    fs::write(&r2_path, "<!doctype html><title>Beta Report</title>").unwrap();

    let cfg = Config {
        vault: vault_dir.path().to_path_buf(),
        report_roots: vec![extra_dir.path().to_path_buf()],
        pinned_reports_path: Some(pins_path.clone()),
        ..Config::default()
    };
    let app = build_router(AppState::new(cfg.clone()));

    // Initially empty pins and pinned=false on reports
    let initial_pins = json_body(get(&app, "/api/reports/pins", &[]).await).await;
    assert_eq!(initial_pins["pins"].as_array().unwrap().len(), 0);

    let list = json_body(get(&app, "/api/reports", &[]).await).await;
    let reports = list["reports"].as_array().unwrap();
    let alpha = reports.iter().find(|r| r["rel_path"] == "alpha.html").unwrap();
    let beta = reports.iter().find(|r| r["rel_path"] == "beta.html").unwrap();
    let alpha_id = alpha["id"].as_str().unwrap().to_string();
    let beta_id = beta["id"].as_str().unwrap().to_string();
    assert_eq!(alpha["pinned"], false);
    assert_eq!(beta["pinned"], false);

    // Pin alpha via POST /api/reports/{id}/pin
    let r = app
        .clone()
        .oneshot(
            Request::post(format!("/api/reports/{alpha_id}/pin"))
                .header("X-Folio", "1")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"pinned":true}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let pinned_resp = json_body(r).await;
    assert_eq!(pinned_resp["id"], alpha_id);
    assert_eq!(pinned_resp["pinned"], true);
    let pins_arr = pinned_resp["pins"].as_array().unwrap();
    assert_eq!(pins_arr.len(), 1);
    assert_eq!(pins_arr[0]["id"], alpha_id);
    assert_eq!(pins_arr[0]["abs_path"], r1_path.to_string_lossy().as_ref());
    assert_eq!(pins_arr[0]["rel_path"], "alpha.html");
    assert!(pins_arr[0]["pinned_at"].as_i64().unwrap() > 0);
    assert!(pins_path.exists(), "pins file must be persisted atomically");

    // GET /api/reports reflects pinned: true for alpha, false for beta
    let list2 = json_body(get(&app, "/api/reports", &[]).await).await;
    let alpha2 = list2["reports"].as_array().unwrap().iter().find(|r| r["id"] == alpha_id).unwrap();
    let beta2 = list2["reports"].as_array().unwrap().iter().find(|r| r["id"] == beta_id).unwrap();
    assert_eq!(alpha2["pinned"], true);
    assert_eq!(beta2["pinned"], false);

    // Sync merges legacy IDs (beta + an unknown ID) without removing alpha
    let later_path = extra_dir.path().join("later.html");
    let later_id = folio::vault::sha256_str(&later_path.to_string_lossy())[..12].to_string();
    let r = app
        .clone()
        .oneshot(
            Request::post("/api/reports/pins/sync")
                .header("X-Folio", "1")
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::json!({ "ids": [beta_id, later_id, "deadbeefcafe"] }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let sync_resp = json_body(r).await;
    let synced = sync_resp["pins"].as_array().unwrap();
    assert_eq!(synced.len(), 4);
    assert!(synced.iter().any(|p| p["id"] == alpha_id));
    assert!(synced.iter().any(|p| p["id"] == beta_id && p["rel_path"] == "beta.html"));
    assert!(synced.iter().any(|p| p["id"] == later_id && p["abs_path"] == ""));
    assert!(synced.iter().any(|p| p["id"] == "deadbeefcafe"));

    // Create later.html after sync and verify enrichment on GET /api/reports
    fs::write(&later_path, "<!doctype html><title>Later Report</title>").unwrap();
    let list3 = json_body(get(&app, "/api/reports", &[]).await).await;
    let later3 = list3["reports"].as_array().unwrap().iter().find(|r| r["id"] == later_id).unwrap();
    assert_eq!(later3["pinned"], true);

    let pins_after_enrich = json_body(get(&app, "/api/reports/pins", &[]).await).await;
    let later_pin = pins_after_enrich["pins"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == later_id)
        .unwrap();
    assert_eq!(later_pin["abs_path"], later_path.to_string_lossy().as_ref());
    assert_eq!(later_pin["rel_path"], "later.html");

    // Unpin alpha
    let r = app
        .clone()
        .oneshot(
            Request::post(format!("/api/reports/{alpha_id}/pin"))
                .header("X-Folio", "1")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"pinned":false}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let unpin_resp = json_body(r).await;
    assert_eq!(unpin_resp["pinned"], false);
    assert!(!unpin_resp["pins"].as_array().unwrap().iter().any(|p| p["id"] == alpha_id));

    // Fresh AppState (simulated restart) reloads persisted pins from disk
    let restarted = build_router(AppState::new(cfg));
    let reloaded = json_body(get(&restarted, "/api/reports/pins", &[]).await).await;
    let reloaded_pins = reloaded["pins"].as_array().unwrap();
    assert_eq!(reloaded_pins.len(), 3);
    assert!(reloaded_pins.iter().any(|p| p["id"] == beta_id));
    assert!(reloaded_pins.iter().any(|p| p["id"] == later_id));
    assert!(reloaded_pins.iter().any(|p| p["id"] == "deadbeefcafe"));
}

#[tokio::test]
async fn report_saved_persists_enriches_and_stays_independent_from_pins() {
    let (vault_dir, _) = setup_vault();
    let extra_dir = TempDir::new().unwrap();
    let pins_path = extra_dir.path().join("pinned-reports.json");
    let r1_path = extra_dir.path().join("alpha.html");
    let r2_path = extra_dir.path().join("beta.html");
    fs::write(&r1_path, "<!doctype html><title>Alpha Report</title>").unwrap();
    fs::write(&r2_path, "<!doctype html><title>Beta Report</title>").unwrap();

    let cfg = Config {
        vault: vault_dir.path().to_path_buf(),
        report_roots: vec![extra_dir.path().to_path_buf()],
        pinned_reports_path: Some(pins_path.clone()),
        ..Config::default()
    };
    let app = build_router(AppState::new(cfg.clone()));

    let list = json_body(get(&app, "/api/reports", &[]).await).await;
    let reports = list["reports"].as_array().unwrap();
    let alpha_id = reports
        .iter()
        .find(|r| r["rel_path"] == "alpha.html")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let beta_id = reports
        .iter()
        .find(|r| r["rel_path"] == "beta.html")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();

    // Save alpha (without pinning)
    let r = app
        .clone()
        .oneshot(
            Request::post(format!("/api/reports/{alpha_id}/save"))
                .header("X-Folio", "1")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"saved":true}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let save_resp = json_body(r).await;
    assert_eq!(save_resp["id"], alpha_id);
    assert_eq!(save_resp["saved"], true);
    let saved_arr = save_resp["saved_reports"].as_array().unwrap();
    assert_eq!(saved_arr.len(), 1);
    assert_eq!(saved_arr[0]["id"], alpha_id);
    assert_eq!(saved_arr[0]["abs_path"], r1_path.to_string_lossy().as_ref());
    assert_eq!(saved_arr[0]["rel_path"], "alpha.html");
    assert!(saved_arr[0]["saved_at"].as_i64().unwrap() > 0);

    // Pin beta (without saving)
    let r = app
        .clone()
        .oneshot(
            Request::post(format!("/api/reports/{beta_id}/pin"))
                .header("X-Folio", "1")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"pinned":true}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);

    // GET /api/reports reflects independent pinned/saved flags and explicit keep_state
    let list2 = json_body(get(&app, "/api/reports", &[]).await).await;
    let alpha2 = list2["reports"].as_array().unwrap().iter().find(|r| r["id"] == alpha_id).unwrap();
    let beta2 = list2["reports"].as_array().unwrap().iter().find(|r| r["id"] == beta_id).unwrap();
    assert_eq!(alpha2["pinned"], false);
    assert_eq!(alpha2["saved"], true);
    assert_eq!(alpha2["keep_state"], "saved");
    assert_eq!(beta2["pinned"], true);
    assert_eq!(beta2["saved"], false);
    assert_eq!(beta2["keep_state"], "pinned");

    // GET /api/reports/pins exposes both pins and saved; GET /api/reports/saved exposes saved
    let pins_and_saved = json_body(get(&app, "/api/reports/pins", &[]).await).await;
    assert_eq!(pins_and_saved["pins"].as_array().unwrap().len(), 1);
    assert_eq!(pins_and_saved["saved"].as_array().unwrap().len(), 1);
    assert_eq!(pins_and_saved["saved"][0]["id"], alpha_id);
    let saved_only = json_body(get(&app, "/api/reports/saved", &[]).await).await;
    assert_eq!(saved_only["saved"].as_array().unwrap().len(), 1);
    assert_eq!(saved_only["saved"][0]["id"], alpha_id);

    // Pinning then unpinning alpha keeps it saved
    for body in [r#"{"pinned":true}"#, r#"{"pinned":false}"#] {
        let r = app
            .clone()
            .oneshot(
                Request::post(format!("/api/reports/{alpha_id}/pin"))
                    .header("X-Folio", "1")
                    .header("content-type", "application/json")
                    .body(Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
    }

    // Legacy pin sync preserves saved entries
    let r = app
        .clone()
        .oneshot(
            Request::post("/api/reports/pins/sync")
                .header("X-Folio", "1")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"ids":["deadbeefcafe"]}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let sync_resp = json_body(r).await;
    assert_eq!(sync_resp["saved"].as_array().unwrap().len(), 1);
    assert_eq!(sync_resp["saved"][0]["id"], alpha_id);

    // Save an ID before the file exists, then verify enrichment when file appears
    let later_path = extra_dir.path().join("later-saved.html");
    let later_id = folio::vault::sha256_str(&later_path.to_string_lossy())[..12].to_string();
    let r = app
        .clone()
        .oneshot(
            Request::post(format!("/api/reports/{later_id}/save"))
                .header("X-Folio", "1")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"saved":true}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    fs::write(&later_path, "<!doctype html><title>Later Saved</title>").unwrap();
    let list3 = json_body(get(&app, "/api/reports", &[]).await).await;
    let later3 = list3["reports"].as_array().unwrap().iter().find(|r| r["id"] == later_id).unwrap();
    assert_eq!(later3["saved"], true);

    // Restart reloads both pins and saved with enriched paths
    let restarted = build_router(AppState::new(cfg));
    let reloaded = json_body(get(&restarted, "/api/reports/pins", &[]).await).await;
    let reloaded_saved = reloaded["saved"].as_array().unwrap();
    assert_eq!(reloaded_saved.len(), 2);
    let later_saved = reloaded_saved.iter().find(|s| s["id"] == later_id).unwrap();
    assert_eq!(later_saved["abs_path"], later_path.to_string_lossy().as_ref());
    assert_eq!(later_saved["rel_path"], "later-saved.html");

    // Unsave alpha leaves later_id saved
    let r = restarted
        .clone()
        .oneshot(
            Request::post(format!("/api/reports/{alpha_id}/save"))
                .header("X-Folio", "1")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"saved":false}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let unsaved = json_body(r).await;
    assert_eq!(unsaved["saved"], false);
    assert_eq!(unsaved["saved_reports"].as_array().unwrap().len(), 1);
    assert_eq!(unsaved["saved_reports"][0]["id"], later_id);
}

#[tokio::test]
async fn direct_report_rel_path_serves_report_and_sibling_assets_without_hijacking_spa() {
    let (vault_dir, _) = setup_vault();
    let extra_dir = TempDir::new().unwrap();
    let report_dir = extra_dir.path().join("clean-reader-2x-5x-10x-2026-12-12");
    fs::create_dir_all(&report_dir).unwrap();
    fs::write(
        report_dir.join("report.html"),
        "<!doctype html><title>Clean Reader</title><h1>Direct Report OK</h1>",
    )
    .unwrap();
    fs::write(report_dir.join("chart.svg"), "<svg>ok</svg>").unwrap();
    // Root index.html in a report root must not hijack Folio's own `/` or `/index.html`.
    fs::write(
        extra_dir.path().join("index.html"),
        "<!doctype html><title>Shadow Index</title><h1>Should Not Hijack Root</h1>",
    )
    .unwrap();

    let cfg = Config {
        vault: vault_dir.path().to_path_buf(),
        report_roots: vec![extra_dir.path().to_path_buf()],
        pinned_reports_path: Some(vault_dir.path().join(".folio-test-pins.json")),
        ..Config::default()
    };
    let app = build_router(AppState::new(cfg));

    // Direct report path serves the report HTML with sandbox CSP
    let r = get(&app, "/clean-reader-2x-5x-10x-2026-12-12/report.html", &[]).await;
    assert_eq!(r.status(), StatusCode::OK);
    assert!(header(&r, "content-type").starts_with("text/html"));
    assert!(header(&r, "content-security-policy").contains("sandbox"));
    let body = String::from_utf8(axum::body::to_bytes(r.into_body(), 1 << 20).await.unwrap().to_vec()).unwrap();
    assert!(body.contains("Direct Report OK"));

    // Directory path resolves report.html
    let r = get(&app, "/clean-reader-2x-5x-10x-2026-12-12/", &[]).await;
    assert_eq!(r.status(), StatusCode::OK);
    let body = String::from_utf8(axum::body::to_bytes(r.into_body(), 1 << 20).await.unwrap().to_vec()).unwrap();
    assert!(body.contains("Direct Report OK"));

    // Sibling asset in the report directory serves with its MIME type
    let r = get(&app, "/clean-reader-2x-5x-10x-2026-12-12/chart.svg", &[]).await;
    assert_eq!(r.status(), StatusCode::OK);
    assert!(header(&r, "content-type").contains("svg"));
    let body = String::from_utf8(axum::body::to_bytes(r.into_body(), 1 << 20).await.unwrap().to_vec()).unwrap();
    assert_eq!(body, "<svg>ok</svg>");

    // Newly written report after startup is discovered on demand
    let live_dir = extra_dir.path().join("fresh-live-report");
    fs::create_dir_all(&live_dir).unwrap();
    fs::write(
        live_dir.join("report.html"),
        "<!doctype html><title>Fresh</title><h1>Live Discovered</h1>",
    )
    .unwrap();
    let r = get(&app, "/fresh-live-report/report.html", &[]).await;
    assert_eq!(r.status(), StatusCode::OK);
    let body = String::from_utf8(axum::body::to_bytes(r.into_body(), 1 << 20).await.unwrap().to_vec()).unwrap();
    assert!(body.contains("Live Discovered"));

    // `/` still serves Folio's SPA index.html, not the report root's index.html
    let r = get(&app, "/", &[]).await;
    assert_eq!(r.status(), StatusCode::OK);
    let body = String::from_utf8(axum::body::to_bytes(r.into_body(), 1 << 20).await.unwrap().to_vec()).unwrap();
    assert!(!body.contains("Should Not Hijack Root"));
    assert!(body.contains("<title>folio</title>"));

    // Path traversal never escapes the report directory
    let r = get(&app, "/clean-reader-2x-5x-10x-2026-12-12/../index.html", &[]).await;
    let body = String::from_utf8(axum::body::to_bytes(r.into_body(), 1 << 20).await.unwrap().to_vec()).unwrap();
    assert!(!body.contains("Should Not Hijack Root"));
}

#[tokio::test]
async fn board_add_and_empty_capture_do_not_duplicate_title_in_body() {
    let (_dir, state) = setup_vault();
    let app = build_router(state);

    let r = app
        .clone()
        .oneshot(
            Request::post("/api/board/add")
                .header("X-Folio", "1")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"lane":"TODO","title":"Buy milk","create_note":true}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let added = json_body(r).await;
    let path = added["path"].as_str().unwrap();

    let note = json_body(get(&app, &format!("/api/notes/{}", path.replace(' ', "%20")), &[]).await).await;
    let content = note["content"].as_str().unwrap();
    assert_eq!(added["content"].as_str(), Some(content));
    assert_eq!(added["note_sha256"].as_str(), note["sha256"].as_str());
    let body_after_fm = content.split_once("\n---\n").map(|(_, b)| b.trim()).unwrap_or("");
    assert_eq!(body_after_fm, "# Buy milk", "title must not be duplicated in the note body");

    // Plain-text card promoted to a note also returns its note content and sha256
    let plain_add = app
        .clone()
        .oneshot(
            Request::post("/api/board/add")
                .header("X-Folio", "1")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"lane":"TODO","title":"Plain card","create_note":false}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(plain_add.status(), StatusCode::OK);
    let plain_json = json_body(plain_add).await;
    assert!(plain_json["path"].is_null());
    assert!(plain_json["content"].is_null());
    assert!(plain_json["note_sha256"].is_null());

    let promoted = app
        .clone()
        .oneshot(
            Request::post("/api/board/promote")
                .header("X-Folio", "1")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"lane":"TODO","card_index":0}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(promoted.status(), StatusCode::OK);
    let promoted_json = json_body(promoted).await;
    let promoted_path = promoted_json["path"].as_str().unwrap();
    let promoted_note =
        json_body(get(&app, &format!("/api/notes/{}", promoted_path.replace(' ', "%20")), &[]).await)
            .await;
    assert_eq!(promoted_json["content"].as_str(), promoted_note["content"].as_str());
    assert_eq!(promoted_json["note_sha256"].as_str(), promoted_note["sha256"].as_str());

    // Capture with explicit body keeps the body
    let r = app
        .clone()
        .oneshot(
            Request::post("/api/capture")
                .header("X-Folio", "1")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"title":"With details","body":"Line one.","kind":"todo"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let cap = json_body(r).await;
    let cap_path = cap["path"].as_str().unwrap();
    let cap_note = json_body(get(&app, &format!("/api/notes/{}", cap_path.replace(' ', "%20")), &[]).await).await;
    let cap_after_fm = cap_note["content"].as_str().unwrap().split_once("\n---\n").map(|(_, b)| b.trim()).unwrap_or("");
    assert_eq!(cap_after_fm, "# With details\n\nLine one.");
}

#[tokio::test]
async fn report_sidecar_assets_support_http_range_head_and_block_traversal() {
    let (dir, _state) = setup_vault();
    let v = dir.path();
    let rep_dir = v.join("reports-demo");
    fs::create_dir_all(rep_dir.join("media")).unwrap();
    fs::write(
        rep_dir.join("report.html"),
        "<!doctype html><title>Video Report</title><video src=\"clip.mp4\"></video>",
    )
    .unwrap();
    let clip_bytes: Vec<u8> = (0u8..100u8).collect();
    fs::write(rep_dir.join("clip.mp4"), &clip_bytes).unwrap();
    let sub_bytes: Vec<u8> = (0u8..64u8).collect();
    fs::write(rep_dir.join("media/sub.mp4"), &sub_bytes).unwrap();
    fs::write(v.join("secret.txt"), "top-secret-outside-report").unwrap();

    let cfg = Config {
        vault: v.to_path_buf(),
        pinned_reports_path: Some(v.join(".folio-test-pins.json")),
        ..Config::default()
    };
    let app = build_router(AppState::new(cfg));

    // Find the report ID for reports-demo/report.html
    let reports_resp = app
        .clone()
        .oneshot(Request::get("/api/reports").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(reports_resp.status(), StatusCode::OK);
    let reports_json = json_body(reports_resp).await;
    let rep_id = reports_json["reports"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["rel_path"] == "reports-demo/report.html")
        .expect("reports-demo/report.html should be discovered")["id"]
        .as_str()
        .unwrap()
        .to_string();

    // Existing /api/reports/{id}/raw still works
    let raw_resp = app
        .clone()
        .oneshot(
            Request::get(format!("/api/reports/{rep_id}/raw"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(raw_resp.status(), StatusCode::OK);
    assert!(raw_resp
        .headers()
        .get("content-type")
        .unwrap()
        .to_str()
        .unwrap()
        .starts_with("text/html"));

    // Full GET /api/reports/{id}/clip.mp4
    let full_resp = app
        .clone()
        .oneshot(
            Request::get(format!("/api/reports/{rep_id}/clip.mp4"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(full_resp.status(), StatusCode::OK);
    assert_eq!(full_resp.headers().get("accept-ranges").unwrap(), "bytes");
    assert_eq!(full_resp.headers().get("content-length").unwrap(), "100");
    assert_eq!(full_resp.headers().get("content-type").unwrap(), "video/mp4");
    let full_body = axum::body::to_bytes(full_resp.into_body(), 1024).await.unwrap();
    assert_eq!(full_body.as_ref(), clip_bytes.as_slice());

    // HEAD /api/reports/{id}/clip.mp4
    let head_resp = app
        .clone()
        .oneshot(
            Request::head(format!("/api/reports/{rep_id}/clip.mp4"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(head_resp.status(), StatusCode::OK);
    assert_eq!(head_resp.headers().get("accept-ranges").unwrap(), "bytes");
    assert_eq!(head_resp.headers().get("content-length").unwrap(), "100");
    let head_body = axum::body::to_bytes(head_resp.into_body(), 1024).await.unwrap();
    assert!(head_body.is_empty());

    // Range: bytes=0-9
    let r1 = app
        .clone()
        .oneshot(
            Request::get(format!("/api/reports/{rep_id}/clip.mp4"))
                .header("range", "bytes=0-9")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r1.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(r1.headers().get("accept-ranges").unwrap(), "bytes");
    assert_eq!(r1.headers().get("content-range").unwrap(), "bytes 0-9/100");
    assert_eq!(r1.headers().get("content-length").unwrap(), "10");
    let r1_body = axum::body::to_bytes(r1.into_body(), 1024).await.unwrap();
    assert_eq!(r1_body.as_ref(), &clip_bytes[0..10]);

    // Range: bytes=90-
    let r2 = app
        .clone()
        .oneshot(
            Request::get(format!("/api/reports/{rep_id}/clip.mp4"))
                .header("range", "bytes=90-")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r2.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(r2.headers().get("content-range").unwrap(), "bytes 90-99/100");
    assert_eq!(r2.headers().get("content-length").unwrap(), "10");
    let r2_body = axum::body::to_bytes(r2.into_body(), 1024).await.unwrap();
    assert_eq!(r2_body.as_ref(), &clip_bytes[90..100]);

    // Range: bytes=-10
    let r3 = app
        .clone()
        .oneshot(
            Request::get(format!("/api/reports/{rep_id}/clip.mp4"))
                .header("range", "bytes=-10")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r3.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(r3.headers().get("content-range").unwrap(), "bytes 90-99/100");
    assert_eq!(r3.headers().get("content-length").unwrap(), "10");
    let r3_body = axum::body::to_bytes(r3.into_body(), 1024).await.unwrap();
    assert_eq!(r3_body.as_ref(), &clip_bytes[90..100]);

    // Unsatisfiable range -> 416
    let r416 = app
        .clone()
        .oneshot(
            Request::get(format!("/api/reports/{rep_id}/clip.mp4"))
                .header("range", "bytes=200-300")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r416.status(), StatusCode::RANGE_NOT_SATISFIABLE);
    assert_eq!(r416.headers().get("content-range").unwrap(), "bytes */100");

    // Nested sidecar asset
    let rsub = app
        .clone()
        .oneshot(
            Request::get(format!("/api/reports/{rep_id}/media/sub.mp4"))
                .header("range", "bytes=4-7")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(rsub.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(rsub.headers().get("content-range").unwrap(), "bytes 4-7/64");
    let rsub_body = axum::body::to_bytes(rsub.into_body(), 1024).await.unwrap();
    assert_eq!(rsub_body.as_ref(), &sub_bytes[4..8]);

    // Path traversal attempts rejected
    for bad in [
        format!("/api/reports/{rep_id}/../secret.txt"),
        format!("/api/reports/{rep_id}/%2e%2e/secret.txt"),
        format!("/api/reports/{rep_id}/media/../../secret.txt"),
    ] {
        let resp = app
            .clone()
            .oneshot(Request::get(&bad).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert!(
            resp.status() == StatusCode::BAD_REQUEST || resp.status() == StatusCode::NOT_FOUND,
            "expected 400 or 404 for traversal {bad}, got {}",
            resp.status()
        );
    }

    // Direct report sidecar asset: HEAD, 206, 416
    let d_head = app
        .clone()
        .oneshot(
            Request::head("/reports-demo/clip.mp4")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(d_head.status(), StatusCode::OK);
    assert_eq!(d_head.headers().get("accept-ranges").unwrap(), "bytes");
    assert_eq!(d_head.headers().get("content-length").unwrap(), "100");

    let d_range = app
        .clone()
        .oneshot(
            Request::get("/reports-demo/clip.mp4")
                .header("range", "bytes=10-19")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(d_range.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(d_range.headers().get("accept-ranges").unwrap(), "bytes");
    assert_eq!(d_range.headers().get("content-range").unwrap(), "bytes 10-19/100");
    assert_eq!(d_range.headers().get("content-length").unwrap(), "10");
    let d_body = axum::body::to_bytes(d_range.into_body(), 1024).await.unwrap();
    assert_eq!(d_body.as_ref(), &clip_bytes[10..20]);

    let d_416 = app
        .clone()
        .oneshot(
            Request::get("/reports-demo/clip.mp4")
                .header("range", "bytes=500-600")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(d_416.status(), StatusCode::RANGE_NOT_SATISFIABLE);
    assert_eq!(d_416.headers().get("content-range").unwrap(), "bytes */100");
}

#[tokio::test]
async fn report_raw_extracts_inline_video_to_media_route_with_206_range_and_playsinline() {
    let dir = TempDir::new().unwrap();
    let media_dir = TempDir::new().unwrap();
    let rep_dir = dir.path().join("inline-demo");
    fs::create_dir_all(&rep_dir).unwrap();

    let mp4_bytes: Vec<u8> = b"\x00\x00\x00\x18ftypisom\x00\x00\x02\x00isommp41\x00\x00\x00\x08mdat".to_vec();
    let mp4_b64 = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &mp4_bytes);
    let raw_html = format!(
        r#"<!doctype html><title>Inline Demo</title><video id="v1" controls src="data:video/mp4;base64,{mp4_b64}"></video>"#
    );
    fs::write(rep_dir.join("report.html"), &raw_html).unwrap();

    let cfg = Config {
        vault: dir.path().to_path_buf(),
        report_roots: vec![dir.path().to_path_buf()],
        ..Config::default()
    };
    let mut state = AppState::new(cfg);
    state.report_media = std::sync::Arc::new(folio::report_media::ReportMediaCache::new(
        media_dir.path().to_path_buf(),
        folio::report_media::DEFAULT_MEDIA_CACHE_MAX_BYTES,
        folio::report_media::DEFAULT_INLINE_IMAGE_THRESHOLD_BYTES,
    ));
    let id = state
        .reports
        .read()
        .await
        .iter()
        .find(|r| r.rel_path == "inline-demo/report.html")
        .expect("report discovered")
        .id
        .clone();
    let app = build_router(state);

    // 1. Normal view extracts inline video to /api/reports/_media/<hash>.mp4 and injects playsinline.
    let raw_res = app
        .clone()
        .oneshot(Request::get(format!("/api/reports/{id}/raw")).body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(raw_res.status(), StatusCode::OK);
    let rewritten = String::from_utf8(
        axum::body::to_bytes(raw_res.into_body(), 1024 * 1024).await.unwrap().to_vec(),
    )
    .unwrap();
    assert!(!rewritten.contains("data:video/mp4"));
    assert!(rewritten.contains(r#"<video playsinline id="v1" controls src="/api/reports/_media/"#));

    let prefix = "/api/reports/_media/";
    let start = rewritten.find(prefix).expect("media url present");
    let end = rewritten[start..].find('"').unwrap() + start;
    let media_url = &rewritten[start..end];

    // 2. iOS AVPlayer probe (Range: bytes=0-1 with gzip offered) returns uncompressed 206 with no CSP.
    let probe = app
        .clone()
        .oneshot(
            Request::get(media_url)
                .header("range", "bytes=0-1")
                .header("accept-encoding", "gzip, br")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(probe.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(probe.headers().get("accept-ranges").unwrap(), "bytes");
    assert_eq!(
        probe.headers().get("content-range").unwrap(),
        &format!("bytes 0-1/{}", mp4_bytes.len())
    );
    assert_eq!(probe.headers().get("content-length").unwrap(), "2");
    assert!(probe.headers().get("content-encoding").is_none());
    assert!(probe.headers().get("content-security-policy").is_none());
    let slice = axum::body::to_bytes(probe.into_body(), 64).await.unwrap();
    assert_eq!(slice.as_ref(), &mp4_bytes[0..2]);

    // 3. HEAD returns 200 with Accept-Ranges and Content-Length.
    let head = app
        .clone()
        .oneshot(Request::head(media_url).body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(head.status(), StatusCode::OK);
    assert_eq!(head.headers().get("accept-ranges").unwrap(), "bytes");
    assert_eq!(
        head.headers().get("content-length").unwrap(),
        &mp4_bytes.len().to_string()
    );

    // 4. Invalid filename / traversal on _media returns 404.
    let bad = app
        .clone()
        .oneshot(Request::get("/api/reports/_media/not-a-hash.mp4").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(bad.status(), StatusCode::NOT_FOUND);

    // 5. ?original=1 returns unmodified HTML for the Download HTML action.
    let orig = app
        .clone()
        .oneshot(
            Request::get(format!("/api/reports/{id}/raw?original=1"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(orig.status(), StatusCode::OK);
    let orig_body = String::from_utf8(
        axum::body::to_bytes(orig.into_body(), 1024 * 1024).await.unwrap().to_vec(),
    )
    .unwrap();
    assert!(orig_body.contains("data:video/mp4;base64,"));
}

#[tokio::test]
async fn report_videos_endpoint_lists_inline_and_sidecar_videos() {
    let dir = TempDir::new().unwrap();
    let media_dir = TempDir::new().unwrap();
    let rep_dir = dir.path().join("video-list-demo");
    fs::create_dir_all(rep_dir.join("media")).unwrap();

    let mp4_bytes: Vec<u8> = b"\x00\x00\x00\x18ftypisom\x00\x00\x02\x00isommp41\x00\x00\x00\x08mdat".to_vec();
    let mp4_b64 = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &mp4_bytes);
    let sidecar_bytes = vec![0x42u8; 256];
    fs::write(rep_dir.join("media/clip.mp4"), &sidecar_bytes).unwrap();

    let html = format!(
        r#"<!doctype html><title>Video List</title>
        <figure>
          <video controls src="data:video/mp4;base64,{mp4_b64}"></video>
          <figcaption>Inline Walkthrough</figcaption>
        </figure>
        <video data-title="Sidecar Demo"><source src="media/clip.mp4" type="video/mp4"></video>"#
    );
    fs::write(rep_dir.join("report.html"), &html).unwrap();

    let cfg = Config {
        vault: dir.path().to_path_buf(),
        report_roots: vec![dir.path().to_path_buf()],
        pinned_reports_path: Some(dir.path().join(".folio-test-pins.json")),
        ..Config::default()
    };
    let mut state = AppState::new(cfg);
    state.report_media = std::sync::Arc::new(folio::report_media::ReportMediaCache::new(
        media_dir.path().to_path_buf(),
        folio::report_media::DEFAULT_MEDIA_CACHE_MAX_BYTES,
        folio::report_media::DEFAULT_INLINE_IMAGE_THRESHOLD_BYTES,
    ));
    let id = state
        .reports
        .read()
        .await
        .iter()
        .find(|r| r.rel_path == "video-list-demo/report.html")
        .expect("report discovered")
        .id
        .clone();
    let app = build_router(state);

    let resp = get(&app, &format!("/api/reports/{id}/videos"), &[]).await;
    assert_eq!(resp.status(), StatusCode::OK);
    let body = json_body(resp).await;
    let videos = body["videos"].as_array().unwrap();
    assert_eq!(videos.len(), 2);

    assert!(videos[0]["url"].as_str().unwrap().starts_with("/api/reports/_media/"));
    assert_eq!(
        videos[0]["share_url"].as_str().unwrap(),
        format!("{}?share=1", videos[0]["url"].as_str().unwrap())
    );
    assert_eq!(videos[0]["label"], "Inline Walkthrough");
    assert_eq!(videos[0]["filename"], "Inline-Walkthrough.mp4");
    assert_eq!(videos[0]["size_bytes"], mp4_bytes.len() as u64);

    assert_eq!(videos[1]["url"], format!("/api/reports/{id}/media/clip.mp4"));
    assert_eq!(
        videos[1]["share_url"],
        format!("/api/reports/{id}/media/clip.mp4?share=1")
    );
    assert_eq!(videos[1]["label"], "Sidecar Demo");
    assert_eq!(videos[1]["filename"], "clip.mp4");
    assert_eq!(videos[1]["size_bytes"], sidecar_bytes.len() as u64);
}

#[tokio::test]
async fn share_video_passthrough_and_transcode_cache_with_range() {
    let dir = TempDir::new().unwrap();
    let media_dir = TempDir::new().unwrap();
    let rep_dir = dir.path().join("share-demo");
    fs::create_dir_all(&rep_dir).unwrap();

    // Generate a tiny real H.264 yuv420p + AAC + faststart MP4 using ffmpeg.
    let small_mp4 = rep_dir.join("small.mp4");
    let status = std::process::Command::new("ffmpeg")
        .args([
            "-y",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=blue:s=64x64:d=1",
            "-f",
            "lavfi",
            "-i",
            "anullsrc=r=44100:cl=stereo",
            "-t",
            "1",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-movflags",
            "+faststart",
        ])
        .arg(&small_mp4)
        .status()
        .expect("ffmpeg must be available in test environment");
    assert!(status.success(), "ffmpeg failed generating test MP4");
    let orig_bytes = fs::read(&small_mp4).unwrap();
    assert!(orig_bytes.len() > 200);

    let mp4_b64 = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &orig_bytes);
    let html = format!(
        r#"<!doctype html><title>Share Demo</title>
        <video controls src="small.mp4"></video>
        <video controls title="Inline Clip" src="data:video/mp4;base64,{mp4_b64}"></video>"#
    );
    fs::write(rep_dir.join("report.html"), &html).unwrap();

    let cfg = Config {
        vault: dir.path().to_path_buf(),
        report_roots: vec![dir.path().to_path_buf()],
        pinned_reports_path: Some(dir.path().join(".folio-test-pins.json")),
        ..Config::default()
    };

    // 1. Passthrough: small valid iOS MP4 <= 25 MiB serves original directly with zero transcode.
    let mut state_pass = AppState::new(cfg.clone());
    state_pass.report_media = std::sync::Arc::new(folio::report_media::ReportMediaCache::new(
        media_dir.path().to_path_buf(),
        folio::report_media::DEFAULT_MEDIA_CACHE_MAX_BYTES,
        folio::report_media::DEFAULT_INLINE_IMAGE_THRESHOLD_BYTES,
    ));
    let id = state_pass
        .reports
        .read()
        .await
        .iter()
        .find(|r| r.rel_path == "share-demo/report.html")
        .expect("report discovered")
        .id
        .clone();
    let app_pass = build_router(state_pass);

    let pass_resp = get(&app_pass, &format!("/api/reports/{id}/small.mp4?share=1"), &[]).await;
    assert_eq!(pass_resp.status(), StatusCode::OK);
    assert_eq!(header(&pass_resp, "content-type"), "video/mp4");
    assert_eq!(
        header(&pass_resp, "content-disposition"),
        "inline; filename=\"small.mp4\""
    );
    let pass_body = axum::body::to_bytes(pass_resp.into_body(), 10 * 1024 * 1024)
        .await
        .unwrap();
    assert_eq!(pass_body.as_ref(), orig_bytes.as_slice());
    assert!(
        !media_dir.path().join("share").exists(),
        "passthrough must not transcode or populate share cache"
    );

    // 2. Transcode + disk cache hit + HTTP 206 Range when exceeding share max bytes.
    let transcode_media_dir = TempDir::new().unwrap();
    let mut state_tx = AppState::new(cfg);
    state_tx.report_media = std::sync::Arc::new(
        folio::report_media::ReportMediaCache::new(
            transcode_media_dir.path().to_path_buf(),
            folio::report_media::DEFAULT_MEDIA_CACHE_MAX_BYTES,
            folio::report_media::DEFAULT_INLINE_IMAGE_THRESHOLD_BYTES,
        )
        .with_share_max_bytes(100),
    );
    let app_tx = build_router(state_tx);

    let tx_resp = get(&app_tx, &format!("/api/reports/{id}/small.mp4?share=1"), &[]).await;
    assert_eq!(tx_resp.status(), StatusCode::OK);
    assert_eq!(header(&tx_resp, "content-type"), "video/mp4");
    assert_eq!(
        header(&tx_resp, "content-disposition"),
        "inline; filename=\"small.mp4\""
    );
    let tx_body = axum::body::to_bytes(tx_resp.into_body(), 10 * 1024 * 1024)
        .await
        .unwrap();
    assert!(!tx_body.is_empty());

    let share_files: Vec<_> = fs::read_dir(transcode_media_dir.path().join("share"))
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .collect();
    assert_eq!(share_files.len(), 1, "transcoded MP4 must be cached in share/");
    assert!(
        folio::report_media::mp4_is_faststart(&share_files[0]),
        "transcoded MP4 must have +faststart (moov before mdat)"
    );
    let cached_bytes = fs::read(&share_files[0]).unwrap();
    assert_eq!(tx_body.as_ref(), cached_bytes.as_slice());

    // Second request hits disk cache and supports HTTP 206 Range.
    let range_resp = get(
        &app_tx,
        &format!("/api/reports/{id}/small.mp4?share=1"),
        &[("range", "bytes=0-15")],
    )
    .await;
    assert_eq!(range_resp.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(header(&range_resp, "accept-ranges"), "bytes");
    assert_eq!(
        header(&range_resp, "content-range"),
        format!("bytes 0-15/{}", cached_bytes.len())
    );
    assert_eq!(header(&range_resp, "content-length"), "16");
    assert_eq!(
        header(&range_resp, "content-disposition"),
        "inline; filename=\"small.mp4\""
    );
    let range_body = axum::body::to_bytes(range_resp.into_body(), 64).await.unwrap();
    assert_eq!(range_body.as_ref(), &cached_bytes[0..16]);

    // 3. Inline extracted /api/reports/_media/{filename}?share=1 also works with HTTP 206 Range.
    let vids = json_body(get(&app_tx, &format!("/api/reports/{id}/videos"), &[]).await).await;
    let inline_share_url = vids["videos"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["label"] == "Inline Clip")
        .expect("inline clip listed")["share_url"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(inline_share_url.starts_with("/api/reports/_media/"));
    assert!(inline_share_url.ends_with("?share=1"));

    let media_range = get(&app_tx, &inline_share_url, &[("range", "bytes=0-7")]).await;
    assert_eq!(media_range.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(header(&media_range, "accept-ranges"), "bytes");
    assert_eq!(header(&media_range, "content-length"), "8");
    assert!(header(&media_range, "content-disposition").starts_with("inline; filename=\""));
}

#[tokio::test]
async fn editing_note_h1_renames_file_and_syncs_board_and_incoming_links() {
    let (dir, state) = setup_vault();
    let app = build_router(state);

    // Add both a self-titled link and a custom-alias link in another note before board_add refreshes the index.
    fs::write(
        dir.path().join("Reference/Recipes.md"),
        "---\ntype: reference\ntags:\n  - personal\n---\n# Recipes\n\n- [[Inbox/Cookie|Cookie]]\n- [[Inbox/Cookie|biscoff notes]]\n",
    )
    .unwrap();

    // 1. Add a card "Cookie" to Backlog (creates Inbox/Cookie.md + [[Inbox/Cookie|Cookie]]).
    let r = app
        .clone()
        .oneshot(
            Request::post("/api/board/add")
                .header("X-Folio", "1")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"lane":"Backlog","title":"Cookie","create_note":true}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let added = json_body(r).await;
    assert_eq!(added["path"], "Inbox/Cookie.md");

    let note = json_body(get(&app, "/api/notes/Inbox/Cookie.md", &[]).await).await;
    let orig_content = note["content"].as_str().unwrap().to_string();
    let orig_sha = note["sha256"].as_str().unwrap().to_string();

    // 2. Edit the note's H1 title via PUT /api/notes/Inbox/Cookie.md.
    let edited = orig_content.replace(
        "# Cookie",
        "# Rory cookie recipe biscoff\n1 large egg\n1 jar Biscoff spread",
    );
    let put_resp = app
        .clone()
        .oneshot(
            Request::put("/api/notes/Inbox/Cookie.md")
                .header("X-Folio", "1")
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "content": edited,
                        "base_sha256": orig_sha,
                        "base_content": orig_content,
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(put_resp.status(), StatusCode::OK);
    let saved = json_body(put_resp).await;
    assert_eq!(saved["path"], "Inbox/Rory cookie recipe biscoff.md");
    assert_eq!(saved["renamed_from"], "Inbox/Cookie.md");
    let updated_content = saved["content"].as_str().expect("server returns synced frontmatter content");
    assert!(updated_content.contains("description: \"Rory cookie recipe biscoff\""));
    let updated_sha = saved["sha256"].as_str().unwrap().to_string();

    // 3. File renamed on disk, TODO.md card updated, incoming links rewritten cleanly.
    assert!(!dir.path().join("Inbox/Cookie.md").exists());
    assert!(dir.path().join("Inbox/Rory cookie recipe biscoff.md").exists());

    let todo_disk = fs::read_to_string(dir.path().join("TODO.md")).unwrap();
    assert!(
        todo_disk.contains("[[Inbox/Rory cookie recipe biscoff|Rory cookie recipe biscoff]]"),
        "TODO.md must stay synced with renamed title: {todo_disk}"
    );
    assert!(!todo_disk.contains("[[Inbox/Cookie|Cookie]]"));

    let recipes_disk = fs::read_to_string(dir.path().join("Reference/Recipes.md")).unwrap();
    assert!(recipes_disk.contains("[[Inbox/Rory cookie recipe biscoff|Rory cookie recipe biscoff]]"));
    assert!(recipes_disk.contains("[[Inbox/Rory cookie recipe biscoff|biscoff notes]]"));

    let board = json_body(get(&app, "/api/board", &[]).await).await;
    let backlog = &board["lanes"][0]["cards"];
    assert_eq!(backlog[0]["title"], "Rory cookie recipe biscoff");
    assert_eq!(backlog[0]["target"], "Inbox/Rory cookie recipe biscoff");

    // 4. Subsequent body-only edit at the new path does not conflict or rename.
    let edited2 = format!("{updated_content}\nChill dough 3hrs.\n");
    let put_resp2 = app
        .clone()
        .oneshot(
            Request::put("/api/notes/Inbox/Rory%20cookie%20recipe%20biscoff.md")
                .header("X-Folio", "1")
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "content": edited2,
                        "base_sha256": updated_sha,
                        "base_content": updated_content,
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(put_resp2.status(), StatusCode::OK);
    let saved2 = json_body(put_resp2).await;
    assert_eq!(saved2["path"], "Inbox/Rory cookie recipe biscoff.md");
    assert!(saved2.get("renamed_from").is_none());
}

#[tokio::test]
async fn external_h1_edit_syncs_board_title_and_protected_or_colliding_notes_stay_safe() {
    let (dir, _old) = setup_vault();
    let v = dir.path();
    fs::write(v.join("PROMPTS.md"), "---\ntype: reference\n---\n# Prompts\n\nKeep me.\n").unwrap();
    fs::write(
        v.join("Inbox/Taken.md"),
        "---\ntype: task\n---\n# Taken\n\nExisting note.\n",
    )
    .unwrap();
    let cfg = Config {
        vault: v.to_path_buf(),
        pinned_reports_path: Some(v.join(".folio-test-pins.json")),
        pinned_paths: vec!["PROMPTS.md".into()],
        ..Config::default()
    };
    let state = AppState::new(cfg);
    let app = build_router(state.clone());

    // 0. A board card whose disk alias differs from its target note title still displays the live note title
    //    and reports explicit drift state in both /api/board and /api/lints.
    let todo_path = v.join("TODO.md");
    let orig_todo = fs::read_to_string(&todo_path).unwrap();
    fs::write(
        &todo_path,
        orig_todo.replace(
            "- [ ] [[Inbox/Task One|Task One]]",
            "- [ ] [[Inbox/Task One|Task One]]\n- [ ] [[Reference/Alpha|Alpha kickoff]]",
        ),
    )
    .unwrap();

    // 1. External edit of H1 on disk (without touching TODO.md) still shows live title on /api/board
    //    and marks title_source as explicit note_drifted until synced.
    fs::write(
        v.join("Inbox/Task One.md"),
        "---\ntype: task\ntags:\n  - tools\n---\n# Task One Revised\n\nCheck [[Alpha]].\n",
    )
    .unwrap();
    state.refresh("external").await;
    let board = json_body(get(&app, "/api/board", &[]).await).await;
    let cards = board["lanes"][0]["cards"].as_array().unwrap();
    let card = cards
        .iter()
        .find(|c| c["target"] == "Inbox/Task One")
        .expect("Task One card");
    assert_eq!(card["title"], "Task One Revised");
    assert_eq!(card["title_source"]["state"], "note_drifted");
    assert_eq!(card["title_source"]["note_path"], "Inbox/Task One.md");

    let drifted_alpha = cards
        .iter()
        .find(|c| c["target"] == "Reference/Alpha")
        .expect("Alpha board card");
    assert_eq!(drifted_alpha["title"], "Alpha");
    assert_eq!(drifted_alpha["title_source"]["state"], "note_drifted");
    assert_eq!(drifted_alpha["title_source"]["note_path"], "Reference/Alpha.md");

    let lints = json_body(get(&app, "/api/lints", &[]).await).await;
    let drift_ids: Vec<&str> = lints["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|l| l["kind"] == "board-title-drift")
        .filter_map(|l| l["id"].as_str())
        .collect();
    assert!(drift_ids.contains(&"board:drift:Inbox/Task One.md"));
    assert!(drift_ids.contains(&"board:drift:Reference/Alpha.md"));

    // 2. Pinned note PROMPTS.md never auto-renames when its H1 changes and reports blocked_protected.
    let prompts_put = app
        .clone()
        .oneshot(
            Request::put("/api/notes/PROMPTS.md")
                .header("X-Folio", "1")
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "content": "---\ntype: reference\n---\n# Renamed Prompts\n\nKeep me.\n"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(prompts_put.status(), StatusCode::OK);
    let prompts_saved = json_body(prompts_put).await;
    assert_eq!(prompts_saved["path"], "PROMPTS.md");
    assert_eq!(prompts_saved["rename"]["status"], "blocked_protected");
    assert!(v.join("PROMPTS.md").exists());
    assert!(!v.join("Renamed Prompts.md").exists());

    // 3. Collision with an existing note does not overwrite it, reports blocked_collision,
    //    and still syncs the board alias.
    let collide_put = app
        .clone()
        .oneshot(
            Request::put("/api/notes/Inbox/Task%20One.md")
                .header("X-Folio", "1")
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "content": "---\ntype: task\ntags:\n  - tools\n---\n# Taken\n\nCheck [[Alpha]].\n"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(collide_put.status(), StatusCode::OK);
    let collide_saved = json_body(collide_put).await;
    assert_eq!(collide_saved["path"], "Inbox/Task One.md");
    assert_eq!(collide_saved["rename"]["status"], "blocked_collision");
    assert_eq!(collide_saved["rename"]["desired_path"], "Inbox/Taken.md");
    assert_eq!(collide_saved["board_synced"], true);
    assert!(fs::read_to_string(v.join("Inbox/Taken.md")).unwrap().contains("Existing note."));
    assert!(fs::read_to_string(v.join("TODO.md")).unwrap().contains("[[Inbox/Task One|Taken]]"));
}

#[tokio::test]
async fn board_card_with_url_and_h1_rename_stays_100_percent_in_sync() {
    let (dir, state) = setup_vault();
    let app = build_router(state);

    // 1. Add a TODO containing text + URL (the exact pattern that produced "videos").
    let add = app
        .clone()
        .oneshot(
            Request::post("/api/board/add")
                .header("X-Folio", "1")
                .header("content-type", "application/json")
                .body(Body::from(
                    r#"{"lane":"Backlog","title":"watch more https://www.youtube.com/@lofi.cinema/videos","create_note":true}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(add.status(), StatusCode::OK);
    let added = json_body(add).await;
    let created_path = added["path"].as_str().unwrap().to_string();

    let note = json_body(
        get(&app, &format!("/api/notes/{}", created_path.replace(' ', "%20")), &[]).await,
    )
    .await;
    let note_title = note["meta"]["title"].as_str().unwrap().to_string();
    let orig_content = note["content"].as_str().unwrap().to_string();
    let orig_sha = note["sha256"].as_str().unwrap().to_string();

    assert_eq!(
        note["meta"]["frontmatter"]["source_url"],
        "https://www.youtube.com/@lofi.cinema/videos"
    );
    assert!(
        orig_content.contains("https://www.youtube.com/@lofi.cinema/videos"),
        "URL must remain preserved in note: {orig_content}"
    );

    let board_initial = json_body(get(&app, "/api/board", &[]).await).await;
    let card0 = &board_initial["lanes"][0]["cards"][0];
    assert_ne!(card0["title"], "videos", "board card must never chop URL alias at '/'");
    assert_eq!(
        card0["title"], note_title,
        "board card title and note title must be the exact same field at creation"
    );
    let expected_target = created_path.strip_suffix(".md").unwrap();
    let todo_initial = fs::read_to_string(dir.path().join("TODO.md")).unwrap();
    assert!(
        todo_initial.contains(&format!("[[{expected_target}|{note_title}]]")),
        "TODO.md must start 100% in sync at creation: {todo_initial}"
    );

    // 2. Rename H1 to "watch more youtube loficinemavideos".
    let edited = orig_content.replace(
        &format!("# {note_title}"),
        "# watch more youtube loficinemavideos",
    );
    let put_resp = app
        .clone()
        .oneshot(
            Request::put(format!("/api/notes/{}", created_path.replace(' ', "%20")))
                .header("X-Folio", "1")
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "content": edited,
                        "base_sha256": orig_sha,
                        "base_content": orig_content,
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(put_resp.status(), StatusCode::OK);
    let saved = json_body(put_resp).await;
    assert_eq!(saved["path"], "Inbox/watch more youtube loficinemavideos.md");
    assert!(
        fs::read_to_string(dir.path().join("Inbox/watch more youtube loficinemavideos.md"))
            .unwrap()
            .contains("description: \"watch more youtube loficinemavideos\"")
    );
    let todo_after = fs::read_to_string(dir.path().join("TODO.md")).unwrap();
    assert!(
        todo_after.contains("[[Inbox/watch more youtube loficinemavideos|watch more youtube loficinemavideos]]"),
        "TODO.md must sync both target and alias on H1 edit: {todo_after}"
    );
    let board_after = json_body(get(&app, "/api/board", &[]).await).await;
    assert_eq!(
        board_after["lanes"][0]["cards"][0]["title"],
        "watch more youtube loficinemavideos"
    );
}

#[tokio::test]
async fn stale_board_alias_with_slashes_always_resolves_to_note_title_and_heals_on_save() {
    let (dir, state) = setup_vault();
    let v = dir.path();
    fs::write(
        v.join("Inbox/watch more youtube loficinemavideos.md"),
        "---\ntype: task\nstatus: open\ntags:\n  - todo\ndescription: \"watch more https://www.youtube.com/@lofi.cinema/videos\"\nsource_url: https://www.youtube.com/@lofi.cinema/videos\n---\n\n# watch more youtube loficinemavideos\n\nhttps://www.youtube.com/@lofi.cinema/videos\n",
    )
    .unwrap();
    fs::write(
        v.join("TODO.md"),
        "---\nkanban-plugin: board\n---\n\n## Backlog\n\n- [ ] [[Inbox/watch more youtube loficinemavideos|watch more https://www.youtube.com/@lofi.cinema/videos]]\n\n## TODO\n\n## Done\n\n## File to note\n",
    )
    .unwrap();
    state.refresh("seed-drifted").await;
    let app = build_router(state);

    // 1. Even with a drifted URL alias on disk, /api/board ALWAYS shows the note's live title.
    let board = json_body(get(&app, "/api/board", &[]).await).await;
    let card = &board["lanes"][0]["cards"][0];
    assert_eq!(card["title"], "watch more youtube loficinemavideos");
    assert_eq!(card["target"], "Inbox/watch more youtube loficinemavideos");
    assert_eq!(card["title_source"]["state"], "note_drifted");
    assert_eq!(
        card["title_source"]["note_path"],
        "Inbox/watch more youtube loficinemavideos.md"
    );

    // 2. Saving the note (even without changing H1) heals the drifted alias on TODO.md.
    let note = json_body(
        get(&app, "/api/notes/Inbox/watch%20more%20youtube%20loficinemavideos.md", &[]).await,
    )
    .await;
    let content = note["content"].as_str().unwrap();
    let updated = format!("{content}\nGreat ambient mixes.\n");
    let put = app
        .clone()
        .oneshot(
            Request::put("/api/notes/Inbox/watch%20more%20youtube%20loficinemavideos.md")
                .header("X-Folio", "1")
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "content": updated,
                        "base_sha256": note["sha256"],
                        "base_content": content,
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(put.status(), StatusCode::OK);
    let todo_disk = fs::read_to_string(v.join("TODO.md")).unwrap();
    assert!(
        todo_disk.contains("[[Inbox/watch more youtube loficinemavideos|watch more youtube loficinemavideos]]"),
        "saving note must heal stale board card alias: {todo_disk}"
    );
    let board_healed = json_body(get(&app, "/api/board", &[]).await).await;
    assert_eq!(board_healed["lanes"][0]["cards"][0]["title_source"]["state"], "note_synced");
}

#[tokio::test]
async fn h1_with_slash_keeps_full_title_on_board_without_chopping() {
    let (dir, state) = setup_vault();
    let app = build_router(state);

    let note = json_body(get(&app, "/api/notes/Inbox/Task%20One.md", &[]).await).await;
    let orig = note["content"].as_str().unwrap();
    let edited = orig.replace("# Task One", "# Review A/B test");
    let put = app
        .clone()
        .oneshot(
            Request::put("/api/notes/Inbox/Task%20One.md")
                .header("X-Folio", "1")
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "content": edited,
                        "base_sha256": note["sha256"],
                        "base_content": orig,
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(put.status(), StatusCode::OK);
    let saved = json_body(put).await;
    assert_eq!(saved["path"], "Inbox/Review A-B test.md");

    let todo_disk = fs::read_to_string(dir.path().join("TODO.md")).unwrap();
    assert!(
        todo_disk.contains("[[Inbox/Review A-B test|Review A/B test]]"),
        "board wikilink must preserve full H1 title with slash: {todo_disk}"
    );
    let board = json_body(get(&app, "/api/board", &[]).await).await;
    assert_eq!(board["lanes"][0]["cards"][0]["title"], "Review A/B test");
}
