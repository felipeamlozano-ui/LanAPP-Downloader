# LanAPP (`webhook_musicas`)

Aplicativo desktop nativo em Rust para captura, fila e download de músicas e vídeos (MP3/MP4) com suporte a YouTube, Instagram, TikTok, Facebook, SoundCloud, navegador integrado, captura automática via clipboard e webhook do WhatsApp Cloud API.

## Requisitos

- Rust (`stable-x86_64-pc-windows-gnu` ou MSVC)
- `yt-dlp`, `ffmpeg` e `node` disponíveis no `PATH` (ou na pasta do projeto)
- Microsoft Edge WebView2 Runtime (pré-instalado no Windows 10/11)

## Build e Execução

O arquivo `.cargo/config.toml` já configura `-C link-self-contained=yes` para builds `x86_64-pc-windows-gnu`.

```powershell
# Executar testes unitários
cargo test

# Compilar versão otimizada (LTO thin, strip, opt-level="s")
cargo build --release

# Executar diretamente
.\target\release\webhook_musicas.exe
```

Ou simplesmente execute `iniciar.bat`, que inicia `target\release\webhook_musicas.exe` (ou compila automaticamente via `cargo build --release` caso ainda não exista).

## Recursos

- **Interface Glassmorphic (`ui/`)**: carregada via protocolo customizado `lanapp://` no Edge WebView2 com ponte assíncrona `window.pywebview.api` e atualizações em tempo real via `tokio::sync::broadcast`.
- **Instância única & Bandeja do sistema (`src/main.rs`, `src/tray.rs`)**: mutex nomeado `Global\LanAPP_SingleInstance_v2` (foca a janela existente ao abrir novamente), close-to-tray e menu nativo com *Abrir LanAPP*, *Explorar Navegador*, *Pausar/Retomar Clipboard* e *Sair*.
- **Captura de Clipboard (`src/popup.rs`)**: polling com `GetClipboardSequenceNumber` (zero alocações quando o clipboard não mudou) exibindo mini-popup `wry` transparente ou enfileirando automaticamente no modo silencioso.
- **Navegador Integrado Explorar (`src/browser.rs`)**: WebView2 sob demanda com perfil persistente em `browser_profile/`, barra flutuante e menu de contexto para baixar MP3/MP4/Playlist e exportar cookies em formato Netscape (`cookies.txt`). A WebView é destruída ao fechar a janela para liberar 100% da RAM.
- **Servidor Unificado Axum (`src/webhook.rs`)**: IPC local em `127.0.0.1:<porta>` (`/health`, `/enqueue`, `/popup_action`) e Webhook WhatsApp Cloud API em `0.0.0.0:<PORT>` (`GET/POST /webhook`) quando `VERIFY_TOKEN` está configurado no `.env`, com deduplicação SQLite (`processados.db`).

## Otimizações de GPU e SSD

- **GPU-first MP4 (`src/downloader.rs`)**: detecção em `OnceLock` de encoders de hardware (`h264_amf`, `h264_nvenc`, `h264_qsv`, `h264_mf`) com fallback para `libx264` e semáforo serializado (`ffmpeg_semaphore(1)`).
- **SSD leve**: WebView2 configurado com `--disk-cache-size=52428800 --media-cache-size=33554432`, SQLite em modo `WAL` + `synchronous=NORMAL`, e limpeza automática de temporários na inicialização e encerramento.
