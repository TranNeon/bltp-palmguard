# Removes HKLM PrecisionTouchPad Curtain & SuperCurtain tuning keys and restores AAPThreshold=2.

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$exe = Join-Path $root 'target\release\bltp-palmguard.exe'

if (-not (Test-Path $exe)) {
    throw "Release binary not found at $exe. Run 'cargo build --release' first."
}

$isAdmin = ([Security.Principal.WindowsPrincipal] [Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
if (-not $isAdmin) {
    Write-Host "Requesting Administrator elevation to revert HKLM PrecisionTouchPad tuning..."
    Start-Process -FilePath $exe -ArgumentList "--revert-oem-tuning" -Verb RunAs -Wait
    & $exe --status
} else {
    & $exe --revert-oem-tuning
}
