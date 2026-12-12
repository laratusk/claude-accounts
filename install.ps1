$ErrorActionPreference = 'Stop'

$Base = if ($env:CLAUDE_ACCOUNTS_BASE) { $env:CLAUDE_ACCOUNTS_BASE } else { 'https://laratusk.github.io/claude-accounts' }
$Dir = Join-Path $HOME '.claude-accounts'
$SkillDir = Join-Path $HOME '.claude\skills\claude-accounts'
$Target = 'x86_64-pc-windows-msvc'

Write-Host "Installing claude-accounts into $Dir" -ForegroundColor Cyan
New-Item -ItemType Directory -Force -Path $Dir, $SkillDir | Out-Null
$Tmp = Join-Path ([System.IO.Path]::GetTempPath()) "claude-accounts-$PID.exe"
try {
  Invoke-WebRequest -UseBasicParsing "$Base/bin/$Target/claude-accounts.exe" -OutFile $Tmp
  Invoke-WebRequest -UseBasicParsing "$Base/skill/SKILL.md" -OutFile (Join-Path $SkillDir 'SKILL.md')
  Write-Host "Skill installed in $SkillDir"

  # The program copies itself into $Dir\bin and sets up the profile and Claude's settings.
  & $Tmp install powershell
  if ($LASTEXITCODE -ne 0) { throw 'claude-accounts install failed' }
} finally {
  Remove-Item -Force -ErrorAction SilentlyContinue $Tmp
}
# The Node version that this one replaces.
Remove-Item -Force -ErrorAction SilentlyContinue (Join-Path $Dir 'claude-accounts.mjs')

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
