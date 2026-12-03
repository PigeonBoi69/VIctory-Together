<#
.SYNOPSIS
    Sets up a second PC for the experimental multiplayer test, as far as a script can.

.DESCRIPTION
    Run it from the folder the branch was unzipped to (scripts\setup-second-pc.ps1) in a
    PowerShell window; "Run as administrator" lets it add the firewall rule too. It:

      1. checks the game's executable (your own copy, on this PC);
      2. installs what is missing, after asking: Git, Rustup (the toolchain the repo pins),
         and the Visual Studio C++ Build Tools (winget; several GB, a few minutes);
      3. builds the layer:  cargo build --locked --release -p victory;
      4. adds a Windows Firewall rule for UDP (private/domain networks) for victory.exe;
      5. writes the launcher's settings (%LOCALAPPDATA%\revictory\launcher.txt): the game,
         multiplayer on, join or host, your name, the address and the port, and
         "Translate and warm before playing" (this PC's shaders have to be made once);
      6. opens the launcher. Press PLAY there.

    Nothing is sent anywhere: the only downloads are the tools above (winget, rustup)
    and the repo's crates. -DryRun prints what would be done and changes nothing.

.PARAMETER GameExe
    The game's executable on this PC (your own copy).
.PARAMETER Role
    Join (default) a host's session, or Host one.
.PARAMETER HostAddress
    The host's address, for Join (a LAN address such as 192.168.1.20, or a VPN one).
.PARAMETER Extra
    More VICTORY_NAME=value settings for the launcher's "More" field, with ; between them.

.EXAMPLE
    .\scripts\setup-second-pc.ps1 -GameExe 'D:\Games\Leonida\game_scarlett_master.exe' -HostAddress 192.168.1.20
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$GameExe,
    [ValidateSet('Join', 'Host')][string]$Role = 'Join',
    [string]$HostAddress = '',
    [ValidateRange(1, 65535)][int]$Port = 47770,
    [string]$PlayerName = $env:USERNAME,
    [string]$Extra = '',
    [string]$RepoUrl = 'https://github.com/ReTerryDavis/ReVIctory',
    [string]$Branch = 'multiplayer',
    [switch]$Yes,
    [switch]$DryRun,
    [switch]$SkipPrerequisites,
    [switch]$SkipBuild,
    [switch]$SkipFirewall,
    [switch]$NoPrepare,
    [switch]$NoLaunch
)

$ErrorActionPreference = 'Stop'

function Say([string]$text) { Write-Host "[setup] $text" -ForegroundColor Cyan }
function Warn([string]$text) { Write-Host "[setup] $text" -ForegroundColor Yellow }
function Dry([string]$text) { Write-Host "[dry run] would: $text" -ForegroundColor DarkYellow }

function Test-Admin {
    $id = [Security.Principal.WindowsIdentity]::GetCurrent()
    return (New-Object Security.Principal.WindowsPrincipal($id)).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
}

function Ask([string]$question) {
    if ($Yes) { return $true }
    $answer = Read-Host "$question [y/N]"
    return ($answer -match '^(y|yes)$')
}

function Update-SessionPath {
    $machine = [Environment]::GetEnvironmentVariable('Path', 'Machine')
    $user = [Environment]::GetEnvironmentVariable('Path', 'User')
    $env:Path = "$machine;$user;$env:USERPROFILE\.cargo\bin"
}

function Test-Command([string]$name) {
    return [bool](Get-Command $name -ErrorAction SilentlyContinue)
}

function Test-MsvcTools {
    $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
    if (-not (Test-Path -LiteralPath $vswhere)) { return $false }
    $found = & $vswhere -products '*' -requires 'Microsoft.VisualStudio.Component.VC.Tools.x86.x64' -property installationPath
    return [bool]$found
}

# Lines of key=value kept as they are, except the keys given, which are set.
function Set-SettingLines([string]$path, [System.Collections.Specialized.OrderedDictionary]$values) {
    $lines = @()
    if (Test-Path -LiteralPath $path) { $lines = @(Get-Content -LiteralPath $path) }
    $kept = @()
    foreach ($line in $lines) {
        $key = ($line -split '=', 2)[0].Trim()
        if (-not $values.Contains($key)) { $kept += $line }
    }
    foreach ($key in $values.Keys) { $kept += ('{0}={1}' -f $key, $values[$key]) }
    return (($kept -join "`n") + "`n")
}

function Write-Utf8([string]$path, [string]$text) {
    # No byte order mark: the launcher reads the first key as it is.
    [System.IO.File]::WriteAllText($path, $text, (New-Object System.Text.UTF8Encoding($false)))
}

# --- what was asked, made safe --------------------------------------------------------
$name = (($PlayerName -replace '[;\x00-\x1f]', '').Trim())
if ($name.Length -gt 24) { $name = $name.Substring(0, 24) }
if (-not $name) { $name = 'Player2' }
$address = ($HostAddress.Trim() -replace '[^A-Za-z0-9.:\[\]_-]', '')

Say "Second-PC setup: $Role as '$name', port $Port."
if ($Role -eq 'Join' -and -not $address) {
    throw 'Joining needs the host''s address: -HostAddress 192.168.1.20 (the host''s own address on your network, or its VPN address).'
}
if (-not (Test-Path -LiteralPath $GameExe -PathType Leaf)) {
    throw "The game's executable was not found: $GameExe  (give the path of your own copy on this PC with -GameExe)."
}

# --- where the source is --------------------------------------------------------------
$repo = Split-Path -Parent $PSScriptRoot
if (-not (Test-Path -LiteralPath (Join-Path $repo 'Cargo.toml'))) {
    $repo = Join-Path $env:USERPROFILE 'ReVIctory'
    Say "This script is not inside the repo; the source goes to $repo ($RepoUrl, branch $Branch)."
}
Say "Repo: $repo"

# --- 1. prerequisites -----------------------------------------------------------------
if (-not $SkipPrerequisites) {
    Update-SessionPath
    $missing = @()
    if (-not (Test-Command 'git')) { $missing += 'Git (winget: Git.Git)' }
    if (-not (Test-Command 'rustup')) { $missing += 'Rustup, the Rust toolchain manager (winget: Rustlang.Rustup)' }
    if (-not (Test-MsvcTools)) { $missing += 'Visual Studio 2022 Build Tools with the C++ workload (winget: Microsoft.VisualStudio.2022.BuildTools; several GB)' }
    if ($missing.Count -eq 0) {
        Say 'Prerequisites are there: git, rustup, the C++ build tools.'
    } else {
        Say 'Missing:'
        $missing | ForEach-Object { Write-Host "   - $_" }
        if ($DryRun) {
            Dry 'install the above with winget, after asking'
        } elseif (-not (Test-Command 'winget')) {
            throw 'winget is not available. Install the tools above by hand (git-scm.com, rustup.rs, the VS Build Tools "Desktop development with C++"), then run this again with -SkipPrerequisites.'
        } elseif (Ask 'Install them now with winget?') {
            if (-not (Test-Command 'git')) {
                winget install --id Git.Git -e --accept-package-agreements --accept-source-agreements
            }
            if (-not (Test-Command 'rustup')) {
                winget install --id Rustlang.Rustup -e --accept-package-agreements --accept-source-agreements
            }
            if (-not (Test-MsvcTools)) {
                winget install --id Microsoft.VisualStudio.2022.BuildTools -e --accept-package-agreements --accept-source-agreements --override '--quiet --wait --norestart --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended'
            }
            Update-SessionPath
            if (-not (Test-Command 'cargo')) {
                throw 'cargo is still not found. Close this window, open a new PowerShell, and run the script again.'
            }
        } else {
            throw 'Cancelled: the build needs those tools.'
        }
    }
}

# --- 2. the source, when the script is on its own -------------------------------------
if (-not (Test-Path -LiteralPath (Join-Path $repo 'Cargo.toml'))) {
    if ($DryRun) {
        Dry "git clone --branch $Branch $RepoUrl $repo"
    } else {
        Say "Cloning $RepoUrl ($Branch) to $repo"
        git clone --branch $Branch $RepoUrl $repo
        if ($LASTEXITCODE -ne 0) {
            throw "The clone failed (the branch '$Branch' may not be on GitHub). Copy the zip of the branch from the other PC and run its scripts\setup-second-pc.ps1 instead."
        }
    }
}

# --- 3. build -------------------------------------------------------------------------
$exe = Join-Path $repo 'target\release\victory.exe'
if ($SkipBuild) {
    Say 'Build skipped.'
} elseif ($DryRun) {
    Dry "cargo build --locked --release -p victory   (in $repo; the first build takes a while and fetches the pinned Rust toolchain)"
} else {
    Say 'Building (the first time takes several minutes) ...'
    Push-Location $repo
    try {
        cargo build --locked --release -p victory
        if ($LASTEXITCODE -ne 0) { throw 'The build failed; the messages above say why.' }
    } finally {
        Pop-Location
    }
    if (-not (Test-Path -LiteralPath $exe)) { throw "The build finished but $exe is not there." }
    Say "Built: $exe"
}

# --- 4. firewall ----------------------------------------------------------------------
if ($SkipFirewall) {
    Say 'Firewall rule skipped.'
} else {
    $ruleName = "ReVIctory multiplayer ($Role, UDP)"
    if ($DryRun) {
        Dry "add an inbound UDP allow rule '$ruleName' for victory.exe (private and domain networks only)"
    } elseif (-not (Test-Admin)) {
        Warn 'Not running as administrator, so no firewall rule was added. If Windows asks whether to allow victory.exe on a network, allow it on PRIVATE networks. Or run this once from an administrator PowerShell.'
    } else {
        Get-NetFirewallRule -DisplayName $ruleName -ErrorAction SilentlyContinue | Remove-NetFirewallRule
        $rule = @{
            DisplayName = $ruleName
            Direction   = 'Inbound'
            Action      = 'Allow'
            Protocol    = 'UDP'
            Program     = $exe
            Profile     = 'Private,Domain'
        }
        if ($Role -eq 'Host') { $rule['LocalPort'] = $Port }
        New-NetFirewallRule @rule | Out-Null
        Say "Firewall: '$ruleName' added (private/domain networks)."
    }
}

# --- 5. the launcher's settings -------------------------------------------------------
$state = Join-Path $env:LOCALAPPDATA 'revictory'
$settings = Join-Path $state 'launcher.txt'
$values = [ordered]@{
    exe     = $GameExe
    mp      = '1'
    mp_mode = $(if ($Role -eq 'Host') { 'host' } else { 'join' })
    mp_name = $name
    mp_addr = $(if ($Role -eq 'Host') { '' } else { $address })
    mp_port = "$Port"
    log     = '1'
}
if (-not $NoPrepare) { $values['prepare'] = '1' }
if ($Extra) { $values['extra'] = ($Extra -replace '[\r\n]', ' ') }
$text = Set-SettingLines $settings $values
if ($DryRun) {
    Dry "write $settings :"
    $text -split "`n" | Where-Object { $_ } | ForEach-Object { Write-Host "      $_" }
} else {
    New-Item -ItemType Directory -Force -Path $state | Out-Null
    Write-Utf8 $settings $text
    Say "Launcher settings written: $settings"
}

# --- 6. what to check, then the launcher ----------------------------------------------
if ($Role -eq 'Join') {
    try {
        $resolved = [System.Net.Dns]::GetHostAddresses($address) | Select-Object -First 1
        Say "The host address $address is $resolved."
    } catch {
        Warn "The host address '$address' could not be resolved: check it."
    }
} else {
    $mine = Get-NetIPAddress -AddressFamily IPv4 -ErrorAction SilentlyContinue |
        Where-Object { $_.IPAddress -notlike '169.254.*' -and $_.IPAddress -ne '127.0.0.1' } |
        ForEach-Object { $_.IPAddress }
    Say ('Tell the other PC to join: ' + ($mine -join ' or ') + " (UDP port $Port).")
}

Write-Host ''
Say 'Done. Then:'
Write-Host '   1. In the launcher, press PLAY. With "Translate and warm before playing" on,'
Write-Host '      the first start makes this PC''s shaders first: that takes a long while, once.'
Write-Host '   2. Load into the open world. The player list (top right) shows the other PC.'
Write-Host '   3. The host must be started first (join: the other PC is the host).'

if ($NoLaunch -or $DryRun) {
    if ($DryRun) { Dry "start $exe (the launcher)" }
} elseif (Test-Path -LiteralPath $exe) {
    Say 'Starting the launcher.'
    Start-Process -FilePath $exe -WorkingDirectory (Split-Path -Parent $exe)
} else {
    Warn "$exe was not found, so the launcher was not started."
}
