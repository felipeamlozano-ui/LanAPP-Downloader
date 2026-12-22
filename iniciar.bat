@echo off
chcp 65001 >nul
cd /d "%~dp0"
if not exist ".env" if exist ".env.example" copy ".env.example" ".env" >nul

set "APP_EXE="
if exist "webhook_musicas.exe" set "APP_EXE=webhook_musicas.exe"
if not defined APP_EXE if exist "target\release\webhook_musicas.exe" set "APP_EXE=target\release\webhook_musicas.exe"

if not defined APP_EXE (
    where cargo >nul 2>nul
    if errorlevel 1 (
        echo ==============================================================
        echo  LanAPP Downloader - Executavel nao encontrado
        echo ==============================================================
        echo.
        echo  Voce baixou o codigo-fonte sem o executavel compilado,
        echo  e o compilador Rust ^(cargo^) nao esta instalado neste PC.
        echo.
        echo  SOLUCAO: Baixe o pacote pronto ^(.zip^) na pagina de Releases
        echo  do GitHub em vez de baixar o codigo-fonte.
        echo.
        echo  Se voce for desenvolvedor, instale o Rust em:
        echo  https://rustup.rs/
        echo ==============================================================
        echo.
        pause
        exit /b 1
    )

    echo Compilando LanAPP ^(Rust release^)...
    cargo build --release
    if errorlevel 1 (
        echo Falha ao compilar o projeto.
        pause
        exit /b 1
    )
    set "APP_EXE=target\release\webhook_musicas.exe"
)

if not exist "bin" mkdir "bin"

set "HAS_YTDLP=0"
if exist "bin\yt-dlp.exe" set "HAS_YTDLP=1"
if "%HAS_YTDLP%"=="0" (
    where yt-dlp >nul 2>nul
    if not errorlevel 1 set "HAS_YTDLP=1"
)
if "%HAS_YTDLP%"=="0" (
    echo Baixando yt-dlp.exe automaticamente para bin\...
    powershell -NoProfile -ExecutionPolicy Bypass -Command "try { [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12; Invoke-WebRequest -Uri 'https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp.exe' -OutFile 'bin\yt-dlp.exe' -UseBasicParsing; exit 0 } catch { exit 1 }"
    if errorlevel 1 (
        echo [AVISO] Nao foi possivel baixar yt-dlp.exe automaticamente.
        echo         Verifique sua internet ou baixe manualmente em:
        echo         https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp.exe
    ) else (
        echo [OK] yt-dlp.exe instalado em bin\yt-dlp.exe
    )
)

set "HAS_FFMPEG=0"
if exist "bin\ffmpeg.exe" set "HAS_FFMPEG=1"
if "%HAS_FFMPEG%"=="0" (
    where ffmpeg >nul 2>nul
    if not errorlevel 1 set "HAS_FFMPEG=1"
)
if "%HAS_FFMPEG%"=="0" (
    where winget >nul 2>nul
    if not errorlevel 1 (
        echo Instalando ffmpeg via winget...
        winget install -e --id Gyan.FFmpeg --accept-package-agreements --accept-source-agreements
    ) else (
        echo [AVISO] ffmpeg nao encontrado. Instale o ffmpeg para converter MP3/MP4.
    )
)

start "" "%APP_EXE%"
exit /b 0
