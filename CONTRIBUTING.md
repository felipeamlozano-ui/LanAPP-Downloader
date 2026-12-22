# Como Contribuir com o LanAPP Downloader

Obrigado pelo interesse em contribuir!

## Reportando Problemas (Bugs)

Antes de abrir uma nova issue, verifique se o problema já foi relatado. Ao abrir um bug report, inclua:

- Versão do Windows (10/11).
- Se você instalou via `LanAPP-Downloader-Setup.exe` ou compilou do código-fonte.
- Passos para reproduzir o erro e captura de tela (se possível).
- Informações do painel **Ajustes → Saúde do Sistema** (`agy`, `yt-dlp`, `ffmpeg`, `Node.js`).

## Configurando o Ambiente de Desenvolvimento

1. Instale o [Rust](https://rustup.rs/) (stable).
2. Clone o repositório:
   ```powershell
   git clone https://github.com/felipeamlozano-ui/LanAPP-Downloader.git
   cd LanAPP-Downloader
   ```
3. Execute os testes e compile:
   ```powershell
   cargo test
   cargo build --release
   ```

## Gerando o Instalador Windows (`.exe`)

Com o [Inno Setup 6](https://jrsoftware.org/isinfo.php) instalado e o `yt-dlp.exe` standalone disponível:

```powershell
& "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe" "/DYtDlpPath=caminho\para\yt-dlp.exe" "installer\LanAPP.iss"
```

## Enviando Pull Requests

1. Crie uma branch descritiva a partir da `main` (`feat/...`, `fix/...`, `docs/...`).
2. Mantenha as alterações focadas e objetivas.
3. Rode `cargo test` antes de abrir o PR.
4. Descreva claramente o que foi alterado e como testar.
