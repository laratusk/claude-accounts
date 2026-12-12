//! What an account's profile shares with the main one (~/.claude), so that an account differs
//! by its login and nothing else.
//!
//! - Setup (CLAUDE.md, settings, skills, ...) is linked into the profile.
//! - Folders that only Claude itself writes (the registry of running sessions, tasks, todos,
//!   the IDE lock files) are linked too.
//! - `projects` is NOT linked. Claude refuses its own file tools a path that resolves through a
//!   link to outside the profile: memory notes could not be written, saved tool output could
//!   not be read. So each profile keeps a real `projects` folder, and the transcripts in it
//!   are hard links: the same file under the main profile and under the account's, a plain
//!   file to everyone who reads it (Claude, an IDE that lists ~/.claude itself).
//! - Memory is kept in the main profile by an environment variable; see `launch`.

use std::collections::BTreeSet;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::paths::{norm, paths, project_dir_name, same_path, tilde};
use crate::store::{pretty, read_json, write_atomic, Account};

const SHARED: [&str; 7] = ["CLAUDE.md", "settings.json", "skills", "agents", "commands", "plugins", "statusline-command.sh"];
pub const SHARED_STATE: [&str; 4] = ["sessions", "tasks", "todos", "ide"];
const KEPT_SUFFIX: &str = ".before-sharing";
const COPY_MARKER: &str = ".claude-accounts-copied";

fn exists(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok()
}

pub fn is_link(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink()) || is_junction(p)
}

#[cfg(windows)]
fn is_junction(p: &Path) -> bool {
    junction::exists(p).unwrap_or(false)
}

#[cfg(not(windows))]
fn is_junction(_: &Path) -> bool {
    false
}

#[cfg(unix)]
fn link_dir(target: &Path, link: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

#[cfg(unix)]
fn link_file(target: &Path, link: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

// A junction needs no privilege; a file symlink needs Developer Mode, hence the copy below.
#[cfg(windows)]
fn link_dir(target: &Path, link: &Path) -> io::Result<()> {
    junction::create(target, link)
}

#[cfg(windows)]
fn link_file(target: &Path, link: &Path) -> io::Result<()> {
    std::os::windows::fs::symlink_file(target, link)
}

/// Makes the profile of an account ready to start Claude in. The main account needs nothing.
pub fn prepare(account: &Account) {
    if account.is_main() {
        return;
    }
    let main = &paths().main_dir;
    if !account.dir.exists() {
        if let Err(e) = fs::create_dir_all(&account.dir) {
            eprintln!("claude-accounts: could not create {}: {e}", tilde(&account.dir));
            return;
        }
        eprintln!("claude-accounts: created profile {} - run /login inside Claude", tilde(&account.dir));
    }
    let marker = account.dir.join(COPY_MARKER);
    let mut copied: BTreeSet<String> =
        fs::read_to_string(&marker).unwrap_or_default().lines().filter(|l| !l.is_empty()).map(str::to_string).collect();
    for name in SHARED {
        let src = main.join(name);
        let dst = account.dir.join(name);
        if !src.exists() {
            continue;
        }
        let result = if !exists(&dst) {
            if src.is_dir() {
                link_dir(&src, &dst)
            } else {
                link_file(&src, &dst).or_else(|_| {
                    copied.insert(name.to_string());
                    fs::copy(&src, &dst).map(drop)
                })
            }
        } else if copied.contains(name) {
            fs::copy(&src, &dst).map(drop)
        } else {
            Ok(())
        };
        if let Err(e) = result {
            eprintln!("claude-accounts: could not share {name}: {e}");
        }
    }
    if !copied.is_empty() {
        let _ = fs::write(&marker, copied.iter().map(|n| format!("{n}\n")).collect::<String>());
    }
    share_state(account);
    if account.shares_mcp() {
        sync_mcp(account);
    }
}

#[derive(PartialEq, Debug)]
enum Relation {
    Same,
    /// The first file is the beginning of the second.
    Older,
    /// The second file is the beginning of the first.
    Newer,
    Differs,
}

fn read_full(file: &mut fs::File, buf: &mut [u8]) -> io::Result<usize> {
    let mut got = 0;
    while got < buf.len() {
        match file.read(&mut buf[got..])? {
            0 => break,
            n => got += n,
        }
    }
    Ok(got)
}

/// Transcripts only grow, so a copy that another copy begins with is an earlier state of the
/// same file.
fn compare_files(a: &Path, b: &Path) -> io::Result<Relation> {
    let (size_a, size_b) = (fs::metadata(a)?.len(), fs::metadata(b)?.len());
    let (mut file_a, mut file_b) = (fs::File::open(a)?, fs::File::open(b)?);
    let (mut buf_a, mut buf_b) = (vec![0u8; 1 << 16], vec![0u8; 1 << 16]);
    let mut left = size_a.min(size_b);
    while left > 0 {
        let n = left.min(buf_a.len() as u64) as usize;
        if read_full(&mut file_a, &mut buf_a[..n])? != n || read_full(&mut file_b, &mut buf_b[..n])? != n || buf_a[..n] != buf_b[..n] {
            return Ok(Relation::Differs);
        }
        left -= n as u64;
    }
    Ok(match size_a.cmp(&size_b) {
        std::cmp::Ordering::Equal => Relation::Same,
        std::cmp::Ordering::Less => Relation::Older,
        std::cmp::Ordering::Greater => Relation::Newer,
    })
}

#[cfg(unix)]
fn same_file(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (fs::metadata(a), fs::metadata(b)) {
        (Ok(x), Ok(y)) => x.dev() == y.dev() && x.ino() == y.ino(),
        _ => false,
    }
}

/// Makes `name` the same file as `source`, replacing what is there in one step.
#[cfg(unix)]
fn relink(source: &Path, name: &Path) -> io::Result<()> {
    let tmp = PathBuf::from(format!("{}.{}.tmp", name.display(), std::process::id()));
    let _ = fs::remove_file(&tmp);
    fs::hard_link(source, &tmp)?;
    fs::rename(&tmp, name).inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
}

/// One transcript under two profiles becomes one file with two names. Where both profiles
/// have it and one copy is the beginning of the other (an old copy, from the time a switch
/// of account copied the transcript), the longer one is kept under both names. Two copies
/// that really differ are left alone.
fn unify(a: &Path, b: &Path) -> io::Result<()> {
    match (a.is_file(), b.is_file()) {
        (true, false) if !exists(b) => fs::hard_link(a, b),
        (false, true) if !exists(a) => fs::hard_link(b, a),
        #[cfg(unix)]
        (true, true) if !same_file(a, b) => match compare_files(a, b)? {
            Relation::Same | Relation::Older => relink(b, a),
            Relation::Newer => relink(a, b),
            Relation::Differs => Ok(()),
        },
        _ => Ok(()),
    }
}

fn transcripts(dir: &Path) -> BTreeSet<std::ffi::OsString> {
    let Ok(entries) = fs::read_dir(dir) else { return BTreeSet::new() };
    entries
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "jsonl") && e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| e.file_name())
        .collect()
}

fn link_project(main: &Path, own: &Path) {
    let names: BTreeSet<_> = transcripts(main).union(&transcripts(own)).cloned().collect();
    if names.is_empty() || fs::create_dir_all(main).is_err() || fs::create_dir_all(own).is_err() {
        return;
    }
    for name in names {
        // A link that cannot be made (another volume) leaves things as they were.
        let _ = unify(&main.join(&name), &own.join(&name));
    }
}

/// Before Claude starts on an account in a folder: every session of the folder, whichever
/// account ran it, is there for this account to resume, and its own are there for the main
/// profile.
pub fn link_sessions(account: &Account, cwd: &Path) {
    if account.is_main() {
        return;
    }
    if let Some(name) = project_dir_name(cwd) {
        link_project(&paths().main_dir.join("projects").join(&name), &account.dir.join("projects").join(&name));
    }
}

/// The same for every folder the account has sessions of.
pub fn link_all_sessions(account: &Account) {
    if account.is_main() {
        return;
    }
    let Ok(entries) = fs::read_dir(account.dir.join("projects")) else { return };
    for entry in entries.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())) {
        link_project(&paths().main_dir.join("projects").join(entry.file_name()), &entry.path());
    }
}

/// While a session runs: its transcript appears under the main profile as soon as it exists.
/// Called from the statusline, which Claude runs from the first moment of a session.
pub fn bridge_transcript(account: &Account, transcript: &Path) {
    if account.is_main() || !transcript.is_file() {
        return;
    }
    let (Some(file), Some(project)) = (transcript.file_name(), transcript.parent()) else { return };
    let (Some(name), Some(root)) = (project.file_name(), project.parent()) else { return };
    if !same_path(&norm(root), &norm(account.dir.join("projects"))) {
        return;
    }
    let main = paths().main_dir.join("projects").join(name);
    let twin = main.join(file);
    if !exists(&twin) && fs::create_dir_all(&main).is_ok() {
        let _ = fs::hard_link(transcript, &twin);
    }
}

/// Gives another account the transcript of a session, to continue it there.
pub fn share_transcript(to: &Account, transcript: &Path) -> bool {
    let (Some(file), Some(project)) = (transcript.file_name(), transcript.parent()) else { return false };
    let Some(name) = project.file_name() else { return false };
    if !transcript.is_file() || project.parent().and_then(Path::file_name).is_none_or(|n| n != "projects") {
        return false;
    }
    let dir = if to.is_main() { paths().main_dir.clone() } else { to.dir.clone() }.join("projects").join(name);
    let twin = dir.join(file);
    if exists(&twin) {
        return true;
    }
    if fs::create_dir_all(&dir).is_err() {
        return false;
    }
    fs::hard_link(transcript, &twin).or_else(|_| fs::copy(transcript, &twin).map(drop)).is_ok()
}

// ---- folders that only Claude itself writes ----

#[derive(Default)]
struct Moved {
    moved: usize,
    same: usize,
    kept: usize,
}

/// Moves what an account's folder holds into the main one. Nothing there is overwritten:
/// what the main folder has under the same name with other content stays behind, counted.
fn merge_dir(own: &Path, main: &Path, log: &mut Moved) -> io::Result<bool> {
    let mut empty = true;
    for entry in fs::read_dir(own)?.flatten() {
        let (from, to) = (entry.path(), main.join(entry.file_name()));
        let kind = entry.file_type()?;
        if !exists(&to) {
            fs::rename(&from, &to)?;
            log.moved += 1;
        } else if kind.is_dir() && to.is_dir() && !is_link(&to) {
            if merge_dir(&from, &to, log)? {
                fs::remove_dir(&from)?;
            } else {
                empty = false;
            }
        } else if kind.is_file() && to.is_file() && compare_files(&from, &to)? == Relation::Same {
            fs::remove_file(&from)?;
            log.same += 1;
        } else {
            log.kept += 1;
            empty = false;
        }
    }
    Ok(empty)
}

/// A session that runs on the account writes into these folders by path, so they are not
/// moved under it. Only the account's own registry can say so: once it is a link, it is the
/// registry of every account.
fn has_live_session(dir: &Path) -> bool {
    let registry = dir.join("sessions");
    if is_link(&registry) {
        return false;
    }
    let Ok(entries) = fs::read_dir(&registry) else { return false };
    entries.flatten().any(|e| {
        let name = e.file_name();
        let name = name.to_string_lossy();
        name.strip_suffix(".json").and_then(|pid| pid.parse::<i32>().ok()).is_some_and(alive)
    })
}

#[cfg(unix)]
fn alive(pid: i32) -> bool {
    // Signal 0 only asks. EPERM means the process is there and is someone else's.
    pid > 0 && (unsafe { libc::kill(pid, 0) } == 0 || io::Error::last_os_error().raw_os_error() == Some(libc::EPERM))
}

#[cfg(not(unix))]
fn alive(_: i32) -> bool {
    false
}

fn free_path(p: PathBuf) -> PathBuf {
    let mut candidate = p.clone();
    let mut n = 2;
    while exists(&candidate) {
        candidate = PathBuf::from(format!("{}-{n}", p.display()));
        n += 1;
    }
    candidate
}

fn share_one(account: &Account, name: &str, busy: &mut Option<bool>) -> io::Result<()> {
    let main = paths().main_dir.join(name);
    let own = account.dir.join(name);
    if is_link(&own) {
        return Ok(());
    }
    if exists(&own) {
        if !own.is_dir() {
            return Ok(());
        }
        if *busy.get_or_insert_with(|| has_live_session(&account.dir)) {
            return Ok(());
        }
        fs::create_dir_all(&main)?;
        let mut log = Moved::default();
        let mut kept = None;
        if merge_dir(&own, &main, &mut log)? {
            fs::remove_dir(&own)?;
        } else {
            let aside = free_path(PathBuf::from(format!("{}{KEPT_SUFFIX}", own.display())));
            fs::rename(&own, &aside)?;
            kept = Some(aside);
        }
        if log.moved + log.same + log.kept > 0 {
            let aside = kept.map(|k| format!("; {} differ from the main copy and stay in {}", log.kept, tilde(&k))).unwrap_or_default();
            eprintln!(
                "claude-accounts: {}: {name} moved to {} ({} moved, {} already there){aside}",
                account.name,
                tilde(&main),
                log.moved,
                log.same
            );
        }
    } else {
        fs::create_dir_all(&main)?;
    }
    link_dir(&main, &own)
}

fn share_state(account: &Account) {
    let mut busy = None;
    for name in SHARED_STATE {
        match share_one(account, name, &mut busy) {
            // Two starts at once (an IDE that reopens its sessions) both make the link; one wins.
            Err(e) if e.kind() != io::ErrorKind::AlreadyExists => eprintln!("claude-accounts: could not share {name}: {e}"),
            _ => {}
        }
    }
    if busy == Some(true) {
        eprintln!(
            "claude-accounts: {} has a running session, so its {} move to {} at a later start",
            account.name,
            SHARED_STATE.join(", "),
            tilde(&paths().main_dir)
        );
    }
}

// ---- MCP servers ----

fn object<'a>(value: &'a mut Value, key: &str) -> Option<&'a mut Map<String, Value>> {
    let map = value.as_object_mut()?;
    let slot = map.entry(key.to_string()).or_insert_with(|| Value::Object(Map::new()));
    if !slot.is_object() {
        *slot = Value::Object(Map::new());
    }
    slot.as_object_mut()
}

/// Adds the main account's user- and local-scope MCP servers to the account's own. The file
/// is Claude's, so it is written only when something is in fact new.
fn sync_mcp(account: &Account) {
    let Some(src) = read_json(&paths().main_json) else { return };
    let file = account.dir.join(".claude.json");
    let before = if file.exists() {
        match read_json(&file) {
            Some(v) if v.is_object() => v,
            _ => return,
        }
    } else {
        Value::Object(Map::new())
    };
    let mut dst = before.clone();
    if let Some(servers) = src.get("mcpServers").and_then(Value::as_object).filter(|s| !s.is_empty()) {
        if let Some(mine) = object(&mut dst, "mcpServers") {
            mine.extend(servers.clone());
        }
    }
    for (project, config) in src.get("projects").and_then(Value::as_object).into_iter().flatten() {
        let Some(servers) = config.get("mcpServers").and_then(Value::as_object).filter(|s| !s.is_empty()) else { continue };
        let Some(projects) = object(&mut dst, "projects") else { continue };
        let entry = projects.entry(project.clone()).or_insert_with(|| Value::Object(Map::new()));
        if let Some(mine) = object(entry, "mcpServers") {
            mine.extend(servers.clone());
        }
    }
    if dst == before {
        return;
    }
    if let Err(e) = write_atomic(&file, pretty(&dst).as_bytes(), Some(0o600)) {
        eprintln!("claude-accounts: MCP sync skipped: {e}");
    }
}
