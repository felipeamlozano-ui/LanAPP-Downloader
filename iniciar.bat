@echo off
cd /d "%~dp0"
if not exist ".env" if exist ".env.example" copy ".env.example" ".env" >nul

if exist "target\release\webhook_musicas.exe" (
    start "" "target\release\webhook_musicas.exe"
    exit /b 0
)

echo Compilando LanAPP (Rust release)...
cargo build --release
if errorlevel 1 (
    echo Falha ao compilar o projeto.
    pause
    exit /b 1
)

start "" "target\release\webhook_musicas.exe"
