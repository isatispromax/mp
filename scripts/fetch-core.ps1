# Fetch the exact mihomo Windows binary, Wintun driver and geodata baked into MP.
# Run from the repository root or any directory: .\scripts\fetch-core.ps1
$ErrorActionPreference = "Stop"
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

$Root = Split-Path -Parent $PSScriptRoot
$Dest = Join-Path $Root "src-tauri\resources"
$Tmp = Join-Path $env:TEMP ("mp-core-" + [guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $Tmp | Out-Null

function Get-Checked {
    param([string]$Url, [string]$Out, [string]$Sha)
    Invoke-WebRequest -Uri $Url -OutFile $Out -UseBasicParsing
    $Actual = (Get-FileHash -Algorithm SHA256 -Path $Out).Hash.ToLowerInvariant()
    if ($Actual -ne $Sha) {
        throw "checksum mismatch for $Out`n  expected $Sha`n  actual   $Actual"
    }
}

try {
    $CoreVersion = "1.19.36"
    $CoreUrl = "https://github.com/MetaCubeX/mihomo/releases/download/v$CoreVersion/mihomo-windows-amd64-v$CoreVersion.zip"
    $CoreZipSha = "be7d4d65be38412824e1e2b0a416ca05ddacaaf74153756b4f0b7285c678cde7"
    $CoreExeSha = "f57bb7a7989c0a47aa48d397d0a7bd389e04780a1d2021afb34ad84da851d9aa"
    $WintunUrl = "https://www.wintun.net/builds/wintun-0.14.1.zip"
    $WintunZipSha = "07c256185d6ee3652e09fa55c0b673e2624b565e02c4b9091c79ca7d2f24ef51"
    $WintunDllSha = "e5da8447dc2c320edc0fc52fa01885c103de8c118481f683643cacc3220dafce"

    New-Item -ItemType Directory -Force -Path (Join-Path $Dest "bin") | Out-Null
    New-Item -ItemType Directory -Force -Path (Join-Path $Dest "geo") | Out-Null

    $CoreZip = Join-Path $Tmp "mihomo-win.zip"
    Get-Checked $CoreUrl $CoreZip $CoreZipSha
    $CoreDir = Join-Path $Tmp "core"
    Expand-Archive -Path $CoreZip -DestinationPath $CoreDir -Force
    $CoreExe = Join-Path $CoreDir "mihomo-windows-amd64.exe"
    $CoreActual = (Get-FileHash -Algorithm SHA256 -Path $CoreExe).Hash.ToLowerInvariant()
    if ($CoreActual -ne $CoreExeSha) {
        throw "checksum mismatch for $CoreExe`n  expected $CoreExeSha`n  actual   $CoreActual"
    }
    Copy-Item -Path $CoreExe -Destination (Join-Path $Dest "bin\mihomo.exe") -Force

    $WintunZip = Join-Path $Tmp "wintun.zip"
    Get-Checked $WintunUrl $WintunZip $WintunZipSha
    $WintunDir = Join-Path $Tmp "wintun"
    Expand-Archive -Path $WintunZip -DestinationPath $WintunDir -Force
    $WintunDll = Join-Path $WintunDir "wintun\bin\amd64\wintun.dll"
    $WintunActual = (Get-FileHash -Algorithm SHA256 -Path $WintunDll).Hash.ToLowerInvariant()
    if ($WintunActual -ne $WintunDllSha) {
        throw "checksum mismatch for $WintunDll`n  expected $WintunDllSha`n  actual   $WintunActual"
    }
    Copy-Item -Path $WintunDll -Destination (Join-Path $Dest "bin\wintun.dll") -Force

    $GeoBase = "https://github.com/MetaCubeX/meta-rules-dat/releases/download/latest"
    $GeoShas = @{
        "country.mmdb" = "fded1433834a974a398e7c8f2841246df152badbbb69264e4c14b24b98a63a66"
        "geoip.metadb" = "b81c3e34f5eda4d2c079bb21393bee87e6375c92f090d910709660af250aa503"
        "geosite.dat"  = "1539862baf6ba6116a7021f47cc1966da4df3f8422f38fb7d17791e81b7a2cd6"
    }
    foreach ($Name in $GeoShas.Keys) {
        $Target = Join-Path $Dest ("geo\" + $Name)
        Get-Checked "$GeoBase/$Name" $Target $GeoShas[$Name]
    }

    Write-Host "Core assets for windows-x64 verified and installed under $Dest"
}
finally {
    Remove-Item -Recurse -Force -Path $Tmp -ErrorAction SilentlyContinue
}
