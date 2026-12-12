//! Where things are, and how two paths are compared.

use std::env;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;

pub const PROJECT_FILE: &str = ".claudes";
pub const BINARY: &str = if cfg!(windows) { "claude-accounts.exe" } else { "claude-accounts" };

pub struct Paths {
    pub home: PathBuf,
    pub state: PathBuf,
    pub accounts: PathBuf,
    pub default: PathBuf,
    pub map: PathBuf,
    pub share: PathBuf,
    pub usage: PathBuf,
    pub statusline: PathBuf,
    /// Holds the binary, and a "claude" for programs that start it without the shell.
    pub bin: PathBuf,
    pub main_dir: PathBuf,
    pub main_json: PathBuf,
    pub settings: PathBuf,
}

pub fn paths() -> &'static Paths {
    static PATHS: OnceLock<Paths> = OnceLock::new();
    PATHS.get_or_init(|| {
        let var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
        let home = match env::var_os(var).filter(|v| !v.is_empty()) {
            Some(v) => PathBuf::from(v),
            None => {
                eprintln!("claude-accounts: {var} is not set");
                std::process::exit(1);
            }
        };
        let state = env::var_os("CLAUDE_ACCOUNTS_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".claude-accounts"));
        let main_dir = home.join(".claude");
        Paths {
            accounts: state.join("accounts"),
            default: state.join("default"),
            map: state.join("map"),
            share: state.join("share-mcp"),
            usage: state.join("usage"),
            statusline: state.join("statusline-original.json"),
            bin: state.join("bin"),
            main_json: home.join(".claude.json"),
            settings: main_dir.join("settings.json"),
            main_dir,
            state,
            home,
        }
    })
}

/// "~/x" for a path under the home folder, for messages.
pub fn tilde(p: &Path) -> String {
    match p.strip_prefix(&paths().home) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".to_string(),
        Ok(rest) => format!("~{}{}", std::path::MAIN_SEPARATOR, rest.display()),
        Err(_) => p.display().to_string(),
    }
}

// Windows gives canonical paths as \\?\C:\..., which reads badly and compares unequal to the
// same path written plainly.
#[cfg(windows)]
fn simplify(p: PathBuf) -> PathBuf {
    let text = p.to_string_lossy().into_owned();
    match text.strip_prefix(r"\\?\") {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => PathBuf::from(rest),
        _ => p,
    }
}

#[cfg(not(windows))]
fn simplify(p: PathBuf) -> PathBuf {
    p
}

/// The real path of what exists, with the part that does not exist yet added as written.
pub fn realish(p: &Path) -> PathBuf {
    match fs::canonicalize(p) {
        Ok(real) => simplify(real),
        Err(_) => match (p.parent(), p.file_name()) {
            (Some(parent), Some(name)) if !parent.as_os_str().is_empty() => realish(parent).join(name),
            _ => p.to_path_buf(),
        },
    }
}

fn expand_tilde(p: &Path) -> PathBuf {
    let text = p.to_string_lossy();
    match text.strip_prefix('~') {
        Some("") => paths().home.clone(),
        Some(rest) if rest.starts_with('/') || rest.starts_with('\\') => paths().home.join(&rest[1..]),
        _ => p.to_path_buf(),
    }
}

/// One spelling for a folder: absolute, without "." and "..", symlinks resolved.
pub fn norm(p: impl AsRef<Path>) -> PathBuf {
    let p = expand_tilde(p.as_ref());
    let absolute = if p.is_absolute() { p } else { env::current_dir().unwrap_or_default().join(p) };
    let mut lexical = PathBuf::new();
    for part in absolute.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                lexical.pop();
            }
            other => lexical.push(other.as_os_str()),
        }
    }
    realish(&lexical)
}

fn folded(p: &Path) -> PathBuf {
    PathBuf::from(p.to_string_lossy().to_lowercase())
}

pub fn same_path(a: &Path, b: &Path) -> bool {
    if cfg!(windows) {
        folded(a) == folded(b)
    } else {
        a == b
    }
}

pub fn is_inside(dir: &Path, parent: &Path) -> bool {
    if cfg!(windows) {
        folded(dir).starts_with(folded(parent))
    } else {
        dir.starts_with(parent)
    }
}

pub fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || "_.@+-".contains(c))
}

pub fn dir_safe(name: &str) -> String {
    name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '-' }).collect()
}

/// The name Claude Code gives the folder of a project's sessions under `projects/`: the real
/// path with every character that is not a letter or a digit turned into "-". Past 200
/// characters Claude adds a hash of its own, so such a folder has no name that can be known
/// here.
pub fn project_dir_name(cwd: &Path) -> Option<String> {
    let real = realish(cwd);
    let name: String = real
        .to_string_lossy()
        .encode_utf16()
        .map(|unit| match u8::try_from(unit) {
            Ok(byte) if byte.is_ascii_alphanumeric() => byte as char,
            _ => '-',
        })
        .collect();
    (name.len() <= 200).then_some(name)
}
