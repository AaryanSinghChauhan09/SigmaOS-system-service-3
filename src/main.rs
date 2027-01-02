#![forbid(unsafe_code)]

// SPDX-License-Identifier: GPL-3.0-or-later
//! sigmaos-system-service-3 — service journal query tool.

use std::process::ExitCode;
use system_service_3 as lib;

fn usage() -> ! {
    eprintln!("usage: sigmaos-system-service-3 <cmd> [args]");
    eprintln!("  logs <unit> [-n N] [--priority P] [--since S] [--until U] [--grep PAT]");
    eprintln!("  boots                   list journal boots");
    eprintln!("  errors [unit] [-n N]    show err-and-above priority entries");
    std::process::exit(2);
}

fn parse_priority(s: &str) -> Option<u8> {
    // Accept number, name, or journalctl range like "err" / "warning".
    match s.to_ascii_lowercase().as_str() {
        "emerg" | "emergency" | "0" => Some(0),
        "alert" | "1" => Some(1),
        "crit" | "critical" | "2" => Some(2),
        "err" | "error" | "3" => Some(3),
        "warning" | "warn" | "4" => Some(4),
        "notice" | "5" => Some(5),
        "info" | "6" => Some(6),
        "debug" | "7" => Some(7),
        _ => s.parse().ok(),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 2 {
        usage();
    }
    match args[1].as_str() {
        "boots" => {
            for b in lib::list_boots() {
                println!("{:>3} {}  {} .. {}", b.index, b.id, b.first, b.last);
            }
            ExitCode::SUCCESS
        }
        "logs" | "errors" => {
            let mut q = lib::Query::default();
            let mut it = args[2..].iter().peekable();
            // First positional = unit (unless it's a flag).
            if let Some(first) = it.peek() {
                if !first.starts_with('-') {
                    q.units.push((*first).clone());
                    it.next();
                }
            }
            while let Some(a) = it.next() {
                match a.as_str() {
                    "-n" | "--lines" => {
                        if let Some(v) = it.next().and_then(|v| v.parse().ok()) {
                            q.lines = Some(v);
                        }
                    }
                    "--priority" | "-p" => {
                        if let Some(v) = it.next().and_then(|v| parse_priority(v)) {
                            q.max_priority = Some(v);
                        }
                    }
                    "--since" => {
                        if let Some(v) = it.next() {
                            q.since = Some(v.clone());
                        }
                    }
                    "--until" => {
                        if let Some(v) = it.next() {
                            q.until = Some(v.clone());
                        }
                    }
                    "--grep" => {
                        if let Some(v) = it.next() {
                            q.grep = Some(v.clone());
                        }
                    }
                    "-b" | "--boot" => {
                        if let Some(v) = it.next() {
                            q.boot = Some(v.clone());
                        }
                    }
                    other => {
                        eprintln!("warning: ignoring unknown arg {other}");
                    }
                }
            }
            if args[1] == "errors" && q.max_priority.is_none() {
                q.max_priority = Some(3); // err and above
            }
            if q.lines.is_none() {
                q.lines = Some(50);
            }
            match q.run() {
                Some(entries) => {
                    for e in entries {
                        let prio = e
                            .priority()
                            .map(|p| p.label().to_string())
                            .unwrap_or_else(|| "-".into());
                        let ts = e
                            .timestamp_us()
                            .map(|t| format!("{}.{:06}", t / 1_000_000, t % 1_000_000))
                            .unwrap_or_default();
                        println!(
                            "[{ts}] {prio:<7} {}",
                            e.message().lines().next().unwrap_or("")
                        );
                    }
                    ExitCode::SUCCESS
                }
                None => {
                    eprintln!("error: journalctl query failed");
                    ExitCode::FAILURE
                }
            }
        }
        _ => usage(),
    }
}
