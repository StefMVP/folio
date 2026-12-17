use crate::index::VaultIndex;
use crate::vault::wikilink_alias;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CardKind {
    /// Card backed by a wikilink (`[[target]]` or `[[target|alias]]`).
    NoteLink {
        target: String,
        alias: Option<String>,
    },
    /// Plain text card without a note wikilink.
    PlainText,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum CardTitleSource {
    /// Title is read directly from the linked note (`note.title`) and `TODO.md` matches on disk.
    NoteSynced { note_path: String },
    /// Title is read directly from the linked note (`note.title`); `TODO.md` link or alias drifted.
    NoteDrifted { note_path: String },
    /// Card links to a note not found in the vault; title falls back to link text.
    UnresolvedLink,
    /// Plain text card not backed by a note.
    PlainText,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BoardCard {
    pub id: String,
    pub raw: String,
    pub title: String,
    pub target: Option<String>,
    pub checked: bool,
    pub kind: CardKind,
    pub title_source: CardTitleSource,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BoardLane {
    pub name: String,
    pub cards: Vec<BoardCard>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Board {
    pub preamble: String,
    pub lanes: Vec<BoardLane>,
    pub footer: String,
}

pub fn canonical_card_wikilink(note_rel: &str, note_title: &str) -> String {
    let target = note_rel.strip_suffix(".md").unwrap_or(note_rel);
    let safe_alias = wikilink_alias(note_title);
    let alias = if safe_alias.is_empty() {
        target_stem(target)
    } else {
        safe_alias
    };
    format!("[[{target}|{alias}]]")
}

/// If `raw` contains a wikilink resolving to an existing note, normalize its wikilink
/// to the note's canonical path and title while preserving any surrounding card text.
pub fn normalize_card_raw_for_index(raw: &str, idx: &VaultIndex) -> String {
    if let (Some(start), Some(end)) = (raw.find("[["), raw.find("]]"))
        && end > start + 2
    {
        let inner = &raw[start + 2..end];
        let target_raw = inner.split('|').next().unwrap_or(inner).trim();
        let target = target_raw.split('#').next().unwrap_or(target_raw).trim();
        if let Some(note) = idx.resolve_link(target) {
            let canonical = canonical_card_wikilink(&note.path, &note.title);
            return format!("{}{canonical}{}", &raw[..start], &raw[end + 2..]);
        }
    }
    raw.to_string()
}

pub fn parse_board(content: &str) -> Board {
    let mut preamble_lines: Vec<&str> = Vec::new();
    let mut footer_lines: Vec<&str> = Vec::new();
    let mut lanes: Vec<BoardLane> = Vec::new();
    let mut in_footer = false;
    let mut card_seq = 0usize;

    for line in content.lines() {
        if line.trim_start().starts_with("%% kanban:settings") {
            in_footer = true;
        }
        if in_footer {
            footer_lines.push(line);
            continue;
        }
        if let Some(heading) = line.strip_prefix("## ") {
            lanes.push(BoardLane {
                name: heading.trim().to_string(),
                cards: Vec::new(),
            });
            continue;
        }
        if let Some(lane) = lanes.last_mut() {
            let trimmed = line.trim_start();
            if let Some(rest) = trimmed
                .strip_prefix("- [ ] ")
                .or_else(|| trimmed.strip_prefix("- [x] "))
                .or_else(|| trimmed.strip_prefix("- [X] "))
            {
                let checked = !trimmed.starts_with("- [ ] ");
                let raw_trimmed = rest.trim();
                let (title, target, kind, title_source) = parse_card_text(raw_trimmed);
                card_seq += 1;
                lane.cards.push(BoardCard {
                    id: format!("c{card_seq}"),
                    raw: raw_trimmed.to_string(),
                    title,
                    target,
                    checked,
                    kind,
                    title_source,
                });
            }
        } else {
            preamble_lines.push(line);
        }
    }

    Board {
        preamble: preamble_lines.join("\n").trim_end().to_string(),
        lanes,
        footer: footer_lines.join("\n"),
    }
}

fn target_stem(target: &str) -> String {
    let no_ext = target.strip_suffix(".md").unwrap_or(target);
    no_ext.rsplit('/').next().unwrap_or(no_ext).to_string()
}

fn parse_card_text(raw: &str) -> (String, Option<String>, CardKind, CardTitleSource) {
    if let (Some(start), Some(end)) = (raw.find("[["), raw.find("]]"))
        && end > start + 2
    {
        let inner = &raw[start + 2..end];
        let (target_str, alias) = match inner.split_once('|') {
            Some((t, a)) => {
                let a = a.trim();
                (
                    t.trim().to_string(),
                    if a.is_empty() {
                        None
                    } else {
                        Some(a.to_string())
                    },
                )
            }
            None => (inner.trim().to_string(), None),
        };
        // Explicit aliases are kept verbatim (never split on `/`); only bare targets strip folder prefixes.
        let fallback_title = alias
            .clone()
            .unwrap_or_else(|| target_stem(&target_str));
        return (
            fallback_title,
            Some(target_str.clone()),
            CardKind::NoteLink {
                target: target_str,
                alias,
            },
            CardTitleSource::UnresolvedLink,
        );
    }
    (
        raw.to_string(),
        None,
        CardKind::PlainText,
        CardTitleSource::PlainText,
    )
}

pub fn serialize_board(board: &Board) -> String {
    let mut out = String::new();
    if !board.preamble.is_empty() {
        out.push_str(&board.preamble);
        out.push_str("\n\n");
    }
    for (idx, lane) in board.lanes.iter().enumerate() {
        if idx > 0 {
            out.push_str("\n\n");
        }
        out.push_str("## ");
        out.push_str(&lane.name);
        out.push_str("\n\n");
        for card in &lane.cards {
            let box_str = if card.checked { "- [x] " } else { "- [ ] " };
            out.push_str(box_str);
            out.push_str(&card.raw);
            out.push('\n');
        }
    }
    if !board.footer.is_empty() {
        out.push_str("\n\n\n");
        out.push_str(&board.footer);
        out.push('\n');
    }
    out
}

impl Board {
    /// Resolve every linked card against `VaultIndex`.
    /// A linked card's `title` is ALWAYS the target note's canonical `note.title`.
    pub fn resolve_cards(&mut self, idx: &VaultIndex) {
        for lane in &mut self.lanes {
            for card in &mut lane.cards {
                match &card.kind {
                    CardKind::PlainText => {
                        card.title_source = CardTitleSource::PlainText;
                    }
                    CardKind::NoteLink { target, alias } => {
                        let Some(note) = idx.resolve_link(target) else {
                            card.title_source = CardTitleSource::UnresolvedLink;
                            continue;
                        };
                        card.title = note.title.clone();
                        let expected_target = note.path.strip_suffix(".md").unwrap_or(&note.path);
                        let expected_alias = wikilink_alias(&note.title);
                        let target_matches = target
                            .strip_suffix(".md")
                            .unwrap_or(target)
                            .eq_ignore_ascii_case(expected_target);
                        let alias_matches = alias
                            .as_deref()
                            .is_some_and(|a| a == expected_alias);
                        card.title_source = if target_matches && alias_matches {
                            CardTitleSource::NoteSynced {
                                note_path: note.path.clone(),
                            }
                        } else {
                            CardTitleSource::NoteDrifted {
                                note_path: note.path.clone(),
                            }
                        };
                    }
                }
            }
        }
    }

    /// Return the stored display alias for a card pointing to `rel_path`, if any.
    pub fn find_card_alias_for(&self, rel_path: &str) -> Option<String> {
        let rel_no_ext = rel_path.strip_suffix(".md").unwrap_or(rel_path);
        let rel_stem = target_stem(rel_no_ext);
        for lane in &self.lanes {
            for card in &lane.cards {
                if let CardKind::NoteLink { target, alias } = &card.kind {
                    let target_no_ext = target.strip_suffix(".md").unwrap_or(target);
                    if target_no_ext.eq_ignore_ascii_case(rel_no_ext)
                        || target_no_ext.eq_ignore_ascii_case(&rel_stem)
                    {
                        return alias.clone();
                    }
                }
            }
        }
        None
    }

    pub fn prepend_card(&mut self, lane_name: &str, raw: String) -> bool {
        let lane = match self
            .lanes
            .iter_mut()
            .find(|l| l.name.eq_ignore_ascii_case(lane_name))
        {
            Some(l) => l,
            None => {
                self.lanes.push(BoardLane {
                    name: lane_name.to_string(),
                    cards: Vec::new(),
                });
                self.lanes.last_mut().unwrap()
            }
        };
        let (title, target, kind, title_source) = parse_card_text(&raw);
        let id = format!("c-new-{}", lane.cards.len() + 1);
        lane.cards.insert(
            0,
            BoardCard {
                id,
                raw,
                title,
                target,
                checked: false,
                kind,
                title_source,
            },
        );
        true
    }

    pub fn move_card(
        &mut self,
        from_lane: &str,
        card_index: usize,
        to_lane: &str,
        to_index: Option<usize>,
    ) -> Result<(), String> {
        let src = self
            .lanes
            .iter_mut()
            .find(|l| l.name.eq_ignore_ascii_case(from_lane))
            .ok_or_else(|| format!("lane not found: {from_lane}"))?;
        if card_index >= src.cards.len() {
            return Err(format!("card index {card_index} out of range"));
        }
        let card = src.cards.remove(card_index);
        let dst = self
            .lanes
            .iter_mut()
            .find(|l| l.name.eq_ignore_ascii_case(to_lane))
            .ok_or_else(|| format!("lane not found: {to_lane}"))?;
        let pos = to_index.unwrap_or(0).min(dst.cards.len());
        dst.cards.insert(pos, card);
        Ok(())
    }

    pub fn remove_card(&mut self, lane_name: &str, card_index: usize) -> Result<BoardCard, String> {
        let src = self
            .lanes
            .iter_mut()
            .find(|l| l.name.eq_ignore_ascii_case(lane_name))
            .ok_or_else(|| format!("lane not found: {lane_name}"))?;
        if card_index >= src.cards.len() {
            return Err(format!("card index {card_index} out of range"));
        }
        Ok(src.cards.remove(card_index))
    }

    pub fn replace_card_raw(
        &mut self,
        lane_name: &str,
        card_index: usize,
        new_raw: String,
    ) -> Result<(), String> {
        let lane = self
            .lanes
            .iter_mut()
            .find(|l| l.name.eq_ignore_ascii_case(lane_name))
            .ok_or_else(|| format!("lane not found: {lane_name}"))?;
        if card_index >= lane.cards.len() {
            return Err(format!("card index {card_index} out of range"));
        }
        let (title, target, kind, title_source) = parse_card_text(&new_raw);
        let card = &mut lane.cards[card_index];
        card.raw = new_raw;
        card.title = title;
        card.target = target;
        card.kind = kind;
        card.title_source = title_source;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_card_preserves_slashes_in_explicit_alias_and_strips_folder_from_bare_link() {
        let board = parse_board(
            "## Backlog\n\n\
             - [ ] [[Inbox/watch more youtube loficinemavideos|watch more https://www.youtube.com/@lofi.cinema/videos]]\n\
             - [ ] [[Inbox/Review A-B test|Review A/B test]]\n\
             - [ ] [[Inbox/Bare link]]\n\
             - [ ] Plain task\n",
        );
        let cards = &board.lanes[0].cards;
        assert_eq!(
            cards[0].title,
            "watch more https://www.youtube.com/@lofi.cinema/videos"
        );
        assert_eq!(
            cards[0].kind,
            CardKind::NoteLink {
                target: "Inbox/watch more youtube loficinemavideos".into(),
                alias: Some("watch more https://www.youtube.com/@lofi.cinema/videos".into()),
            }
        );
        assert_eq!(cards[1].title, "Review A/B test");
        assert_eq!(cards[2].title, "Bare link");
        assert_eq!(
            cards[2].kind,
            CardKind::NoteLink {
                target: "Inbox/Bare link".into(),
                alias: None,
            }
        );
        assert_eq!(cards[3].title, "Plain task");
        assert_eq!(cards[3].kind, CardKind::PlainText);
        assert_eq!(cards[3].title_source, CardTitleSource::PlainText);
    }
}
