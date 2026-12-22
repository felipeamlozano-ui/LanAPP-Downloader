# Instala o Antigravity CLI (agy) se não estiver presente e abre o login
$ErrorActionPreference = 'Continue'
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

function Find-Agy {
    $cmd = Get-Command agy -ErrorAction SilentlyContinue
    if ($cmd) { return $cmd.Source }
    $defaultPath = Join-Path $env:LOCALAPPDATA 'agy\bin\agy.exe'
    if (Test-Path $defaultPath) { return $defaultPath }
    return $null
}

Write-Host "==============================================================" -ForegroundColor Cyan
Write-Host "  LanAPP Downloader - Configuracao do Antigravity CLI (agy)" -ForegroundColor Cyan
Write-Host "==============================================================" -ForegroundColor Cyan
Write-Host ""

$agyBin = Find-Agy
if (-not $agyBin) {
    Write-Host "Instalando Antigravity CLI (agy)..." -ForegroundColor Yellow
    try {
        Invoke-RestMethod -Uri 'https://antigravity.google/cli/install.ps1' | Invoke-Expression
    } catch {
        Write-Host "[AVISO] Nao foi possivel instalar o agy CLI automaticamente: $_" -ForegroundColor Red
        Write-Host "O LanAPP funcionara normalmente usando os metadados originais." -ForegroundColor Gray
        Start-Sleep -Seconds 3
        exit 0
    }
    $agyBin = Find-Agy
}

if (-not $agyBin) {
    Write-Host "[AVISO] agy.exe nao foi encontrado apos a instalacao." -ForegroundColor Yellow
    Write-Host "Voce pode instalar depois com: irm https://antigravity.google/cli/install.ps1 | iex" -ForegroundColor Gray
    Read-Host "Pressione Enter para continuar"
    exit 0
}

Write-Host "[OK] agy encontrado em: $agyBin" -ForegroundColor Green
Write-Host ""
Write-Host "Abrindo o agy para concluir o login na sua conta Antigravity..." -ForegroundColor Cyan
Write-Host "(Se ja estiver logado, basta fechar esta janela apos confirmar.)" -ForegroundColor Gray
Write-Host ""

& $agyBin
