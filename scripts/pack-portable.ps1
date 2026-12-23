# Build a portable Windows folder, dist-portable/carbonstt/, and a zip of a clean copy.
# The folder may be in daily use: settings, history, keys, word lists and templates in it are kept, and a
# running carbonstt keeps working until it is restarted.
$ErrorActionPreference = "Stop"

$root = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$outDir = Join-Path $root "dist-portable\carbonstt"
$stageDir = Join-Path $root "dist-portable\.stage"
$zipPath = Join-Path $root "dist-portable\carbonstt-windows-portable.zip"

# `tauri build` runs `npm run build` itself. A failing exe does not stop the script by itself.
Push-Location $root
try { npx tauri build --no-bundle } finally { Pop-Location }
if ($LASTEXITCODE -ne 0) { throw "tauri build failed" }

# The zip is made from a separate clean folder, so it can never contain personal data.
if (Test-Path $stageDir) { Remove-Item -Recurse -Force $stageDir }
New-Item -ItemType Directory -Path $stageDir | Out-Null
Copy-Item (Join-Path $root "src-tauri\target\release\carbonstt.exe") $stageDir
Copy-Item (Join-Path $root "LICENSE"), (Join-Path $root "CHANGELOG.md") $stageDir
Copy-Item -Recurse (Join-Path $root "providers"), (Join-Path $root "vocabularies"), (Join-Path $root "replacements") $stageDir
if (Test-Path $zipPath) { Remove-Item -Force $zipPath }
Compress-Archive -Path "$stageDir\*" -DestinationPath $zipPath

foreach ($dir in $outDir, "$outDir\providers", "$outDir\vocabularies", "$outDir\replacements") {
    New-Item -ItemType Directory -Force -Path $dir | Out-Null
}

# Windows cannot overwrite a running program, but it can rename it.
$exe = Join-Path $outDir "carbonstt.exe"
$oldExe = Join-Path $outDir "carbonstt.old.exe"
$running = $false
if (Test-Path $exe) {
    if (Test-Path $oldExe) {
        try { Remove-Item -Force $oldExe }
        catch { $oldExe = Join-Path $outDir "carbonstt.old-$(Get-Date -Format yyyyMMddHHmmss).exe" }
    }
    Move-Item $exe $oldExe
}
Copy-Item (Join-Path $stageDir "carbonstt.exe") $exe
Get-ChildItem $outDir -Filter "carbonstt.old*.exe" | ForEach-Object {
    try { Remove-Item -Force $_.FullName } catch { $running = $true }
}
Copy-Item -Force (Join-Path $stageDir "LICENSE"), (Join-Path $stageDir "CHANGELOG.md") $outDir

# Provider files must match the program. A replaced file that differs is kept in providers-backup.
$backupDir = Join-Path $outDir "providers-backup\$(Get-Date -Format yyyy-MM-dd_HHmmss)"
foreach ($file in Get-ChildItem "$stageDir\providers" -File) {
    $target = Join-Path "$outDir\providers" $file.Name
    if ((Test-Path $target) -and (Get-FileHash $target).Hash -ne (Get-FileHash $file.FullName).Hash) {
        New-Item -ItemType Directory -Force -Path $backupDir | Out-Null
        Copy-Item $target $backupDir
    }
    Copy-Item -Force $file.FullName $target
}

# Word lists and templates belong to the user: only add missing ones.
foreach ($folder in "vocabularies", "replacements") {
    foreach ($file in Get-ChildItem "$stageDir\$folder" -File) {
        $target = Join-Path "$outDir\$folder" $file.Name
        if (-not (Test-Path $target)) { Copy-Item $file.FullName $target }
    }
}
Remove-Item -Recurse -Force $stageDir

Write-Host "Portable build ready:" -ForegroundColor Green
Write-Host "  Folder: $outDir"
Write-Host "  Zip:    $zipPath"
if (Test-Path $backupDir) { Write-Host "  Replaced provider files are in $backupDir" }
if ($running) { Write-Host "  carbonstt is running: quit and start it again to use this build." -ForegroundColor Yellow }
