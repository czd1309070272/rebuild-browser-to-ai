# Installs the aib server on this computer, so another computer can control its browsers.
#
#   powershell -ExecutionPolicy Bypass -File install-aib-server.ps1 [-Allow private] [-Port 7799] [-Dir <folder>]
#
# Put aib.exe next to this script first (or pass -Exe). It copies aib.exe to a folder of your own,
# makes the server start when you sign in, starts it now, and prints the line to run on the computer
# you control it from. Nothing needs administrator rights; the one exception is the firewall rule
# (Windows asks to allow the server on private networks the first time it listens).
param(
    [string]$Exe = (Join-Path $PSScriptRoot 'aib.exe'),
    [string]$Dir = (Join-Path $env:USERPROFILE '.aib\bin'),
    [string]$Allow = 'private',
    [int]$Port = 7799
)
$ErrorActionPreference = 'Stop'
if (-not (Test-Path $Exe)) { throw "aib.exe not found at $Exe (put it next to this script, or pass -Exe <path>)" }
New-Item -ItemType Directory -Force -Path $Dir | Out-Null
$target = Join-Path $Dir 'aib.exe'
# an older server still running holds the file: stop it first
Get-Process aib -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $target } | ForEach-Object { $_.Kill(); $_.WaitForExit(5000) | Out-Null }
Copy-Item -Force $Exe $target
& $target serve --listen "0.0.0.0:$Port" --allow $Allow --install
Start-Process -WindowStyle Hidden -FilePath $target -ArgumentList 'serve'
Write-Host "`nThe server is running. To stop it: Task Manager > aib.exe, or  $target serve --uninstall  to also remove the startup entry."
