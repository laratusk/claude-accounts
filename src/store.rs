//! The files under ~/.claude-accounts, and the .claudes file of a project.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;

use crate::paths::{dir_safe, is_inside, norm, paths, same_path, tilde, valid_name, PROJECT_FILE};

pub const DEFAULT_SWITCH_AT: f64 = 90.0;

pub type Res<T> = Result<T, String>;

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

pub fn read_tsv(file: &Path) -> Vec<Vec<String>> {
    let Ok(text) = fs::read_to_string(file) else { return Vec::new() };
    text.lines()
        .filter(|line| !line.is_empty())
        .map(|line| line.split('\t').map(str::to_string).collect::<Vec<_>>())
        .filter(|row| row.len() >= 2 && !row[0].is_empty())
        .collect()
}

/// Writes beside the file and renames over it, so a reader never sees half of it. A file that
/// is a link (a dotfiles setup) is written where the link points, and the mode of an existing
/// file is kept unless one is given.
pub fn write_atomic(file: &Path, content: &[u8], mode: Option<u32>) -> io::Result<()> {
    let file = fs::canonicalize(file).unwrap_or_else(|_| file.to_path_buf());
    let tmp = PathBuf::from(format!("{}.{}.tmp", file.display(), std::process::id()));
    #[cfg(unix)]
    let mode = {
        use std::os::unix::fs::PermissionsExt;
        mode.or_else(|| fs::metadata(&file).ok().map(|m| m.permissions().mode() & 0o777))
    };
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    if let Some(mode) = mode {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(mode);
    }
    let written = options.open(&tmp).and_then(|mut f| f.write_all(content));
    #[cfg(unix)]
    let written = written.and_then(|()| match mode {
        Some(mode) => {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&tmp, fs::Permissions::from_mode(mode))
        }
        None => Ok(()),
    });
    #[cfg(not(unix))]
    let _ = mode;
    written.and_then(|()| fs::rename(&tmp, &file)).inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
}

pub fn write_tsv(file: &Path, rows: &[Vec<String>]) -> io::Result<()> {
    let mut text = rows.iter().map(|row| row.join("\t")).collect::<Vec<_>>().join("\n");
    if !rows.is_empty() {
        text.push('\n');
    }
    write_atomic(file, text.as_bytes(), None)
}

pub fn read_json(file: &Path) -> Option<Value> {
    serde_json::from_slice(&fs::read(file).ok()?).ok()
}

pub fn pretty(value: &Value) -> String {
    serde_json::to_string_pretty(value).unwrap_or_else(|_| "{}".to_string())
}

pub fn io_err(what: &str, e: io::Error) -> String {
    format!("{what}: {e}")
}

pub fn init() -> Res<()> {
    let p = paths();
    fs::create_dir_all(&p.usage).map_err(|e| io_err(&tilde(&p.usage), e))?;
    if read_tsv(&p.accounts).is_empty() {
        write_tsv(&p.accounts, &[vec!["main".to_string(), p.main_dir.display().to_string()]]).map_err(|e| io_err("accounts", e))?;
        fs::write(&p.default, "main\n").map_err(|e| io_err("default", e))?;
    }
    for file in [&p.map, &p.share] {
        if !file.exists() {
            fs::write(file, "").map_err(|e| io_err(&tilde(file), e))?;
        }
    }
    Ok(())
}

#[derive(Clone, Debug)]
pub struct Account {
    pub name: String,
    pub dir: PathBuf,
}

impl Account {
    pub fn is_main(&self) -> bool {
        same_path(&norm(&self.dir), &norm(&paths().main_dir))
    }

    pub fn json_path(&self) -> PathBuf {
        if self.is_main() {
            paths().main_json.clone()
        } else {
            self.dir.join(".claude.json")
        }
    }

    pub fn email(&self) -> String {
        read_json(&self.json_path())
            .and_then(|j| j.pointer("/oauthAccount/emailAddress").and_then(Value::as_str).map(str::to_string))
            .unwrap_or_default()
    }

    pub fn label(&self) -> String {
        let mail = self.email();
        if !mail.is_empty() && mail != self.name {
            format!("{} <{}>", self.name, mail)
        } else {
            self.name.clone()
        }
    }

    /// Whether the main account's MCP servers are merged into this one on launch.
    pub fn shares_mcp(&self) -> bool {
        if self.is_main() {
            return true;
        }
        read_tsv(&paths().share).into_iter().rfind(|row| row[0] == self.name).is_none_or(|row| row[1] == "yes")
    }
}

pub fn accounts() -> Vec<Account> {
    read_tsv(&paths().accounts).into_iter().map(|row| Account { name: row[0].clone(), dir: PathBuf::from(&row[1]) }).collect()
}

pub fn write_accounts(list: &[Account]) -> Res<()> {
    let rows: Vec<Vec<String>> = list.iter().map(|a| vec![a.name.clone(), a.dir.display().to_string()]).collect();
    write_tsv(&paths().accounts, &rows).map_err(|e| io_err("accounts", e))
}

pub fn by_name(name: &str) -> Option<Account> {
    accounts().into_iter().find(|a| a.name == name)
}

/// An account by its alias, or by the email it is logged in with.
pub fn resolve_account(id: &str) -> Option<Account> {
    if id.is_empty() {
        return None;
    }
    by_name(id).or_else(|| {
        let wanted = id.to_lowercase();
        accounts().into_iter().find(|a| a.email().to_lowercase() == wanted)
    })
}

pub fn require_account(id: Option<&str>) -> Res<Account> {
    resolve_account(id.unwrap_or(""))
        .ok_or_else(|| format!("Account not found: {} (use an alias or an email from \"claude-accounts list\")", id.unwrap_or("")))
}

/// The account a running Claude belongs to, from its CLAUDE_CONFIG_DIR.
pub fn account_for_config_dir(dir: Option<&str>) -> Option<Account> {
    let target = match dir.filter(|d| !d.is_empty()) {
        Some(dir) => norm(dir),
        None => norm(&paths().main_dir),
    };
    accounts().into_iter().find(|a| same_path(&norm(&a.dir), &target))
}

pub fn default_account() -> Option<Account> {
    let name = fs::read_to_string(&paths().default).unwrap_or_default();
    by_name(name.trim()).or_else(|| accounts().into_iter().next())
}

pub fn set_kv(file: &Path, key: &str, value: Option<&str>) -> Res<()> {
    let mut rows: Vec<Vec<String>> = read_tsv(file).into_iter().filter(|row| row[0] != key).collect();
    if let Some(value) = value {
        rows.push(vec![key.to_string(), value.to_string()]);
    }
    write_tsv(file, &rows).map_err(|e| io_err(&tilde(file), e))
}

pub fn add_account(name: &str, dir: Option<&str>) -> Res<Account> {
    if !valid_name(name) {
        return Err("Account name may only contain letters, digits and . _ - @ +".to_string());
    }
    if resolve_account(name).is_some() {
        return Err(format!("Account \"{name}\" already exists"));
    }
    let resolved = match dir.filter(|d| !d.is_empty()) {
        Some(dir) => norm(dir),
        None => norm(paths().home.join(format!(".claude-{}", dir_safe(name)))),
    };
    let mut list = accounts();
    if let Some(owner) = list.iter().find(|a| same_path(&norm(&a.dir), &resolved)) {
        return Err(format!("{} already belongs to \"{}\"", tilde(&resolved), owner.name));
    }
    let account = Account { name: name.to_string(), dir: resolved };
    list.push(account.clone());
    write_accounts(&list)?;
    eprintln!("Added: {} -> {}", name, tilde(&account.dir));
    Ok(account)
}

// ---- the .claudes file of a project ----

#[derive(Clone, Debug)]
pub struct Project {
    pub file: PathBuf,
    pub dir: PathBuf,
    pub account: String,
    pub fallback: Vec<String>,
    /// A percentage of a usage window, or None for "never offer a switch".
    pub switch_at: Option<f64>,
}

pub fn find_project_file(start: &Path) -> Option<PathBuf> {
    let mut dir = norm(start);
    loop {
        let file = dir.join(PROJECT_FILE);
        if file.is_file() {
            return Some(file);
        }
        if !dir.pop() {
            return None;
        }
    }
}

pub fn parse_switch_at(value: Option<&str>) -> Res<Option<f64>> {
    let text = value.unwrap_or("").trim().to_lowercase();
    match text.as_str() {
        "" => Ok(Some(DEFAULT_SWITCH_AT)),
        "off" | "never" | "no" => Ok(None),
        "limit" | "100" | "100%" => Ok(Some(100.0)),
        other => match other.replace('%', "").parse::<f64>() {
            Ok(n) if n.is_finite() && n > 0.0 && n <= 100.0 => Ok(Some(n)),
            _ => Err(format!("Invalid switch-at value: {} (use e.g. 90%, limit or off)", value.unwrap_or(""))),
        },
    }
}

/// "key = value" or "key: value", with "#" comments. Returns the key in lower case.
fn parse_line(line: &str) -> Option<(String, String)> {
    // A comment is "#" at the start of the line, or "#" after whitespace.
    let mut text = line;
    let bytes = line.as_bytes();
    if let Some(hash) = (0..bytes.len()).find(|&i| bytes[i] == b'#' && (i == 0 || bytes[i - 1].is_ascii_whitespace())) {
        text = &line[..hash];
    }
    let text = text.trim();
    let key_len = text.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-')).unwrap_or(text.len());
    let (key, rest) = text.split_at(key_len);
    if !key.starts_with(|c: char| c.is_ascii_alphabetic()) {
        return None;
    }
    let rest = rest.trim_start();
    let value = rest.strip_prefix('=').or_else(|| rest.strip_prefix(':'))?;
    Some((key.to_lowercase(), value.trim().to_string()))
}

pub fn read_project(start: &Path) -> Res<Option<Project>> {
    let Some(file) = find_project_file(start) else { return Ok(None) };
    let mut account = String::new();
    let mut fallback = String::new();
    let mut switch_at = None;
    for line in fs::read_to_string(&file).unwrap_or_default().lines() {
        match parse_line(line) {
            Some((key, value)) if key == "account" => account = value,
            Some((key, value)) if key == "fallback" => fallback = value,
            Some((key, value)) if key == "switch-at" || key == "switch_at" => switch_at = Some(value),
            _ => {}
        }
    }
    Ok(Some(Project {
        dir: file.parent().map(Path::to_path_buf).unwrap_or_default(),
        file,
        account,
        fallback: fallback.split(|c: char| c.is_whitespace() || c == ',').filter(|s| !s.is_empty()).map(str::to_string).collect(),
        switch_at: parse_switch_at(switch_at.as_deref())?,
    }))
}

fn sets_key(line: &str, key: &str) -> bool {
    let line = line.trim_start().to_lowercase();
    [key.to_string(), key.replace('-', "_")]
        .iter()
        .any(|k| line.strip_prefix(k.as_str()).is_some_and(|rest| rest.trim_start().starts_with(['=', ':'])))
}

/// Sets, or with None removes, one key of the nearest .claudes file (a new one in `dir`
/// otherwise). Other lines stay as they are.
pub fn write_project_key(dir: &Path, key: &str, value: Option<&str>) -> Res<PathBuf> {
    let file = find_project_file(dir).unwrap_or_else(|| norm(dir).join(PROJECT_FILE));
    let text = fs::read_to_string(&file).unwrap_or_default();
    let mut lines: Vec<String> =
        if file.exists() { text.split('\n').map(|l| l.trim_end_matches('\r').to_string()).collect() } else { Vec::new() };
    let at = lines.iter().position(|line| sets_key(line, key));
    match (value, at) {
        (None, Some(i)) => {
            lines.remove(i);
        }
        (None, None) => {}
        (Some(value), Some(i)) => lines[i] = format!("{key} = {value}"),
        (Some(value), None) => {
            while lines.last().is_some_and(String::is_empty) {
                lines.pop();
            }
            lines.push(format!("{key} = {value}"));
        }
    }
    if lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    write_atomic(&file, format!("{}\n", lines.join("\n")).as_bytes(), None).map_err(|e| io_err(&tilde(&file), e))?;
    Ok(file)
}

fn map_account_for_dir(dir: &Path) -> Option<Account> {
    let target = norm(dir);
    let mut best: Option<(usize, Account)> = None;
    for row in read_tsv(&paths().map) {
        let Some(account) = resolve_account(&row[1]) else { continue };
        let bound = norm(&row[0]);
        let depth = bound.as_os_str().len();
        if is_inside(&target, &bound) && best.as_ref().is_none_or(|(len, _)| depth > *len) {
            best = Some((depth, account));
        }
    }
    best.map(|(_, account)| account)
}

pub struct Resolved {
    pub account: Option<Account>,
    pub source: Option<String>,
    pub project: Option<Project>,
}

/// The account of a folder: the nearest .claudes, then the central map.
pub fn resolve_for_dir(dir: &Path) -> Res<Resolved> {
    let project = read_project(dir)?;
    if let Some(p) = project.as_ref().filter(|p| !p.account.is_empty()) {
        if let Some(account) = resolve_account(&p.account) {
            return Ok(Resolved { account: Some(account), source: Some(tilde(&p.file)), project });
        }
        eprintln!("claude-accounts: {} names unknown account \"{}\"", tilde(&p.file), p.account);
    }
    match map_account_for_dir(dir) {
        Some(account) => Ok(Resolved { account: Some(account), source: Some("central map".to_string()), project }),
        None => Ok(Resolved { account: None, source: None, project }),
    }
}
