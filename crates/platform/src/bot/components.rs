//! A card as Discord's message components (v2): an orange-edged box, the text with the cover beside it, the buttons under.

use super::cards::Card;
use serde_json::{Value, json};

/// Spotifry's orange (Ember, the app's default accent) down the card's left edge.
const CARD_ACCENT: u32 = 0xFF8A3D;
const IS_COMPONENTS_V2: u32 = 1 << 15;

fn button_emoji(id: &str) -> Option<&'static str> {
    Some(match id {
        "mb:pause" => "⏸️",
        "mb:play" => "▶️",
        "mb:skip" => "⏭️",
        "mb:queue" => "📜",
        "mb:leave" => "⏹️",
        _ => return None,
    })
}

/// The body for a create or edit request. Nothing the bot sends pings anyone: a song called "@everyone" stays text.
pub fn message_json(card: &Card) -> Value {
    // the small grey headings, in Discord's subtext
    let text = card
        .lines
        .iter()
        .map(|l| match l.as_str() {
            "NOW PLAYING" | "PAUSED" | "Up next" => format!("-# {l}"),
            _ => l.clone(),
        })
        .collect::<Vec<_>>()
        .join("\n");
    let text = json!({"type": 10, "content": text});
    let mut parts = vec![match &card.thumbnail {
        Some(url) => json!({
            "type": 9,
            "components": [text],
            "accessory": {"type": 11, "media": {"url": url}},
        }),
        None => text,
    }];
    if !card.buttons.is_empty() {
        let buttons: Vec<Value> = card
            .buttons
            .iter()
            .map(|b| {
                let mut v = json!({
                    "type": 2,
                    "style": if b.danger { 4 } else { 2 },
                    "label": b.label,
                    "custom_id": b.id,
                    "disabled": b.disabled,
                });
                if let Some(e) = button_emoji(&b.id) {
                    v["emoji"] = json!({"name": e});
                }
                v
            })
            .collect();
        parts.push(json!({"type": 1, "components": buttons}));
    }
    json!({
        "flags": IS_COMPONENTS_V2,
        "allowed_mentions": {"parse": []},
        "components": [{"type": 17, "accent_color": CARD_ACCENT, "components": parts}],
    })
}
