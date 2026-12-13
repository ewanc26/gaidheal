//! Occasional, non-intrusive support hint for interactive terminal sessions.
//!
//! Rules:
//! - The first run only records when the tool was first used; nothing is shown.
//! - Nothing is shown until 14 days after that first use.
//! - At most one hint every 180 days.
//! - Hints go to stderr and only when stdout and stderr are both terminals.
//! - Set `GAIDHEAL_NO_SUPPORT_NOTICE=1` to opt out. State is local; nothing is sent.

use std::fs;
use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const FIRST_RUN_DELAY_S: i64 = 14 * 24 * 60 * 60;
const REPEAT_INTERVAL_S: i64 = 180 * 24 * 60 * 60;
const OPT_OUT_ENV: &str = "GAIDHEAL_NO_SUPPORT_NOTICE";

const SUPPORT_TEXT: &str = "Enjoying Gàidheal? Support its development: \
https://ko-fi.com/ewancroft · https://github.com/sponsors/ewanc26 \
(set GAIDHEAL_NO_SUPPORT_NOTICE=1 to hide this hint)";

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct NoticeState {
    pub first_seen: Option<i64>,
    pub last_shown: Option<i64>,
    pub opted_out: bool,
}

impl NoticeState {
    /// Parses `key=value` lines. Unknown or malformed lines are ignored.
    pub fn parse(text: &str) -> Self {
        let mut state = NoticeState::default();
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            match key {
                "first_seen" => state.first_seen = value.parse().ok(),
                "last_shown" => state.last_shown = value.parse().ok(),
                "opted_out" => state.opted_out = value == "1",
                _ => {}
            }
        }
        state
    }

    pub fn serialize(&self) -> String {
        let mut out = String::new();
        if let Some(t) = self.first_seen {
            out.push_str(&format!("first_seen={t}\n"));
        }
        if let Some(t) = self.last_shown {
            out.push_str(&format!("last_shown={t}\n"));
        }
        if self.opted_out {
            out.push_str("opted_out=1\n");
        }
        out
    }

    /// Whether a hint should be shown at time `now` (Unix seconds).
    pub fn is_due(&self, now: i64) -> bool {
        if self.opted_out {
            return false;
        }
        let Some(first) = self.first_seen else {
            return false;
        };
        if now - first < FIRST_RUN_DELAY_S {
            return false;
        }
        match self.last_shown {
            Some(last) => now - last >= REPEAT_INTERVAL_S,
            None => true,
        }
    }
}

/// `$HOME/.ewanc26/gaidheal/support-notice`, or `None` when HOME is unset.
pub fn default_state_path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(
        PathBuf::from(home)
            .join(".ewanc26")
            .join("gaidheal")
            .join("support-notice"),
    )
}

/// Shows the hint if it is due. Returns true when it was printed.
/// Writes state only when it changes. Never fails the caller.
pub fn maybe_show_with(out: &mut impl Write, interactive: bool, path: &Path, now: i64) -> bool {
    if !interactive {
        return false;
    }
    let mut state = fs::read_to_string(path)
        .map(|text| NoticeState::parse(&text))
        .unwrap_or_default();

    if state.first_seen.is_none() {
        state.first_seen = Some(now);
        save(path, &state);
        return false;
    }
    if !state.is_due(now) {
        return false;
    }

    let _ = writeln!(out, "{SUPPORT_TEXT}");
    state.last_shown = Some(now);
    save(path, &state);
    true
}

/// Entry point for the CLI: checks the opt-out variable and terminal state, then
/// shows the hint on stderr if it is due.
pub fn maybe_show_support_hint() {
    if std::env::var_os(OPT_OUT_ENV).is_some_and(|v| !v.is_empty()) {
        return;
    }
    let Some(path) = default_state_path() else {
        return;
    };
    let interactive = io::stdout().is_terminal() && io::stderr().is_terminal();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let mut err = io::stderr();
    maybe_show_with(&mut err, interactive, &path, now);
}

fn save(path: &Path, state: &NoticeState) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::write(path, state.serialize());
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: i64 = 24 * 60 * 60;

    fn temp_path(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("gaidheal-support-{}-{}", name, std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir.join("support-notice")
    }

    #[test]
    fn due_rules() {
        assert!(!NoticeState::default().is_due(1000 * DAY));
        let s = NoticeState {
            first_seen: Some(0),
            ..Default::default()
        };
        assert!(!s.is_due(13 * DAY));
        assert!(s.is_due(14 * DAY));
        let shown = NoticeState {
            first_seen: Some(0),
            last_shown: Some(20 * DAY),
            opted_out: false,
        };
        assert!(!shown.is_due(199 * DAY));
        assert!(shown.is_due(200 * DAY));
        let out = NoticeState {
            first_seen: Some(0),
            opted_out: true,
            ..Default::default()
        };
        assert!(!out.is_due(1000 * DAY));
    }

    #[test]
    fn state_round_trips_and_tolerates_junk() {
        let s = NoticeState {
            first_seen: Some(5),
            last_shown: Some(9),
            opted_out: true,
        };
        assert_eq!(NoticeState::parse(&s.serialize()), s);
        let junk = NoticeState::parse("garbage\nfirst_seen=abc\nlast_shown=7x\n");
        assert_eq!(junk, NoticeState::default());
    }

    #[test]
    fn not_interactive_never_shows_or_writes() {
        let path = temp_path("noninteractive");
        let mut out = Vec::new();
        assert!(!maybe_show_with(&mut out, false, &path, 100 * DAY));
        assert!(out.is_empty());
        assert!(!path.exists());
    }

    #[test]
    fn first_run_records_then_shows_once_due() {
        let path = temp_path("flow");
        let mut out = Vec::new();
        assert!(!maybe_show_with(&mut out, true, &path, 0));
        assert!(path.exists());
        assert!(out.is_empty());

        assert!(maybe_show_with(&mut out, true, &path, 14 * DAY));
        assert!(String::from_utf8_lossy(&out).contains("ko-fi.com/ewancroft"));

        let mut again = Vec::new();
        assert!(!maybe_show_with(&mut again, true, &path, 100 * DAY));
        assert!(again.is_empty());
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }
}
