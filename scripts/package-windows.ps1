# Builds the portable ZIP and the installer from target/release/zmf-engine.exe.
$ErrorActionPreference = "Stop"
$root = Split-Path $PSScriptRoot
Set-Location $root
$stage = "dist/portable/ZMF Hosting Engine"
Remove-Item -Recurse -Force dist -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force $stage | Out-Null
Copy-Item target/release/zmf-engine.exe, "apps/windows/Start Engine.cmd", "apps/windows/Pair a Phone.cmd", apps/windows/README.txt $stage
# Its presence makes the engine keep data beside the program.
Set-Content "$stage/portable.txt" "Portable mode: servers and settings are stored in the 'data' folder next to this file."
Compress-Archive "$stage" "dist/ZMF-Hosting-Engine-Portable-0.1.0.zip"
$iscc = @("${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe", "$env:ProgramFiles\Inno Setup 6\ISCC.exe") | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $iscc) {
    choco install innosetup --no-progress -y
    $iscc = "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe"
}
& $iscc /Q installers/windows.iss
if ($LASTEXITCODE -ne 0) { throw "Inno Setup failed" }
Remove-Item -Recurse dist/portable
Get-ChildItem dist | ForEach-Object { "{0}  {1}" -f (Get-FileHash $_.FullName -Algorithm SHA256).Hash.ToLower(), $_.Name } | Set-Content dist/SHA256SUMS.txt
Get-Content dist/SHA256SUMS.txt
