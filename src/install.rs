//! install / uninstall: the binary in its place, the shell functions and the PATH entry, the
//! "claude" for programs, and the two entries in Claude's settings.json.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

use crate::paths::{paths, realish, same_path, tilde, BINARY};
use crate::store::{io_err, pretty, read_json, write_atomic, Res};

const HOOK_BEGIN: &str = "# >>> claude-accounts >>>";
const HOOK_END: &str = "# <<< claude-accounts <<<";

fn installed_binary() -> PathBuf {
    paths().bin.join(BINARY)
}

pub fn detect_shell() -> &'static str {
    if cfg!(windows) {
        return "powershell";
    }
    let shell = env::var("SHELL").unwrap_or_default();
    if Path::new(&shell).file_name().is_some_and(|n| n == "bash") {
        "bash"
    } else {
        "zsh"
    }
}

fn rc_files(shell: &str) -> Res<Vec<PathBuf>> {
    let home = &paths().home;
    match shell {
        "zsh" => {
            Ok(vec![env::var_os("ZDOTDIR").filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| home.clone()).join(".zshrc")])
        }
        "bash" => Ok(vec![home.join(if cfg!(target_os = "macos") { ".bash_profile" } else { ".bashrc" })]),
        "powershell" => {
            let docs = home.join("Documents");
            Ok(vec![
                docs.join("PowerShell").join("Microsoft.PowerShell_profile.ps1"),
                docs.join("WindowsPowerShell").join("Microsoft.PowerShell_profile.ps1"),
            ])
        }
        other => Err(format!("Unsupported shell: {other} (use zsh, bash or powershell)")),
    }
}

/// A path for a shell profile: "$HOME/..." where it is under the home folder, so the profile
/// stays right when it is copied to another machine.
fn from_home(p: &Path) -> String {
    match p.strip_prefix(&paths().home) {
        Ok(rest) => format!("$HOME/{}", rest.display()),
        Err(_) => p.display().to_string(),
    }
}

fn hook_body(shell: &str) -> String {
    let binary = installed_binary();
    if shell == "powershell" {
        let exe = binary.display().to_string().replace('\'', "''");
        return [
            HOOK_BEGIN.to_string(),
            format!("function claude {{ & '{exe}' run @args }}"),
            format!("function claudes {{ & '{exe}' pick @args }}"),
            format!("function claude-accounts {{ & '{exe}' @args }}"),
            HOOK_END.to_string(),
        ]
        .join("\n");
    }
    // The functions serve the shell, and may ask. The PATH entry serves everything that starts
    // "claude" without a shell. It is put first on every start, so that it stays ahead of
    // Claude's own folder.
    let exe = from_home(&binary);
    [
        HOOK_BEGIN.to_string(),
        format!("export PATH=\"{}:$PATH\"", from_home(&paths().bin)),
        format!("claude() {{ \"{exe}\" run \"$@\"; }}"),
        format!("claudes() {{ \"{exe}\" pick \"$@\"; }}"),
        HOOK_END.to_string(),
    ]
    .join("\n")
}

/// The profile without our block. What stood before and after it is left one blank line apart.
fn strip_hook(text: &str) -> String {
    let mut out = text.to_string();
    while let Some(begin) = out.find(HOOK_BEGIN) {
        let Some(end) = out[begin..].find(HOOK_END).map(|i| begin + i + HOOK_END.len()) else { break };
        let before = out[..begin].trim_end_matches(['\n', '\r']);
        let after = out[end..].trim_start_matches(['\n', '\r']);
        out = match (before.is_empty(), after.is_empty()) {
            (true, _) => after.to_string(),
            (false, true) => format!("{before}\n"),
            (false, false) => format!("{before}\n\n{after}"),
        };
    }
    out
}

fn install_shell(shell: &str, remove: bool) -> Res<()> {
    for file in rc_files(shell)? {
        if !file.exists() && remove {
            continue;
        }
        if let Some(dir) = file.parent().filter(|_| !remove) {
            fs::create_dir_all(dir).map_err(|e| io_err(&tilde(dir), e))?;
        }
        let before = fs::read_to_string(&file).unwrap_or_default();
        let mut after = strip_hook(&before);
        let body = after.trim_end_matches('\n').len();
        if after.len() - body >= 3 {
            after.truncate(body + 2);
        }
        if !remove {
            let kept = after.trim_end().to_string();
            after = format!("{kept}{}{}\n", if kept.is_empty() { "" } else { "\n\n" }, hook_body(shell));
        }
        if after != before {
            write_atomic(&file, after.as_bytes(), None).map_err(|e| io_err(&tilde(&file), e))?;
        }
        eprintln!("{} {}", if remove { "Removed shell hook from" } else { "Shell hook installed in" }, tilde(&file));
    }
    Ok(())
}

/// Puts this program where the shell profile and Claude's settings point.
fn install_binary() -> Res<()> {
    let target = installed_binary();
    let running = env::current_exe().map_err(|e| format!("cannot find this program: {e}"))?;
    if same_path(&realish(&running), &realish(&target)) {
        return Ok(());
    }
    fs::create_dir_all(&paths().bin).map_err(|e| io_err(&tilde(&paths().bin), e))?;
    // A new file renamed into place, never a write into the old one: a copy of it may be running.
    let tmp = paths().bin.join(format!("{BINARY}.{}.tmp", std::process::id()));
    fs::copy(&running, &tmp).and_then(|_| fs::rename(&tmp, &target)).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        io_err(&tilde(&target), e)
    })?;
    eprintln!("claude-accounts installed in {}", tilde(&target));
    Ok(())
}

/// "claude" beside the binary: the same program under the name that programs look for. There
/// is none on Windows yet, where programs that start Claude without the shell still use the
/// main account.
#[cfg(unix)]
fn install_shim() -> Res<()> {
    let shim = paths().bin.join("claude");
    let _ = fs::remove_file(&shim);
    std::os::unix::fs::symlink(BINARY, &shim).map_err(|e| io_err(&tilde(&shim), e))?;
    eprintln!("\"claude\" for IDEs and scripts installed in {}", tilde(&paths().bin));
    Ok(())
}

#[cfg(not(unix))]
fn install_shim() -> Res<()> {
    Ok(())
}

fn is_ours(command: Option<&Value>) -> bool {
    // Also the commands of the Node version that this one replaces.
    command
        .and_then(Value::as_str)
        .is_some_and(|c| c.contains("claude-accounts") && (c.ends_with(" statusline") || c.ends_with(" hook stop-failure")))
}

fn settings_command(args: &str) -> String {
    format!("\"{}\" {args}", installed_binary().display().to_string().replace('\\', "/"))
}

fn install_settings(remove: bool) -> Res<()> {
    let p = paths();
    fs::create_dir_all(&p.main_dir).map_err(|e| io_err(&tilde(&p.main_dir), e))?;
    let mut settings = match read_json(&p.settings) {
        Some(Value::Object(map)) => map,
        _ => Map::new(),
    };
    let backup = p.state.join("settings.backup.json");
    if !backup.exists() && p.settings.exists() {
        let _ = fs::copy(&p.settings, &backup);
    }

    let mut groups: Vec<Value> = Vec::new();
    for group in settings.get("hooks").and_then(|h| h.get("StopFailure")).and_then(Value::as_array).into_iter().flatten() {
        let mut group = group.clone();
        let kept: Vec<Value> =
            group.get("hooks").and_then(Value::as_array).into_iter().flatten().filter(|h| !is_ours(h.get("command"))).cloned().collect();
        if kept.is_empty() {
            continue;
        }
        if let Some(map) = group.as_object_mut() {
            map.insert("hooks".to_string(), Value::Array(kept));
        }
        groups.push(group);
    }
    if !remove {
        groups.push(json!({ "matcher": "rate_limit", "hooks": [{ "type": "command", "command": settings_command("hook stop-failure") }] }));
    }
    let hooks = settings.entry("hooks".to_string()).or_insert_with(|| Value::Object(Map::new()));
    if let Some(hooks) = hooks.as_object_mut() {
        if groups.is_empty() {
            hooks.remove("StopFailure");
        } else {
            hooks.insert("StopFailure".to_string(), Value::Array(groups));
        }
    }
    if settings.get("hooks").and_then(Value::as_object).is_some_and(Map::is_empty) {
        settings.remove("hooks");
    }

    // The statusline that was there is kept in a file, wrapped while we are installed, and
    // put back on uninstall.
    let current = settings.get("statusLine").cloned();
    let ours = is_ours(current.as_ref().and_then(|c| c.get("command")));
    let original = || read_json(&p.statusline).and_then(|j| j.get("statusLine").cloned()).filter(Value::is_object);
    if remove {
        if ours {
            match original() {
                Some(line) => settings.insert("statusLine".to_string(), line),
                None => settings.remove("statusLine"),
            };
        }
    } else {
        if !ours {
            let saved = json!({ "statusLine": current.unwrap_or(Value::Null) });
            write_atomic(&p.statusline, pretty(&saved).as_bytes(), None).map_err(|e| io_err(&tilde(&p.statusline), e))?;
        }
        let mut line = match original() {
            Some(Value::Object(map)) => map,
            _ => Map::new(),
        };
        line.insert("type".to_string(), Value::from("command"));
        line.insert("command".to_string(), Value::from(settings_command("statusline")));
        settings.insert("statusLine".to_string(), Value::Object(line));
    }
    write_atomic(&p.settings, format!("{}\n", pretty(&Value::Object(settings))).as_bytes(), None)
        .map_err(|e| io_err(&tilde(&p.settings), e))?;
    eprintln!(
        "{} {}",
        if remove { "Removed StopFailure hook and statusline wrapper from" } else { "StopFailure hook + statusline wrapper installed in" },
        tilde(&p.settings)
    );
    Ok(())
}

pub fn install(shell: Option<&str>, remove: bool) -> Res<()> {
    let shell = match shell {
        Some(shell) => shell,
        None => detect_shell(),
    };
    rc_files(shell)?;
    if !remove {
        install_binary()?;
        install_shim()?;
    }
    install_shell(shell, remove)?;
    install_settings(remove)?;
    if remove {
        // The folder holds this very program. Where a running program cannot be deleted
        // (Windows), it stays.
        let _ = fs::remove_dir_all(&paths().bin);
        return Ok(());
    }
    match shell {
        "powershell" => eprintln!("Restart PowerShell or run: . $PROFILE"),
        _ => {
            eprintln!("Open a new terminal or run: source {}", tilde(&rc_files(shell)?[0]));
            eprintln!("Restart your IDE (and anything else that starts Claude) so that it reads the new PATH.");
        }
    }
    Ok(())
}
