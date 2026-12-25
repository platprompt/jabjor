# Build the release programs and put them together in dist\
$ErrorActionPreference = 'Stop'
Set-Location (Split-Path $PSScriptRoot)
$running = Get-Process jabjor, jabjor-editor, jabjor-recorder -ErrorAction SilentlyContinue |
    Where-Object { $_.Path -like "$PWD\dist\*" }
if ($running) { throw 'jabjor is running from dist. Quit it from the tray icon first.' }
cargo build --release
if ($LASTEXITCODE) { throw 'build failed' }
New-Item -ItemType Directory -Force dist | Out-Null
$target = (cargo metadata --format-version 1 --no-deps | ConvertFrom-Json).target_directory
Copy-Item "$target\release\jabjor*.exe" dist
Get-ChildItem dist | Select-Object Name, @{n = 'KB'; e = { [int]($_.Length / 1KB) } }
