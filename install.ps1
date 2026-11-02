$ErrorActionPreference = 'Stop'

$Base = if ($env:CLAUDE_ACCOUNTS_BASE) { $env:CLAUDE_ACCOUNTS_BASE } else { 'https://laratusk.github.io/claude-accounts' }
$Dir = Join-Path $HOME '.claude-accounts'
$SkillDir = Join-Path $HOME '.claude\skills\claude-accounts'

if (-not (Get-Command node -ErrorAction SilentlyContinue)) {
  throw 'Node.js 18+ is required. Install it from https://nodejs.org (or: winget install OpenJS.NodeJS.LTS) and re-run.'
}
$major = [int](node -p "process.versions.node.split('.')[0]")
if ($major -lt 18) { throw "Node.js 18+ is required (found $(node -v))." }

Write-Host "Installing claude-accounts into $Dir" -ForegroundColor Cyan
New-Item -ItemType Directory -Force -Path $Dir, $SkillDir | Out-Null
Invoke-WebRequest -UseBasicParsing "$Base/claude-accounts.mjs" -OutFile (Join-Path $Dir 'claude-accounts.mjs')
Invoke-WebRequest -UseBasicParsing "$Base/skill/SKILL.md" -OutFile (Join-Path $SkillDir 'SKILL.md')
Write-Host "Skill installed in $SkillDir"

node (Join-Path $Dir 'claude-accounts.mjs') install powershell

$policy = Get-ExecutionPolicy -Scope CurrentUser
if ($policy -in 'Restricted', 'Undefined' -and (Get-ExecutionPolicy) -eq 'Restricted') {
  Write-Host ''
  Write-Host 'Your execution policy blocks $PROFILE. Run once:' -ForegroundColor Yellow
  Write-Host '  Set-ExecutionPolicy -Scope CurrentUser RemoteSigned'
}

Write-Host ''
Write-Host 'Done. Next:' -ForegroundColor Green
Write-Host '  1. Restart PowerShell'
Write-Host '  2. claude-accounts add <alias|email>'
Write-Host '  3. claude-accounts login <alias|email>'
Write-Host '  4. cd your\project; claude-accounts use <alias|email>'
