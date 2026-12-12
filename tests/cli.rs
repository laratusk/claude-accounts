//! The program as a whole, in a home folder of its own, with a fake `claude` on PATH that
//! writes down how it was started.

use std::ffi::OsString;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::{json, Value};

const SHELL: &str = if cfg!(windows) { "powershell" } else { "zsh" };
const EXE: &str = env!("CARGO_BIN_EXE_claude-accounts");

struct Out {
    code: i32,
    out: String,
    err: String,
}

impl Out {
    fn all(&self) -> String {
        format!("{}{}", self.out, self.err)
    }
}

struct Sandbox {
    root: PathBuf,
    home: PathBuf,
    bin: PathBuf,
    proj: PathBuf,
    log: PathBuf,
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn write(path: impl AsRef<Path>, text: &str) {
    let path = path.as_ref();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn read(path: impl AsRef<Path>) -> String {
    fs::read_to_string(path.as_ref()).unwrap_or_else(|e| panic!("{}: {e}", path.as_ref().display()))
}

fn read_json(path: impl AsRef<Path>) -> Value {
    serde_json::from_str(&read(path)).unwrap()
}

fn is_link(path: impl AsRef<Path>) -> bool {
    fs::symlink_metadata(path).unwrap().file_type().is_symlink()
}

/// The folder Claude Code keeps a project's sessions in, as claude-accounts must name it.
fn project_dir_name(cwd: &Path) -> String {
    let real = fs::canonicalize(cwd).unwrap();
    let text = real.to_string_lossy();
    let text = text.strip_prefix(r"\\?\").unwrap_or(&text);
    text.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect()
}

impl Sandbox {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root =
            std::env::temp_dir().join(format!("claude-accounts-test-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::SeqCst)));
        let _ = fs::remove_dir_all(&root);
        let s = Sandbox { home: root.join("home"), bin: root.join("bin"), proj: root.join("proj"), log: root.join("calls.log"), root };
        fs::create_dir_all(s.home.join(".claude").join("skills")).unwrap();
        fs::create_dir_all(&s.bin).unwrap();
        fs::create_dir_all(s.proj.join("deep").join("er")).unwrap();
        write(s.home.join(".claude").join("CLAUDE.md"), "# shared\n");
        write(
            s.home.join(".claude").join("settings.json"),
            &json!({ "statusLine": { "type": "command", "command": "echo ORIGINAL" }, "hooks": { "Stop": [{ "hooks": [{ "type": "command", "command": "true" }] }] } }).to_string(),
        );
        write(
            s.home.join(".claude.json"),
            &json!({
                "oauthAccount": { "emailAddress": "work@corp.com" },
                "mcpServers": { "shared": { "type": "http", "url": "https://example.invalid/mcp" } },
                "projects": { s.proj.to_string_lossy(): { "mcpServers": { "local": { "type": "stdio", "command": "x" } } } },
            })
            .to_string(),
        );
        if cfg!(windows) {
            write(
                s.bin.join("claude.cmd"),
                "@echo off\r\necho dir=%CLAUDE_CONFIG_DIR% mem=%CLAUDE_CODE_REMOTE_MEMORY_DIR% args=%*>> \"%FAKE_LOG%\"\r\n",
            );
        } else {
            write(
                s.bin.join("claude"),
                "#!/bin/sh\necho \"dir=${CLAUDE_CONFIG_DIR} mem=${CLAUDE_CODE_REMOTE_MEMORY_DIR} args=$*\" >> \"$FAKE_LOG\"\n",
            );
            make_executable(&s.bin.join("claude"));
        }
        s
    }

    /// A sandbox after `install`, with the main account renamed to "company" and a second
    /// account "personal" that is logged in as me@home.com.
    fn with_accounts() -> Self {
        let s = Sandbox::new();
        assert_eq!(s.ca(&["install", SHELL]).code, 0);
        assert_eq!(s.ca(&["rename", "main", "company"]).code, 0);
        assert_eq!(s.ca(&["add", "personal"]).code, 0);
        write(s.personal().join(".claude.json"), &json!({ "oauthAccount": { "emailAddress": "me@home.com" } }).to_string());
        s
    }

    fn main(&self) -> PathBuf {
        self.home.join(".claude")
    }

    fn personal(&self) -> PathBuf {
        self.home.join(".claude-personal")
    }

    fn state(&self) -> PathBuf {
        self.home.join(".claude-accounts")
    }

    fn shim(&self) -> PathBuf {
        self.state().join("bin").join("claude")
    }

    fn rc(&self) -> PathBuf {
        if cfg!(windows) {
            self.home.join("Documents").join("PowerShell").join("Microsoft.PowerShell_profile.ps1")
        } else {
            self.home.join(".zshrc")
        }
    }

    fn path_var(&self, first: &[&Path]) -> OsString {
        let mut dirs: Vec<PathBuf> = first.iter().map(|p| p.to_path_buf()).collect();
        dirs.push(self.bin.clone());
        dirs.extend(std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()));
        std::env::join_paths(dirs).unwrap()
    }

    fn start(&self, program: &Path, args: &[&str], cwd: &Path, input: Option<&str>, extra: &[(&str, &str)]) -> Out {
        let mut cmd = Command::new(program);
        cmd.args(args).current_dir(cwd);
        for name in ["CLAUDE_CONFIG_DIR", "CLAUDE_ACCOUNTS_HOME", "ZDOTDIR", "CLAUDE_CODE_REMOTE_MEMORY_DIR"] {
            cmd.env_remove(name);
        }
        cmd.env("HOME", &self.home)
            .env("USERPROFILE", &self.home)
            .env("PATH", self.path_var(&[]))
            .env("SHELL", "/bin/zsh")
            .env("FAKE_LOG", &self.log);
        for (name, value) in extra {
            cmd.env(name, value);
        }
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = cmd.spawn().unwrap_or_else(|e| panic!("{}: {e}", program.display()));
        child.stdin.take().unwrap().write_all(input.unwrap_or("").as_bytes()).ok();
        let done = child.wait_with_output().unwrap();
        Out {
            code: done.status.code().unwrap_or(-1),
            out: String::from_utf8_lossy(&done.stdout).into_owned(),
            err: String::from_utf8_lossy(&done.stderr).into_owned(),
        }
    }

    fn ca(&self, args: &[&str]) -> Out {
        self.start(Path::new(EXE), args, &self.root, None, &[])
    }

    fn ca_in(&self, cwd: &Path, args: &[&str]) -> Out {
        self.start(Path::new(EXE), args, cwd, None, &[])
    }

    fn calls(&self) -> Vec<String> {
        fs::read_to_string(&self.log).unwrap_or_default().lines().filter(|l| !l.is_empty()).map(str::to_string).collect()
    }

    fn forget_calls(&self) {
        let _ = fs::remove_file(&self.log);
    }
}

#[cfg(unix)]
fn make_executable(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

#[cfg(not(unix))]
fn make_executable(_: &Path) {}

#[cfg(unix)]
fn same_file(a: impl AsRef<Path>, b: impl AsRef<Path>) -> bool {
    use std::os::unix::fs::MetadataExt;
    let (a, b) = (fs::metadata(a).unwrap(), fs::metadata(b).unwrap());
    a.dev() == b.dev() && a.ino() == b.ino()
}

#[test]
fn first_run_seeds_the_main_account() {
    let s = Sandbox::new();
    let r = s.ca(&["list"]);
    assert_eq!(r.code, 0, "{}", r.all());
    assert!(r.out.contains("main") && r.out.contains("work@corp.com"), "{}", r.out);
    assert!(r.out.contains("(default)"));
    assert!(r.out.contains("(none)"));
}

#[test]
fn install_puts_everything_in_place_once() {
    let s = Sandbox::new();
    assert_eq!(s.ca(&["install", SHELL]).code, 0);
    let again = s.ca(&["install", SHELL]);
    assert_eq!(again.code, 0, "{}", again.all());

    let rc = read(s.rc());
    assert_eq!(rc.matches("# >>> claude-accounts >>>").count(), 1);
    if cfg!(windows) {
        assert!(rc.contains("function claudes { & '") && rc.contains("' pick @args }"), "{rc}");
    } else {
        assert!(rc.contains("export PATH=\"$HOME/.claude-accounts/bin:$PATH\"\n"), "{rc}");
        assert!(rc.contains("claude() { \"$HOME/.claude-accounts/bin/claude-accounts\" run \"$@\"; }\n"), "{rc}");
        assert!(rc.contains("claudes() { \"$HOME/.claude-accounts/bin/claude-accounts\" pick \"$@\"; }\n"), "{rc}");
    }

    let settings = read_json(s.main().join("settings.json"));
    let statusline = settings["statusLine"]["command"].as_str().unwrap();
    assert!(statusline.ends_with("\" statusline") && statusline.contains("/.claude-accounts/bin/claude-accounts"), "{statusline}");
    assert!(!statusline.contains('\\'), "the commands in settings.json use forward slashes");
    assert_eq!(settings["hooks"]["Stop"].as_array().unwrap().len(), 1);
    assert_eq!(settings["hooks"]["StopFailure"].as_array().unwrap().len(), 1);
    assert_eq!(settings["hooks"]["StopFailure"][0]["matcher"], "rate_limit");
    assert!(s.state().join("settings.backup.json").exists());
    assert_eq!(read_json(s.state().join("statusline-original.json"))["statusLine"]["command"], "echo ORIGINAL");

    // The installed program is a copy that runs on its own.
    let installed = s.state().join("bin").join(if cfg!(windows) { "claude-accounts.exe" } else { "claude-accounts" });
    let r = s.start(&installed, &["list"], &s.root, None, &[]);
    assert_eq!(r.code, 0, "{}", r.all());
    #[cfg(unix)]
    assert_eq!(fs::read_link(s.shim()).unwrap(), Path::new("claude-accounts"));
}

#[test]
fn install_takes_over_from_the_node_version() {
    let s = Sandbox::new();
    let old = |args: &str| format!("node \"{}/claude-accounts.mjs\" {args}", s.state().display());
    write(
        s.main().join("settings.json"),
        &json!({
            "model": "x",
            "statusLine": { "type": "command", "command": old("statusline") },
            "hooks": { "StopFailure": [{ "matcher": "rate_limit", "hooks": [{ "type": "command", "command": old("hook stop-failure") }] }] },
            "theme": "dark",
        })
        .to_string(),
    );
    write(
        s.state().join("statusline-original.json"),
        &json!({ "statusLine": { "type": "command", "command": "echo ORIGINAL" } }).to_string(),
    );
    write(
        s.rc(),
        "export A=1\n\n# >>> claude-accounts >>>\nclaude() { node \"$HOME/.claude-accounts/claude-accounts.mjs\" run \"$@\"; }\n# <<< claude-accounts <<<\n\nexport B=2\n",
    );
    assert_eq!(s.ca(&["install", SHELL]).code, 0);

    let text = read(s.main().join("settings.json"));
    assert!(!text.contains("claude-accounts.mjs"), "{text}");
    let settings: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(settings["hooks"]["StopFailure"].as_array().unwrap().len(), 1);
    assert_eq!(
        settings.as_object().unwrap().keys().collect::<Vec<_>>(),
        ["model", "statusLine", "hooks", "theme"],
        "the keys keep their order"
    );
    assert_eq!(
        read_json(s.state().join("statusline-original.json"))["statusLine"]["command"],
        "echo ORIGINAL",
        "the statusline from before the first install is still known"
    );
    let rc = read(s.rc());
    assert!(!rc.contains("node "), "{rc}");
    assert!(rc.starts_with("export A=1\n\nexport B=2\n\n# >>> claude-accounts >>>\n"), "{rc}");
}

#[test]
fn accounts_can_be_added_renamed_and_found_by_email() {
    let s = Sandbox::with_accounts();
    assert_eq!(s.ca(&["add", "side@gmail.com"]).code, 0);
    assert_ne!(s.ca(&["add", "personal"]).code, 0);
    assert_ne!(s.ca(&["add", "bad name"]).code, 0);
    let list = s.ca(&["list"]).out;
    let line =
        |name: &str| list.lines().find(|l| l.trim_start().starts_with(name)).unwrap_or_else(|| panic!("{name} in {list}")).to_string();
    assert!(line("company").contains("work@corp.com"));
    assert!(line("personal").contains("me@home.com"));
    assert!(line("side@gmail.com").contains("(not logged in)"));
    assert_eq!(s.ca(&["default", "me@home.com"]).code, 0);
    assert!(s.ca(&["list"]).out.lines().any(|l| l.contains("personal") && l.contains("(default)")));
    assert_eq!(s.ca(&["default", "company"]).code, 0);
    assert_ne!(s.ca(&["rename", "personal", "company"]).code, 0);
}

#[test]
fn the_project_file_is_written_by_use_fallback_and_switch_at() {
    let s = Sandbox::with_accounts();
    assert_eq!(s.ca(&["add", "side@gmail.com"]).code, 0);
    assert_eq!(s.ca_in(&s.proj, &["use", "work@corp.com"]).code, 0);
    assert_eq!(s.ca_in(&s.proj, &["fallback", "me@home.com", "side@gmail.com"]).code, 0);
    assert_eq!(s.ca_in(&s.proj, &["switch-at", "80%"]).code, 0);
    assert_ne!(s.ca_in(&s.proj, &["switch-at", "150"]).code, 0);
    assert_ne!(s.ca_in(&s.proj, &["fallback", "nobody"]).code, 0);
    assert_eq!(read(s.proj.join(".claudes")), "account = work@corp.com\nfallback = me@home.com, side@gmail.com\nswitch-at = 80%\n");

    let status = s.ca_in(&s.proj.join("deep").join("er"), &["status"]).out;
    assert!(status.lines().any(|l| l.starts_with("Account:   company <work@corp.com>  via ") && l.ends_with(".claudes")), "{status}");
    assert!(status.contains("Switch at: 80%"));

    // Comments, either separator, and a key that is replaced where it stands.
    write(s.proj.join(".claudes"), "# who pays\naccount: personal   # for now\n\nswitch_at = off\n");
    assert_eq!(s.ca_in(&s.proj, &["switch-at", "limit"]).code, 0);
    assert_eq!(read(s.proj.join(".claudes")), "# who pays\naccount: personal   # for now\n\nswitch-at = limit\n");
    let status = s.ca_in(&s.proj, &["status"]).out;
    assert!(status.contains("Account:   personal <me@home.com>") && status.contains("Switch at: limit"), "{status}");
    assert_eq!(s.ca_in(&s.proj, &["fallback", "none"]).code, 0);
}

#[test]
fn a_run_without_a_terminal_uses_the_account_of_the_folder() {
    let s = Sandbox::with_accounts();
    assert_eq!(s.ca_in(&s.proj, &["use", "company"]).code, 0);
    assert_eq!(s.ca_in(&s.proj, &["run", "-p", "hi"]).code, 0);
    assert_eq!(s.ca_in(&s.proj, &["use", "personal"]).code, 0);
    assert_eq!(s.ca_in(&s.proj, &["run", "-p", "hi"]).code, 0);
    let calls = s.calls();
    assert!(calls[0] == "dir= mem= args=-p hi" || calls[0].starts_with("dir=%CLAUDE_CONFIG_DIR%"), "{}", calls[0]);
    assert!(calls[1].contains(".claude-personal mem="), "{}", calls[1]);
    assert!(calls[1].ends_with(".claude args=-p hi"), "memory stays in the main profile: {}", calls[1]);
}

#[test]
fn a_profile_shares_the_setup_and_the_mcp_servers() {
    let s = Sandbox::with_accounts();
    write(s.personal().join(".claude.json"), "{\"z\": 1.50, \"oauthAccount\": {\"emailAddress\": \"me@home.com\"}, \"a\": 2}");
    assert_eq!(s.ca_in(&s.proj, &["use", "personal"]).code, 0);
    assert_eq!(s.ca_in(&s.proj, &["run", "-p", "x"]).code, 0);
    assert!(s.personal().join("CLAUDE.md").exists());
    assert!(s.personal().join("skills").exists());
    let text = read(s.personal().join(".claude.json"));
    let j: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(j["oauthAccount"]["emailAddress"], "me@home.com");
    assert!(j["mcpServers"]["shared"].is_object());
    assert!(j["projects"][s.proj.to_string_lossy().as_ref()]["mcpServers"]["local"].is_object());
    assert!(text.contains("\"z\": 1.50"), "numbers are written back as they were: {text}");
    assert!(
        text.find("\"z\"").unwrap() < text.find("\"oauthAccount\"").unwrap()
            && text.find("\"oauthAccount\"").unwrap() < text.find("\"a\"").unwrap()
    );

    // Claude's file is left alone when there is nothing new to add.
    write(s.personal().join(".claude.json"), &text.replace("  ", "\t"));
    assert_eq!(s.ca_in(&s.proj, &["run", "-p", "x"]).code, 0);
    assert_eq!(read(s.personal().join(".claude.json")), text.replace("  ", "\t"));
}

#[test]
fn sharing_off_stops_the_mcp_merge() {
    let s = Sandbox::with_accounts();
    assert_eq!(s.ca(&["add", "side@gmail.com"]).code, 0);
    assert_eq!(s.ca(&["share", "side@gmail.com", "off"]).code, 0);
    let other = s.root.join("other");
    fs::create_dir_all(&other).unwrap();
    assert_eq!(s.ca(&["bind", "side@gmail.com", &other.to_string_lossy()]).code, 0);
    assert_eq!(s.ca_in(&other, &["run", "-p", "x"]).code, 0);
    let dir = s.home.join(".claude-side-gmail-com");
    assert!(dir.join("CLAUDE.md").exists());
    assert!(!dir.join(".claude.json").exists());
    assert!(s.ca(&["list"]).out.lines().any(|l| l.contains("side@gmail.com") && l.contains("mcp:separate")));
    assert_ne!(s.ca(&["share", "company", "off"]).code, 0);
}

#[test]
fn the_project_file_beats_the_central_map() {
    let s = Sandbox::with_accounts();
    assert_eq!(s.ca(&["add", "side"]).code, 0);
    assert_eq!(s.ca_in(&s.proj, &["use", "personal"]).code, 0);
    assert_eq!(s.ca(&["bind", "side", &s.proj.to_string_lossy()]).code, 0);
    assert!(s.ca_in(&s.proj, &["status"]).out.contains("personal"));
    fs::remove_file(s.proj.join(".claudes")).unwrap();
    let status = s.ca_in(&s.proj.join("deep"), &["status"]).out;
    assert!(status.contains("Account:   side  via central map"), "{status}");
    assert_eq!(s.ca(&["unbind", &s.proj.to_string_lossy()]).code, 0);
    assert!(s.ca(&["unbind", &s.proj.to_string_lossy()]).err.contains("No binding"));
    assert!(s.ca_in(&s.proj, &["status"]).out.contains("(none - will ask)"));
}

#[test]
fn claudes_asks_and_remembers() {
    let s = Sandbox::with_accounts();
    // Account 2, keep MCP sharing as it is, remember in a .claudes file.
    let r = s.start(Path::new(EXE), &["pick", "-p", "x"], &s.proj, Some("2\n\n1\n"), &[]);
    assert_eq!(r.code, 0, "{}", r.all());
    assert!(r.err.contains("1) company <work@corp.com> (default)") && r.err.contains("2) personal <me@home.com>"), "{}", r.err);
    assert_eq!(read(s.proj.join(".claudes")), "account = personal\n");
    assert!(s.calls()[0].contains(".claude-personal mem="), "{:?}", s.calls());

    let r = s.start(Path::new(EXE), &["pick", "-p", "x"], &s.proj, Some("nobody\n"), &[]);
    assert_ne!(r.code, 0);
    assert!(r.err.contains("Invalid choice"), "{}", r.err);
}

#[cfg(unix)]
#[test]
fn the_claude_on_path_uses_the_account_of_the_folder_without_asking() {
    let s = Sandbox::with_accounts();
    assert_eq!(s.ca_in(&s.proj, &["use", "personal"]).code, 0);
    let deep = s.proj.join("deep").join("er");
    assert_eq!(s.start(&s.shim(), &["--session-id", "abc", "two words"], &deep, None, &[]).code, 0);
    assert_eq!(s.start(&s.shim(), &["--version"], &s.root, None, &[]).code, 0);
    assert_eq!(s.start(&s.shim(), &["-p", "x"], &s.proj, None, &[("CLAUDE_CONFIG_DIR", "/somewhere/else")]).code, 0);
    let calls = s.calls();
    assert!(calls[0].contains(".claude-personal mem="), "{}", calls[0]);
    assert!(calls[0].ends_with(".claude args=--session-id abc two words"), "{}", calls[0]);
    assert_eq!(calls[1], "dir= mem= args=--version", "an unbound folder gets the default account");
    assert_eq!(calls[2], "dir=/somewhere/else mem= args=-p x", "a profile that the caller chose is kept");
}

#[cfg(unix)]
#[test]
fn the_claude_on_path_refuses_an_unknown_account() {
    let s = Sandbox::with_accounts();
    write(s.proj.join(".claudes"), "account = nobody\n");
    let r = s.start(&s.shim(), &["-p", "x"], &s.proj, None, &[]);
    assert_ne!(r.code, 0);
    assert!(r.err.contains("names unknown account \"nobody\""), "{}", r.err);
    assert!(r.err.contains("Claude was not started"), "{}", r.err);
    assert!(s.calls().is_empty());
}

#[cfg(unix)]
#[test]
fn the_claude_on_path_is_never_taken_for_claude_itself() {
    let s = Sandbox::with_accounts();
    assert_eq!(s.ca_in(&s.proj, &["use", "personal"]).code, 0);
    let alias = s.root.join("alias");
    fs::create_dir_all(&alias).unwrap();
    std::os::unix::fs::symlink(s.shim(), alias.join("claude")).unwrap();
    let path = s.path_var(&[s.shim().parent().unwrap(), &alias]);
    let path = path.to_string_lossy();
    assert_eq!(s.start(&s.shim(), &["-p", "once"], &s.proj, None, &[("PATH", &path)]).code, 0);
    assert_eq!(s.start(Path::new(EXE), &["run", "-p", "twice"], &s.proj, None, &[("PATH", &path)]).code, 0);
    let calls = s.calls();
    assert_eq!(calls.len(), 2, "{calls:?}");
    assert!(calls[0].ends_with("args=-p once") && calls[1].ends_with("args=-p twice"));

    // With nothing else on PATH there is no Claude to start, and it says so.
    let only = std::env::join_paths([s.shim().parent().unwrap(), Path::new("/usr/bin"), Path::new("/bin")]).unwrap();
    let r = s.start(&s.shim(), &["-p", "x"], &s.proj, None, &[("PATH", &only.to_string_lossy())]);
    assert_ne!(r.code, 0);
    assert!(r.err.contains("claude executable not found on PATH"), "{}", r.err);
}

#[test]
fn the_statusline_records_usage_keeps_the_original_and_warns() {
    let s = Sandbox::with_accounts();
    assert_eq!(s.ca_in(&s.proj, &["use", "personal"]).code, 0);
    let resets = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() + 3600;
    let payload =
        json!({ "workspace": { "current_dir": s.proj }, "rate_limits": { "five_hour": { "used_percentage": 85, "resets_at": resets } } })
            .to_string();
    let personal = s.personal().to_string_lossy().into_owned();
    let r = s.start(Path::new(EXE), &["statusline"], &s.root, Some(&payload), &[("CLAUDE_CONFIG_DIR", &personal)]);
    assert_eq!(r.code, 0, "{}", r.all());
    assert_eq!(r.out.trim_end(), "ORIGINAL │ personal");
    assert_eq!(read_json(s.state().join("usage").join("personal.json"))["five_hour"]["used_percentage"], 85);
    assert!(s.ca(&["list"]).out.lines().any(|l| l.contains("personal") && l.contains("5h 85%")));

    assert_eq!(s.ca_in(&s.proj, &["switch-at", "80%"]).code, 0);
    let r = s.start(Path::new(EXE), &["statusline"], &s.root, Some(&payload), &[("CLAUDE_CONFIG_DIR", &personal)]);
    assert_eq!(r.out.trim_end(), "ORIGINAL │ personal ⚠ 85% - /exit to switch account");

    // The main account, and input that is not JSON.
    let r = s.start(Path::new(EXE), &["statusline"], &s.root, Some("not json"), &[]);
    assert_eq!((r.code, r.out.trim_end()), (0, "ORIGINAL │ company"));
}

#[test]
fn the_stop_failure_hook_marks_the_account_and_keeps_the_session() {
    let s = Sandbox::with_accounts();
    let personal = s.personal().to_string_lossy().into_owned();
    let payload = json!({ "error": "rate_limit", "session_id": "S1", "transcript_path": s.personal().join("projects").join("p").join("S1.jsonl"), "cwd": s.proj }).to_string();
    assert_eq!(s.start(Path::new(EXE), &["hook", "stop-failure"], &s.root, Some(&payload), &[("CLAUDE_CONFIG_DIR", &personal)]).code, 0);
    assert_eq!(read_json(s.state().join("usage").join("personal.json"))["limit_session"]["session_id"], "S1");
    assert!(s.ca(&["list"]).out.lines().any(|l| l.contains("personal") && l.contains("LIMIT")));
    assert_eq!(s.start(Path::new(EXE), &["hook", "stop-failure"], &s.root, Some("not json"), &[("CLAUDE_CONFIG_DIR", &personal)]).code, 0);
    assert_ne!(s.ca(&["hook", "nonsense"]).code, 1, "a hook never fails Claude");
}

#[test]
fn what_only_claude_writes_is_linked_and_projects_stays_a_real_folder() {
    let s = Sandbox::with_accounts();
    assert_eq!(s.ca_in(&s.proj, &["use", "personal"]).code, 0);
    assert_eq!(s.ca_in(&s.proj, &["run", "-p", "x"]).code, 0);
    for name in ["sessions", "tasks", "todos", "ide"] {
        let own = s.personal().join(name);
        assert!(is_link(&own) || cfg!(windows), "{name}");
        assert_eq!(fs::canonicalize(&own).unwrap(), fs::canonicalize(s.main().join(name)).unwrap(), "{name}");
    }
    // Claude's file tools refuse a path that leaves the profile through a link, so the
    // folder of the sessions is never one.
    fs::create_dir_all(s.personal().join("projects")).unwrap();
    assert_eq!(s.ca_in(&s.proj, &["run", "-p", "x"]).code, 0);
    assert!(!is_link(s.personal().join("projects")));
    for name in ["plans", "file-history"] {
        assert!(!s.personal().join(name).exists(), "{name}");
    }
}

#[test]
fn the_sessions_of_a_folder_are_one_set_of_files_for_every_account() {
    let s = Sandbox::with_accounts();
    assert_eq!(s.ca_in(&s.proj, &["use", "personal"]).code, 0);
    let name = project_dir_name(&s.proj);
    let (main, own) = (s.main().join("projects").join(&name), s.personal().join("projects").join(&name));
    write(main.join("in-main.jsonl"), "M\n");
    write(main.join("in-main").join("subagents").join("a.jsonl"), "sub\n");
    write(own.join("in-own.jsonl"), "O\n");
    write(main.join("grown.jsonl"), "A\n");
    write(own.join("grown.jsonl"), "A\nB\n");
    write(main.join("fork.jsonl"), "A\nX\n");
    write(own.join("fork.jsonl"), "A\nY\n");
    write(main.join("notes.txt"), "not a transcript\n");

    assert_eq!(s.ca_in(&s.proj.join("deep"), &["run", "-p", "x"]).code, 0, "a subfolder is another project to Claude");
    assert!(!own.join("in-main.jsonl").exists());
    assert_eq!(s.ca_in(&s.proj, &["run", "-p", "x"]).code, 0);

    assert_eq!(read(own.join("in-main.jsonl")), "M\n");
    assert_eq!(read(main.join("in-own.jsonl")), "O\n");
    assert!(!own.join("notes.txt").exists() && !own.join("in-main").exists(), "only the transcripts themselves are shared");
    assert_eq!(read(main.join("fork.jsonl")), "A\nX\n", "two different files stay two files");
    assert_eq!(read(own.join("fork.jsonl")), "A\nY\n");
    #[cfg(unix)]
    {
        assert!(same_file(main.join("in-main.jsonl"), own.join("in-main.jsonl")));
        assert!(same_file(main.join("in-own.jsonl"), own.join("in-own.jsonl")));
        assert_eq!(read(main.join("grown.jsonl")), "A\nB\n", "of two copies of one transcript the longer one is kept");
        assert!(same_file(main.join("grown.jsonl"), own.join("grown.jsonl")));
        assert!(!same_file(main.join("fork.jsonl"), own.join("fork.jsonl")));
    }
    // What one account appends, the other reads: it is one file.
    fs::OpenOptions::new().append(true).open(own.join("in-main.jsonl")).unwrap().write_all(b"more\n").unwrap();
    assert_eq!(read(main.join("in-main.jsonl")), "M\nmore\n");
    assert!(!is_link(main.join("in-own.jsonl")) && !is_link(&own), "plain files in plain folders");
}

#[test]
fn a_running_session_shows_up_under_the_main_profile() {
    let s = Sandbox::with_accounts();
    let personal = s.personal().to_string_lossy().into_owned();
    let transcript = s.personal().join("projects").join("-some-project").join("S9.jsonl");
    let twin = s.main().join("projects").join("-some-project").join("S9.jsonl");
    let payload = json!({ "session_id": "S9", "transcript_path": transcript, "cwd": s.proj }).to_string();
    let statusline = |s: &Sandbox| s.start(Path::new(EXE), &["statusline"], &s.root, Some(&payload), &[("CLAUDE_CONFIG_DIR", &personal)]);

    assert_eq!(statusline(&s).code, 0, "before the first message there is no transcript yet");
    assert!(!twin.exists());
    write(&transcript, "first\n");
    assert_eq!(statusline(&s).code, 0);
    assert_eq!(read(&twin), "first\n");
    fs::OpenOptions::new().append(true).open(&transcript).unwrap().write_all(b"second\n").unwrap();
    assert_eq!(read(&twin), "first\nsecond\n");
    assert!(!is_link(&twin));

    // A path that is not a transcript of this account is not touched.
    let stray = s.root.join("elsewhere").join("projects").join("-x").join("S1.jsonl");
    write(&stray, "x\n");
    let payload = json!({ "transcript_path": stray }).to_string();
    assert_eq!(s.start(Path::new(EXE), &["statusline"], &s.root, Some(&payload), &[("CLAUDE_CONFIG_DIR", &personal)]).code, 0);
    assert!(!s.main().join("projects").join("-x").exists());
}

#[test]
fn a_state_folder_that_an_account_already_has_is_moved_and_nothing_is_overwritten() {
    let s = Sandbox::with_accounts();
    write(s.personal().join("tasks").join("only").join("1.json"), "{}");
    write(s.personal().join("tasks").join("both").join("same.json"), "{\"a\":1}");
    write(s.main().join("tasks").join("both").join("same.json"), "{\"a\":1}");
    write(s.personal().join("tasks").join("both").join("clash.json"), "{\"mine\":1}");
    write(s.main().join("tasks").join("both").join("clash.json"), "{\"main\":1}");

    let r = s.ca(&["sync", "personal"]);
    assert_eq!(r.code, 0, "{}", r.all());
    assert!(
        r.err.contains("personal: tasks moved to") && r.err.contains("(1 moved, 1 already there); 1 differ from the main copy and stay in"),
        "{}",
        r.err
    );
    assert!(r.err.contains("personal: linked to"), "{}", r.err);
    assert_eq!(read(s.main().join("tasks").join("only").join("1.json")), "{}");
    assert_eq!(read(s.main().join("tasks").join("both").join("clash.json")), "{\"main\":1}");
    assert_eq!(read(s.personal().join("tasks.before-sharing").join("both").join("clash.json")), "{\"mine\":1}");
    assert!(!s.personal().join("tasks.before-sharing").join("only").exists());
    assert_eq!(fs::canonicalize(s.personal().join("tasks")).unwrap(), fs::canonicalize(s.main().join("tasks")).unwrap());

    let again = s.ca(&["sync"]);
    assert_eq!(again.code, 0);
    assert!(!again.err.contains("moved to"), "{}", again.err);
}

#[cfg(unix)]
#[test]
fn state_folders_are_not_moved_while_a_session_runs_on_the_account() {
    let s = Sandbox::with_accounts();
    let me = std::process::id();
    write(s.personal().join("sessions").join(format!("{me}.json")), "{}");
    write(s.personal().join("tasks").join("t").join("1.json"), "{}");
    let r = s.ca(&["sync", "personal"]);
    assert_eq!(r.code, 0, "{}", r.all());
    assert!(r.err.contains("personal has a running session"), "{}", r.err);
    assert!(r.err.contains("personal: not shared yet: sessions, tasks"), "{}", r.err);
    assert!(!is_link(s.personal().join("tasks")));
    assert!(is_link(s.personal().join("todos")), "what the account does not have yet is linked at once");

    fs::remove_file(s.personal().join("sessions").join(format!("{me}.json"))).unwrap();
    assert!(s.ca(&["sync", "personal"]).err.contains("personal: linked to"));
    assert_eq!(read(s.main().join("tasks").join("t").join("1.json")), "{}");
}

#[test]
fn sync_shares_the_sessions_of_every_folder_the_account_knows() {
    let s = Sandbox::with_accounts();
    write(s.personal().join("projects").join("-one").join("a.jsonl"), "1\n");
    write(s.personal().join("projects").join("-two").join("b.jsonl"), "2\n");
    write(s.main().join("projects").join("-two").join("c.jsonl"), "3\n");
    write(s.main().join("projects").join("-three").join("d.jsonl"), "4\n");
    assert_eq!(s.ca(&["sync"]).code, 0);
    assert_eq!(read(s.main().join("projects").join("-one").join("a.jsonl")), "1\n");
    assert_eq!(read(s.main().join("projects").join("-two").join("b.jsonl")), "2\n");
    assert_eq!(read(s.personal().join("projects").join("-two").join("c.jsonl")), "3\n");
    assert!(!s.personal().join("projects").join("-three").exists(), "a folder the account never ran in is linked when it first does");
}

#[test]
fn remove_keeps_the_profile_and_refuses_the_default_account() {
    let s = Sandbox::with_accounts();
    assert_eq!(s.ca_in(&s.proj, &["use", "personal"]).code, 0);
    assert_eq!(s.ca_in(&s.proj, &["run", "-p", "x"]).code, 0);
    assert_ne!(s.ca(&["remove", "company"]).code, 0);
    assert_eq!(s.ca(&["remove", "personal"]).code, 0);
    assert!(s.personal().exists());
    assert!(!s.ca(&["list"]).out.contains("personal"));
}

#[test]
fn uninstall_puts_things_back() {
    let s = Sandbox::with_accounts();
    assert_eq!(s.ca(&["uninstall", SHELL]).code, 0);
    let settings = read_json(s.main().join("settings.json"));
    assert_eq!(settings["statusLine"], json!({ "type": "command", "command": "echo ORIGINAL" }));
    assert!(settings["hooks"].get("StopFailure").is_none());
    assert_eq!(settings["hooks"]["Stop"].as_array().unwrap().len(), 1);
    assert!(!read(s.rc()).contains("claude-accounts"));
    #[cfg(unix)]
    assert!(!s.state().join("bin").exists());
}

#[test]
fn unknown_commands_fail_with_the_help() {
    let s = Sandbox::new();
    let r = s.ca(&["bogus"]);
    assert_eq!(r.code, 1);
    assert!(r.out.contains("Usage: claude-accounts"));
    assert!(s.ca(&["--version"]).out.starts_with("claude-accounts "));
    s.forget_calls();
}
