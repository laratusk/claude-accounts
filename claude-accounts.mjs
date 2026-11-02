#!/usr/bin/env node
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import readline from 'node:readline';
import { spawn, spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const IS_WIN = process.platform === 'win32';
const HOME = os.homedir();
const STATE_DIR = process.env.CLAUDE_ACCOUNTS_HOME || path.join(HOME, '.claude-accounts');
const FILES = {
  accounts: path.join(STATE_DIR, 'accounts'),
  default: path.join(STATE_DIR, 'default'),
  map: path.join(STATE_DIR, 'map'),
  share: path.join(STATE_DIR, 'share-mcp'),
  usage: path.join(STATE_DIR, 'usage'),
  statusline: path.join(STATE_DIR, 'statusline-original.json'),
};
const MAIN_DIR = path.join(HOME, '.claude');
const MAIN_JSON = path.join(HOME, '.claude.json');
const SETTINGS = path.join(MAIN_DIR, 'settings.json');
const PROJECT_FILE = '.claudes';
const SHARED = ['CLAUDE.md', 'settings.json', 'skills', 'agents', 'commands', 'plugins', 'statusline-command.sh'];
const COPY_MARKER = '.claude-accounts-copied';
const SELF = fileURLToPath(import.meta.url);
const HOOK_BEGIN = '# >>> claude-accounts >>>';
const HOOK_END = '# <<< claude-accounts <<<';
const DEFAULT_SWITCH_AT = 90;

const err = (msg) => process.stderr.write(msg + '\n');
const tilde = (p) => (p.startsWith(HOME) ? '~' + p.slice(HOME.length) : p);
const realish = (p) => {
  try {
    return fs.realpathSync.native(p);
  } catch {
    const parent = path.dirname(p);
    return parent === p ? p : path.join(realish(parent), path.basename(p));
  }
};
const norm = (p) => {
  const r = realish(path.resolve(p.replace(/^~(?=$|[\\/])/, HOME)));
  return IS_WIN ? r.replace(/[\\/]+$/, '') : r.replace(/\/+$/, '') || '/';
};
const samePath = (a, b) => (IS_WIN ? a.toLowerCase() === b.toLowerCase() : a === b);
const isInside = (dir, parent) => {
  if (samePath(dir, parent)) return true;
  const p = parent.endsWith(path.sep) ? parent : parent + path.sep;
  return IS_WIN ? dir.toLowerCase().startsWith(p.toLowerCase()) : dir.startsWith(p);
};
const validName = (n) => /^[A-Za-z0-9_.@+-]+$/.test(n || '');
const dirSafe = (n) => n.replace(/[^A-Za-z0-9_-]/g, '-');
const nodeCmd = (args) => `node "${SELF.replace(/\\/g, '/')}" ${args}`;
const now = () => Math.floor(Date.now() / 1000);
const fmtTime = (epoch) => new Date(epoch * 1000).toLocaleString([], { weekday: 'short', hour: '2-digit', minute: '2-digit' });

function readTsv(file) {
  if (!fs.existsSync(file)) return [];
  return fs.readFileSync(file, 'utf8').split(/\r?\n/).filter(Boolean).map((l) => l.split('\t')).filter((r) => r.length >= 2 && r[0]);
}

function writeAtomic(file, content, mode) {
  const tmp = `${file}.${process.pid}.tmp`;
  fs.writeFileSync(tmp, content, mode ? { mode } : undefined);
  fs.renameSync(tmp, file);
}

const writeTsv = (file, rows) => writeAtomic(file, rows.map((r) => r.join('\t')).join('\n') + (rows.length ? '\n' : ''));

function readJson(file) {
  try {
    return JSON.parse(fs.readFileSync(file, 'utf8'));
  } catch {
    return null;
  }
}

function init() {
  fs.mkdirSync(FILES.usage, { recursive: true });
  if (readTsv(FILES.accounts).length === 0) {
    writeTsv(FILES.accounts, [['main', MAIN_DIR]]);
    fs.writeFileSync(FILES.default, 'main\n');
  }
  for (const f of [FILES.map, FILES.share]) if (!fs.existsSync(f)) fs.writeFileSync(f, '');
}

const accounts = () => readTsv(FILES.accounts).map(([name, dir]) => ({ name, dir }));
const byName = (name) => accounts().find((a) => a.name === name);
const isMain = (acct) => samePath(norm(acct.dir), norm(MAIN_DIR));
const jsonPath = (acct) => (isMain(acct) ? MAIN_JSON : path.join(acct.dir, '.claude.json'));
const email = (acct) => readJson(jsonPath(acct))?.oauthAccount?.emailAddress || '';
const label = (acct) => {
  const mail = email(acct);
  return mail && mail !== acct.name ? `${acct.name} <${mail}>` : acct.name;
};

function resolveAccount(id) {
  if (!id) return null;
  const direct = byName(id);
  if (direct) return direct;
  const lower = id.toLowerCase();
  return accounts().find((a) => email(a).toLowerCase() === lower) || null;
}

function requireAccount(id) {
  const acct = resolveAccount(id);
  if (!acct) throw new Error(`Account not found: ${id ?? ''} (use an alias or an email from "claude-accounts list")`);
  return acct;
}

function accountForConfigDir(dir) {
  const target = norm(dir || MAIN_DIR);
  return accounts().find((a) => samePath(norm(a.dir), target)) || null;
}

function defaultAccount() {
  const name = fs.existsSync(FILES.default) ? fs.readFileSync(FILES.default, 'utf8').trim() : '';
  return byName(name) || accounts()[0];
}

function shareOn(acct) {
  if (isMain(acct)) return true;
  const row = readTsv(FILES.share).filter((r) => r[0] === acct.name).pop();
  return (row ? row[1] : 'yes') === 'yes';
}

function setKv(file, key, value) {
  const rows = readTsv(file).filter((r) => r[0] !== key);
  if (value !== undefined) rows.push([key, value]);
  writeTsv(file, rows);
}

function findProjectFile(start) {
  let dir = norm(start);
  for (;;) {
    const file = path.join(dir, PROJECT_FILE);
    if (fs.existsSync(file) && fs.statSync(file).isFile()) return file;
    const parent = path.dirname(dir);
    if (parent === dir) return null;
    dir = parent;
  }
}

function parseSwitchAt(v) {
  if (v === undefined || v === '') return DEFAULT_SWITCH_AT;
  const s = String(v).trim().toLowerCase();
  if (s === 'off' || s === 'never' || s === 'no') return null;
  if (s === 'limit' || s === '100' || s === '100%') return 100;
  const n = parseFloat(s.replace('%', ''));
  if (!Number.isFinite(n) || n <= 0 || n > 100) throw new Error(`Invalid switch-at value: ${v} (use e.g. 90%, limit or off)`);
  return n;
}

function readProject(start) {
  const file = findProjectFile(start);
  if (!file) return null;
  const raw = {};
  for (const line of fs.readFileSync(file, 'utf8').split(/\r?\n/)) {
    const clean = line.replace(/\s+#.*$/, '').replace(/^#.*$/, '').trim();
    const m = clean.match(/^([A-Za-z][\w-]*)\s*[=:]\s*(.*)$/);
    if (m) raw[m[1].toLowerCase()] = m[2].trim();
  }
  return {
    file,
    dir: path.dirname(file),
    account: raw.account || '',
    fallback: (raw.fallback || '').split(/[\s,]+/).filter(Boolean),
    switchAt: parseSwitchAt(raw['switch-at'] ?? raw.switch_at),
  };
}

function writeProjectKey(dir, key, value) {
  const file = findProjectFile(dir) || path.join(norm(dir), PROJECT_FILE);
  const lines = fs.existsSync(file) ? fs.readFileSync(file, 'utf8').split(/\r?\n/) : [];
  const re = new RegExp(`^\\s*${key.replace('-', '[-_]')}\\s*[=:]`, 'i');
  const idx = lines.findIndex((l) => re.test(l));
  const entry = `${key} = ${value}`;
  if (value === undefined) {
    if (idx >= 0) lines.splice(idx, 1);
  } else if (idx >= 0) lines[idx] = entry;
  else {
    while (lines.length && lines[lines.length - 1] === '') lines.pop();
    lines.push(entry);
  }
  writeAtomic(file, lines.filter((l, i) => l !== '' || i < lines.length - 1).join('\n') + '\n');
  return file;
}

function mapAccountForDir(dir) {
  const target = norm(dir);
  let best = null;
  let bestLen = -1;
  for (const [p, name] of readTsv(FILES.map)) {
    const acct = resolveAccount(name);
    if (!acct) continue;
    const np = norm(p);
    if (isInside(target, np) && np.length > bestLen) {
      best = acct;
      bestLen = np.length;
    }
  }
  return best;
}

function resolveForDir(dir) {
  const project = readProject(dir);
  if (project?.account) {
    const acct = resolveAccount(project.account);
    if (acct) return { acct, source: tilde(project.file), project };
    err(`claude-accounts: ${tilde(project.file)} names unknown account "${project.account}"`);
  }
  const mapped = mapAccountForDir(dir);
  if (mapped) return { acct: mapped, source: 'central map', project };
  return { acct: null, source: null, project };
}

function addAccount(name, dir) {
  if (!validName(name)) throw new Error('Account name may only contain letters, digits and . _ - @ +');
  if (resolveAccount(name)) throw new Error(`Account "${name}" already exists`);
  const resolved = norm(dir || path.join(HOME, `.claude-${dirSafe(name)}`));
  const owner = accounts().find((a) => samePath(norm(a.dir), resolved));
  if (owner) throw new Error(`${tilde(resolved)} already belongs to "${owner.name}"`);
  writeTsv(FILES.accounts, [...accounts().map((a) => [a.name, a.dir]), [name, resolved]]);
  err(`Added: ${name} -> ${tilde(resolved)}`);
  return byName(name);
}

const usageFile = (acct) => path.join(FILES.usage, `${dirSafe(acct.name)}.json`);
const readUsage = (acct) => readJson(usageFile(acct)) || {};
function writeUsage(acct, patch) {
  const next = { ...readUsage(acct), ...patch, updated_at: now() };
  writeAtomic(usageFile(acct), JSON.stringify(next, null, 2));
  return next;
}

function usageState(acct) {
  const u = readUsage(acct);
  const t = now();
  const windows = [];
  for (const [key, title] of [['five_hour', '5h'], ['seven_day', '7d']]) {
    const w = u[key];
    if (w && typeof w.used_percentage === 'number' && (!w.resets_at || w.resets_at > t)) windows.push({ title, pct: w.used_percentage, resets_at: w.resets_at });
  }
  const full = windows.filter((w) => w.pct >= 100).sort((x, y) => (y.resets_at || 0) - (x.resets_at || 0))[0];
  const recoveredAfterHit = (u.rate_limits_at || 0) > (u.limited_at || 0) && !full;
  const recentHit = Boolean(u.limited_at) && t - u.limited_at < 5 * 3600 && !recoveredAfterHit;
  const peak = windows.reduce((m, w) => (!m || w.pct > m.pct ? w : m), null);
  return { u, windows, peak, limited: Boolean(full) || recentHit, resets_at: full?.resets_at || peak?.resets_at };
}

function usageText(acct) {
  const s = usageState(acct);
  if (s.limited) return `LIMIT${s.resets_at ? ` until ${fmtTime(s.resets_at)}` : ''}`;
  return s.windows.map((w) => `${w.title} ${Math.round(w.pct)}%`).join(' · ');
}

function overThreshold(acct, switchAt) {
  if (switchAt == null) return null;
  const s = usageState(acct);
  if (s.limited) return s;
  if (s.peak && s.peak.pct >= switchAt) return s;
  return null;
}

function linkShared(src, dst, name, copied) {
  const isDir = fs.statSync(src).isDirectory();
  try {
    fs.symlinkSync(src, dst, isDir ? (IS_WIN ? 'junction' : 'dir') : 'file');
    return;
  } catch (e) {
    if (isDir) throw e;
  }
  fs.copyFileSync(src, dst);
  copied.add(name);
}

function prepare(acct) {
  if (isMain(acct)) return;
  if (!fs.existsSync(acct.dir)) {
    fs.mkdirSync(acct.dir, { recursive: true });
    err(`claude-accounts: created profile ${tilde(acct.dir)} - run /login inside Claude`);
  }
  const markerFile = path.join(acct.dir, COPY_MARKER);
  const copied = new Set(fs.existsSync(markerFile) ? fs.readFileSync(markerFile, 'utf8').split(/\r?\n/).filter(Boolean) : []);
  for (const name of SHARED) {
    const src = path.join(MAIN_DIR, name);
    const dst = path.join(acct.dir, name);
    if (!fs.existsSync(src)) continue;
    let exists = false;
    try {
      fs.lstatSync(dst);
      exists = true;
    } catch {}
    try {
      if (!exists) linkShared(src, dst, name, copied);
      else if (copied.has(name)) fs.copyFileSync(src, dst);
    } catch (e) {
      err(`claude-accounts: could not share ${name}: ${e.message}`);
    }
  }
  if (copied.size) fs.writeFileSync(markerFile, [...copied].join('\n') + '\n');
  if (shareOn(acct)) syncMcp(acct);
}

function syncMcp(acct) {
  const src = readJson(MAIN_JSON);
  if (!src) return;
  const dstFile = path.join(acct.dir, '.claude.json');
  const dst = fs.existsSync(dstFile) ? readJson(dstFile) : {};
  if (!dst) return;
  dst.mcpServers = { ...(dst.mcpServers || {}), ...(src.mcpServers || {}) };
  for (const [proj, cfg] of Object.entries(src.projects || {})) {
    if (!cfg?.mcpServers || !Object.keys(cfg.mcpServers).length) continue;
    dst.projects ??= {};
    dst.projects[proj] ??= {};
    dst.projects[proj].mcpServers = { ...(dst.projects[proj].mcpServers || {}), ...cfg.mcpServers };
  }
  try {
    writeAtomic(dstFile, JSON.stringify(dst, null, 2), 0o600);
  } catch (e) {
    err(`claude-accounts: MCP sync skipped: ${e.message}`);
  }
}

function prompter() {
  const rl = readline.createInterface({ input: process.stdin, output: process.stderr });
  return {
    ask: (q) => new Promise((res) => rl.question(q, (a) => res(a.trim()))),
    close: () => rl.close(),
  };
}

async function pick(cwd, { exclude = [], title } = {}) {
  const p = prompter();
  try {
    const list = accounts();
    const { acct: cur, project } = resolveForDir(cwd);
    const def = defaultAccount();
    err(title || `Which account? (${tilde(norm(cwd))})`);
    list.forEach((a, i) => {
      let line = `  ${i + 1}) ${label(a)}`;
      const usage = usageText(a);
      if (usage) line += `  [${usage}]`;
      if (a.name === def?.name) line += ' (default)';
      if (a.name === cur?.name) line += ' <- this folder';
      if (exclude.includes(a.name)) line += ' (current)';
      err(line);
    });
    const fallbackPreset = list.findIndex((a) => !exclude.includes(a.name) && !usageState(a).limited);
    const defIdx = list.findIndex((a) => a.name === def?.name);
    let preset = cur && !exclude.includes(cur.name) ? list.findIndex((a) => a.name === cur.name) : exclude.length || (def && usageState(def).limited) ? fallbackPreset : defIdx;
    preset = Math.max(0, preset) + 1;
    err('  +) add a new account');
    const choice = (await p.ask(`Choice [${preset}]: `)) || String(preset);

    let acct;
    if (choice === '+') {
      const name = await p.ask('Alias or email: ');
      const dir = await p.ask(`Config directory [${tilde(path.join(HOME, `.claude-${dirSafe(name)}`))}]: `);
      acct = addAccount(name, dir);
    } else if (/^\d+$/.test(choice) && +choice >= 1 && +choice <= list.length) {
      acct = list[+choice - 1];
    } else {
      acct = resolveAccount(choice);
      if (!acct) throw new Error('Invalid choice');
    }

    if (!isMain(acct)) {
      const on = shareOn(acct);
      const a = await p.ask(`Share MCP servers with the main account (${tilde(MAIN_DIR)})? [${on ? 'Y/n' : 'y/N'}]: `);
      if (a) setKv(FILES.share, acct.name, /^y/i.test(a) ? 'yes' : 'no');
    }

    if (!exclude.length) {
      const where = project ? tilde(project.file) : `${tilde(path.join(norm(cwd), PROJECT_FILE))}`;
      const r = (await p.ask(`Remember for this folder? 1) ${PROJECT_FILE} file (${where})  2) central map  3) no [3]: `)) || '3';
      if (r === '1') err(`Saved: ${tilde(writeProjectKey(project?.dir || cwd, 'account', acct.name))} -> account = ${acct.name}`);
      else if (r === '2') {
        setKv(FILES.map, norm(cwd), acct.name);
        err(`Saved: ${tilde(norm(cwd))} -> ${acct.name} (central map)`);
      }
    }
    return acct;
  } finally {
    p.close();
  }
}

async function confirm(q, def = true) {
  const p = prompter();
  try {
    const a = await p.ask(`${q} [${def ? 'Y/n' : 'y/N'}]: `);
    return a ? /^y/i.test(a) : def;
  } finally {
    p.close();
  }
}

function findClaude() {
  const exts = IS_WIN ? (process.env.PATHEXT || '.EXE;.CMD;.BAT').split(';').filter(Boolean) : [''];
  for (const dir of (process.env.PATH || '').split(path.delimiter)) {
    if (!dir) continue;
    for (const ext of exts) {
      const candidate = path.join(dir, 'claude' + ext.toLowerCase());
      try {
        if (!fs.statSync(candidate).isFile()) continue;
        if (!IS_WIN) fs.accessSync(candidate, fs.constants.X_OK);
        return candidate;
      } catch {}
    }
  }
  throw new Error('claude executable not found on PATH');
}

const winQuote = (a) => (/^[\w\-.,:=\/\\@]+$/.test(a) ? a : `"${a.replace(/(\\*)"/g, '$1$1\\"').replace(/(\\+)$/, '$1$1')}"`);

function launch(acct, args) {
  if (acct) prepare(acct);
  const env = { ...process.env };
  if (acct && isMain(acct)) delete env.CLAUDE_CONFIG_DIR;
  else if (acct) env.CLAUDE_CONFIG_DIR = acct.dir;
  const exe = findClaude();
  const viaShell = IS_WIN && /\.(cmd|bat)$/i.test(exe);
  const child = viaShell
    ? spawn([winQuote(exe), ...args.map(winQuote)].join(' '), { stdio: 'inherit', env, shell: true })
    : spawn(exe, args, { stdio: 'inherit', env });
  const ignore = () => {};
  const sigs = ['SIGINT', 'SIGTERM', 'SIGHUP'];
  for (const s of sigs) process.on(s, ignore);
  return new Promise((res) => {
    const done = (code) => {
      for (const s of sigs) process.off(s, ignore);
      res(code);
    };
    child.on('exit', (code, signal) => done(code ?? (signal ? 1 : 0)));
    child.on('error', (e) => {
      err(e.message);
      done(1);
    });
  });
}

const SUBCOMMANDS = ['auth', 'mcp', 'plugin', 'config', 'doctor', 'update', 'install', 'setup-token', 'migrate-installer'];
function interactive(args) {
  if (!process.stdin.isTTY || !process.stdout.isTTY) return false;
  if (SUBCOMMANDS.includes(args[0])) return false;
  return !args.some((a) => ['-p', '--print', '-v', '--version', '-h', '--help'].includes(a));
}

function nextCandidate(current, project) {
  const order = [...(project?.fallback || []).map(resolveAccount).filter(Boolean), ...accounts()];
  return order.find((a) => a.name !== current.name && !usageState(a).limited) || null;
}

function transferSession(from, to, info) {
  if (!info?.session_id || !info?.transcript_path || !fs.existsSync(info.transcript_path)) return false;
  const fromRoot = norm(path.join(isMain(from) ? MAIN_DIR : from.dir, 'projects'));
  const toRoot = path.join(isMain(to) ? MAIN_DIR : to.dir, 'projects');
  const rel = path.relative(fromRoot, norm(info.transcript_path));
  if (rel.startsWith('..') || path.isAbsolute(rel)) return false;
  const dst = path.join(toRoot, rel);
  fs.mkdirSync(path.dirname(dst), { recursive: true });
  fs.copyFileSync(info.transcript_path, dst);
  const sideDir = info.transcript_path.replace(/\.jsonl$/, '');
  if (fs.existsSync(sideDir) && fs.statSync(sideDir).isDirectory()) fs.cpSync(sideDir, dst.replace(/\.jsonl$/, ''), { recursive: true });
  return true;
}

async function run(args, forcePick = false) {
  if (process.env.CLAUDE_CONFIG_DIR && !forcePick) return launch(null, args);
  const cwd = process.cwd();
  const tty = interactive(args);
  let { acct, project } = resolveForDir(cwd);
  if (forcePick || (!acct && tty)) acct = await pick(cwd);
  if (!acct) acct = defaultAccount();
  if (!tty) return launch(acct, args);

  const switchAt = project ? project.switchAt : DEFAULT_SWITCH_AT;
  const hot = overThreshold(acct, switchAt);
  if (hot) {
    const alt = nextCandidate(acct, project);
    const why = hot.limited ? 'has hit its usage limit' : `is at ${Math.round(hot.peak.pct)}% (${hot.peak.title})`;
    const reset = hot.resets_at ? `, resets ${fmtTime(hot.resets_at)}` : '';
    if (alt && (await confirm(`${label(acct)} ${why}${reset}. Use ${label(alt)} instead?`))) acct = alt;
  }

  let current = args;
  for (;;) {
    const started = now();
    const code = await launch(acct, current);
    const u = readUsage(acct);
    if (!(u.limited_at >= started) || !u.limit_session) return code;
    const sameDir = u.limit_session.cwd && samePath(norm(u.limit_session.cwd), norm(cwd));
    if (!sameDir) return code;
    const alt = nextCandidate(acct, project);
    const reset = usageState(acct).resets_at;
    err(`\n${label(acct)} hit its usage limit${reset ? ` (resets ${fmtTime(reset)})` : ''}.`);
    let target = alt;
    if (alt) {
      if (!(await confirm(`Switch to ${label(alt)} and continue this conversation?`))) return code;
    } else {
      err('No other account without a recorded limit.');
      if (!(await confirm('Pick another account anyway?', false))) return code;
      target = await pick(cwd, { exclude: [acct.name], title: 'Continue with which account?' });
    }
    const moved = transferSession(acct, target, u.limit_session);
    current = moved ? ['--resume', u.limit_session.session_id] : [];
    if (!moved) err('Could not copy the conversation; starting a new session.');
    acct = target;
  }
}

async function readStdin() {
  const chunks = [];
  for await (const c of process.stdin) chunks.push(c);
  return Buffer.concat(chunks).toString('utf8');
}

async function hookStopFailure() {
  const raw = await readStdin();
  const payload = JSON.parse(raw || '{}');
  const acct = accountForConfigDir(process.env.CLAUDE_CONFIG_DIR);
  if (!acct || payload.error !== 'rate_limit') return;
  writeUsage(acct, {
    limited_at: now(),
    limit_session: { session_id: payload.session_id, transcript_path: payload.transcript_path, cwd: payload.cwd },
  });
}

async function statusline() {
  const raw = await readStdin();
  let payload = {};
  try {
    payload = JSON.parse(raw || '{}');
  } catch {}
  const acct = accountForConfigDir(process.env.CLAUDE_CONFIG_DIR);
  if (acct && payload.rate_limits) {
    const patch = {};
    for (const k of ['five_hour', 'seven_day']) if (payload.rate_limits[k]) patch[k] = payload.rate_limits[k];
    if (Object.keys(patch).length) writeUsage(acct, { ...patch, rate_limits_at: now() });
  }
  let out = '';
  const original = readJson(FILES.statusline)?.statusLine;
  if (original?.command) {
    const r = spawnSync(original.command, { input: raw, shell: true, encoding: 'utf8', timeout: 10000 });
    out = (r.stdout || '').replace(/\s+$/, '');
  }
  if (acct) {
    const cwd = payload.workspace?.current_dir || payload.cwd || process.cwd();
    const project = readProject(cwd);
    const hot = overThreshold(acct, project ? project.switchAt : DEFAULT_SWITCH_AT);
    const tag = accounts().length > 1 ? acct.name : '';
    const warn = hot ? `⚠ ${hot.limited ? 'limit' : Math.round(hot.peak.pct) + '%'} - /exit to switch account` : '';
    const extra = [tag, warn].filter(Boolean).join(' ');
    if (extra) out = out ? `${out} │ ${extra}` : extra;
  }
  if (out) process.stdout.write(out + '\n');
}

function list() {
  const def = defaultAccount();
  const rows = accounts().map((a) => [
    a.name,
    email(a) || '(not logged in)',
    tilde(a.dir),
    isMain(a) ? 'mcp:source' : shareOn(a) ? 'mcp:shared' : 'mcp:separate',
    usageText(a),
    a.name === def?.name ? '(default)' : '',
  ]);
  const widths = rows[0]?.map((_, i) => Math.max(...rows.map((r) => r[i].length))) || [];
  console.log('Accounts:');
  for (const r of rows) console.log('  ' + r.map((c, i) => c.padEnd(widths[i])).join('  ').trimEnd());
  console.log('\nCentral folder map:');
  const map = readTsv(FILES.map);
  if (!map.length) console.log('  (none)');
  const w = Math.max(0, ...map.map(([p]) => tilde(p).length));
  for (const [p, n] of map) console.log(`  ${tilde(p).padEnd(w)}  -> ${n}${resolveAccount(n) ? '' : ' (missing account)'}`);
}

function status() {
  const cwd = process.cwd();
  const { acct, source, project } = resolveForDir(cwd);
  console.log(`Folder:    ${tilde(norm(cwd))}`);
  console.log(`Account:   ${acct ? label(acct) : '(none - will ask)'}${source ? `  via ${source}` : ''}`);
  if (project) {
    console.log(`Project:   ${tilde(project.file)}`);
    console.log(`Fallback:  ${project.fallback.length ? project.fallback.join(', ') : '(any other account)'}`);
    console.log(`Switch at: ${project.switchAt == null ? 'off' : project.switchAt >= 100 ? 'limit' : project.switchAt + '%'}`);
  }
  if (acct) {
    const u = usageText(acct);
    console.log(`Usage:     ${u || '(unknown - recorded by the statusline while Claude runs)'}`);
  }
}

const HELP = `Usage: claude-accounts <command>

Accounts (refer to an account by its alias or its login email):
  list                         accounts, logins, usage, central folder map (default)
  add <alias|email> [dir]      add an account (dir defaults to ~/.claude-<alias>)
  remove <account>             remove an account (its config directory is kept)
  rename <account> <alias>     rename an account
  default <account>            account used when no prompt is possible
  login <account>              run "claude auth login" for that account
  share <account> on|off       share MCP servers with the main account (~/.claude)

Per project (.claudes file, nearest one up the tree wins):
  status                       which account this folder uses and why
  use <account>                write "account = <account>" to .claudes
  fallback <account>...        accounts to offer when the current one runs out
  switch-at <90%|limit|off>    when to offer switching (default 90%)

Central map (no file in the project):
  bind <account> [dir]         bind a folder (defaults to the current folder)
  unbind [dir]                 remove a binding

Setup:
  install [zsh|bash|powershell]    shell functions + Claude hook + statusline
  uninstall [zsh|bash|powershell]  remove all of it

Shell functions:
  claude    uses .claudes / the central map, asks otherwise; offers a switch near the limit
  claudes   always asks: account -> share MCP servers? -> remember (.claudes / map / no)`;

function detectShell() {
  if (IS_WIN) return 'powershell';
  return path.basename(process.env.SHELL || '') === 'bash' ? 'bash' : 'zsh';
}

function rcFiles(shell) {
  if (shell === 'zsh') return [path.join(process.env.ZDOTDIR || HOME, '.zshrc')];
  if (shell === 'bash') return [path.join(HOME, process.platform === 'darwin' ? '.bash_profile' : '.bashrc')];
  if (shell === 'powershell') {
    const docs = path.join(HOME, 'Documents');
    return [path.join(docs, 'PowerShell', 'Microsoft.PowerShell_profile.ps1'), path.join(docs, 'WindowsPowerShell', 'Microsoft.PowerShell_profile.ps1')];
  }
  throw new Error(`Unsupported shell: ${shell} (use zsh, bash or powershell)`);
}

function hookBody(shell) {
  if (shell === 'powershell') {
    const p = SELF.replace(/'/g, "''");
    return [HOOK_BEGIN, `function claude { node '${p}' run @args }`, `function claudes { node '${p}' pick @args }`, `function claude-accounts { node '${p}' @args }`, HOOK_END].join('\n');
  }
  const p = SELF.startsWith(HOME) ? `$HOME${SELF.slice(HOME.length)}` : SELF;
  return [HOOK_BEGIN, `claude() { node "${p}" run "$@"; }`, `claudes() { node "${p}" pick "$@"; }`, `claude-accounts() { node "${p}" "$@"; }`, HOOK_END].join('\n');
}

const escRe = (s) => s.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
const stripHook = (text) => text.replace(new RegExp(`\\r?\\n?${escRe(HOOK_BEGIN)}[\\s\\S]*?${escRe(HOOK_END)}\\r?\\n?`, 'g'), '\n');

function installShell(shell, remove) {
  for (const file of rcFiles(shell)) {
    if (!fs.existsSync(file) && remove) continue;
    if (!remove) fs.mkdirSync(path.dirname(file), { recursive: true });
    const before = fs.existsSync(file) ? fs.readFileSync(file, 'utf8') : '';
    let after = stripHook(before).replace(/\n{3,}$/, '\n\n');
    if (!remove) after = after.replace(/\s*$/, '') + (after.trim() ? '\n\n' : '') + hookBody(shell) + '\n';
    if (after !== before) fs.writeFileSync(file, after);
    err(`${remove ? 'Removed shell hook from' : 'Shell hook installed in'} ${tilde(file)}`);
  }
}

const isOurs = (cmd) => typeof cmd === 'string' && cmd.includes('claude-accounts.mjs');

function installSettings(remove) {
  fs.mkdirSync(MAIN_DIR, { recursive: true });
  const settings = readJson(SETTINGS) || {};
  if (!fs.existsSync(path.join(STATE_DIR, 'settings.backup.json')) && fs.existsSync(SETTINGS)) fs.copyFileSync(SETTINGS, path.join(STATE_DIR, 'settings.backup.json'));

  const groups = (settings.hooks?.StopFailure || []).map((g) => ({ ...g, hooks: (g.hooks || []).filter((h) => !isOurs(h.command)) })).filter((g) => g.hooks.length);
  if (!remove) groups.push({ matcher: 'rate_limit', hooks: [{ type: 'command', command: nodeCmd('hook stop-failure') }] });
  settings.hooks ??= {};
  if (groups.length) settings.hooks.StopFailure = groups;
  else delete settings.hooks.StopFailure;
  if (!Object.keys(settings.hooks).length) delete settings.hooks;

  const current = settings.statusLine;
  if (remove) {
    if (isOurs(current?.command)) {
      const orig = readJson(FILES.statusline);
      if (orig?.statusLine) settings.statusLine = orig.statusLine;
      else delete settings.statusLine;
    }
  } else {
    if (!isOurs(current?.command)) writeAtomic(FILES.statusline, JSON.stringify({ statusLine: current || null }, null, 2));
    settings.statusLine = { ...(readJson(FILES.statusline)?.statusLine || { type: 'command' }), type: 'command', command: nodeCmd('statusline') };
  }
  writeAtomic(SETTINGS, JSON.stringify(settings, null, 2) + '\n');
  err(`${remove ? 'Removed StopFailure hook and statusline wrapper from' : 'StopFailure hook + statusline wrapper installed in'} ${tilde(SETTINGS)}`);
}

function install(shell, remove = false) {
  shell ||= detectShell();
  installShell(shell, remove);
  installSettings(remove);
  if (!remove) err(shell === 'powershell' ? 'Restart PowerShell or run: . $PROFILE' : `Open a new terminal or run: source ${tilde(rcFiles(shell)[0])}`);
}

async function main() {
  init();
  const [cmd = 'list', ...rest] = process.argv.slice(2);
  switch (cmd) {
    case 'run':
      return run(rest);
    case 'pick':
      return run(rest, true);
    case 'hook':
      if (rest[0] === 'stop-failure') return hookStopFailure();
      throw new Error(`Unknown hook: ${rest[0]}`);
    case 'statusline':
      return statusline();
    case 'list':
    case 'ls':
      return list();
    case 'status':
      return status();
    case 'add':
      if (!rest[0]) throw new Error('Usage: claude-accounts add <alias|email> [dir]');
      return void addAccount(rest[0], rest[1]);
    case 'remove':
    case 'rm': {
      const acct = requireAccount(rest[0]);
      if (acct.name === defaultAccount()?.name) throw new Error('Cannot remove the default account - run: claude-accounts default <other> first');
      writeTsv(FILES.accounts, accounts().filter((a) => a.name !== acct.name).map((a) => [a.name, a.dir]));
      setKv(FILES.share, acct.name);
      writeTsv(FILES.map, readTsv(FILES.map).filter((r) => r[1] !== acct.name));
      fs.rmSync(usageFile(acct), { force: true });
      return err(`Removed: ${acct.name}. Config directory kept: ${tilde(acct.dir)}`);
    }
    case 'rename':
    case 'mv': {
      const acct = requireAccount(rest[0]);
      const next = rest[1];
      if (!validName(next)) throw new Error('Invalid new alias');
      if (resolveAccount(next)) throw new Error(`Account "${next}" already exists`);
      const wasDefault = defaultAccount()?.name === acct.name;
      const oldUsage = usageFile(acct);
      writeTsv(FILES.accounts, accounts().map((a) => [a.name === acct.name ? next : a.name, a.dir]));
      writeTsv(FILES.share, readTsv(FILES.share).map(([k, v]) => [k === acct.name ? next : k, v]));
      writeTsv(FILES.map, readTsv(FILES.map).map(([p, n]) => [p, n === acct.name ? next : n]));
      if (fs.existsSync(oldUsage)) fs.renameSync(oldUsage, usageFile({ name: next }));
      if (wasDefault) fs.writeFileSync(FILES.default, next + '\n');
      return err(`Renamed: ${acct.name} -> ${next} (.claudes files that use the old alias need updating; emails keep working)`);
    }
    case 'default': {
      const acct = requireAccount(rest[0]);
      fs.writeFileSync(FILES.default, acct.name + '\n');
      return err(`Default: ${acct.name}`);
    }
    case 'login':
      return launch(requireAccount(rest[0]), ['auth', 'login']);
    case 'share': {
      const acct = requireAccount(rest[0]);
      if (isMain(acct)) throw new Error('The main account is the MCP source');
      if (!['on', 'off', 'yes', 'no'].includes(rest[1])) throw new Error('Usage: claude-accounts share <account> on|off');
      const on = ['on', 'yes'].includes(rest[1]);
      setKv(FILES.share, acct.name, on ? 'yes' : 'no');
      return err(`${acct.name}: MCP servers ${on ? 'shared' : 'separate'}`);
    }
    case 'use': {
      const acct = requireAccount(rest[0]);
      return err(`${tilde(writeProjectKey(process.cwd(), 'account', rest[0]))}: account = ${rest[0]}${rest[0] !== acct.name ? ` (${acct.name})` : ''}`);
    }
    case 'fallback': {
      if (!rest.length) throw new Error('Usage: claude-accounts fallback <account>... (or "none")');
      if (rest[0] === 'none') return err(`${tilde(writeProjectKey(process.cwd(), 'fallback', undefined))}: fallback removed`);
      rest.forEach(requireAccount);
      return err(`${tilde(writeProjectKey(process.cwd(), 'fallback', rest.join(', ')))}: fallback = ${rest.join(', ')}`);
    }
    case 'switch-at': {
      parseSwitchAt(rest[0] ?? '');
      if (!rest[0]) throw new Error('Usage: claude-accounts switch-at <90%|limit|off>');
      return err(`${tilde(writeProjectKey(process.cwd(), 'switch-at', rest[0]))}: switch-at = ${rest[0]}`);
    }
    case 'bind': {
      const acct = requireAccount(rest[0]);
      const target = norm(rest[1] || process.cwd());
      setKv(FILES.map, target, acct.name);
      return err(`Bound: ${tilde(target)} -> ${acct.name}`);
    }
    case 'unbind': {
      const target = norm(rest[0] || process.cwd());
      const rows = readTsv(FILES.map);
      const kept = rows.filter((r) => !samePath(norm(r[0]), target));
      writeTsv(FILES.map, kept);
      return err(kept.length === rows.length ? `No binding for ${tilde(target)}` : `Unbound: ${tilde(target)}`);
    }
    case 'install':
      return install(rest[0]);
    case 'uninstall':
      return install(rest[0], true);
    case 'help':
    case '-h':
    case '--help':
      return console.log(HELP);
    default:
      err(`Unknown command: ${cmd}\n`);
      console.log(HELP);
      return 1;
  }
}

main().then(
  (code) => process.exit(typeof code === 'number' ? code : 0),
  (e) => {
    err(`claude-accounts: ${e.message}`);
    process.exit(cmd() === 'statusline' || cmd() === 'hook' ? 0 : 1);
  },
);

function cmd() {
  return process.argv[2];
}
