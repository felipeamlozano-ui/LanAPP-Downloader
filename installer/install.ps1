# Instalador rápido do LanAPP Downloader (Windows x64)
$ErrorActionPreference = 'Stop'

[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

$repo = 'felipeamlozano-ui/LanAPP-Downloader'
$assetName = 'LanAPP-Downloader-Setup.exe'
$downloadUrl = "https://github.com/$repo/releases/latest/download/$assetName"
$tempExe = Join-Path $env:TEMP $assetName

Write-Host "Baixando $assetName..." -ForegroundColor Cyan
Invoke-WebRequest -Uri $downloadUrl -OutFile $tempExe -UseBasicParsing

Write-Host "Iniciando instalador..." -ForegroundColor Green
Start-Process -FilePath $tempExe -Wait
