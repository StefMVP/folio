use crate::board::{parse_board, CardTitleSource};
use crate::config::Config;
use crate::index::VaultIndex;
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct LintItem {
    pub id: String,
    pub kind: String,
    pub severity: String,
    pub title: String,
    pub detail: String,
    pub path: String,
    pub fixable: bool,
    pub action: String,
}

pub fn run_lints(cfg: &Config, index: &VaultIndex) -> Vec<LintItem> {
    let mut items = Vec::new();
    let inbox_prefix = format!("{}/", cfg.inbox_folder.trim_end_matches('/'));

    // 1. Inbox notes missing a topic tag (ignoring scratch/ignore notes)
    for n in &index.notes {
        if n.is_base || !n.path.starts_with(&inbox_prefix) {
            continue;
        }
        let lower = n.path.to_lowercase();
        if lower.contains("scratch") || lower.contains("ignore") {
            continue;
        }
        let has_topic = n
            .tags
            .iter()
            .any(|t| !matches!(t.as_str(), "todo" | "x-bookmark" | "inbox"));
        if !has_topic {
            items.push(LintItem {
                id: format!("tag:{}", n.path),
                kind: "missing-tag".into(),
                severity: "warn".into(),
                title: "Missing topic tag".into(),
                detail: n.path.clone(),
                path: n.path.clone(),
                fixable: true,
                action: "Fix".into(),
            });
        }
    }

    // 2. Unresolved wikilinks (cap to top 20 so popover stays concise)
    let mut broken_count = 0usize;
    for n in &index.notes {
        if n.is_base || broken_count >= 20 {
            continue;
        }
        for target in &n.outgoing_links {
            // Skip attachment / image / html embeds
            let tl = target.to_lowercase();
            if tl.ends_with(".png")
                || tl.ends_with(".jpg")
                || tl.ends_with(".jpeg")
                || tl.ends_with(".webp")
                || tl.ends_with(".gif")
                || tl.ends_with(".svg")
                || tl.ends_with(".pdf")
                || tl.ends_with(".html")
                || tl.ends_with(".mp4")
                || tl.ends_with(".webm")
            {
                continue;
            }
            if index.resolve_link(target).is_none() {
                broken_count += 1;
                items.push(LintItem {
                    id: format!("link:{}:{}", n.path, target),
                    kind: "unresolved-link".into(),
                    severity: "error".into(),
                    title: "Unresolved wikilink".into(),
                    detail: format!("[[{target}]] in {}", n.title),
                    path: n.path.clone(),
                    fixable: false,
                    action: "Open".into(),
                });
                break;
            }
        }
    }

    // 3. Cards waiting in Done / File to note, plus drifted board card links/aliases
    if let Some(board_body) = index.bodies.get(&cfg.board_path) {
        let mut board = parse_board(board_body);
        board.resolve_cards(index);
        let pending: usize = board
            .lanes
            .iter()
            .filter(|l| {
                l.name.eq_ignore_ascii_case("Done")
                    || l.name.eq_ignore_ascii_case("File to note")
            })
            .map(|l| l.cards.len())
            .sum();
        if pending > 0 {
            items.push(LintItem {
                id: "board:drop-zones".into(),
                kind: "board-pending".into(),
                severity: "warn".into(),
                title: format!("{pending} in Done / File to note"),
                detail: cfg.board_path.clone(),
                path: cfg.board_path.clone(),
                fixable: false,
                action: "Run".into(),
            });
        }
        for lane in &board.lanes {
            for card in &lane.cards {
                if let CardTitleSource::NoteDrifted { note_path } = &card.title_source {
                    items.push(LintItem {
                        id: format!("board:drift:{note_path}"),
                        kind: "board-title-drift".into(),
                        severity: "warn".into(),
                        title: "Board card link drifted from note title".into(),
                        detail: format!("{} -> {}", card.raw, card.title),
                        path: cfg.board_path.clone(),
                        fixable: true,
                        action: "Run".into(),
                    });
                }
            }
        }
    }

    items
}
