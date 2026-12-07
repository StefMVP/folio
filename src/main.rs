use clap::{Parser, Subcommand};
use folio::client::ApiClient;
use folio::config::Config;
use folio::server::{build_router, spawn_watcher, AppState};
use std::path::PathBuf;
use tracing_subscriber::EnvFilter;

#[derive(Parser)]
#[command(name = "folio", version, about = "Fast, local-first, agent-native Markdown vault server and CLI")]
struct Cli {
    /// Path to config.toml
    #[arg(long, env = "FOLIO_CONFIG", global = true)]
    config: Option<PathBuf>,

    /// Server base URL for CLI commands
    #[arg(long, env = "FOLIO_SERVER_URL", default_value = "http://127.0.0.1:7795", global = true)]
    server: String,

    #[command(subcommand)]
    cmd: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Start the HTTP + WebSocket vault server
    Serve {
        #[arg(long)]
        vault: Option<PathBuf>,
        #[arg(long)]
        port: Option<u16>,
    },
    /// Search notes via the running server
    Search {
        query: String,
        #[arg(long)]
        tag: Option<String>,
        #[arg(long)]
        folder: Option<String>,
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    /// Batch-read one or more notes in a single HTTP request
    Read {
        paths: Vec<String>,
    },
    /// Capture a note to Inbox or a TODO to Backlog
    Capture {
        title: String,
        #[arg(long, default_value = "")]
        body: String,
        #[arg(long)]
        todo: bool,
        #[arg(long)]
        url: Option<String>,
        #[arg(long)]
        tag: Vec<String>,
    },
    /// Move or rename a note and rewrite incoming wikilinks
    Move {
        from: String,
        to: String,
    },
    /// List current vault lints
    Lints,
    /// Manage and run declarative mods
    Mod {
        #[command(subcommand)]
        action: ModCommand,
    },
}

#[derive(Subcommand)]
enum ModCommand {
    /// List bundled and enabled mods
    List,
    /// Enable a bundled mod in ~/.config/folio/mods/
    Enable {
        name: String,
        #[arg(long)]
        force: bool,
    },
    /// Disable an enabled mod
    Disable {
        name: String,
    },
    /// Run a configured action mod via the running server
    Run {
        id: String,
    },
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();

    let cli = Cli::parse();

    match cli.cmd {
        Command::Serve { vault, port } => {
            let mut cfg = Config::load(cli.config.as_deref())?;
            if let Some(v) = vault {
                cfg.vault = folio::config::expand_tilde(&v);
            }
            if let Some(p) = port {
                cfg.port = p;
            }
            let addr = format!("{}:{}", cfg.host, cfg.port);
            let state = AppState::new(cfg);
            let _watcher = spawn_watcher(state.clone());
            let app = build_router(state.clone());
            let listener = tokio::net::TcpListener::bind(&addr).await?;
            tracing::info!("folio listening on http://{addr}");
            axum::serve(listener, app).await?;
        }
        Command::Search {
            query,
            tag,
            folder,
            limit,
        } => {
            let client = ApiClient::new(&cli.server);
            let mut url = format!("/api/search?q={}&limit={}", urlencoding(&query), limit);
            if let Some(t) = tag {
                url.push_str(&format!("&tag={}", urlencoding(&t)));
            }
            if let Some(f) = folder {
                url.push_str(&format!("&folder={}", urlencoding(&f)));
            }
            let val = client.get(&url).await?;
            println!("{}", serde_json::to_string_pretty(&val)?);
        }
        Command::Read { paths } => {
            let client = ApiClient::new(&cli.server);
            let val = client
                .post("/api/read", &serde_json::json!({ "paths": paths }))
                .await?;
            println!("{}", serde_json::to_string_pretty(&val)?);
        }
        Command::Capture {
            title,
            body,
            todo,
            url,
            tag,
        } => {
            let client = ApiClient::new(&cli.server);
            let val = client
                .post(
                    "/api/capture",
                    &serde_json::json!({
                        "title": title,
                        "body": body,
                        "kind": if todo { "todo" } else { "note" },
                        "source_url": url,
                        "tags": tag,
                    }),
                )
                .await?;
            println!("{}", serde_json::to_string_pretty(&val)?);
        }
        Command::Move { from, to } => {
            let client = ApiClient::new(&cli.server);
            let val = client
                .post("/api/move", &serde_json::json!({ "from": from, "to": to }))
                .await?;
            println!("{}", serde_json::to_string_pretty(&val)?);
        }
        Command::Lints => {
            let client = ApiClient::new(&cli.server);
            let val = client.get("/api/lints").await?;
            println!("{}", serde_json::to_string_pretty(&val)?);
        }
        Command::Mod { action } => match action {
            ModCommand::List => {
                let mods_dir = Config::resolved_mods_dir(cli.config.as_deref());
                println!("Bundled mods (enable with `folio mod enable <name>`):");
                for m in folio::mods::BUNDLED_MODS {
                    let enabled = mods_dir.join(format!("{}.toml", m.name)).exists();
                    let mark = if enabled { "enabled" } else { "available" };
                    println!("  {:<12} [{:<6}] ({:<9}) {}", m.name, m.kind, mark, m.description);
                }
                if mods_dir.is_dir() {
                    let mut custom: Vec<String> = std::fs::read_dir(&mods_dir)?
                        .flatten()
                        .filter_map(|e| {
                            let p = e.path();
                            if p.extension().and_then(|s| s.to_str()) == Some("toml") {
                                let stem = p.file_stem()?.to_str()?.to_string();
                                if !folio::mods::BUNDLED_MODS.iter().any(|b| b.name == stem) {
                                    return Some(stem);
                                }
                            }
                            None
                        })
                        .collect();
                    custom.sort();
                    if !custom.is_empty() {
                        println!("\nCustom mods in {}:", mods_dir.display());
                        for name in custom {
                            println!("  {name}");
                        }
                    }
                }
            }
            ModCommand::Enable { name, force } => {
                let mods_dir = Config::resolved_mods_dir(cli.config.as_deref());
                let dest = folio::mods::enable_mod(&mods_dir, &name, force)?;
                println!("Enabled mod '{name}' at {}", dest.display());
            }
            ModCommand::Disable { name } => {
                let mods_dir = Config::resolved_mods_dir(cli.config.as_deref());
                let dest = folio::mods::disable_mod(&mods_dir, &name)?;
                println!("Disabled mod '{name}' (removed {})", dest.display());
            }
            ModCommand::Run { id } => {
                let client = ApiClient::new(&cli.server);
                let val = client
                    .post(&format!("/api/mods/{id}/run"), &serde_json::json!({}))
                    .await?;
                println!("{}", serde_json::to_string_pretty(&val)?);
            }
        },
    }

    Ok(())
}

fn urlencoding(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            b' ' => out.push_str("%20"),
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}
