# Publishes the version in VERSION: tests, builds the zip and the setup
# program, signs the update information, and makes the GitHub release that
# every copy of the app finds. docs/development.md ("Releasing") explains it.
#
# Needs GitHub's command-line tool (gh), signed in, OpenSSL 3 (Git for Windows
# has it), Inno Setup 7, and the private signing key, which never leaves this
# PC and is never printed.
#
# Usage: powershell -File tools/release/publish.ps1 [-DryRun] [-Key <file>] [-TargetDir <dir>] [-OutDir <dir>] [-SkipTests]
#   -DryRun     everything but publishing
#   -SkipTests  only when the same commit's tests just passed
param(
  [string]$Key = (Join-Path $env:USERPROFILE "chezharuo-signing\update-key.pem"),
  [string]$TargetDir = "",
  [string]$OutDir = "",
  [switch]$DryRun,
  [switch]$SkipTests
)
$ErrorActionPreference = "Stop"
$repo = (Resolve-Path (Join-Path $PSScriptRoot "..\..")).Path
Set-Location $repo
if (-not $OutDir) { $OutDir = Join-Path $repo "target\package" }
if (-not $TargetDir) { $TargetDir = Join-Path $repo "target" }

function Find-Tool([string]$Name, [string[]]$Places) {
  $found = Get-Command $Name -ErrorAction SilentlyContinue | Select-Object -First 1
  if ($found) { return $found.Source }
  $place = $Places | Where-Object { Test-Path $_ } | Select-Object -First 1
  if ($place) { return $place }
  throw "$Name isn't installed"
}
$openssl = Find-Tool "openssl.exe" @("$env:ProgramFiles\Git\usr\bin\openssl.exe")

# --- what is published

$version = (Get-Content VERSION -Raw).Trim()
if ($version -notmatch '^\d+\.\d+\.\d+$') { throw "VERSION isn't like 1.2.3: $version" }
$tag = "v$version"
$brand = Get-Content crates\hydra-brand\src\lib.rs -Raw
$repository = [regex]::Match($brand, 'REPOSITORY: &str = "([^"]*)"').Groups[1].Value
$publicKey = [regex]::Match($brand, 'UPDATE_KEY: &str = "([^"]*)"').Groups[1].Value
if (-not $repository) { throw "hydra_brand::REPOSITORY is empty: the app wouldn't look for updates" }
if (& git status --porcelain) { throw "commit or remove your changes first" }

$section = [regex]::Match((Get-Content CHANGELOG.md -Raw -Encoding UTF8), "(?ms)^## $([regex]::Escape($version))\s*?\r?\n(.*?)(?=^## |\z)")
$notes = $section.Groups[1].Value.Trim() -replace "`r", ""
# the update window shows plain text
$plain = $notes -replace "\*\*", ""
if (-not $notes) { throw "CHANGELOG.md says nothing about $version" }

if (-not $DryRun) {
  $gh = Find-Tool "gh.exe" @("$env:ProgramFiles\GitHub CLI\gh.exe", "$env:LOCALAPPDATA\Programs\GitHub CLI\bin\gh.exe")
  $commit = (& git rev-parse HEAD).Trim()
  $published = (& $gh api "repos/$repository/commits/main" --jq .sha)
  if ($LASTEXITCODE -or $published.Trim() -ne $commit) { throw "push this commit to main of $repository first" }
  $tags = @(& $gh api "repos/$repository/releases" --paginate --jq ".[].tag_name")
  if ($LASTEXITCODE) { throw "couldn't read the releases of $repository" }
  if ($tags -contains $tag) { throw "$tag is already published: raise VERSION" }
}

# --- the key belongs to the app: a wrong one would publish an update that
#     every copy refuses

if (-not (Test-Path -LiteralPath $Key -PathType Leaf)) { throw "no signing key at $Key" }
$work = Join-Path $OutDir "signing"
New-Item -ItemType Directory -Force $work | Out-Null
$public = Join-Path $work "public.der"
& $openssl pkey -in $Key -pubout -outform DER -out $public
if ($LASTEXITCODE) { throw "couldn't read the signing key" }
$bytes = [IO.File]::ReadAllBytes($public)
$half = [Convert]::ToBase64String($bytes[($bytes.Length - 32)..($bytes.Length - 1)])
if ($half -ne $publicKey) { throw "this key isn't the one in hydra_brand::UPDATE_KEY" }

# --- test and build

if (-not $SkipTests) {
  & (Join-Path $repo "tools\test.ps1") -TargetDir $TargetDir
}
& (Join-Path $repo "tools\package\package-windows.ps1") -Setup -OutDir $OutDir -TargetDir $TargetDir
$short = (& git rev-parse --short HEAD).Trim()
$zip = Join-Path $OutDir "Chez-Haruo-$version-$short-windows-x64.zip"
$installer = Join-Path $OutDir "Chez-Haruo-Setup-$version.exe"
$app = Join-Path $OutDir "Chez-Haruo-$version-$short-windows-x64\Chez Haruo"
foreach ($file in $zip, $installer) { if (-not (Test-Path $file)) { throw "missing: $file" } }
if (-not (Test-Path (Join-Path $app "licenses\THIRD-PARTY-RUST.html"))) {
  throw "the package lacks the Rust libraries' licences: cargo install --locked cargo-about@0.9.3 --features cli"
}

# --- the update information and its signature

$sha = [Security.Cryptography.SHA512]::Create()
$stream = [IO.File]::OpenRead($zip)
try { $hash = [Convert]::ToBase64String($sha.ComputeHash($stream)) } finally { $stream.Dispose() }
$name = Split-Path $zip -Leaf
$lines = @("version: $version", "notes: |") + @($plain -split "`n" | ForEach-Object { "  $_".TrimEnd() }) +
  @("files:", "  - url: $name", "    sha512: $hash", "    size: $((Get-Item $zip).Length)")
$feed = Join-Path $OutDir "latest.yml"
[IO.File]::WriteAllText($feed, ($lines -join "`n") + "`n", [Text.UTF8Encoding]::new($false))
$raw = Join-Path $work "latest.sig"
& $openssl pkeyutl -sign -rawin -inkey $Key -in $feed -out $raw
if ($LASTEXITCODE) { throw "signing failed" }
& $openssl pkeyutl -verify -rawin -pubin -keyform DER -inkey $public -in $feed -sigfile $raw
if ($LASTEXITCODE) { throw "the signature doesn't check out" }
[IO.File]::WriteAllText("$feed.sig", [Convert]::ToBase64String([IO.File]::ReadAllBytes($raw)))
Remove-Item -Recurse -Force $work

$files = $installer, $zip, $feed, "$feed.sig"
if ($DryRun) {
  "Ready, not published: $tag"
  $files
  return
}

# --- publish

$text = Join-Path $OutDir "notes.md"
[IO.File]::WriteAllText($text, $notes + "`n", [Text.UTF8Encoding]::new($false))
& $gh release create $tag @files --repo $repository --target $commit --title "Chez Haruo $version" --notes-file $text
if ($LASTEXITCODE) { throw "publishing failed: look at https://github.com/$repository/releases" }
"Published: https://github.com/$repository/releases/tag/$tag"
