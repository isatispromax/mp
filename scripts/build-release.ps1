# Build the Windows x64 release bundle and stage versioned artifacts under release/.
# Prerequisites: Node.js 24, pnpm 10, Rust (stable MSVC toolchain), Visual Studio
# Build Tools (C++ workload) and the WebView2 runtime for running the app.
$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent $PSScriptRoot
Set-Location $Root

if (-not (Test-Path "src-tauri\resources\bin\mihomo.exe") -or
    -not (Test-Path "src-tauri\resources\bin\wintun.dll")) {
    & "$PSScriptRoot\fetch-core.ps1"
}

pnpm install --frozen-lockfile
if ($LASTEXITCODE -ne 0) { throw "pnpm install failed" }
pnpm build
if ($LASTEXITCODE -ne 0) { throw "frontend build failed" }
pnpm tauri build
if ($LASTEXITCODE -ne 0) { throw "tauri build failed" }

$Version = (Get-Content "package.json" -Raw | ConvertFrom-Json).version
$Setup = Get-ChildItem "src-tauri\target\release\bundle\nsis" -Filter "MP_*_x64-setup.exe" |
    Sort-Object LastWriteTime -Descending |
    Select-Object -First 1
if (-not $Setup) {
    throw "Release installer was not produced."
}

New-Item -ItemType Directory -Force -Path "release" | Out-Null
$Name = "MP-$Version-windows-x64-setup.exe"
$Out = Join-Path "release" $Name
Copy-Item -Path $Setup.FullName -Destination $Out -Force

$Hash = (Get-FileHash -Algorithm SHA256 -Path $Out).Hash.ToLowerInvariant()
"$Hash  $Name" | Set-Content -Encoding ascii "release\SHA256SUMS-windows.txt"
Write-Host "Built $Out"
Get-Content "release\SHA256SUMS-windows.txt"
