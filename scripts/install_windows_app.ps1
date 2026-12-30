# Installs Desktop and Start Menu shortcuts for OrthoCraft on Windows.
# Points directly to target\release\OrthoCraft.exe so 1-click in-app updates keep working.

$ErrorActionPreference = "Stop"

$ScriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$RepoDir = Resolve-Path (Join-Path $ScriptDir "..")
$Bin = Join-Path $RepoDir "target\release\OrthoCraft.exe"
$Icon = Join-Path $RepoDir "assets\icons\icon.ico"

if (-not (Test-Path $Bin)) {
    Write-Host "Building OrthoCraft (release)..."
    Push-Location $RepoDir
    cargo build --release --bin OrthoCraft
    Pop-Location
}

$WshShell = New-Object -ComObject WScript.Shell
$DesktopLnk = Join-Path ([Environment]::GetFolderPath("Desktop")) "OrthoCraft.lnk"
$StartMenuLnk = Join-Path ([Environment]::GetFolderPath("Programs")) "OrthoCraft.lnk"

foreach ($LnkPath in @($DesktopLnk, $StartMenuLnk)) {
    $Shortcut = $WshShell.CreateShortcut($LnkPath)
    $Shortcut.TargetPath = $Bin
    $Shortcut.WorkingDirectory = $RepoDir.Path
    if (Test-Path $Icon) {
        $Shortcut.IconLocation = $Icon
    }
    $Shortcut.Description = "OrthoCraft — Local-first digital orthodontics"
    $Shortcut.Save()
    Write-Host "Created shortcut: $LnkPath"
}

Write-Host "You can now open OrthoCraft from the Desktop or Start Menu."
