use std::fmt;
use std::path::PathBuf;

use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Agent {
    Claude,
    Codex,
    Cursor,
    Pi,
    OpenCode,
}

impl Agent {
    pub const ALL: [Self; 5] = [
        Self::Codex,
        Self::Claude,
        Self::Cursor,
        Self::Pi,
        Self::OpenCode,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Claude => "Claude",
            Self::Codex => "Codex",
            Self::Cursor => "Cursor",
            Self::Pi => "Pi",
            Self::OpenCode => "OpenCode",
        }
    }

    pub fn binary(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Cursor => "cursor-agent",
            Self::Pi => "pi",
            Self::OpenCode => "opencode",
        }
    }
}

impl fmt::Display for Agent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SessionStatus {
    Active,
    Idle,
    Stale,
    Error,
}

impl SessionStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Idle => "idle",
            Self::Stale => "stale",
            Self::Error => "error",
        }
    }

    pub fn glyph(self) -> &'static str {
        match self {
            Self::Active => "●",
            Self::Idle => "◐",
            Self::Stale => "○",
            Self::Error => "×",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Session {
    pub id: String,
    pub agent: Agent,
    pub project: String,
    pub repository: Option<String>,
    pub branch: Option<String>,
    pub cwd: PathBuf,
    pub title: String,
    pub status: SessionStatus,
    pub last_activity: Timestamp,
    pub transcript: PathBuf,
    pub preview: String,
    pub archived: bool,
    #[serde(skip)]
    pub parse_error: Option<String>,
    #[serde(skip)]
    pub preview_loaded: bool,
}

impl Session {
    pub fn search_text(&self) -> String {
        format!(
            "{} {} {} {} {} {} {}",
            self.agent.label(),
            self.project,
            self.repository.as_deref().unwrap_or_default(),
            self.branch.as_deref().unwrap_or_default(),
            self.cwd.display(),
            self.title,
            self.id
        )
        .to_lowercase()
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Recency {
    #[default]
    Any,
    Day,
    Week,
    Month,
}

impl Recency {
    pub fn label(self) -> &'static str {
        match self {
            Self::Any => "any time",
            Self::Day => "24 hours",
            Self::Week => "7 days",
            Self::Month => "30 days",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Any => Self::Day,
            Self::Day => Self::Week,
            Self::Week => Self::Month,
            Self::Month => Self::Any,
        }
    }

    pub fn previous(self) -> Self {
        match self {
            Self::Any => Self::Month,
            Self::Day => Self::Any,
            Self::Week => Self::Day,
            Self::Month => Self::Week,
        }
    }

    pub fn matches(self, time: Timestamp) -> bool {
        let age = Timestamp::now().duration_since(time);
        match self {
            Self::Any => true,
            Self::Day => age <= SignedDuration::from_hours(24),
            Self::Week => age <= SignedDuration::from_hours(7 * 24),
            Self::Month => age <= SignedDuration::from_hours(30 * 24),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Filters {
    pub project: String,
    pub repository: String,
    pub recency: Recency,
}

impl Filters {
    pub fn is_empty(&self) -> bool {
        self.project.is_empty() && self.repository.is_empty() && self.recency == Recency::Any
    }

    pub fn matches(&self, session: &Session) -> bool {
        let project = self.project.to_lowercase();
        let repository = self.repository.to_lowercase();
        (project.is_empty() || session.project.to_lowercase().contains(&project))
            && (repository.is_empty()
                || session
                    .repository
                    .as_deref()
                    .unwrap_or_default()
                    .to_lowercase()
                    .contains(&repository))
            && self.recency.matches(session.last_activity)
    }
}

#[derive(Clone, Debug)]
pub struct Handoff {
    pub markdown: String,
    pub suggested_name: String,
}

pub fn relative_time(time: Timestamp) -> String {
    let seconds = Timestamp::now().duration_since(time).as_secs();
    let (minutes, hours, days) = (seconds / 60, seconds / 3600, seconds / 86_400);
    if seconds < 60 {
        "now".to_owned()
    } else if minutes < 60 {
        format!("{minutes}m")
    } else if hours < 24 {
        format!("{hours}h")
    } else if days < 30 {
        format!("{days}d")
    } else {
        time.strftime("%Y-%m-%d").to_string()
    }
}

pub fn truncate_width(value: &str, width: usize) -> String {
    use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};
    if value.width() <= width {
        return value.to_owned();
    }
    if width == 0 {
        return String::new();
    }
    let mut result = String::new();
    let mut used = 0;
    for character in value.chars() {
        let cells = character.width().unwrap_or(0);
        if used + cells >= width {
            break;
        }
        result.push(character);
        used += cells;
    }
    result.push('…');
    result
}

pub fn padded(value: &str, width: usize) -> String {
    use unicode_width::UnicodeWidthStr;
    let text = truncate_width(value, width);
    format!("{}{}", text, " ".repeat(width.saturating_sub(text.width())))
}

#[cfg(test)]
mod tests {
    use jiff::{SignedDuration, Timestamp};

    use super::relative_time;

    #[test]
    fn relative_time_buckets_elapsed_time() {
        let ago = |seconds| Timestamp::now() - SignedDuration::from_secs(seconds);
        assert_eq!(relative_time(ago(30)), "now");
        assert_eq!(relative_time(ago(5 * 60 + 30)), "5m");
        assert_eq!(relative_time(ago(3 * 3600 + 59)), "3h");
        assert_eq!(relative_time(ago(2 * 86_400 + 10)), "2d");
        let old = Timestamp::from_second(1_700_000_000).unwrap();
        assert_eq!(relative_time(old), "2023-11-14");
    }
}
