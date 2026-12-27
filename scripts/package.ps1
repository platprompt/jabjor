# Build the release programs into dist\, and what a release offers for download into dist\release\
$ErrorActionPreference = 'Stop'
Set-Location (Split-Path $PSScriptRoot)
$running = Get-Process jabjor, jabjor-editor, jabjor-recorder -ErrorAction SilentlyContinue |
    Where-Object { $_.Path -like "$PWD\dist\*" }
if ($running) { throw 'jabjor is running from dist. Quit it from the tray icon first.' }

# With the C runtime inside, the programs start on a PC that has never had Visual C++ installed.
# Library paths are shortened so the name of the Windows account does not end up in the programs.
$cargo = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { "$env:USERPROFILE\.cargo" }
$flags = @('--release', '--config', "target.x86_64-pc-windows-msvc.rustflags=['-Ctarget-feature=+crt-static','--remap-path-prefix=$cargo=cargo']")
$meta = cargo metadata --format-version 1 | ConvertFrom-Json
$built = "$($meta.target_directory)\release"
$version = ($meta.packages | Where-Object name -eq 'jab-setup').version

Remove-Item Env:JAB_PAYLOAD -ErrorAction SilentlyContinue
cargo build @flags
if ($LASTEXITCODE) { throw 'build failed' }
New-Item -ItemType Directory -Force dist, dist\payload, dist\release | Out-Null
Remove-Item dist\*.exe, dist\payload\*, dist\release\*
Copy-Item "$built\jabjor.exe", "$built\jabjor-editor.exe", "$built\jabjor-recorder.exe" dist

# The licence of jabjor, then those of the libraries that are part of the programs.
$text = foreach ($p in $meta.packages | Where-Object source | Sort-Object name, version) {
    "== $($p.name) $($p.version) ($($p.license))"; ''
    Get-ChildItem (Split-Path $p.manifest_path) -File |
        Where-Object { $_.Name -match '^(licen[sc]e|copying)' -and $_.Name -notmatch 'apache' } |
        ForEach-Object { Get-Content $_.FullName -Encoding UTF8; '' }
}
$own = Get-Content LICENSE -Encoding UTF8
$head = 'jabjor is built with these libraries. JPEG writing is based in part on the work of the Independent JPEG Group.', ''
[IO.File]::WriteAllLines("$PWD\dist\licenses.txt", [string[]](@('== jabjor', '') + $own + '' + $head + $text))

# Built without a payload the setup program is the uninstaller; built again with one, it installs.
Copy-Item dist\*.exe, dist\licenses.txt dist\payload
Copy-Item "$built\jabjor-setup.exe" dist\payload\jabjor-uninstall.exe
$env:JAB_PAYLOAD = "$PWD\dist\payload"
try { cargo build @flags } finally { Remove-Item Env:JAB_PAYLOAD }
if ($LASTEXITCODE) { throw 'setup build failed' }
Copy-Item "$built\jabjor-setup.exe" dist\release
foreach ($f in Get-ChildItem dist\*.exe, dist\payload\*.exe, dist\release\*.exe) {
    $inside = [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($f.FullName))
    if ($inside.IndexOf($env:USERPROFILE, [StringComparison]::OrdinalIgnoreCase) -ge 0) { throw "$($f.Name) contains the path of your user folder" }
}
Compress-Archive dist\*.exe, dist\licenses.txt "dist\release\jabjor-$version-portable.zip"
Get-ChildItem dist, dist\release -File | Select-Object Name, @{n = 'KB'; e = { [int]($_.Length / 1KB) } }
