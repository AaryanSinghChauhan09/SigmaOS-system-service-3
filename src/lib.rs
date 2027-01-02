// SPDX-License-Identifier: GPL-3.0-or-later
//! SigmaOS-system-service-3: service journal/log access.
//!
//! Wraps `journalctl` with structured output:
//! - `-o export` KEY=VALUE block parsing → JournalEntry records
//! - query builder: unit, priority range, since/until, grep, boot
//! - boot list parsing (`--list-boots`)
//! - priority → human label mapping (syslog(3))
//!
//! Env: SIGMAOS_JOURNALCTL (default "journalctl").

#![forbid(unsafe_code)]
use std::collections::BTreeMap;
use std::process::Command;

fn journalctl() -> String {
    std::env::var("SIGMAOS_JOURNALCTL").unwrap_or_else(|_| "journalctl".into())
}

fn run(args: &[&str]) -> Option<String> {
    let out = Command::new(journalctl()).args(args).output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).to_string())
}

/// Syslog priority levels (journal PRIORITY= field).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Priority {
    Emergency = 0,
    Alert = 1,
    Critical = 2,
    Error = 3,
    Warning = 4,
    Notice = 5,
    Info = 6,
    Debug = 7,
}

impl Priority {
    pub fn from_u8(v: u8) -> Option<Self> {
        Some(match v {
            0 => Self::Emergency,
            1 => Self::Alert,
            2 => Self::Critical,
            3 => Self::Error,
            4 => Self::Warning,
            5 => Self::Notice,
            6 => Self::Info,
            7 => Self::Debug,
            _ => return None,
        })
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Emergency => "EMERG",
            Self::Alert => "ALERT",
            Self::Critical => "CRIT",
            Self::Error => "ERR",
            Self::Warning => "WARNING",
            Self::Notice => "NOTICE",
            Self::Info => "INFO",
            Self::Debug => "DEBUG",
        }
    }
    /// Minimum severity for filtering (lower number = more severe).
    pub fn at_least(self, min: Self) -> bool {
        self <= min
    }
}

/// A parsed journal entry (export format).
#[derive(Debug, Clone, Default)]
pub struct JournalEntry {
    /// All exported fields.
    pub fields: BTreeMap<String, String>,
}

impl JournalEntry {
    pub fn get(&self, key: &str) -> Option<&str> {
        self.fields.get(key).map(String::as_str)
    }
    /// MESSAGE field (may be multiline-escaped in export).
    pub fn message(&self) -> &str {
        self.get("MESSAGE").unwrap_or("")
    }
    /// PRIORITY as enum.
    pub fn priority(&self) -> Option<Priority> {
        self.get("PRIORITY")?
            .parse()
            .ok()
            .and_then(Priority::from_u8)
    }
    /// _SYSTEMD_UNIT or SYSLOG_IDENTIFIER.
    pub fn unit(&self) -> &str {
        self.get("_SYSTEMD_UNIT")
            .or_else(|| self.get("SYSLOG_IDENTIFIER"))
            .unwrap_or("")
    }
    /// __REALTIME_TIMESTAMP (µs since epoch).
    pub fn timestamp_us(&self) -> Option<u64> {
        self.get("__REALTIME_TIMESTAMP")?.parse().ok()
    }
    /// True if entry is from a systemd unit.
    pub fn is_unit(&self) -> bool {
        self.get("_SYSTEMD_UNIT").is_some()
    }
}

/// Parse journalctl `-o export` output: entries separated by blank
/// lines, fields as `KEY=value` (values may contain \n escapes).
pub fn parse_export(text: &str) -> Vec<JournalEntry> {
    let mut entries = Vec::new();
    let mut cur = JournalEntry::default();
    let mut has_fields = false;
    for line in text.lines() {
        if line.is_empty() {
            if has_fields {
                entries.push(std::mem::take(&mut cur));
                has_fields = false;
            }
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            // Export escapes newlines as \n literal.
            cur.fields.insert(k.to_string(), v.replace("\\n", "\n"));
            has_fields = true;
        }
    }
    if has_fields {
        entries.push(cur);
    }
    entries
}

/// A journal query spec.
#[derive(Debug, Clone, Default)]
pub struct Query {
    /// -u UNIT (repeatable → stored once; journalctl accepts multiple).
    pub units: Vec<String>,
    /// Max priority (only show <= this severity number).
    pub max_priority: Option<u8>,
    /// Grep pattern (journalctl PATTERN positional arg).
    pub grep: Option<String>,
    /// --since value.
    pub since: Option<String>,
    /// --until value.
    pub until: Option<String>,
    /// -b boot index/id.
    pub boot: Option<String>,
    /// -n lines.
    pub lines: Option<u32>,
    /// Extra raw args appended verbatim.
    pub extra: Vec<String>,
}

impl Query {
    /// Build journalctl argv.
    pub fn argv(&self) -> Vec<String> {
        let mut a = vec![journalctl(), "-o".into(), "export".into()];
        for u in &self.units {
            a.push("-u".into());
            a.push(u.clone());
        }
        if let Some(p) = self.max_priority {
            a.push("-p".into());
            a.push(format!("0..{p}"));
        }
        if let Some(s) = &self.since {
            a.push("--since".into());
            a.push(s.clone());
        }
        if let Some(u) = &self.until {
            a.push("--until".into());
            a.push(u.clone());
        }
        if let Some(b) = &self.boot {
            a.push("-b".into());
            a.push(b.clone());
        }
        if let Some(n) = self.lines {
            a.push("-n".into());
            a.push(n.to_string());
        }
        if let Some(g) = &self.grep {
            a.push(g.clone());
        }
        a.extend(self.extra.iter().cloned());
        a
    }

    /// Execute and parse.
    pub fn run(&self) -> Option<Vec<JournalEntry>> {
        let argv = self.argv();
        let args: Vec<&str> = argv[1..].iter().map(String::as_str).collect();
        run(&args).map(|t| parse_export(&t))
    }
}

/// A boot record from `journalctl --list-boots`.
#[derive(Debug, Clone)]
pub struct Boot {
    /// Index (0 = current).
    pub index: i64,
    /// Boot ID.
    pub id: String,
    /// First entry timestamp (raw string).
    pub first: String,
    /// Last entry timestamp.
    pub last: String,
}

/// Parse `--list-boots` output: `IDX BOOTID FIRST LAST`.
pub fn parse_boots(text: &str) -> Vec<Boot> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with(' ') && line.contains("BOOT ID") {
            continue;
        }
        let mut it = line.split_whitespace();
        let (Some(idx), Some(id)) = (it.next(), it.next()) else {
            continue;
        };
        let Ok(index) = idx.parse() else { continue };
        // FIRST/LAST are `Dow YYYY-MM-DD HH:MM:SS TZ` = 4 tokens each.
        let rest: Vec<&str> = it.collect();
        if rest.len() < 8 {
            continue;
        }
        let first = rest[..4].join(" ");
        let last = rest[4..8].join(" ");
        out.push(Boot {
            index,
            id: id.to_string(),
            first,
            last,
        });
    }
    out
}

/// List boots live.
pub fn list_boots() -> Vec<Boot> {
    run(&["--list-boots", "--no-pager"])
        .map(|t| parse_boots(&t))
        .unwrap_or_default()
}

/// Filter entries by minimum priority severity client-side too
/// (journalctl -p already filters; this is belt & suspenders for
/// entries lacking PRIORITY).
pub fn filter_priority(entries: &[JournalEntry], max: Priority) -> Vec<JournalEntry> {
    entries
        .iter()
        .filter(|e| match e.priority() {
            Some(p) => p <= max,
            None => true, // keep unknowns
        })
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_export_entries() {
        let text =
            "__CURSOR=s=abc\nMESSAGE=hello world\nPRIORITY=6\n_SYSTEMD_UNIT=dbus.service\n\n\
                    __CURSOR=s=def\nMESSAGE=line2\nPRIORITY=3\n\n";
        let entries = parse_export(text);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].message(), "hello world");
        assert_eq!(entries[0].priority(), Some(Priority::Info));
        assert_eq!(entries[0].unit(), "dbus.service");
        assert_eq!(entries[1].priority(), Some(Priority::Error));
    }

    #[test]
    fn export_escapes() {
        let text = "MESSAGE=line1\\nline2\nPRIORITY=6\n\n";
        let e = parse_export(text);
        assert_eq!(e[0].message(), "line1\nline2");
    }

    #[test]
    fn query_argv() {
        let q = Query {
            units: vec!["dbus.service".into()],
            max_priority: Some(4),
            lines: Some(50),
            grep: Some("activat".into()),
            ..Default::default()
        };
        let argv = q.argv();
        assert!(argv.contains(&"-u".to_string()));
        assert!(argv.contains(&"dbus.service".to_string()));
        assert!(argv.contains(&"-p".to_string()));
        assert!(argv.contains(&"0..4".to_string()));
        assert!(argv.contains(&"-n".to_string()));
        assert!(argv.contains(&"50".to_string()));
        assert!(argv.contains(&"activat".to_string()));
        assert!(argv.contains(&"export".to_string()));
    }

    #[test]
    fn parse_boots_list() {
        let text = " 0 560e42a313744a65944c676edc9e7e5a Thu 2026-10-15 21:28:12 IST Mon 2026-12-07 23:14:53 IST\n\
                     -1 11d2fa19153d4912bbe9d2d351655627 Thu 2026-10-15 21:28:12 IST Mon 2026-12-07 21:47:31 IST\n";
        let boots = parse_boots(text);
        assert_eq!(boots.len(), 2);
        assert_eq!(boots[0].index, 0);
        assert_eq!(boots[0].id, "560e42a313744a65944c676edc9e7e5a");
        assert_eq!(boots[1].index, -1);
    }

    #[test]
    fn priority_ordering() {
        assert!(Priority::Emergency < Priority::Error);
        assert!(Priority::Error <= Priority::Warning);
        assert!(Priority::Debug > Priority::Info);
    }

    #[test]
    fn filter_priority_client() {
        let entries = parse_export(
            "PRIORITY=3\nMESSAGE=e\n\nPRIORITY=7\nMESSAGE=d\n\nPRIORITY=6\nMESSAGE=i\n\n",
        );
        let filtered = filter_priority(&entries, Priority::Warning);
        // Only PRIORITY=3 (Error) is <= Warning(4); Info(6)/Debug(7) drop.
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].priority(), Some(Priority::Error));
    }
}
