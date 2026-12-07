use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BoardCard {
    pub id: String,
    pub raw: String,
    pub title: String,
    pub target: Option<String>,
    pub checked: bool,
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
                let (title, target) = parse_card_text(rest.trim());
                card_seq += 1;
                lane.cards.push(BoardCard {
                    id: format!("c{card_seq}"),
                    raw: rest.trim().to_string(),
                    title,
                    target,
                    checked,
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

fn parse_card_text(raw: &str) -> (String, Option<String>) {
    if let (Some(start), Some(end)) = (raw.find("[["), raw.find("]]"))
        && end > start + 2 {
            let inner = &raw[start + 2..end];
            let (target, alias) = match inner.split_once('|') {
                Some((t, a)) => (t.trim(), a.trim()),
                None => (inner.trim(), inner.trim()),
            };
            let title = if alias.contains('/') {
                alias.rsplit('/').next().unwrap_or(alias).to_string()
            } else {
                alias.to_string()
            };
            return (title, Some(target.to_string()));
        }
    (raw.to_string(), None)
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
        let (title, target) = parse_card_text(&raw);
        let id = format!("c-new-{}", lane.cards.len() + 1);
        lane.cards.insert(
            0,
            BoardCard {
                id,
                raw,
                title,
                target,
                checked: false,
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
        let (title, target) = parse_card_text(&new_raw);
        let card = &mut lane.cards[card_index];
        card.raw = new_raw;
        card.title = title;
        card.target = target;
        Ok(())
    }
}
