# VIctory Together installer (Windows). Run in PowerShell:
#
#   irm https://raw.githubusercontent.com/PigeonBoi69/VIctory-Together/main/install.ps1 | iex
#
# It finds your game folder (the one with game_scarlett_master.exe), puts the newest
# release's victory.exe (the launcher with the multiplayer addons) and the dedicated
# server into it, and makes a desktop shortcut. It downloads only this project's own
# release files from GitHub, checks them against the release's SHA256SUMS.txt, and
# touches nothing of the game's own (a victory.exe already there is kept as
# victory.exe.bak).
#
# Options, as environment variables set before the line above:
#   $env:VT_GAME_DIR = 'D:\Games\Leonida'   the game folder, if it is not found by itself
#   $env:VT_SERVER_ONLY = '1'               only the dedicated server, into
#                                           %LOCALAPPDATA%\VIctoryTogether\server (no game needed)
#   $env:VT_VERSION = 'v0.1.0-alpha'        a particular release instead of the newest

& {   # (a scope of its own, so nothing is left behind in your PowerShell)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'   # Invoke-WebRequest is far faster without the bar
$Repo = 'PigeonBoi69/VIctory-Together'
$Game = 'game_scarlett_master.exe'

function Say([string]$Text, [string]$Color = 'Cyan') { Write-Host $Text -ForegroundColor $Color }
function Fail([string]$Text) { Write-Host "`n$Text" -ForegroundColor Red; throw $Text }

[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

Say "`nVIctory Together - alpha multiplayer for ReVIctory" 'Magenta'
Say "Experimental. You need your own copy of the game; nothing of it is downloaded.`n" 'DarkGray'

$serverOnly = $env:VT_SERVER_ONLY -eq '1'

function Test-GameDir([string]$Dir) {
    $Dir -and (Test-Path -LiteralPath (Join-Path $Dir $Game) -PathType Leaf)
}

function Find-GameDir {
    if ($env:VT_GAME_DIR) {
        if (Test-GameDir $env:VT_GAME_DIR) { return (Resolve-Path -LiteralPath $env:VT_GAME_DIR).Path }
        Fail "VT_GAME_DIR is '$($env:VT_GAME_DIR)', but there is no $Game in it."
    }
    if (Test-GameDir (Get-Location).Path) { return (Get-Location).Path }

    # The usual places, two folders deep (quick; not the whole disk).
    Say "Looking for $Game ..."
    $places = New-Object System.Collections.Generic.List[string]
    foreach ($d in [IO.DriveInfo]::GetDrives()) {
        if ($d.DriveType -ne 'Fixed' -or -not $d.IsReady) { continue }
        $r = $d.RootDirectory.FullName
        foreach ($sub in '', 'Games', 'XboxGames', 'Program Files', 'Program Files (x86)', 'Downloads') {
            $places.Add((Join-Path $r $sub))
        }
    }
    foreach ($sub in 'Downloads', 'Desktop', 'Documents', 'Games') { $places.Add((Join-Path $HOME $sub)) }
    foreach ($p in $places) {
        if (-not (Test-Path -LiteralPath $p -PathType Container)) { continue }
        if (Test-GameDir $p) { return $p }
        $hit = Get-ChildItem -LiteralPath $p -Filter $Game -File -Recurse -Depth 2 -ErrorAction SilentlyContinue |
            Select-Object -First 1
        if ($hit) { return $hit.DirectoryName }
    }

    # Not found: ask.
    Say "The game folder was not found by itself. Choose the folder that has $Game in it." 'Yellow'
    try {
        Add-Type -AssemblyName System.Windows.Forms
        $dlg = New-Object System.Windows.Forms.FolderBrowserDialog
        $dlg.Description = "The game folder (with $Game)"
        $dlg.ShowNewFolderButton = $false
        if ($dlg.ShowDialog() -eq 'OK' -and (Test-GameDir $dlg.SelectedPath)) { return $dlg.SelectedPath }
    } catch { }
    $typed = Read-Host "Paste the game folder's path"
    $typed = $typed.Trim('"', ' ')
    if (Test-GameDir $typed) { return $typed }
    Fail "There is no $Game in '$typed'. Run the installer again, or set `$env:VT_GAME_DIR first."
}

# The release.
$api = if ($env:VT_VERSION) { "https://api.github.com/repos/$Repo/releases/tags/$($env:VT_VERSION)" }
       else { "https://api.github.com/repos/$Repo/releases?per_page=1" }
try {
    $rel = Invoke-RestMethod -Uri $api -Headers @{ 'User-Agent' = 'VIctoryTogether-installer' }
} catch {
    Fail "Could not reach GitHub for the release list: $($_.Exception.Message)"
}
if ($rel -is [array]) { $rel = $rel | Select-Object -First 1 }
if (-not $rel) { Fail "No release of $Repo was found." }
Say "Release: $($rel.tag_name)"

function Get-Asset([string]$Name, [string]$To) {
    $a = $rel.assets | Where-Object { $_.name -eq $Name } | Select-Object -First 1
    if (-not $a) { Fail "The release has no $Name." }
    Say ("  downloading {0} ({1:N0} MB)" -f $Name, ($a.size / 1MB))
    Invoke-WebRequest -Uri $a.browser_download_url -OutFile $To -UseBasicParsing -Headers @{ 'User-Agent' = 'VIctoryTogether-installer' }
}

$tmp = Join-Path ([IO.Path]::GetTempPath()) ("vt-install-" + [Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $tmp | Out-Null
try {
    $want = if ($serverOnly) { @('victory-mp-server.exe', 'run-server.bat') }
            else { @('victory.exe', 'victory-mp-server.exe', 'run-server.bat') }
    Get-Asset 'SHA256SUMS.txt' (Join-Path $tmp 'SHA256SUMS.txt')
    $sums = @{}
    foreach ($line in Get-Content -LiteralPath (Join-Path $tmp 'SHA256SUMS.txt')) {
        if ($line -match '^([0-9a-fA-F]{64})\s+\*?(.+)$') { $sums[$Matches[2].Trim()] = $Matches[1].ToLower() }
    }
    foreach ($f in $want) {
        $to = Join-Path $tmp $f
        Get-Asset $f $to
        $hash = (Get-FileHash -LiteralPath $to -Algorithm SHA256).Hash.ToLower()
        if ($sums[$f] -ne $hash) { Fail "$f does not match the release's SHA256SUMS.txt; nothing was installed." }
    }

    if ($serverOnly) {
        $dest = Join-Path $env:LOCALAPPDATA 'VIctoryTogether\server'
        New-Item -ItemType Directory -Force -Path $dest | Out-Null
    } else {
        $dest = Find-GameDir
        Say "Game folder: $dest"
        if (Get-Process -Name victory -ErrorAction SilentlyContinue) {
            Fail "The launcher or the game is running. Close it and run the installer again."
        }
        $old = Join-Path $dest 'victory.exe'
        if (Test-Path -LiteralPath $old) {
            Copy-Item -LiteralPath $old -Destination "$old.bak" -Force
            Say "  your previous victory.exe is kept as victory.exe.bak" 'DarkGray'
        }
    }
    foreach ($f in $want) { Copy-Item -LiteralPath (Join-Path $tmp $f) -Destination (Join-Path $dest $f) -Force }

    # A desktop shortcut.
    $desktop = [Environment]::GetFolderPath('Desktop')
    $ws = New-Object -ComObject WScript.Shell
    if ($serverOnly) {
        $lnk = $ws.CreateShortcut((Join-Path $desktop 'VIctory Together server.lnk'))
        $lnk.TargetPath = Join-Path $dest 'run-server.bat'
    } else {
        $lnk = $ws.CreateShortcut((Join-Path $desktop 'VIctory Together.lnk'))
        $lnk.TargetPath = Join-Path $dest 'victory.exe'
        $lnk.IconLocation = (Join-Path $dest 'victory.exe') + ',0'
    }
    $lnk.WorkingDirectory = $dest
    $lnk.Save()
} finally {
    Remove-Item -LiteralPath $tmp -Recurse -Force -ErrorAction SilentlyContinue
}

Say "`nInstalled $($rel.tag_name) into $dest" 'Green'
if ($serverOnly) {
    Say @"
Start the server with the 'VIctory Together server' shortcut on your desktop (allow it
through Windows Firewall when asked). Players join it on UDP port 47770.
"@
} else {
    Say @"
Next:
  1. Open 'VIctory Together' on your desktop (the launcher).
  2. MULTIPLAYER tab: switch it on, enter your name, and either
       - Join a friend: their address and port 47770, or
       - Host a session: friends join your address (forward UDP 47770 or use a VPN), or
       - RUN DEDICATED SERVER, then Join 127.0.0.1 yourself.
  3. PLAY. Allow it through Windows Firewall when asked.
Back up your save first: the multiplayer addons are an alpha.
"@
}
}
