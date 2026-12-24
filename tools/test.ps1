# Builds every test program, then runs them side by side.
#
# Usage (from anywhere): powershell -File tools/test.ps1 [-TargetDir <dir>]
param([string]$TargetDir = "")
$ErrorActionPreference = "Stop"
$repo = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
Set-Location $repo
. (Join-Path $repo "tools\env-windows.ps1") *> $null
if ($TargetDir) { $env:CARGO_TARGET_DIR = $TargetDir }
elseif (-not $env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR = Join-Path $repo "target" }
$logs = Join-Path $env:CARGO_TARGET_DIR "test-logs"
New-Item -ItemType Directory -Force $logs | Out-Null

# through cmd: Windows PowerShell takes a program's messages for errors
$errors = Join-Path $logs "build.txt"
$lines = & cmd /c "cargo test --locked --workspace --no-run --message-format=json-render-diagnostics 2>`"$errors`""
if ($LASTEXITCODE) {
  Get-Content $errors -Tail 60
  throw "the tests didn't build"
}
# the DLLs that build scripts made
$folders = @("$env:CARGO_TARGET_DIR\debug", "$env:CARGO_TARGET_DIR\debug\deps")
$folders += Get-ChildItem "$env:CARGO_TARGET_DIR\debug\build" -Recurse -Filter *.dll | ForEach-Object DirectoryName
$env:PATH = (($folders | Select-Object -Unique) -join ";") + ";$env:PATH"

$runs = foreach ($line in $lines) {
  if ($line -notmatch '"executable":"') { continue }
  $built = $line | ConvertFrom-Json
  if (-not $built.profile.test) { continue }
  $log = Join-Path $logs ([IO.Path]::GetFileNameWithoutExtension($built.executable) + ".txt")
  $process = Start-Process -FilePath $built.executable -WorkingDirectory (Split-Path $built.manifest_path) `
    -RedirectStandardOutput $log -RedirectStandardError "$log.errors" -NoNewWindow -PassThru
  $null = $process.Handle # or its exit code is lost
  [pscustomobject]@{ Name = $built.target.name; Process = $process; Log = $log }
}
$passed = 0
$failed = @()
foreach ($run in $runs) {
  $run.Process.WaitForExit()
  $text = "$(Get-Content $run.Log -Raw)"
  foreach ($found in [regex]::Matches($text, '(\d+) passed;')) { $passed += [int]$found.Groups[1].Value }
  if ($run.Process.ExitCode) {
    $failed += $run.Name
    $text
  }
}
"$passed tests passed in $(@($runs).Count) programs"
if ($failed) { throw "failed: $($failed -join ', ')" }
if ($passed -eq 0) { throw "no test ran" }
