param(
    [switch]$Uninstall
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$exe = Join-Path $root 'target\release\bltp-palmguard.exe'
$cfg = Join-Path $root 'palmguard.toml'
$runKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$valueName = 'BLTP-PalmGuard'

if ($Uninstall) {
    Remove-ItemProperty -Path $runKey -Name $valueName -ErrorAction SilentlyContinue
    Write-Host "Removed $valueName from Windows startup."
    exit 0
}

if (-not (Test-Path $exe)) {
    Write-Host "Release binary not found at $exe. Building..."
    Push-Location $root
    cargo build --release
    Pop-Location
}

$cmd = "`"$exe`" --tray --hide-console --config `"$cfg`""
Set-ItemProperty -Path $runKey -Name $valueName -Value $cmd
Write-Host "Installed $valueName to start silently in the system tray on logon:"
Write-Host "  $cmd"
Write-Host "To uninstall later, run: .\scripts\install-startup.ps1 -Uninstall"
