//! claude-accounts: one Claude subscription per folder.
//!
//! Each account is a profile folder that Claude Code is pointed at with CLAUDE_CONFIG_DIR, so
//! it has its own login. Everything else (setup, sessions, memory) is shared with the main
//! profile, ~/.claude; `profile.rs` says how.

mod hooks;
mod install;
mod launch;
mod paths;
mod profile;
mod store;
mod usage;

use std::env;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use paths::{norm, paths, same_path, tilde, valid_name};
use store::{
    accounts, add_account, default_account, init, parse_switch_at, read_tsv, require_account, resolve_account, resolve_for_dir, set_kv,
    write_accounts, write_project_key, write_tsv, Res,
};

fn help() -> String {
    format!(
        "Usage: claude-accounts <command>

Accounts (refer to an account by its alias or its login email):
  list                         accounts, logins, usage, central folder map (default)
  add <alias|email> [dir]      add an account (dir defaults to ~/.claude-<alias>)
  remove <account>             remove an account (its config directory is kept)
  rename <account> <alias>     rename an account
  default <account>            account used when no prompt is possible
  login <account>              run \"claude auth login\" for that account
  share <account> on|off       share MCP servers with the main account (~/.claude)
  sync [account]               link the profiles to the main one now (every start does it)

Per project (.claudes file, nearest one up the tree wins):
  status                       which account this folder uses and why
  use <account>                write \"account = <account>\" to .claudes
  fallback <account>...        accounts to offer when the current one runs out
  switch-at <90%|limit|off>    when to offer switching (default 90%)

Central map (no file in the project):
  bind <account> [dir]         bind a folder (defaults to the current folder)
  unbind [dir]                 remove a binding

Setup:
  install [zsh|bash|powershell]    shell functions + PATH entry + Claude hook + statusline
  uninstall [zsh|bash|powershell]  remove all of it

Shell functions:
  claude    uses .claudes / the central map, asks otherwise; offers a switch near the limit
  claudes   always asks: account -> share MCP servers? -> remember (.claudes / map / no)

Outside the shell (IDEs, scripts; macOS and Linux):
  {} is first on PATH. It uses .claudes / the central map,
  else the default account, and never asks.",
        tilde(&paths().bin.join("claude"))
    )
}

fn list() {
    let default = default_account();
    let rows: Vec<[String; 6]> = accounts()
        .iter()
        .map(|a| {
            let mail = a.email();
            [
                a.name.clone(),
                if mail.is_empty() { "(not logged in)".to_string() } else { mail },
                tilde(&a.dir),
                if a.is_main() {
                    "mcp:source"
                } else if a.shares_mcp() {
                    "mcp:shared"
                } else {
                    "mcp:separate"
                }
                .to_string(),
                usage::usage_text(a),
                if default.as_ref().is_some_and(|d| d.name == a.name) { "(default)".to_string() } else { String::new() },
            ]
        })
        .collect();
    let width = |i: usize| rows.iter().map(|r| r[i].chars().count()).max().unwrap_or(0);
    println!("Accounts:");
    for row in &rows {
        let line: Vec<String> = row.iter().enumerate().map(|(i, cell)| format!("{cell:<w$}", w = width(i))).collect();
        println!("  {}", line.join("  ").trim_end());
    }
    println!("\nCentral folder map:");
    let map = read_tsv(&paths().map);
    if map.is_empty() {
        println!("  (none)");
    }
    let folder = |row: &Vec<String>| tilde(Path::new(&row[0]));
    let wide = map.iter().map(|r| folder(r).chars().count()).max().unwrap_or(0);
    for row in &map {
        let missing = if resolve_account(&row[1]).is_some() { "" } else { " (missing account)" };
        println!("  {:<wide$}  -> {}{missing}", folder(row), row[1]);
    }
}

fn status() -> Res<()> {
    let cwd = env::current_dir().map_err(|e| format!("current folder: {e}"))?;
    let resolved = resolve_for_dir(&cwd)?;
    println!("Folder:    {}", tilde(&norm(&cwd)));
    let source = resolved.source.map(|s| format!("  via {s}")).unwrap_or_default();
    println!("Account:   {}{source}", resolved.account.as_ref().map(|a| a.label()).unwrap_or_else(|| "(none - will ask)".to_string()));
    if let Some(project) = &resolved.project {
        println!("Project:   {}", tilde(&project.file));
        println!(
            "Fallback:  {}",
            if project.fallback.is_empty() { "(any other account)".to_string() } else { project.fallback.join(", ") }
        );
        let at = match project.switch_at {
            None => "off".to_string(),
            Some(n) if n >= 100.0 => "limit".to_string(),
            Some(n) => format!("{n}%"),
        };
        println!("Switch at: {at}");
    }
    if let Some(account) = &resolved.account {
        let usage = usage::usage_text(account);
        println!("Usage:     {}", if usage.is_empty() { "(unknown - recorded by the statusline while Claude runs)" } else { &usage });
    }
    Ok(())
}

fn cwd() -> Res<PathBuf> {
    env::current_dir().map_err(|e| format!("current folder: {e}"))
}

fn remove(id: Option<&str>) -> Res<()> {
    let account = require_account(id)?;
    if default_account().is_some_and(|d| d.name == account.name) {
        return Err("Cannot remove the default account - run: claude-accounts default <other> first".to_string());
    }
    let p = paths();
    write_accounts(&accounts().into_iter().filter(|a| a.name != account.name).collect::<Vec<_>>())?;
    set_kv(&p.share, &account.name, None)?;
    let kept: Vec<Vec<String>> = read_tsv(&p.map).into_iter().filter(|row| row[1] != account.name).collect();
    write_tsv(&p.map, &kept).map_err(|e| e.to_string())?;
    let _ = fs::remove_file(usage::usage_file(&account.name));
    eprintln!("Removed: {}. Config directory kept: {}", account.name, tilde(&account.dir));
    Ok(())
}

fn rename(id: Option<&str>, next: Option<&str>) -> Res<()> {
    let account = require_account(id)?;
    let next = next.filter(|n| valid_name(n)).ok_or("Invalid new alias")?;
    if resolve_account(next).is_some() {
        return Err(format!("Account \"{next}\" already exists"));
    }
    let p = paths();
    let was_default = default_account().is_some_and(|d| d.name == account.name);
    let renamed = |name: &String| if *name == account.name { next.to_string() } else { name.clone() };
    let mut list = accounts();
    for a in &mut list {
        a.name = renamed(&a.name);
    }
    write_accounts(&list)?;
    let share: Vec<Vec<String>> = read_tsv(&p.share).into_iter().map(|row| vec![renamed(&row[0]), row[1].clone()]).collect();
    write_tsv(&p.share, &share).map_err(|e| e.to_string())?;
    let map: Vec<Vec<String>> = read_tsv(&p.map).into_iter().map(|row| vec![row[0].clone(), renamed(&row[1])]).collect();
    write_tsv(&p.map, &map).map_err(|e| e.to_string())?;
    let old_usage = usage::usage_file(&account.name);
    if old_usage.exists() {
        let _ = fs::rename(old_usage, usage::usage_file(next));
    }
    if was_default {
        fs::write(&p.default, format!("{next}\n")).map_err(|e| e.to_string())?;
    }
    eprintln!("Renamed: {} -> {next} (.claudes files that use the old alias need updating; emails keep working)", account.name);
    Ok(())
}

/// What every start of an account does to its profile, on demand and for all of them.
fn sync(id: Option<&str>) -> Res<()> {
    let list = match id {
        Some(id) => vec![require_account(Some(id))?],
        None => accounts(),
    };
    let here = cwd().ok();
    for account in list.iter().filter(|a| !a.is_main() && a.dir.exists()) {
        profile::prepare(account);
        profile::link_all_sessions(account);
        if let Some(here) = &here {
            profile::link_sessions(account, here);
        }
        let own: Vec<&str> = profile::SHARED_STATE.into_iter().filter(|name| !profile::is_link(&account.dir.join(name))).collect();
        if own.is_empty() {
            eprintln!("{}: linked to {}", account.name, tilde(&paths().main_dir));
        } else {
            eprintln!("{}: not shared yet: {}", account.name, own.join(", "));
        }
    }
    Ok(())
}

fn command(cmd: &str, rest: &[OsString]) -> Res<i32> {
    let words: Vec<String> = rest.iter().map(|a| a.to_string_lossy().into_owned()).collect();
    let word = |i: usize| words.get(i).map(String::as_str);
    let p = paths();
    match cmd {
        "run" => return launch::run(rest, false),
        "pick" => return launch::run(rest, true),
        "hook" => match word(0) {
            Some("stop-failure") => hooks::stop_failure()?,
            other => return Err(format!("Unknown hook: {}", other.unwrap_or(""))),
        },
        "statusline" => hooks::statusline(),
        "list" | "ls" => list(),
        "status" => status()?,
        "add" => {
            add_account(word(0).ok_or("Usage: claude-accounts add <alias|email> [dir]")?, word(1))?;
        }
        "remove" | "rm" => remove(word(0))?,
        "rename" | "mv" => rename(word(0), word(1))?,
        "default" => {
            let account = require_account(word(0))?;
            fs::write(&p.default, format!("{}\n", account.name)).map_err(|e| e.to_string())?;
            eprintln!("Default: {}", account.name);
        }
        "login" => return launch::login(&require_account(word(0))?),
        "share" => {
            let account = require_account(word(0))?;
            if account.is_main() {
                return Err("The main account is the MCP source".to_string());
            }
            let on = match word(1) {
                Some("on" | "yes") => true,
                Some("off" | "no") => false,
                _ => return Err("Usage: claude-accounts share <account> on|off".to_string()),
            };
            set_kv(&p.share, &account.name, Some(if on { "yes" } else { "no" }))?;
            eprintln!("{}: MCP servers {}", account.name, if on { "shared" } else { "separate" });
        }
        "sync" => sync(word(0))?,
        "use" => {
            let account = require_account(word(0))?;
            let id = word(0).unwrap_or_default();
            let file = write_project_key(&cwd()?, "account", Some(id))?;
            let alias = if id != account.name { format!(" ({})", account.name) } else { String::new() };
            eprintln!("{}: account = {id}{alias}", tilde(&file));
        }
        "fallback" => {
            if words.is_empty() {
                return Err("Usage: claude-accounts fallback <account>... (or \"none\")".to_string());
            }
            if words[0] == "none" {
                eprintln!("{}: fallback removed", tilde(&write_project_key(&cwd()?, "fallback", None)?));
            } else {
                for id in &words {
                    require_account(Some(id))?;
                }
                let value = words.join(", ");
                eprintln!("{}: fallback = {value}", tilde(&write_project_key(&cwd()?, "fallback", Some(&value))?));
            }
        }
        "switch-at" => {
            parse_switch_at(word(0))?;
            let value = word(0).ok_or("Usage: claude-accounts switch-at <90%|limit|off>")?;
            eprintln!("{}: switch-at = {value}", tilde(&write_project_key(&cwd()?, "switch-at", Some(value))?));
        }
        "bind" => {
            let account = require_account(word(0))?;
            let target = match word(1) {
                Some(dir) => norm(dir),
                None => norm(cwd()?),
            };
            set_kv(&p.map, &target.display().to_string(), Some(&account.name))?;
            eprintln!("Bound: {} -> {}", tilde(&target), account.name);
        }
        "unbind" => {
            let target = match word(0) {
                Some(dir) => norm(dir),
                None => norm(cwd()?),
            };
            let rows = read_tsv(&p.map);
            let kept: Vec<Vec<String>> = rows.iter().filter(|row| !same_path(&norm(&row[0]), &target)).cloned().collect();
            write_tsv(&p.map, &kept).map_err(|e| e.to_string())?;
            if kept.len() == rows.len() {
                eprintln!("No binding for {}", tilde(&target));
            } else {
                eprintln!("Unbound: {}", tilde(&target));
            }
        }
        "install" => install::install(word(0), false)?,
        "uninstall" => install::install(word(0), true)?,
        "help" | "-h" | "--help" => println!("{}", help()),
        "version" | "-V" | "--version" => println!("claude-accounts {}", env!("CARGO_PKG_VERSION")),
        other => {
            eprintln!("Unknown command: {other}\n");
            println!("{}", help());
            return Ok(1);
        }
    }
    Ok(0)
}

fn main() {
    let mut args = env::args_os();
    let name = args.next().map(PathBuf::from).and_then(|p| p.file_stem().map(|s| s.to_string_lossy().to_lowercase())).unwrap_or_default();
    let rest: Vec<OsString> = args.collect();

    // Started under the name "claude": this is the "claude" that programs find on PATH. Every
    // argument is Claude's.
    if name == "claude" {
        let code = init().and_then(|()| launch::shim(&rest)).unwrap_or_else(|e| {
            eprintln!("claude-accounts: {e}");
            eprintln!("claude-accounts: no account was chosen, so Claude was not started.");
            1
        });
        std::process::exit(code);
    }

    let cmd = rest.first().map(|a| a.to_string_lossy().into_owned()).unwrap_or_else(|| "list".to_string());
    let code = init().and_then(|()| command(&cmd, rest.get(1..).unwrap_or(&[]))).unwrap_or_else(|e| {
        eprintln!("claude-accounts: {e}");
        // Claude runs these two itself; a failure here must not show up as its failure.
        i32::from(cmd != "statusline" && cmd != "hook")
    });
    std::process::exit(code);
}
