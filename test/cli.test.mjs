import { test, before } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const IS_WIN = process.platform === 'win32';
const CLI = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', 'claude-accounts.mjs');
const ROOT = fs.mkdtempSync(path.join(os.tmpdir(), 'claude-accounts-'));
const HOME = path.join(ROOT, 'home');
const BIN = path.join(ROOT, 'bin');
const PROJ = path.join(ROOT, 'proj');
const LOG = path.join(ROOT, 'calls.log');
const SHELL = IS_WIN ? 'powershell' : 'zsh';

const env = () => {
  const e = { ...process.env, HOME, USERPROFILE: HOME, PATH: BIN + path.delimiter + process.env.PATH, SHELL: '/bin/zsh', FAKE_LOG: LOG };
  delete e.CLAUDE_CONFIG_DIR;
  delete e.CLAUDE_ACCOUNTS_HOME;
  delete e.ZDOTDIR;
  return e;
};

function ca(args, { cwd = ROOT, input, extraEnv = {} } = {}) {
  const r = spawnSync(process.execPath, [CLI, ...args], { cwd, input, env: { ...env(), ...extraEnv }, encoding: 'utf8' });
  return { code: r.status, out: r.stdout, err: r.stderr, all: r.stdout + r.stderr };
}

const calls = () => (fs.existsSync(LOG) ? fs.readFileSync(LOG, 'utf8').trim().split(/\r?\n/).filter(Boolean) : []);
const readJson = (f) => JSON.parse(fs.readFileSync(f, 'utf8'));

before(() => {
  fs.mkdirSync(path.join(HOME, '.claude', 'skills'), { recursive: true });
  fs.mkdirSync(BIN, { recursive: true });
  fs.mkdirSync(path.join(PROJ, 'deep', 'er'), { recursive: true });
  fs.writeFileSync(path.join(HOME, '.claude', 'CLAUDE.md'), '# shared\n');
  fs.writeFileSync(
    path.join(HOME, '.claude', 'settings.json'),
    JSON.stringify({ statusLine: { type: 'command', command: 'echo ORIGINAL' }, hooks: { Stop: [{ hooks: [{ type: 'command', command: 'true' }] }] } }),
  );
  fs.writeFileSync(
    path.join(HOME, '.claude.json'),
    JSON.stringify({
      oauthAccount: { emailAddress: 'work@corp.com' },
      mcpServers: { shared: { type: 'http', url: 'https://example.invalid/mcp' } },
      projects: { [PROJ]: { mcpServers: { local: { type: 'stdio', command: 'x' } } } },
    }),
  );
  if (IS_WIN) {
    fs.writeFileSync(path.join(BIN, 'claude.cmd'), '@echo off\r\necho dir=%CLAUDE_CONFIG_DIR% args=%*>> "%FAKE_LOG%"\r\n');
  } else {
    fs.writeFileSync(path.join(BIN, 'claude'), '#!/bin/sh\necho "dir=${CLAUDE_CONFIG_DIR} args=$*" >> "$FAKE_LOG"\n', { mode: 0o755 });
  }
});

test('first run seeds the main account', () => {
  const r = ca(['list']);
  assert.equal(r.code, 0, r.all);
  assert.match(r.out, /main\s+work@corp\.com/);
  assert.match(r.out, /\(default\)/);
});

test('install adds the shell hook, StopFailure hook and statusline wrapper idempotently', () => {
  assert.equal(ca(['install', SHELL]).code, 0);
  assert.equal(ca(['install', SHELL]).code, 0);
  const rc = IS_WIN
    ? path.join(HOME, 'Documents', 'PowerShell', 'Microsoft.PowerShell_profile.ps1')
    : path.join(HOME, '.zshrc');
  const text = fs.readFileSync(rc, 'utf8');
  assert.equal(text.split('# >>> claude-accounts >>>').length - 1, 1);
  assert.match(text, IS_WIN ? /function claudes \{ node '.*' pick @args \}/ : /claudes\(\) \{ node ".*" pick "\$@"; \}/);
  const s = readJson(path.join(HOME, '.claude', 'settings.json'));
  assert.match(s.statusLine.command, /claude-accounts\.mjs" statusline$/);
  assert.equal(s.hooks.Stop.length, 1);
  assert.equal(s.hooks.StopFailure.length, 1);
  assert.equal(s.hooks.StopFailure[0].matcher, 'rate_limit');
  assert.ok(!s.statusLine.command.includes('\\'), 'hook paths use forward slashes');
  assert.ok(fs.existsSync(path.join(HOME, '.claude-accounts', 'settings.backup.json')));
});

test('accounts can be added, renamed and resolved by email', () => {
  assert.equal(ca(['rename', 'main', 'company']).code, 0);
  assert.equal(ca(['add', 'personal']).code, 0);
  assert.equal(ca(['add', 'side@gmail.com']).code, 0);
  assert.notEqual(ca(['add', 'personal']).code, 0);
  assert.notEqual(ca(['add', 'bad name']).code, 0);
  fs.mkdirSync(path.join(HOME, '.claude-personal'), { recursive: true });
  fs.writeFileSync(path.join(HOME, '.claude-personal', '.claude.json'), JSON.stringify({ oauthAccount: { emailAddress: 'me@home.com' } }));
  const r = ca(['list']);
  assert.match(r.out, /company\s+work@corp\.com/);
  assert.match(r.out, /personal\s+me@home\.com/);
  assert.match(r.out, /side@gmail\.com\s+\(not logged in\)/);
  assert.equal(ca(['default', 'me@home.com']).code, 0);
  assert.match(ca(['list']).out, /personal.*\(default\)/);
  assert.equal(ca(['default', 'company']).code, 0);
});

test('.claudes is written by use/fallback/switch-at and found from subfolders', () => {
  assert.equal(ca(['use', 'work@corp.com'], { cwd: PROJ }).code, 0);
  assert.equal(ca(['fallback', 'me@home.com', 'side@gmail.com'], { cwd: PROJ }).code, 0);
  assert.equal(ca(['switch-at', '80%'], { cwd: PROJ }).code, 0);
  assert.notEqual(ca(['switch-at', '150'], { cwd: PROJ }).code, 0);
  assert.notEqual(ca(['fallback', 'nobody'], { cwd: PROJ }).code, 0);
  const file = fs.readFileSync(path.join(PROJ, '.claudes'), 'utf8');
  assert.equal(file, 'account = work@corp.com\nfallback = me@home.com, side@gmail.com\nswitch-at = 80%\n');
  const r = ca(['status'], { cwd: path.join(PROJ, 'deep', 'er') });
  assert.match(r.out, /Account:\s+company <work@corp\.com>\s+via .*\.claudes/);
  assert.match(r.out, /Switch at: 80%/);
});

test('non-interactive run uses the .claudes account without prompting', () => {
  fs.rmSync(LOG, { force: true });
  assert.equal(ca(['run', '-p', 'hi'], { cwd: PROJ }).code, 0);
  assert.equal(ca(['use', 'personal'], { cwd: PROJ }).code, 0);
  assert.equal(ca(['run', '-p', 'hi'], { cwd: PROJ }).code, 0);
  const [main, personal] = calls();
  assert.match(main, /^dir= ?args=-p hi$|^dir=%CLAUDE_CONFIG_DIR% args=-p hi$/);
  assert.ok(personal.includes('.claude-personal'), personal);
  assert.ok(personal.endsWith('args=-p hi'), personal);
});

test('profile links shared files and merges MCP servers when sharing is on', () => {
  const dir = path.join(HOME, '.claude-personal');
  assert.ok(fs.existsSync(path.join(dir, 'CLAUDE.md')));
  assert.ok(fs.existsSync(path.join(dir, 'skills')));
  const j = readJson(path.join(dir, '.claude.json'));
  assert.equal(j.oauthAccount.emailAddress, 'me@home.com');
  assert.ok(j.mcpServers.shared);
  assert.ok(j.projects[PROJ].mcpServers.local);
});

test('sharing off stops the MCP merge', () => {
  assert.equal(ca(['share', 'side@gmail.com', 'off']).code, 0);
  assert.equal(ca(['bind', 'side@gmail.com', path.join(ROOT, 'other')]).code, 0);
  fs.mkdirSync(path.join(ROOT, 'other'), { recursive: true });
  assert.equal(ca(['run', '-p', 'x'], { cwd: path.join(ROOT, 'other') }).code, 0);
  const dir = path.join(HOME, '.claude-side-gmail-com');
  assert.ok(fs.existsSync(path.join(dir, 'CLAUDE.md')));
  const jf = path.join(dir, '.claude.json');
  assert.ok(!fs.existsSync(jf) || readJson(jf).mcpServers === undefined);
  assert.match(ca(['list']).out, /side@gmail\.com.*mcp:separate/);
});

test('.claudes beats the central map, unbind removes a binding', () => {
  assert.equal(ca(['bind', 'side@gmail.com', PROJ]).code, 0);
  assert.match(ca(['status'], { cwd: PROJ }).out, /personal/);
  assert.equal(ca(['unbind', PROJ]).code, 0);
  assert.match(ca(['unbind', PROJ]).err, /No binding/);
});

test('statusline records usage, keeps the original output and warns over the threshold', () => {
  const personalDir = path.join(HOME, '.claude-personal');
  const payload = { workspace: { current_dir: PROJ }, rate_limits: { five_hour: { used_percentage: 85, resets_at: Math.floor(Date.now() / 1000) + 3600 } } };
  const r = ca(['statusline'], { input: JSON.stringify(payload), extraEnv: { CLAUDE_CONFIG_DIR: personalDir } });
  assert.equal(r.code, 0, r.all);
  assert.match(r.out, /ORIGINAL/);
  assert.match(r.out, /personal ⚠ 85%/);
  const u = readJson(path.join(HOME, '.claude-accounts', 'usage', 'personal.json'));
  assert.equal(u.five_hour.used_percentage, 85);
  assert.match(ca(['list']).out, /personal.*5h 85%/);
});

test('StopFailure hook marks the account as limited and keeps the session for resume', () => {
  const personalDir = path.join(HOME, '.claude-personal');
  const payload = { error: 'rate_limit', session_id: 'S1', transcript_path: path.join(personalDir, 'projects', 'p', 'S1.jsonl'), cwd: PROJ };
  assert.equal(ca(['hook', 'stop-failure'], { input: JSON.stringify(payload), extraEnv: { CLAUDE_CONFIG_DIR: personalDir } }).code, 0);
  const u = readJson(path.join(HOME, '.claude-accounts', 'usage', 'personal.json'));
  assert.equal(u.limit_session.session_id, 'S1');
  assert.match(ca(['list']).out, /personal.*LIMIT/);
  assert.equal(ca(['hook', 'stop-failure'], { input: 'not json', extraEnv: { CLAUDE_CONFIG_DIR: personalDir } }).code, 0);
});

test('remove keeps the config dir and refuses the default account', () => {
  assert.notEqual(ca(['remove', 'company']).code, 0);
  assert.equal(ca(['remove', 'side@gmail.com']).code, 0);
  assert.ok(fs.existsSync(path.join(HOME, '.claude-side-gmail-com')));
  assert.doesNotMatch(ca(['list']).out, /side@gmail\.com/);
});

test('uninstall restores the original statusline and hooks', () => {
  assert.equal(ca(['uninstall', SHELL]).code, 0);
  const s = readJson(path.join(HOME, '.claude', 'settings.json'));
  assert.deepEqual(s.statusLine, { type: 'command', command: 'echo ORIGINAL' });
  assert.equal(s.hooks.StopFailure, undefined);
  assert.equal(s.hooks.Stop.length, 1);
  const rc = IS_WIN ? path.join(HOME, 'Documents', 'PowerShell', 'Microsoft.PowerShell_profile.ps1') : path.join(HOME, '.zshrc');
  assert.doesNotMatch(fs.readFileSync(rc, 'utf8'), /claude-accounts/);
});

test('unknown commands fail with help', () => {
  const r = ca(['bogus']);
  assert.equal(r.code, 1);
  assert.match(r.out, /Usage: claude-accounts/);
});
