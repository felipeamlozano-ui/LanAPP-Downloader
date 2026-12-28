# LanAPP — Media & Foto Studio (Rust)

Aplicativo desktop nativo em **Rust** (`tao` + `wry` + `tokio` + `axum` + `rusqlite` + `rayon` + `fast_image_resize`) para captura e download rápido de músicas (`MP3` com ID3v2.3) e vídeos (`MP4` com GPU), além de **Estúdio de Fotos 3×4 profissional** com impressão A4 direta e **melhoria de qualidade em lote 8K** para impressão.

## Instalação Rápida (Windows 10/11)

Não precisa instalar Rust, Python nem configurar `PATH`. Escolha uma das duas opções:

### Opção 1 — Instalador `.exe` (1 clique)
👉 **[Baixar LanAPP-Downloader-Setup.exe](https://github.com/felipeamlozano-ui/LanAPP-Downloader/releases/latest/download/LanAPP-Downloader-Setup.exe)**

Depois de baixar, basta dar **dois cliques** no `.exe`. Ele já inclui o `yt-dlp`, cria atalho na Área de Trabalho e no Menu Iniciar, verifica/instala o `ffmpeg` automaticamente e oferece a instalação do **Antigravity CLI (`agy`)** com prompt de login.

### Opção 2 — Comando no PowerShell
Abra o **PowerShell** e cole:

```powershell
irm https://raw.githubusercontent.com/felipeamlozano-ui/LanAPP-Downloader/main/installer/install.ps1 | iex
```

---

## Principais Recursos

### 1. Identificação Musical via Antigravity CLI (`agy`)
- Substitui chamadas REST pagas pela API do Google pelo CLI oficial **`agy`**, usando a cota do seu plano Antigravity.
- Execução headless segura (`agy -p ... --output-format json --print-timeout 30s`) enviando título/legenda via `stdin` (sem limites de linha de comando nem falhas de escaping em `.cmd`).
- Concorrência controlada (`Semaphore(2)`) com **cache duplo (RAM + SQLite)** com TTL de 30 dias para evitar chamadas repetidas.
- Fallback automático para metadados oficiais (`track`/`artist`) e heurística de legenda quando `agy` não está disponível.

### 2. Tratamento Inteligente de Títulos
- **YouTube MP4**: preserva o título limpo do vídeo do YouTube.
- **YouTube MP3**: remove ruídos como `(Official Video)`, `[Clipe Oficial]`, `(Lyrics)`, `(Visualizer)` e `(HD/4K)`.
- **Instagram / TikTok / Facebook**: identifica `Musica - Artista` ou extrai a primeira frase limpa da legenda, evitando arquivos salvos como `Video by usuario`.
- Grava metadados **ID3v2.3** (`title` e `artist`) diretamente na conversão para MP3.

### 3. Navegador Integrado **Explorar Pro**
- **Omnibox editável** (`Ctrl+L`) com busca direta no YouTube ou na Web.
- **Detector SPA** (`pushState`/`replaceState`/`popstate`) com badge da plataforma e botão contextual **Playlist**.
- **Seletor rápido de destino** (`Rápidos` ou qualquer pasta de **Cliente**).
- **Auto-sync inteligente de cookies** com debounce de 15s por domínio autenticável.
- **Popup Shield** contra abas/janelas invasivas e tema Claro/Escuro sincronizado com o app.
- **Atalhos**:
  - `Ctrl+L` — Focar barra de endereço/busca
  - `Ctrl+Shift+M` — Baixar áudio **MP3** da página
  - `Ctrl+Shift+V` — Baixar vídeo **MP4** da página
  - `Ctrl+Shift+H` — Ocultar / exibir barra flutuante
  - `Alt+←` / `Alt+→` — Voltar / Avançar

### 4. Gerenciamento de SSD, Memória (RAM) e Fila Resiliente
- **Fila persistente no SQLite** (`WAL`, `temp_store=MEMORY`, `cache_size=-4000`, `journal_size_limit=1MB`). Ao reabrir com itens pendentes, a fila inicia pausada por segurança.
- **Deduplicação inteligente** de itens ativos (`url + formato + pasta`).
- **Auto-poda de histórico** em RAM acima de 500 itens finalizados e **throttle de progresso** (120 ms).
- **WebView2 enxuto**: cache em disco limitado a `32 MB`, mídia a `16 MB`, sem cache de shader em disco, `SetProcessWorkingSetSize` ao ocultar na bandeja ou fechar janelas auxiliares.
- **Remoção imediata** do arquivo temporário bruto logo após conversão `ffmpeg`.
- **`yt-dlp` otimizado**: `--concurrent-fragments 4`, `--buffer-size 256K`, `--no-mtime` e cache do runtime `Node.js` (`OnceLock`).
- **`ffmpeg` acelerado por GPU**: detecção automática de `h264_amf`, `h264_nvenc`, `h264_qsv` ou `h264_mf` (fallback `libx264`), além de `-movflags +faststart` nos MP4.

### 5. Qualidade, Filtros & Saúde do Sistema
- **Aba URL**: autocomplete de clientes (`<datalist>`), expansão de playlists e captura global via `Ctrl+C` (mini-popup flutuante, silencioso ou desligado).
- **Aba Downloads**: filtros (`Todos`, `Ativos`, `Concluídos`, `Erros`), botão **`Retentar Erros`** e título real da música/vídeo nos cards.
- **Aba Ajustes**:
  - Qualidade **MP3** (`192 kbps` / `320 kbps`) e **MP4** (`720p Rápido` / `1080p Full HD`).
  - Modelo **`agy`** opcional (vazio = padrão automático do plano).
  - Painel **Saúde do Sistema** (`agy`, `yt-dlp`, `ffmpeg`, `Node.js`, GPU encoder, Estúdio Rust e Skills).
  - Botão **Limpar Cache & RAM** com relatório de MB liberados.
- **Bandeja do Windows**: tooltip dinâmico com contagem (`baixando · na fila`).

### 6. Estúdio de Fotos (3×4 Profissional + Impressão A4 Direta + Melhoria em Lote 8K)
- **Motor puro Rust** (`rayon` + `fast_image_resize` SIMD Lanczos3 + `kamadak-exif` + `sha2`) — 100% multiplataforma (**Windows**, **macOS Universal** e **Linux**), sem dependências nativas externas.
- **Skills embarcadas do `agy`**: `lanapp-foto-3x4` e `lanapp-melhoria-impressao` embutidas no binário (`include_str!`) e materializadas automaticamente em `<base_dir>/agy_studio/.agents/skills/` (passadas via `agy --add-dir`).
- **3 modos de execução**:
  - **Híbrido IA** (*padrão*): em **Foto 3×4** com fundo sólido (`Branco`, `Cinza` ou `Azul`), aciona automaticamente o `image-generator` via `agy` para já entregar o fundo pronto de estúdio (mantendo 100% da fidelidade facial e expressão); em **Melhorar Lote**, analisa iluminação, sombras e contraluz via JSON Schema e executa o ajuste + upscaling diretamente em Rust.
  - **IA Estúdio (`agy`)**: edição/restauração generativa via `image-generator` com direção de estúdio DSLR (`85mm`, luz *high-key* frontal sem borda dura/efeito recorte) + acabamento final e DPI em Rust.
  - **Rápido Rust**: offline, zero cota, processamento paralelo ultrarrápido para lotes grandes.
- **Foto 3×4 close-up padrão brasileiro**: `354 × 472 px @ 300 DPI` (`709 × 945 px @ 600 DPI`), seletor de **Fundo** (`Branco #FFFFFF`, `Cinza`, `Azul`, `Original`), seletor de **Roupa** (`Original`, `Camiseta Branca Lisa`, `Camisa Social`, `Blazer / Terno`), ajuste biométrico visual (oval + linha dos olhos + inclinação `-8°..+8°`) e botão **`Refazer`** ignorando o cache em disco.
- **Impressão A4 Direta com Preview Real**: botão **`Imprimir`** (na barra e em cada card 3×4) com pré-visualização exata da folha **A4 vertical (até 6 fotos 3×4 lado a lado no topo em 3,0 × 4,0 cm reais)**, detecção real das impressoras instaladas no SO (Windows/macOS/Linux), escolha de **qualidade**, **tipo de papel**, **espaçamento (`0 / 1 / 2 mm`)**, **cópias**, **linhas guia de corte**, botão **`Driver`** (preferências nativas) e **`Salvar PDF`**.
- **Melhoria em lote 8K vibrante e nítida para impressão**: seleção múltipla (arquivos ou pasta inteira), presets (`Impressão`, `Contraluz`, `Retrato`, `Documento`), **resolução configurável (`Original` | `4K` | `8K — 7680 px`)** com upscaling progressivo SIMD Lanczos3, nitidez *dual-radius*, vibração protetora de tom de pele, correção automática EXIF, headers reais de DPI (`JFIF APP0` / PNG `pHYs`), semáforo de RAM (`EIGHT_K_SEM`) e comparador **Lado a Lado / Slider** com **Zoom 100%**.

## Pré-requisitos

- **Windows 10/11** com WebView2 Runtime (já presente no Windows moderno)
- **`yt-dlp`** e **`ffmpeg`** no `PATH`
- **Node.js** (opcional, recomendado para extração YouTube)
- **Antigravity CLI (`agy`)** (opcional, recomendado para identificação musical via plano pago):
  ```powershell
  irm https://antigravity.google/cli/install.ps1 | iex
  & "$env:LOCALAPPDATA\agy\bin\agy.exe"
  ```

## Como Executar

```powershell
.\iniciar.bat
```

## Desenvolvimento e Testes

```powershell
cargo test
cargo build --release
```

## Variáveis de Ambiente (`.env`)

Veja [`.env.example`](.env.example). Todas são opcionais — `AGY_BIN` é detectado automaticamente em `%LOCALAPPDATA%\agy\bin\agy.exe` e no `PATH`.

## Estrutura do Projeto

- `src/main.rs` — Janela principal, event loop (`tao`/`wry`), IPC, manutenção SSD/RAM.
- `src/browser.rs` — Navegador integrado **Explorar Pro**.
- `src/downloader.rs` — Pipeline `yt-dlp` / `ffmpeg` GPU / `agy` CLI / diagnóstico.
- `src/queue.rs` — Fila assíncrona, throttle, deduplicação e persistência SQLite.
- `src/db.rs` — SQLite WAL (`processados`, `title_cache`, `photo_cache`, `fila_pendente`).
- `src/photo/` — **Estúdio de Fotos** (`enhance.rs` 8K SIMD/vibração/DPI, `passport.rs` 3×4/A4, `print.rs` impressoras/impressão A4 direta, `agy_vision.rs` integração `agy`, `skills.rs` skills embarcadas).
- `src/platform/` — Camada multiplataforma (Windows, macOS e Linux).
- `.agents/skills/` — Skills permanentes (`lanapp-foto-3x4`, `lanapp-melhoria-impressao`).
- `src/url_utils.rs` — Extração/normalização de links e limpeza inteligente de títulos.
- `src/config.rs` — `config.json` e `.env`.
- `src/popup.rs` — Watcher de área de transferência e mini-popup flutuante.
- `src/tray.rs` — Ícone e menu da bandeja com tooltip dinâmico.
- `src/webhook.rs` — Servidor interno IPC e Webhook WhatsApp (`axum`).
- `ui/` — Interface Glassmorphism (`index.html`, `app.js`, `styles.css`, `i18n.js`).
- `_legacy_python/` — Arquivos da antiga versão Python arquivados para referência.
