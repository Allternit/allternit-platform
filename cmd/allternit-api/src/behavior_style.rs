//! Behavior style: four three-stop controls (warmth, enthusiasm, headers and
//! lists, emoji) plus free-text instructions.
//!
//! - The user's own style (Gizzi, the default assistant) lives in
//!   `runtime_settings` under key `behavior_style` (JSON, no migration) and
//!   rides on `GET|PUT /api/v1/agent-preferences` as `style`.
//! - A bot's style lives in the front matter of its `SOUL.md` (a `style:`
//!   map); `GET|PUT /api/v1/agents/:id/behavior` reads and writes it and keeps
//!   the SOUL body intact. SOUL files without front matter still load.
//! - System prompt: `default` (or unset) adds nothing; each other stop adds
//!   exactly one short line; instructions are appended verbatim inside a
//!   delimited block. A bot's set fields override the user's; unset fields
//!   inherit. The gizzi-code twin is `runtime/bots/behavior-style.ts` — keep
//!   the lines identical.

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

/// runtime_settings key holding the user's style JSON.
pub const USER_STYLE_KEY: &str = "behavior_style";
/// Longest stored instructions text, in characters.
pub const INSTRUCTIONS_MAX: usize = 4000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Stop {
    Less,
    Default,
    More,
}

impl Stop {
    pub fn parse(s: &str) -> Option<Stop> {
        match s.trim() {
            "less" => Some(Stop::Less),
            "default" => Some(Stop::Default),
            "more" => Some(Stop::More),
            _ => None,
        }
    }
    fn as_str(self) -> &'static str {
        match self {
            Stop::Less => "less",
            Stop::Default => "default",
            Stop::More => "more",
        }
    }
}

/// A style where every field is optional: unset = inherit (bots) or
/// default (the user).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BehaviorStyle {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warmth: Option<Stop>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enthusiasm: Option<Stop>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub headers: Option<Stop>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub emoji: Option<Stop>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instructions: Option<String>,
}

/// Fully resolved style, as GET returns it (every stop present).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ResolvedStyle {
    pub warmth: Stop,
    pub enthusiasm: Stop,
    pub headers: Stop,
    pub emoji: Stop,
    pub instructions: String,
}

impl BehaviorStyle {
    /// `self` (the bot) wins where set; unset fields come from `base` (the user).
    pub fn over(&self, base: &BehaviorStyle) -> BehaviorStyle {
        BehaviorStyle {
            warmth: self.warmth.or(base.warmth),
            enthusiasm: self.enthusiasm.or(base.enthusiasm),
            headers: self.headers.or(base.headers),
            emoji: self.emoji.or(base.emoji),
            instructions: match self.instructions.as_deref().map(str::trim) {
                Some(t) if !t.is_empty() => self.instructions.clone(),
                _ => base.instructions.clone(),
            },
        }
    }

    pub fn resolved(&self) -> ResolvedStyle {
        ResolvedStyle {
            warmth: self.warmth.unwrap_or(Stop::Default),
            enthusiasm: self.enthusiasm.unwrap_or(Stop::Default),
            headers: self.headers.unwrap_or(Stop::Default),
            emoji: self.emoji.unwrap_or(Stop::Default),
            instructions: self.instructions.clone().unwrap_or_default(),
        }
    }

    /// PUT semantics: a field present in `patch` replaces ours ("" clears
    /// instructions); absent keeps ours. `default` is stored as-is so a bot
    /// can pin "default" over a user's non-default stop.
    pub fn apply(&self, patch: &BehaviorStyle) -> BehaviorStyle {
        BehaviorStyle {
            warmth: patch.warmth.or(self.warmth),
            enthusiasm: patch.enthusiasm.or(self.enthusiasm),
            headers: patch.headers.or(self.headers),
            emoji: patch.emoji.or(self.emoji),
            instructions: match &patch.instructions {
                Some(t) if t.trim().is_empty() => None,
                Some(t) => Some(t.clone()),
                None => self.instructions.clone(),
            },
        }
    }

    pub fn is_empty(&self) -> bool {
        *self == BehaviorStyle::default()
    }
}

/// The one line a non-default stop adds; None for `default`.
pub fn stop_line(field: &str, stop: Stop) -> Option<&'static str> {
    Some(match (field, stop) {
        (_, Stop::Default) => return None,
        ("warmth", Stop::More) => "Be warm and personable.",
        ("warmth", Stop::Less) => "Keep a neutral, matter-of-fact tone.",
        ("enthusiasm", Stop::More) => "Be upbeat and show enthusiasm.",
        ("enthusiasm", Stop::Less) => "Stay calm and low-key; skip exclamation marks.",
        ("headers", Stop::More) => "Use headers and lists to structure answers.",
        ("headers", Stop::Less) => "Write in plain paragraphs; avoid headers and lists.",
        ("emoji", Stop::More) => "Use emoji where they fit.",
        ("emoji", Stop::Less) => "Do not use emoji.",
        _ => return None,
    })
}

/// The system-prompt layer for a style, or None when it adds nothing.
pub fn style_block(style: &BehaviorStyle) -> Option<String> {
    let mut out: Vec<String> = Vec::new();
    for (field, stop) in [
        ("warmth", style.warmth),
        ("enthusiasm", style.enthusiasm),
        ("headers", style.headers),
        ("emoji", style.emoji),
    ] {
        if let Some(line) = stop.and_then(|s| stop_line(field, s)) {
            out.push(line.to_string());
        }
    }
    if let Some(text) = style.instructions.as_deref().filter(|t| !t.trim().is_empty()) {
        out.push(format!("<behavior_instructions>\n{}\n</behavior_instructions>", text));
    }
    (!out.is_empty()).then(|| out.join("\n"))
}

// ─── SOUL.md front matter ────────────────────────────────────────────────────

/// Split `---\n<yaml>\n---\n<body>`; returns (front matter yaml, body). A
/// file without front matter returns (None, whole text).
pub fn split_front_matter(text: &str) -> (Option<&str>, &str) {
    let rest = match text.strip_prefix("---\n").or_else(|| text.strip_prefix("---\r\n")) {
        Some(r) => r,
        None => return (None, text),
    };
    let mut offset = 0;
    for line in rest.split_inclusive('\n') {
        if line.trim_end() == "---" {
            let body = &rest[offset + line.len()..];
            return (Some(&rest[..offset]), body.strip_prefix('\n').unwrap_or(body));
        }
        offset += line.len();
    }
    (None, text)
}

/// The bot style from a SOUL.md (empty when absent or unreadable).
pub fn soul_style(soul: &str) -> BehaviorStyle {
    let (fm, _) = split_front_matter(soul);
    let Some(fm) = fm else { return BehaviorStyle::default() };
    let Ok(doc) = serde_yaml::from_str::<serde_yaml::Value>(fm) else {
        return BehaviorStyle::default();
    };
    let Some(map) = doc.get("style") else { return BehaviorStyle::default() };
    let stop = |k: &str| map.get(k).and_then(|v| v.as_str()).and_then(Stop::parse);
    BehaviorStyle {
        warmth: stop("warmth"),
        enthusiasm: stop("enthusiasm"),
        headers: stop("headers"),
        emoji: stop("emoji"),
        instructions: map
            .get("instructions")
            .and_then(|v| v.as_str())
            .filter(|t| !t.trim().is_empty())
            .map(str::to_string),
    }
}

/// The SOUL body (front matter removed) for prompt injection.
pub fn soul_body(soul: &str) -> &str {
    split_front_matter(soul).1
}

/// Rewrite a SOUL.md with `style` in its front matter. Other front-matter
/// keys and the body are kept; an empty style drops the `style:` key (and the
/// front matter when nothing else is left).
pub fn write_soul_style(soul: &str, style: &BehaviorStyle) -> String {
    let (fm, body) = split_front_matter(soul);
    let mut map = fm
        .and_then(|f| serde_yaml::from_str::<serde_yaml::Mapping>(f).ok())
        .unwrap_or_default();
    let key = serde_yaml::Value::String("style".into());
    if style.is_empty() {
        map.remove(&key);
    } else {
        let mut s = serde_yaml::Mapping::new();
        for (k, v) in [
            ("warmth", style.warmth),
            ("enthusiasm", style.enthusiasm),
            ("headers", style.headers),
            ("emoji", style.emoji),
        ] {
            if let Some(v) = v {
                s.insert(k.into(), v.as_str().into());
            }
        }
        if let Some(t) = &style.instructions {
            s.insert("instructions".into(), t.clone().into());
        }
        map.insert(key, serde_yaml::Value::Mapping(s));
    }
    if map.is_empty() {
        return body.to_string();
    }
    let yaml = serde_yaml::to_string(&map).unwrap_or_default();
    let yaml = yaml.strip_prefix("---\n").unwrap_or(&yaml);
    format!("---\n{}---\n\n{}", yaml, body)
}

// ─── The user's style (runtime_settings) ────────────────────────────────────

pub fn load_user_style(conn: &Connection, user_id: &str) -> BehaviorStyle {
    conn.query_row(
        "SELECT value FROM runtime_settings WHERE user_id = ?1 AND key = ?2",
        params![user_id, USER_STYLE_KEY],
        |r| r.get::<_, String>(0),
    )
    .optional()
    .ok()
    .flatten()
    .and_then(|v| serde_json::from_str(&v).ok())
    .unwrap_or_default()
}

pub fn save_user_style(conn: &Connection, user_id: &str, style: &BehaviorStyle) -> rusqlite::Result<()> {
    let value = serde_json::to_string(style).unwrap_or_else(|_| "{}".into());
    conn.execute(
        "INSERT INTO runtime_settings (user_id, key, value, updated_at) VALUES (?1, ?2, ?3, CURRENT_TIMESTAMP) \
         ON CONFLICT(user_id, key) DO UPDATE SET value = excluded.value, updated_at = CURRENT_TIMESTAMP",
        params![user_id, USER_STYLE_KEY, value],
    )?;
    Ok(())
}

/// Validation for a PUT patch: Err(field) when instructions are too long.
pub fn validate(patch: &BehaviorStyle) -> Result<(), &'static str> {
    match &patch.instructions {
        Some(t) if t.chars().count() > INSTRUCTIONS_MAX => Err("instructions"),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_adds_nothing() {
        assert_eq!(style_block(&BehaviorStyle::default()), None);
        let all_default = BehaviorStyle {
            warmth: Some(Stop::Default),
            enthusiasm: Some(Stop::Default),
            headers: Some(Stop::Default),
            emoji: Some(Stop::Default),
            instructions: Some("   ".into()),
        };
        assert_eq!(style_block(&all_default), None);
    }

    #[test]
    fn each_stop_adds_exactly_one_line() {
        for field in ["warmth", "enthusiasm", "headers", "emoji"] {
            for stop in [Stop::Less, Stop::More] {
                let mut s = BehaviorStyle::default();
                match field {
                    "warmth" => s.warmth = Some(stop),
                    "enthusiasm" => s.enthusiasm = Some(stop),
                    "headers" => s.headers = Some(stop),
                    _ => s.emoji = Some(stop),
                }
                let block = style_block(&s).unwrap();
                assert_eq!(block.lines().count(), 1, "{field} {stop:?}");
                assert_eq!(block, stop_line(field, stop).unwrap());
            }
        }
        let w = BehaviorStyle { warmth: Some(Stop::More), ..Default::default() };
        assert_eq!(style_block(&w).unwrap(), "Be warm and personable.");
    }

    #[test]
    fn instructions_are_verbatim_in_a_block() {
        let s = BehaviorStyle { instructions: Some("Sign off as *Ada*.\nNo jargon.".into()), ..Default::default() };
        assert_eq!(
            style_block(&s).unwrap(),
            "<behavior_instructions>\nSign off as *Ada*.\nNo jargon.\n</behavior_instructions>"
        );
    }

    #[test]
    fn bot_inherits_unset_fields() {
        let user = BehaviorStyle {
            warmth: Some(Stop::More),
            emoji: Some(Stop::Less),
            instructions: Some("user text".into()),
            ..Default::default()
        };
        let bot = BehaviorStyle { emoji: Some(Stop::More), headers: Some(Stop::Default), ..Default::default() };
        let eff = bot.over(&user);
        assert_eq!(eff.warmth, Some(Stop::More));
        assert_eq!(eff.emoji, Some(Stop::More));
        assert_eq!(eff.headers, Some(Stop::Default));
        assert_eq!(eff.enthusiasm, None);
        assert_eq!(eff.instructions.as_deref(), Some("user text"));
        let bot2 = BehaviorStyle { instructions: Some("bot text".into()), ..Default::default() };
        assert_eq!(bot2.over(&user).instructions.as_deref(), Some("bot text"));
    }

    #[test]
    fn soul_without_front_matter_still_loads() {
        let soul = "# SOUL — ada\n\nBe kind.\n";
        assert_eq!(soul_style(soul), BehaviorStyle::default());
        assert_eq!(soul_body(soul), soul);
    }

    #[test]
    fn soul_front_matter_round_trip_keeps_body() {
        let soul = "# SOUL — ada\n\n---\nnot front matter\n";
        let style = BehaviorStyle {
            warmth: Some(Stop::Less),
            instructions: Some("Line one\nLine \"two\"".into()),
            ..Default::default()
        };
        let written = write_soul_style(soul, &style);
        assert!(written.starts_with("---\n"));
        assert_eq!(soul_body(&written), soul);
        assert_eq!(soul_style(&written), style);
        // Clearing drops the front matter again.
        assert_eq!(write_soul_style(&written, &BehaviorStyle::default()), soul);
    }

    #[test]
    fn hand_written_block_scalar_parses() {
        let soul = "---\nstyle:\n  emoji: more\n  instructions: |\n    Be brief.\n---\nBody\n";
        let s = soul_style(soul);
        assert_eq!(s.emoji, Some(Stop::More));
        assert_eq!(s.instructions.as_deref(), Some("Be brief.\n"));
        assert_eq!(soul_body(soul), "Body\n");
    }
}
