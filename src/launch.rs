//! Starting Claude on an account: from the shell functions (which may ask), and as the
//! "claude" on PATH for programs that start it without a shell (which never asks).

use std::env;
use std::ffi::OsString;
use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

use crate::paths::{dir_safe, is_inside, norm, paths, realish, same_path, tilde, PROJECT_FILE};
use crate::profile::{link_sessions, prepare, share_transcript};
use crate::store::{
    accounts, add_account, default_account, now, read_project, resolve_account, resolve_for_dir, set_kv, write_project_key, Account,
    Project, Res, DEFAULT_SWITCH_AT,
};
use crate::usage::{fmt_time, over_threshold, read_usage, usage_state, usage_text};

/// Where Claude keeps the memory of a project. Sessions of every account are given the main
/// profile here, so a folder has one memory whichever account runs it, at a real path that
/// Claude's own file tools accept.
const MEMORY_DIR: &str = "CLAUDE_CODE_REMOTE_MEMORY_DIR";
const CONFIG_DIR: &str = "CLAUDE_CONFIG_DIR";

fn config_dir_given() -> bool {
    env::var_os(CONFIG_DIR).is_some_and(|v| !v.is_empty())
}

#[cfg(unix)]
fn executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn executable(p: &Path) -> bool {
    p.is_file()
}

/// The real Claude on PATH. Our own "claude" there (or a link to it) is passed over: starting
/// it would choose the account again.
pub fn find_claude() -> Res<PathBuf> {
    let extensions: Vec<String> = if cfg!(windows) {
        env::var("PATHEXT")
            .unwrap_or_else(|_| ".EXE;.CMD;.BAT".to_string())
            .split(';')
            .filter(|e| !e.is_empty())
            .map(str::to_lowercase)
            .collect()
    } else {
        vec![String::new()]
    };
    let ours = norm(&paths().bin);
    for dir in env::split_paths(&env::var_os("PATH").unwrap_or_default()) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        for ext in &extensions {
            let candidate = dir.join(format!("claude{ext}"));
            if executable(&candidate) && !is_inside(&realish(&candidate), &ours) {
                return Ok(candidate);
            }
        }
    }
    Err("claude executable not found on PATH".to_string())
}

fn command(account: Option<&Account>, args: &[OsString]) -> Res<Command> {
    let mut cmd = Command::new(find_claude()?);
    cmd.args(args);
    match account {
        Some(a) if a.is_main() => {
            cmd.env_remove(CONFIG_DIR);
        }
        Some(a) => {
            cmd.env(CONFIG_DIR, &a.dir);
            if env::var_os(MEMORY_DIR).is_none_or(|v| v.is_empty()) {
                cmd.env(MEMORY_DIR, &paths().main_dir);
            }
        }
        None => {}
    }
    Ok(cmd)
}

#[cfg(unix)]
mod signals {
    extern "C" fn nothing(_: libc::c_int) {}

    /// While Claude runs in front of us, Ctrl+C and friends are its business. A handler (not
    /// "ignore") is what keeps them so: a handler does not survive into the child.
    pub struct Quiet;

    const ALL: [libc::c_int; 3] = [libc::SIGINT, libc::SIGTERM, libc::SIGHUP];

    impl Quiet {
        pub fn new() -> Self {
            for signal in ALL {
                unsafe { libc::signal(signal, nothing as extern "C" fn(libc::c_int) as libc::sighandler_t) };
            }
            Quiet
        }
    }

    impl Drop for Quiet {
        fn drop(&mut self) {
            for signal in ALL {
                unsafe { libc::signal(signal, libc::SIG_DFL) };
            }
        }
    }
}

fn exit_code(status: std::process::ExitStatus) -> i32 {
    #[cfg(unix)]
    if let Some(signal) = std::os::unix::process::ExitStatusExt::signal(&status) {
        return 128 + signal;
    }
    status.code().unwrap_or(1)
}

/// Starts Claude and waits for it. With `replace`, this process becomes Claude where the
/// system can do that, so nothing stands between the caller and Claude (its pid, its signals).
fn launch(account: Option<&Account>, args: &[OsString], replace: bool) -> Res<i32> {
    if let Some(account) = account {
        prepare(account);
        if let Ok(cwd) = env::current_dir() {
            link_sessions(account, &cwd);
        }
    }
    let mut cmd = command(account, args)?;
    #[cfg(unix)]
    if replace {
        use std::os::unix::process::CommandExt;
        return Err(format!("could not start Claude: {}", cmd.exec()));
    }
    let _ = replace;
    #[cfg(unix)]
    let _quiet = signals::Quiet::new();
    let status = cmd.status().map_err(|e| format!("could not start Claude: {e}"))?;
    Ok(exit_code(status))
}

pub fn login(account: &Account) -> Res<i32> {
    launch(Some(account), &["auth".into(), "login".into()], false)
}

// ---- questions on the terminal ----

fn ask(question: &str) -> String {
    eprint!("{question}");
    let _ = io::stderr().flush();
    let mut answer = String::new();
    let _ = io::stdin().read_line(&mut answer);
    answer.trim().to_string()
}

fn confirm(question: &str, default: bool) -> bool {
    let answer = ask(&format!("{question} [{}]: ", if default { "Y/n" } else { "y/N" }));
    if answer.is_empty() {
        default
    } else {
        answer.to_lowercase().starts_with('y')
    }
}

fn pick(cwd: &Path, exclude: &[String], title: Option<&str>) -> Res<Account> {
    let list = accounts();
    let resolved = resolve_for_dir(cwd)?;
    let (current, project) = (resolved.account, resolved.project);
    let default = default_account();
    eprintln!("{}", title.map(str::to_string).unwrap_or_else(|| format!("Which account? ({})", tilde(&norm(cwd)))));
    for (i, a) in list.iter().enumerate() {
        let mut line = format!("  {}) {}", i + 1, a.label());
        let usage = usage_text(a);
        if !usage.is_empty() {
            line.push_str(&format!("  [{usage}]"));
        }
        if default.as_ref().is_some_and(|d| d.name == a.name) {
            line.push_str(" (default)");
        }
        if current.as_ref().is_some_and(|c| c.name == a.name) {
            line.push_str(" <- this folder");
        }
        if exclude.contains(&a.name) {
            line.push_str(" (current)");
        }
        eprintln!("{line}");
    }
    let position = |name: &str| list.iter().position(|a| a.name == name);
    let preset = match &current {
        Some(c) if !exclude.contains(&c.name) => position(&c.name),
        _ if !exclude.is_empty() || default.as_ref().is_some_and(|d| usage_state(d).limited) => {
            list.iter().position(|a| !exclude.contains(&a.name) && !usage_state(a).limited)
        }
        _ => default.as_ref().and_then(|d| position(&d.name)),
    }
    .unwrap_or(0)
        + 1;
    eprintln!("  +) add a new account");
    let mut choice = ask(&format!("Choice [{preset}]: "));
    if choice.is_empty() {
        choice = preset.to_string();
    }

    let account = if choice == "+" {
        let name = ask("Alias or email: ");
        let dir = ask(&format!("Config directory [{}]: ", tilde(&paths().home.join(format!(".claude-{}", dir_safe(&name))))));
        add_account(&name, Some(&dir))?
    } else {
        match choice.parse::<usize>() {
            Ok(n) if choice.chars().all(|c| c.is_ascii_digit()) && (1..=list.len()).contains(&n) => list[n - 1].clone(),
            _ => resolve_account(&choice).ok_or("Invalid choice")?,
        }
    };

    if !account.is_main() {
        let on = account.shares_mcp();
        let answer =
            ask(&format!("Share MCP servers with the main account ({})? [{}]: ", tilde(&paths().main_dir), if on { "Y/n" } else { "y/N" }));
        if !answer.is_empty() {
            set_kv(&paths().share, &account.name, Some(if answer.to_lowercase().starts_with('y') { "yes" } else { "no" }))?;
        }
    }

    if exclude.is_empty() {
        let place = project.as_ref().map(|p| p.file.clone()).unwrap_or_else(|| norm(cwd).join(PROJECT_FILE));
        let answer = ask(&format!("Remember for this folder? 1) {PROJECT_FILE} file ({})  2) central map  3) no [3]: ", tilde(&place)));
        match answer.as_str() {
            "1" => {
                let file = write_project_key(project.as_ref().map(|p| p.dir.as_path()).unwrap_or(cwd), "account", Some(&account.name))?;
                eprintln!("Saved: {} -> account = {}", tilde(&file), account.name);
            }
            "2" => {
                let folder = norm(cwd);
                set_kv(&paths().map, &folder.display().to_string(), Some(&account.name))?;
                eprintln!("Saved: {} -> {} (central map)", tilde(&folder), account.name);
            }
            _ => {}
        }
    }
    Ok(account)
}

// ---- the shell functions: claude (run) and claudes (pick) ----

const SUBCOMMANDS: [&str; 9] = ["auth", "mcp", "plugin", "config", "doctor", "update", "install", "setup-token", "migrate-installer"];

/// Whether a person is there to answer: a terminal on both ends, and a Claude that will take
/// it over (not a subcommand, not print mode).
fn interactive(args: &[OsString]) -> bool {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return false;
    }
    let args: Vec<String> = args.iter().map(|a| a.to_string_lossy().into_owned()).collect();
    if args.first().is_some_and(|a| SUBCOMMANDS.contains(&a.as_str())) {
        return false;
    }
    !args.iter().any(|a| ["-p", "--print", "-v", "--version", "-h", "--help"].contains(&a.as_str()))
}

fn next_candidate(current: &Account, project: Option<&Project>) -> Option<Account> {
    let preferred = project.map(|p| p.fallback.iter().filter_map(|id| resolve_account(id)).collect::<Vec<_>>()).unwrap_or_default();
    preferred.into_iter().chain(accounts()).find(|a| a.name != current.name && !usage_state(a).limited)
}

fn text(value: Option<&Value>) -> Option<&str> {
    value.and_then(Value::as_str).filter(|s| !s.is_empty())
}

pub fn run(args: &[OsString], force_pick: bool) -> Res<i32> {
    if config_dir_given() && !force_pick {
        return launch(None, args, true);
    }
    let cwd = env::current_dir().map_err(|e| format!("current folder: {e}"))?;
    let tty = interactive(args);
    let resolved = resolve_for_dir(&cwd)?;
    let project = resolved.project;
    let mut account = resolved.account;
    if force_pick || (account.is_none() && tty) {
        account = Some(pick(&cwd, &[], None)?);
    }
    let mut account = account.or_else(default_account).ok_or("No account")?;
    if !tty {
        return launch(Some(&account), args, true);
    }

    let switch_at = project.as_ref().map_or(Some(DEFAULT_SWITCH_AT), |p| p.switch_at);
    if let Some(hot) = over_threshold(&account, switch_at) {
        if let Some(other) = next_candidate(&account, project.as_ref()) {
            let why = match hot.peak {
                _ if hot.limited => "has hit its usage limit".to_string(),
                Some(peak) => format!("is at {}% ({})", peak.pct.round(), peak.title),
                None => "is over its threshold".to_string(),
            };
            let reset = hot.resets_at.map(|at| format!(", resets {}", fmt_time(at))).unwrap_or_default();
            if confirm(&format!("{} {why}{reset}. Use {} instead?", account.label(), other.label()), true) {
                account = other;
            }
        }
    }

    let mut current: Vec<OsString> = args.to_vec();
    loop {
        let started = now();
        let code = launch(Some(&account), &current, false)?;
        // The StopFailure hook leaves the session here when a request was rejected for the limit.
        let usage = read_usage(&account);
        let limited_at = usage.get("limited_at").and_then(Value::as_f64).unwrap_or(0.0) as i64;
        let Some(session) = usage.get("limit_session").filter(|s| s.is_object() && limited_at >= started) else { return Ok(code) };
        if !text(session.get("cwd")).is_some_and(|dir| same_path(&norm(dir), &norm(&cwd))) {
            return Ok(code);
        }
        let reset = usage_state(&account).resets_at.map(|at| format!(" (resets {})", fmt_time(at))).unwrap_or_default();
        eprintln!("\n{} hit its usage limit{reset}.", account.label());
        let target = match next_candidate(&account, project.as_ref()) {
            Some(other) => {
                if !confirm(&format!("Switch to {} and continue this conversation?", other.label()), true) {
                    return Ok(code);
                }
                other
            }
            None => {
                eprintln!("No other account without a recorded limit.");
                if !confirm("Pick another account anyway?", false) {
                    return Ok(code);
                }
                pick(&cwd, &[account.name.clone()], Some("Continue with which account?"))?
            }
        };
        let moved = match (text(session.get("session_id")), text(session.get("transcript_path"))) {
            (Some(id), Some(transcript)) if share_transcript(&target, Path::new(transcript)) => Some(id.to_string()),
            _ => None,
        };
        current = match moved {
            Some(id) => vec!["--resume".into(), id.into()],
            None => {
                eprintln!("Could not copy the conversation; starting a new session.");
                Vec::new()
            }
        };
        account = target;
    }
}

// ---- "claude" on PATH, for programs ----

/// Starts Claude on the account of the current folder: .claudes, then the central map, then
/// the default account. It never asks, because the caller is a program (an IDE hands the
/// terminal to Claude and types the first prompt into it). And it never falls back when the
/// folder names an account that does not exist: starting Claude on another account is the one
/// thing a folder binding is there to prevent.
pub fn shim(args: &[OsString]) -> Res<i32> {
    if config_dir_given() {
        return launch(None, args, true);
    }
    let cwd = env::current_dir().map_err(|e| format!("current folder: {e}"))?;
    if let Some(p) = read_project(&cwd)?.filter(|p| !p.account.is_empty() && resolve_account(&p.account).is_none()) {
        return Err(format!("{} names unknown account \"{}\" (see \"claude-accounts list\")", tilde(&p.file), p.account));
    }
    let account = resolve_for_dir(&cwd)?.account.or_else(default_account).ok_or("No account")?;
    launch(Some(&account), args, true)
}
