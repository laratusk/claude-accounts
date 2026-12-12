//! What Claude Code itself runs: the statusline wrapper and the StopFailure hook.

use std::env;
use std::io::{self, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};

use crate::paths::paths;
use crate::profile::bridge_transcript;
use crate::store::{account_for_config_dir, accounts, now, read_json, read_project, DEFAULT_SWITCH_AT};
use crate::usage::{over_threshold, write_usage};

fn read_stdin() -> Vec<u8> {
    let mut raw = Vec::new();
    let _ = io::stdin().read_to_end(&mut raw);
    raw
}

fn running_account() -> Option<crate::store::Account> {
    account_for_config_dir(env::var("CLAUDE_CONFIG_DIR").ok().as_deref())
}

/// A request was rejected for the usage limit: the account is marked, and the session is
/// kept so that the launcher can offer to continue it on another account.
pub fn stop_failure() -> Result<(), String> {
    let payload: Value = serde_json::from_slice(&read_stdin()).map_err(|e| e.to_string())?;
    let Some(account) = running_account() else { return Ok(()) };
    if payload.get("error").and_then(Value::as_str) != Some("rate_limit") {
        return Ok(());
    }
    let mut patch = Map::new();
    patch.insert("limited_at".to_string(), Value::from(now()));
    patch.insert(
        "limit_session".to_string(),
        json!({ "session_id": payload.get("session_id"), "transcript_path": payload.get("transcript_path"), "cwd": payload.get("cwd") }),
    );
    write_usage(&account, patch);
    Ok(())
}

fn shell(command: &str) -> Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let mut cmd = Command::new(env::var_os("ComSpec").unwrap_or_else(|| "cmd.exe".into()));
        cmd.args(["/d", "/s", "/c"]).raw_arg(format!("\"{command}\""));
        cmd
    }
    #[cfg(not(windows))]
    {
        let mut cmd = Command::new("sh");
        cmd.arg("-c").arg(command);
        cmd
    }
}

/// The statusline the user had before, given the same input. It gets ten seconds.
fn original_statusline(input: &[u8]) -> String {
    let Some(command) =
        read_json(&paths().statusline).and_then(|j| j.pointer("/statusLine/command").and_then(Value::as_str).map(str::to_string))
    else {
        return String::new();
    };
    let Ok(mut child) = shell(&command).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn() else {
        return String::new();
    };
    let (mut stdin, mut stdout) = (child.stdin.take(), child.stdout.take());
    let input = input.to_vec();
    let writer = thread::spawn(move || {
        if let Some(pipe) = stdin.as_mut() {
            let _ = pipe.write_all(&input);
        }
    });
    let reader = thread::spawn(move || {
        let mut out = Vec::new();
        if let Some(pipe) = stdout.as_mut() {
            let _ = pipe.read_to_end(&mut out);
        }
        out
    });
    let deadline = Instant::now() + Duration::from_secs(10);
    while matches!(child.try_wait(), Ok(None)) {
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }
    let _ = writer.join();
    String::from_utf8_lossy(&reader.join().unwrap_or_default()).trim_end().to_string()
}

pub fn statusline() {
    let raw = read_stdin();
    let payload: Value = serde_json::from_slice(&raw).unwrap_or(Value::Null);
    let account = running_account();

    if let Some(account) = &account {
        // The usage windows, as Claude reports them for the account that is running.
        let mut patch = Map::new();
        for key in ["five_hour", "seven_day"] {
            if let Some(window) = payload.pointer(&format!("/rate_limits/{key}")).filter(|w| w.is_object()) {
                patch.insert(key.to_string(), window.clone());
            }
        }
        if !patch.is_empty() {
            patch.insert("rate_limits_at".to_string(), Value::from(now()));
            write_usage(account, patch);
        }
        if let Some(transcript) = payload.get("transcript_path").and_then(Value::as_str) {
            bridge_transcript(account, Path::new(transcript));
        }
    }

    let mut out = original_statusline(&raw);
    if let Some(account) = &account {
        let cwd = payload
            .pointer("/workspace/current_dir")
            .or_else(|| payload.get("cwd"))
            .and_then(Value::as_str)
            .map(std::path::PathBuf::from)
            .or_else(|| env::current_dir().ok())
            .unwrap_or_default();
        let switch_at = match read_project(&cwd) {
            Ok(Some(project)) => project.switch_at,
            _ => Some(DEFAULT_SWITCH_AT),
        };
        let mut extra = Vec::new();
        if accounts().len() > 1 {
            extra.push(account.name.clone());
        }
        if let Some(hot) = over_threshold(account, switch_at) {
            let level = match hot.peak {
                Some(peak) if !hot.limited => format!("{}%", peak.pct.round()),
                _ => "limit".to_string(),
            };
            extra.push(format!("⚠ {level} - /exit to switch account"));
        }
        if !extra.is_empty() {
            let extra = extra.join(" ");
            out = if out.is_empty() { extra } else { format!("{out} │ {extra}") };
        }
    }
    if !out.is_empty() {
        println!("{out}");
    }
}
