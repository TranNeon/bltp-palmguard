# Applies native Windows 11 Precision Touchpad OEM Curtain & SuperCurtain tuning
# in HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\PrecisionTouchPad.
# Prompts for UAC elevation automatically if not already running as Administrator.

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$exe = Join-Path $root 'target\release\bltp-palmguard.exe'
$cfg = Join-Path $root 'palmguard.toml'

if (-not (Test-Path $exe)) {
    Write-Host "Release binary not found at $exe. Building..."
    Push-Location $root
    cargo build --release
    Pop-Location
}

$isAdmin = ([Security.Principal.WindowsPrincipal] [Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
if (-not $isAdmin) {
    Write-Host "Requesting Administrator elevation to write HKLM PrecisionTouchPad tuning..."
    Start-Process -FilePath $exe -ArgumentList "--config `"$cfg`" --apply-oem-tuning" -Verb RunAs -Wait
    Write-Host "Done! Checking current status:"
    & $exe --config $cfg --status
    Write-Host "Sign out and back in (or reboot) so Windows Precision Touchpad reloads HKLM curtains."
} else {
    & $exe --config $cfg --apply-oem-tuning
}
