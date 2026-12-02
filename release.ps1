<#
  Release helper for DN Invoicing. Same steps as the 7 Days to Die Server Manager's and
  Rust Command Deck's release.ps1.

  Steps (each asks first, so partial runs work):
    0. Bump version    -> rewrites the workspace version in Cargo.toml, offers to commit
    1. Build           -> optimised .exe (with its icon), copied to dist\DNInvoicing-<ver>.exe
    2. Website         -> uploads the exe + latest.json to the update site over SSH and keeps only
                          the newest 5 exes there. Installed apps update from here.
    3. GitHub release  -> archives the exe as a release on the source repo (every version kept)
    4. Source sync     -> optional commit + push of the source

  The SSH login for step 2 (user@host, port, folder, key file) is asked once and saved in
  release.local.psd1 (git-ignored). cPanel SSH uses keys: create one with
    ssh-keygen -t ed25519 -f "$env:USERPROFILE\.ssh\rcd_release"
  then Import + Authorize the .pub file under cPanel > SSH Access (the Rust Command Deck key
  works here too). Nothing secret is stored here.

  -Yes runs steps 1-4 without prompting and SKIPS step 0: a version number can only come from
  a human, and prompting for it unattended would hang the run.

  NOTE: keep this file ASCII-only. Windows PowerShell 5.1 reads a BOM-less script as ANSI, so
  UTF-8 box-drawing or accented characters mangle it into a parse error.
#>
[CmdletBinding()]
param([switch]$Yes)

$ErrorActionPreference = 'Stop'
$repo = $PSScriptRoot

$cargo     = Join-Path $env:USERPROFILE '.cargo\bin\cargo.exe'
# The crates take their version from [workspace.package] in the root Cargo.toml.
$manifests = @(
    (Join-Path $repo 'Cargo.toml')
)
$builtExe  = Join-Path $repo 'target\release\DNInvoicing.exe'
$distDir   = Join-Path $repo 'dist'

# The update site. Must match inv_infra::self_update::MANIFEST_URL (= $publicUrl + latest.json).
$publicUrl = 'https://devnode.co.za/dn-invoicing/app/'
$keepOnSite = 5

# Every version is archived as a release here (the repo can stay private).
$releaseRepo = 'Swannie1971/Invoicing-App_RUST'

$localConfig = Join-Path $repo 'release.local.psd1'
$ssh = Join-Path $env:WINDIR 'System32\OpenSSH\ssh.exe'
$scp = Join-Path $env:WINDIR 'System32\OpenSSH\scp.exe'

function Write-Step ($m) { Write-Host "`n=== $m ===" -ForegroundColor Cyan }
function Write-Ok   ($m) { Write-Host "  OK   $m" -ForegroundColor Green }
function Write-Warn ($m) { Write-Host "  WARN $m" -ForegroundColor Yellow }
function Write-Fail ($m) { Write-Host "  FAIL $m" -ForegroundColor Red }

function Ask ($question) {
    if ($Yes) { return $true }
    while ($true) {
        $a = Read-Host "$question [y/n]"
        if ($a -match '^(y|yes)$') { return $true }
        if ($a -match '^(n|no)$')  { return $false }
    }
}

# Runs a native program (cargo, git, gh) and returns its exit code. Its output - including the
# progress those tools print on STDERR - is shown as plain text. Windows PowerShell 5.1 turns any
# STDERR line into a terminating error under ErrorActionPreference=Stop, which killed the script
# on cargo's normal "Locking 3 packages" message; success is judged by the exit code instead.
function Invoke-Tool {
    param([string]$Exe, [string[]]$ToolArgs, [switch]$Quiet)
    $old = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        & $Exe @ToolArgs 2>&1 | ForEach-Object { if (-not $Quiet) { Write-Host "  $_" } }
        return $LASTEXITCODE
    } finally {
        $ErrorActionPreference = $old
    }
}

# Like Invoke-Tool but attached to the console, so ssh/scp can ask for a password.
function Invoke-Interactive {
    param([string]$Exe, [string[]]$ToolArgs)
    $old = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        & $Exe @ToolArgs
        return $LASTEXITCODE
    } finally {
        $ErrorActionPreference = $old
    }
}

function Get-Gh {
    $cmd = Get-Command gh -ErrorAction SilentlyContinue
    if ($cmd) { return $cmd.Source }
    $default = 'C:\Program Files\GitHub CLI\gh.exe'
    if (Test-Path $default) { return $default }
    return $null
}

# Release notes are asked once and used for both the website and the GitHub release.
$script:notes = $null
function Get-Notes {
    if ($null -ne $script:notes) { return $script:notes }
    $n = if ($Yes) { '' } else { Read-Host "Release notes (blank = default)" }
    if ([string]::IsNullOrWhiteSpace($n)) {
        $n = "Update for existing installs. DN Invoicing offers this automatically on launch."
    }
    $script:notes = $n
    return $n
}

# SSH login for the update site, asked once and kept in release.local.psd1 (git-ignored).
function Get-SiteConfig {
    if (Test-Path $localConfig) {
        $cfg = Import-PowerShellDataFile $localConfig
        # The login is tied to the site it was entered for; a new $publicUrl asks again.
        if ($cfg.SshTarget -and $cfg.RemoteDir -and $cfg.PublicUrl -eq $publicUrl) { return $cfg }
        if ($cfg.SshTarget) { Write-Host "  The update site is now $publicUrl - the saved SSH login was for another site." -ForegroundColor Yellow }
    }
    if ($Yes) { Write-Fail "no SSH login for $publicUrl yet - run once without -Yes to set it up"; exit 1 }
    Write-Host "  Website upload: tell me how to reach the server for $publicUrl (saved in release.local.psd1)." -ForegroundColor Cyan
    $target = (Read-Host "   SSH login, e.g. myuser@devnode.co.za").Trim()
    $port   = (Read-Host "   SSH port (blank = 22)").Trim()
    if ([string]::IsNullOrWhiteSpace($port)) { $port = '22' }
    $dir    = (Read-Host "   Folder on the server that serves $publicUrl (e.g. public_html/dn-invoicing/app)").Trim().Trim('"', "'")
    # Servers use forward slashes; accept a Windows-style public_html\dn-invoicing\app too.
    $dir    = $dir.Replace('\', '/').TrimEnd('/')
    if ($target -notmatch '^[\w.\-]+@[\w.\-]+$') { Write-Fail "the login must look like user@host"; exit 1 }
    if ($port -notmatch '^\d+$') { Write-Fail "the port must be a number"; exit 1 }
    if ([string]::IsNullOrWhiteSpace($dir) -or $dir -match "['`"\\]") { Write-Fail "invalid folder"; exit 1 }
    $defKey = Join-Path $env:USERPROFILE '.ssh\rcd_release'
    $key    = (Read-Host "   SSH key file (blank = $defKey)").Trim().Trim('"')
    if ([string]::IsNullOrWhiteSpace($key)) { $key = $defKey }
    if ($key -match "'") { Write-Fail "invalid key path"; exit 1 }
    if (-not (Test-Path $key)) { Write-Warn "$key doesn't exist yet - create it with ssh-keygen before uploading" }
    $text = "@{`r`n    PublicUrl = '$publicUrl'`r`n    SshTarget = '$target'`r`n    SshPort   = '$port'`r`n    RemoteDir = '$dir'`r`n    SshKey    = '$key'`r`n}`r`n"
    [System.IO.File]::WriteAllText($localConfig, $text, (New-Object System.Text.UTF8Encoding $false))
    Write-Ok "saved $localConfig"
    return Import-PowerShellDataFile $localConfig
}

# ---------------------------------------------------------------------------
# Version helpers - the [workspace.package] version is the first 'version = "..."' line of the
# root Cargo.toml.
# Dependency lines use 'name = { version = ... }' and are never matched by the ^ anchor.
# ---------------------------------------------------------------------------

function Read-AppVersion {
    $m = Select-String -Path $manifests[0] -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1
    if (-not $m) { Write-Fail "Could not find the version in $($manifests[0])"; exit 1 }
    return $m.Matches[0].Groups[1].Value
}

function Set-AppVersion ($new) {
    foreach ($f in $manifests) {
        $text = [System.IO.File]::ReadAllText($f)
        $rx = New-Object System.Text.RegularExpressions.Regex '(?m)^version\s*=\s*"[^"]+"'
        $text = $rx.Replace($text, "version = `"$new`"", 1)
        [System.IO.File]::WriteAllText($f, $text, (New-Object System.Text.UTF8Encoding $false))
    }
}

# ---------------------------------------------------------------------------
# Step 0 - bump
# ---------------------------------------------------------------------------

$version = Read-AppVersion
Write-Host "`n  DN INVOICING" -ForegroundColor Cyan
Write-Host "  ----------------------------" -ForegroundColor Cyan
Write-Host "  current version : $version" -ForegroundColor Cyan
Write-Host "  update site     : $publicUrl (keeps the newest $keepOnSite)" -ForegroundColor Cyan
Write-Host "  archive         : github.com/$releaseRepo releases" -ForegroundColor Cyan

if (-not $Yes -and (Ask "0. Bump the version?")) {
    while ($true) {
        $new = (Read-Host "   New version (blank = keep $version)").Trim()
        if ([string]::IsNullOrWhiteSpace($new)) { break }
        if ($new -notmatch '^\d+\.\d+\.\d+$') { Write-Warn "Use e.g. 2.0.1"; continue }
        if ($new -eq $version) { break }

        Set-AppVersion $new
        $version = Read-AppVersion
        if ($version -ne $new) { Write-Fail "Version did not take - check Set-AppVersion"; exit 1 }
        Write-Ok "bumped to $version"

        # Refresh Cargo.lock so it carries the new version too (offline, no upgrades).
        $null = Invoke-Tool $cargo @('update', '--workspace', '--offline') -Quiet

        # Stages ONLY the version files by path, so unrelated work in progress is never swept
        # into a "Bump version" commit. Nothing is pushed here.
        if (Ask "   Commit the bump locally?") {
            if ((Invoke-Tool git (@('-C', $repo, 'add', '--') + $manifests + (Join-Path $repo 'Cargo.lock'))) -ne 0) { Write-Fail "git add failed"; exit 1 }
            if ((Invoke-Tool git @('-C', $repo, 'commit', '-m', "Bump version to $version")) -ne 0) { Write-Fail "git commit failed"; exit 1 }
            Write-Ok "committed locally: Bump version to $version  (not pushed)"
        } else {
            Write-Warn "the bump is not committed - the release tag will not match any commit"
        }
        break
    }
}

$tag       = "v$version"
$assetName = "DNInvoicing-$version.exe"
$assetPath = Join-Path $distDir $assetName
Write-Host "`n  releasing $tag" -ForegroundColor Cyan

# ---------------------------------------------------------------------------
# Step 1 - build
# ---------------------------------------------------------------------------

if (Ask "1. Build the release exe?") {
    Write-Step "cargo build --release"

    if (-not (Test-Path $cargo)) { Write-Fail "cargo not found at $cargo"; exit 1 }
    if (Get-Process DNInvoicing -ErrorAction SilentlyContinue) {
        Write-Fail "DN Invoicing is running - close it first (Windows locks a running exe)."
        exit 1
    }

    # Remove the old copy first: a stale exe would otherwise be published if the build failed.
    if (Test-Path $assetPath) { Remove-Item -Force $assetPath }

    if ((Invoke-Tool $cargo @('build', '--release', '-p', 'dn-invoicing')) -ne 0) { Write-Fail "build failed"; exit 1 }
    if (-not (Test-Path $builtExe)) { Write-Fail "expected the exe at $builtExe"; exit 1 }

    New-Item -ItemType Directory -Force $distDir | Out-Null
    Copy-Item $builtExe $assetPath -Force

    $mb = [math]::Round((Get-Item $assetPath).Length / 1MB, 1)
    Write-Ok "$assetPath  ($mb MB)"
}

# ---------------------------------------------------------------------------
# Step 2 - update website
# ---------------------------------------------------------------------------

if (Ask "2. Publish $tag to the update site ($publicUrl)?") {
    Write-Step "website upload"

    if (-not (Test-Path $assetPath)) { Write-Fail "no built exe for $version - run step 1 first"; exit 1 }
    if (-not (Test-Path $ssh) -or -not (Test-Path $scp)) {
        Write-Fail "Windows OpenSSH client not found (Settings > Apps > Optional features > OpenSSH Client)"; exit 1
    }
    $site = Get-SiteConfig
    $port = if ($site.SshPort) { "$($site.SshPort)" } else { '22' }
    $dir  = $site.RemoteDir
    # The key from release.local.psd1 (cPanel SSH uses keys); none = ssh's default keys.
    $keyArgs = @()
    if ($site.SshKey) {
        if (-not (Test-Path $site.SshKey)) { Write-Fail "SSH key $($site.SshKey) not found (see release.local.psd1)"; exit 1 }
        $keyArgs = @('-i', $site.SshKey)
    }

    # latest.json - what installed apps read. Written without a BOM.
    $hash = (Get-FileHash -Algorithm SHA256 $assetPath).Hash.ToLowerInvariant()
    $size = (Get-Item $assetPath).Length
    $manifest = [ordered]@{
        version   = $version
        url       = "$publicUrl$assetName"
        size      = $size
        sha256    = $hash
        notes     = (Get-Notes)
        published = (Get-Date).ToString('yyyy-MM-dd')
    }
    $manifestPath = Join-Path $distDir 'latest.json'
    [System.IO.File]::WriteAllText($manifestPath, ($manifest | ConvertTo-Json), (New-Object System.Text.UTF8Encoding $false))
    Write-Ok "latest.json  (sha256 $($hash.Substring(0, 12))...)"

    Write-Host "  Creating $dir on the server (ssh may ask for your password)..." -ForegroundColor Cyan
    if ((Invoke-Interactive $ssh ($keyArgs + @('-p', $port, $site.SshTarget, "mkdir -p '$dir'"))) -ne 0) { Write-Fail "could not reach the server / create the folder"; exit 1 }

    # The exe goes first and latest.json last, so the site never points at a missing file.
    Write-Host "  Uploading the exe, then latest.json (scp may ask for your password)..." -ForegroundColor Cyan
    if ((Invoke-Interactive $scp ($keyArgs + @('-P', $port, $assetPath, $manifestPath, "$($site.SshTarget):$dir/"))) -ne 0) { Write-Fail "upload failed"; exit 1 }

    # Keep only the newest $keepOnSite exes (older ones live on in the GitHub releases).
    Write-Host "  Removing all but the newest $keepOnSite versions (ssh may ask for your password)..." -ForegroundColor Cyan
    $prune = "cd '$dir' && ls -1t DNInvoicing-*.exe 2>/dev/null | tail -n +$($keepOnSite + 1) | while read f; do rm -f -- `"`$f`"; echo removed `$f; done; echo now on the site:; ls -1t DNInvoicing-*.exe"
    if ((Invoke-Interactive $ssh ($keyArgs + @('-p', $port, $site.SshTarget, $prune))) -ne 0) { Write-Warn "clean-up of old versions failed (the release itself is live)" }

    # Check the public URLs really serve what was uploaded.
    try {
        $live = Invoke-RestMethod -Uri ("$($publicUrl)latest.json?t=" + [DateTime]::UtcNow.Ticks) -Headers @{ 'Cache-Control' = 'no-cache' } -TimeoutSec 20
        if ($live.version -eq $version -and $live.sha256 -eq $hash) { Write-Ok "$($publicUrl)latest.json is live: $version" }
        else { Write-Warn "latest.json on the site says $($live.version) - is the folder the one that serves $publicUrl ?" }
    } catch {
        Write-Warn "couldn't read $($publicUrl)latest.json back: $($_.Exception.Message)"
    }
    Write-Host "  Installed apps will offer $version on their next launch." -ForegroundColor Green
}

# ---------------------------------------------------------------------------
# Step 3 - GitHub release (archive)
# ---------------------------------------------------------------------------

if (Ask "3. Archive $tag as a GitHub release on ${releaseRepo}?") {
    Write-Step "gh release create $tag"

    $gh = Get-Gh
    if (-not $gh) {
        Write-Fail "gh.exe not found. Install the GitHub CLI (winget install GitHub.cli), then run: gh auth login"
        exit 1
    }
    if (-not (Test-Path $assetPath)) { Write-Fail "no built exe for $version - run step 1 first"; exit 1 }

    # gh writes "release not found" to STDERR when the tag is absent; judge by exit code.
    $exists = ((Invoke-Tool $gh @('release', 'view', $tag, '--repo', $releaseRepo) -Quiet) -eq 0)
    if ($exists) {
        Write-Warn "release $tag already exists on $releaseRepo"
        if (-not (Ask "  Delete and recreate it?")) { exit 0 }
        if ((Invoke-Tool $gh @('release', 'delete', $tag, '--repo', $releaseRepo, '--yes', '--cleanup-tag')) -ne 0) { Write-Fail "could not delete the existing release"; exit 1 }
    }

    # Notes go through a file: Windows PowerShell 5.1 doesn't escape double quotes inside a
    # native argument, so "quoted words" would be split into separate arguments.
    $notesFile = Join-Path ([System.IO.Path]::GetTempPath()) "dninv-release-notes-$tag.md"
    [System.IO.File]::WriteAllText($notesFile, (Get-Notes), (New-Object System.Text.UTF8Encoding $false))

    $ghArgs  = @('release', 'create', $tag, $assetPath)
    $ghArgs += @('--repo', $releaseRepo, '--title', $tag, '--notes-file', $notesFile)

    $ghExit = Invoke-Tool $gh $ghArgs
    Remove-Item $notesFile -ErrorAction SilentlyContinue
    if ($ghExit -ne 0) { Write-Fail "gh release create failed"; exit 1 }

    Write-Ok "https://github.com/$releaseRepo/releases/tag/$tag"
}

# ---------------------------------------------------------------------------
# Step 4 - source sync
# ---------------------------------------------------------------------------

if (Ask "4. Commit and push source changes to GitHub?") {
    Write-Step "Git sync"

    $msg = if ($Yes) { '' } else { Read-Host "Commit message (blank = 'Update')" }
    if ([string]::IsNullOrWhiteSpace($msg)) { $msg = "Update" }

    if ((Invoke-Tool git @('-C', $repo, 'add', '.')) -ne 0) { Write-Fail "git add failed"; exit 1 }

    # Nothing staged (e.g. already committed) is fine - just push.
    if ((Invoke-Tool git @('-C', $repo, 'diff', '--cached', '--quiet') -Quiet) -ne 0) {
        $msgFile = Join-Path ([System.IO.Path]::GetTempPath()) "dninv-commit-msg.txt"
        [System.IO.File]::WriteAllText($msgFile, $msg, (New-Object System.Text.UTF8Encoding $false))
        $gitExit = Invoke-Tool git @('-C', $repo, 'commit', '-F', $msgFile)
        Remove-Item $msgFile -ErrorAction SilentlyContinue
        if ($gitExit -ne 0) { Write-Fail "git commit failed"; exit 1 }
    }

    if ((Invoke-Tool git @('-C', $repo, 'push', 'origin', 'main')) -ne 0) { Write-Fail "git push failed"; exit 1 }

    Write-Ok "source pushed to main"
}

Write-Host "`nDone." -ForegroundColor Green
