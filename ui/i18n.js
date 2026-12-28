(() => {
  const STORAGE_KEY = "lanapp_lang";
  const SUPPORTED = ["pt-BR", "en", "es"];

  const isMac = (() => {
    try {
      const p = (navigator.platform || "").toLowerCase();
      const ua = (navigator.userAgent || "").toLowerCase();
      return p.includes("mac") || ua.includes("macintosh") || ua.includes("mac os x");
    } catch (_) {
      return false;
    }
  })();

  const modKey = isMac ? "⌘" : "Ctrl";
  const altKey = isMac ? "⌥" : "Alt";

  const DICTS = {
    "pt-BR": {
      "nav.url": "URL",
      "nav.downloads": "Downloads",
      "nav.explore": "Explorar",
      "nav.studio": "Estúdio",
      "nav.config": "Ajustes",
      "top.quick": "Rápidos",
      "top.quick_title": "Abrir pasta Downloads Rápidos",
      "top.clients": "Clientes",
      "top.clients_title": "Abrir pasta de Clientes",
      "top.theme_title": "Alternar tema claro/escuro",
      "top.lang_title": "Idioma da interface",

      "url.client_label": "Cliente ou Pasta de Destino",
      "url.client_ph": "Ex: Joao - Pen Drive (vazio = data e hora)",
      "url.fmt_label": "Formato de Saída",
      "url.fmt_mp3": "MP3 Áudio",
      "url.fmt_mp4": "MP4 Vídeo",
      "url.clip_active": "Captura {mod}+C ativa",
      "url.clip_popup": "Captura {mod}+C ativa (Mini-Popup) -> {dir}",
      "url.clip_silent": "Captura {mod}+C ativa (Silencioso {fmt}) -> {dir}",
      "url.clip_off": "Captura {mod}+C desligada (ative em Ajustes)",
      "url.pl_expand": "Expandir Playlist",
      "url.pl_all": "Todos",
      "url.pl_50": "50 primeiros",
      "url.pl_custom": "Personalizado",
      "url.pl_qty_title": "Quantidade de itens",
      "url.links_label": "Links ou conversa do WhatsApp",
      "url.links_ph": "Cole os links do YouTube, Instagram, Facebook, TikTok ou uma conversa inteira...",
      "url.paste": "Colar",
      "url.clear": "Limpar",
      "url.start": "Adicionar à Fila",

      "dl.title": "Fila de Downloads",
      "dl.sub_empty": "Nenhum item na fila no momento",
      "dl.retry_all": "Retentar Erros",
      "dl.pause_queue": "Pausar Fila",
      "dl.resume_queue": "Retomar Fila",
      "dl.clear_done": "Limpar Concluídos",
      "dl.filter_all": "Todos",
      "dl.filter_active": "Ativos",
      "dl.filter_done": "Concluídos",
      "dl.filter_error": "Erros",
      "dl.empty": "Copie qualquer link ({mod}+C), use o Explorar ou cole na aba URL.",

      "exp.new_tab": "Nova aba ({mod}+T)",
      "exp.close_tab": "Fechar aba ({mod}+W)",
      "exp.back": "Voltar ({alt}+←)",
      "exp.forward": "Avançar ({alt}+→)",
      "exp.reload": "Recarregar",
      "exp.home": "Início",
      "exp.omnibox_ph": "Pesquise no YouTube ou digite uma URL ({mod}+L)",
      "exp.dest_title": "Pasta de destino",
      "exp.mp3_title": "Baixar MP3 ({mod}+Shift+M)",
      "exp.mp4_title": "Baixar MP4 ({mod}+Shift+V)",
      "exp.pl_title": "Baixar Playlist detectada",
      "exp.pl": "Playlist",
      "exp.cookies": "Cookies",
      "exp.cookies_title": "Sincronizar cookies agora",

      "cfg.clip_title": "Captura Global ({mod} + C)",
      "cfg.clip_sub": "Comportamento automático ao copiar um link fora do aplicativo",
      "cfg.clip_popup": "Mini-Popup Flutuante",
      "cfg.clip_silent": "Modo Silencioso",
      "cfg.clip_off": "Desligado",
      "cfg.quick_dir_title": "Pasta Separada (Downloads Rápidos & Explorar)",
      "cfg.quick_dir_sub": "Mantém seus downloads rápidos isolados da pasta de atendimento de clientes",
      "cfg.pick_dir": "Alterar Pasta",
      "cfg.quick_fmt_title": "Formato Padrão (Modo Silencioso)",
      "cfg.quick_fmt_sub": "Usado quando a captura silenciosa baixa automaticamente",
      "cfg.workers_title": "Downloads Simultâneos (Proteção de SSD)",
      "cfg.workers_sub": "Limita escritas simultâneas para nunca travar o computador",
      "cfg.workers_1": "1 (Leve)",
      "cfg.workers_2": "2 (Equilibrado)",
      "cfg.tray_title": "Minimizar para a bandeja ao fechar",
      "cfg.tray_sub": "Mantém a captura {mod}+C e os downloads ativos em segundo plano",
      "cfg.fallback_title": "Extrair áudio direto quando não identificar música",
      "cfg.fallback_sub": "Evita erros em Reels, TikTok e áudios originais sem registro no Shazam",
      "cfg.mp3_title": "Qualidade MP3",
      "cfg.mp3_sub": "Taxa de bits da conversão de áudio (ID3v2.3 incluído)",
      "cfg.mp4_title": "Qualidade Máxima MP4",
      "cfg.mp4_sub": "720p economiza espaço e converte mais rápido; 1080p para Full HD",
      "cfg.mp4_720": "720p Rápido",
      "cfg.mp4_1080": "1080p Full HD",
      "cfg.lang_title": "Idioma",
      "cfg.lang_sub": "Idioma da interface do aplicativo",
      "cfg.agy_title": "Modelo do Antigravity CLI (agy)",
      "cfg.agy_sub": "Opcional — deixe vazio para usar o modelo padrão rápido do seu plano",
      "cfg.agy_ph": "Ex: vazio = padrão automático",
      "cfg.save": "Salvar",
      "cfg.diag_title": "Saúde do Sistema & Manutenção",
      "cfg.diag_sub": "Status dos motores locais e limpeza segura de cache SSD/RAM",
      "cfg.diag_check": "Verificar",
      "cfg.diag_cleanup": "Limpar Cache & RAM",
      "cfg.diag_hint": "Clique em Verificar para checar agy, yt-dlp, ffmpeg e GPU.",
      "studio.mode_3x4": "Foto 3×4",
      "studio.mode_enhance": "Melhorar Lote",
      "studio.ai_hybrid": "Híbrido IA",
      "studio.ai_studio": "IA Estúdio",
      "studio.ai_fast": "Rápido Rust",
      "studio.dest_default": "Estúdio",
      "studio.bg_label": "Fundo:",
      "studio.bg_white": "Branco",
      "studio.bg_gray": "Cinza",
      "studio.bg_blue": "Azul",
      "studio.bg_orig": "Original",
      "studio.sheet_btn": "Imprimir",
      "studio.print_btn": "Imprimir",
      "studio.preset_label": "Preset:",
      "studio.preset_print": "Impressão",
      "studio.preset_backlit": "Contraluz",
      "studio.preset_natural": "Retrato",
      "studio.preset_doc": "Documento",
      "studio.upscale_2x": "2× se pequena",
      "studio.drop_title": "Selecione uma ou várias fotos (ou pasta inteira)",
      "studio.drop_sub": "JPG, PNG, WebP, BMP, TIFF · Fidelidade facial garantida · Processamento paralelo Rust",
      "studio.pick_files": "Selecionar Fotos",
      "studio.pick_folder": "Pasta",
      "studio.open_out": "Abrir Saída",
      "studio.clear": "Limpar",
      "studio.empty": "Clique em Selecionar Fotos para criar fotos 3×4 profissionais ou melhorar qualidade em lote para impressão.",
      "cfg.photo_dir_title": "Estúdio de Fotos — Pasta de Saída",
      "cfg.photo_dir_sub": "Destino padrão das fotos 3×4, folhas de impressão e imagens melhoradas",
      "cfg.photo_ai_title": "Estúdio — Motor Padrão",
      "cfg.photo_ai_sub": "Híbrido mantém 100% da fidelidade facial; IA Estúdio troca fundo via agy; Rápido Rust é offline",
    },
    en: {
      "nav.url": "URL",
      "nav.downloads": "Downloads",
      "nav.explore": "Explore",
      "nav.studio": "Studio",
      "nav.config": "Settings",
      "top.quick": "Quick",
      "top.quick_title": "Open Quick Downloads folder",
      "top.clients": "Clients",
      "top.clients_title": "Open Clients folder",
      "top.theme_title": "Toggle light/dark theme",
      "top.lang_title": "Interface language",

      "url.client_label": "Client or Destination Folder",
      "url.client_ph": "Ex: John - USB Drive (empty = date & time)",
      "url.fmt_label": "Output Format",
      "url.fmt_mp3": "MP3 Audio",
      "url.fmt_mp4": "MP4 Video",
      "url.clip_active": "{mod}+C capture active",
      "url.clip_popup": "{mod}+C capture active (Mini-Popup) -> {dir}",
      "url.clip_silent": "{mod}+C capture active (Silent {fmt}) -> {dir}",
      "url.clip_off": "{mod}+C capture disabled (enable in Settings)",
      "url.pl_expand": "Expand Playlist",
      "url.pl_all": "All",
      "url.pl_50": "First 50",
      "url.pl_custom": "Custom",
      "url.pl_qty_title": "Number of items",
      "url.links_label": "Links or WhatsApp conversation",
      "url.links_ph": "Paste YouTube, Instagram, Facebook, TikTok links or a full chat...",
      "url.paste": "Paste",
      "url.clear": "Clear",
      "url.start": "Add to Queue",

      "dl.title": "Download Queue",
      "dl.sub_empty": "No items in the queue right now",
      "dl.retry_all": "Retry Errors",
      "dl.pause_queue": "Pause Queue",
      "dl.resume_queue": "Resume Queue",
      "dl.clear_done": "Clear Completed",
      "dl.filter_all": "All",
      "dl.filter_active": "Active",
      "dl.filter_done": "Completed",
      "dl.filter_error": "Errors",
      "dl.empty": "Copy any link ({mod}+C), use Explore, or paste on the URL tab.",

      "exp.new_tab": "New tab ({mod}+T)",
      "exp.close_tab": "Close tab ({mod}+W)",
      "exp.back": "Back ({alt}+←)",
      "exp.forward": "Forward ({alt}+→)",
      "exp.reload": "Reload",
      "exp.home": "Home",
      "exp.omnibox_ph": "Search YouTube or enter a URL ({mod}+L)",
      "exp.dest_title": "Destination folder",
      "exp.mp3_title": "Download MP3 ({mod}+Shift+M)",
      "exp.mp4_title": "Download MP4 ({mod}+Shift+V)",
      "exp.pl_title": "Download detected Playlist",
      "exp.pl": "Playlist",
      "exp.cookies": "Cookies",
      "exp.cookies_title": "Sync cookies now",

      "cfg.clip_title": "Global Capture ({mod} + C)",
      "cfg.clip_sub": "Automatic behavior when copying a link outside the app",
      "cfg.clip_popup": "Floating Mini-Popup",
      "cfg.clip_silent": "Silent Mode",
      "cfg.clip_off": "Off",
      "cfg.quick_dir_title": "Separate Folder (Quick Downloads & Explore)",
      "cfg.quick_dir_sub": "Keeps your quick downloads separate from client folders",
      "cfg.pick_dir": "Change Folder",
      "cfg.quick_fmt_title": "Default Format (Silent Mode)",
      "cfg.quick_fmt_sub": "Used when silent capture downloads automatically",
      "cfg.workers_title": "Simultaneous Downloads (SSD Protection)",
      "cfg.workers_sub": "Limits concurrent writes to keep the system responsive",
      "cfg.workers_1": "1 (Light)",
      "cfg.workers_2": "2 (Balanced)",
      "cfg.tray_title": "Minimize to tray on close",
      "cfg.tray_sub": "Keeps {mod}+C capture and active downloads running in background",
      "cfg.fallback_title": "Extract direct audio when song is not recognized",
      "cfg.fallback_sub": "Avoids errors on Reels, TikTok and original sounds not in Shazam",
      "cfg.mp3_title": "MP3 Quality",
      "cfg.mp3_sub": "Audio conversion bitrate (ID3v2.3 included)",
      "cfg.mp4_title": "Max MP4 Quality",
      "cfg.mp4_sub": "720p saves space and converts faster; 1080p for Full HD",
      "cfg.mp4_720": "720p Fast",
      "cfg.mp4_1080": "1080p Full HD",
      "cfg.lang_title": "Language",
      "cfg.lang_sub": "Application interface language",
      "cfg.agy_title": "Antigravity CLI Model (agy)",
      "cfg.agy_sub": "Optional — leave empty to use your plan's default fast model",
      "cfg.agy_ph": "Ex: empty = automatic default",
      "cfg.save": "Save",
      "cfg.diag_title": "System Health & Maintenance",
      "cfg.diag_sub": "Local engine status and safe SSD/RAM cache cleanup",
      "cfg.diag_check": "Check",
      "cfg.diag_cleanup": "Clean Cache & RAM",
      "cfg.diag_hint": "Click Check to inspect agy, yt-dlp, ffmpeg and GPU.",
      "studio.mode_3x4": "3×4 Photo",
      "studio.mode_enhance": "Batch Enhance",
      "studio.ai_hybrid": "Hybrid AI",
      "studio.ai_studio": "Studio AI",
      "studio.ai_fast": "Fast Rust",
      "studio.dest_default": "Studio",
      "studio.bg_label": "BG:",
      "studio.bg_white": "White",
      "studio.bg_gray": "Gray",
      "studio.bg_blue": "Blue",
      "studio.bg_orig": "Original",
      "studio.sheet_btn": "Print",
      "studio.print_btn": "Print",
      "studio.preset_label": "Preset:",
      "studio.preset_print": "Print",
      "studio.preset_backlit": "Backlit",
      "studio.preset_natural": "Portrait",
      "studio.preset_doc": "Document",
      "studio.upscale_2x": "2× if small",
      "studio.drop_title": "Select one or more photos (or an entire folder)",
      "studio.drop_sub": "JPG, PNG, WebP, BMP, TIFF · Facial fidelity preserved · Parallel Rust engine",
      "studio.pick_files": "Select Photos",
      "studio.pick_folder": "Folder",
      "studio.open_out": "Open Output",
      "studio.clear": "Clear",
      "studio.empty": "Click Select Photos to create professional 3×4 photos or enhance batches for print.",
      "cfg.photo_dir_title": "Photo Studio — Output Folder",
      "cfg.photo_dir_sub": "Default destination for 3×4 photos, print sheets and enhanced images",
      "cfg.photo_ai_title": "Studio — Default Engine",
      "cfg.photo_ai_sub": "Hybrid keeps 100% facial fidelity; Studio AI replaces BG via agy; Fast Rust runs offline",
    },
    es: {
      "nav.url": "URL",
      "nav.downloads": "Descargas",
      "nav.explore": "Explorar",
      "nav.studio": "Estudio",
      "nav.config": "Ajustes",
      "top.quick": "Rápidos",
      "top.quick_title": "Abrir carpeta Descargas Rápidas",
      "top.clients": "Clientes",
      "top.clients_title": "Abrir carpeta de Clientes",
      "top.theme_title": "Cambiar tema claro/oscuro",
      "top.lang_title": "Idioma de la interfaz",

      "url.client_label": "Cliente o Carpeta de Destino",
      "url.client_ph": "Ej: Juan - Memoria USB (vacío = fecha y hora)",
      "url.fmt_label": "Formato de Salida",
      "url.fmt_mp3": "MP3 Audio",
      "url.fmt_mp4": "MP4 Video",
      "url.clip_active": "Captura {mod}+C activa",
      "url.clip_popup": "Captura {mod}+C activa (Mini-Popup) -> {dir}",
      "url.clip_silent": "Captura {mod}+C activa (Silencioso {fmt}) -> {dir}",
      "url.clip_off": "Captura {mod}+C desactivada (activa en Ajustes)",
      "url.pl_expand": "Expandir Playlist",
      "url.pl_all": "Todos",
      "url.pl_50": "Primeros 50",
      "url.pl_custom": "Personalizado",
      "url.pl_qty_title": "Cantidad de elementos",
      "url.links_label": "Enlaces o conversación de WhatsApp",
      "url.links_ph": "Pega enlaces de YouTube, Instagram, Facebook, TikTok o un chat completo...",
      "url.paste": "Pegar",
      "url.clear": "Limpiar",
      "url.start": "Añadir a la Cola",

      "dl.title": "Cola de Descargas",
      "dl.sub_empty": "No hay elementos en la cola",
      "dl.retry_all": "Reintentar Errores",
      "dl.pause_queue": "Pausar Cola",
      "dl.resume_queue": "Reanudar Cola",
      "dl.clear_done": "Limpiar Completados",
      "dl.filter_all": "Todos",
      "dl.filter_active": "Activos",
      "dl.filter_done": "Completados",
      "dl.filter_error": "Errores",
      "dl.empty": "Copia cualquier enlace ({mod}+C), usa Explorar o pega en la pestaña URL.",

      "exp.new_tab": "Nueva pestaña ({mod}+T)",
      "exp.close_tab": "Cerrar pestaña ({mod}+W)",
      "exp.back": "Atrás ({alt}+←)",
      "exp.forward": "Adelante ({alt}+→)",
      "exp.reload": "Recargar",
      "exp.home": "Inicio",
      "exp.omnibox_ph": "Busca en YouTube o escribe una URL ({mod}+L)",
      "exp.dest_title": "Carpeta de destino",
      "exp.mp3_title": "Descargar MP3 ({mod}+Shift+M)",
      "exp.mp4_title": "Descargar MP4 ({mod}+Shift+V)",
      "exp.pl_title": "Descargar Playlist detectada",
      "exp.pl": "Playlist",
      "exp.cookies": "Cookies",
      "exp.cookies_title": "Sincronizar cookies ahora",

      "cfg.clip_title": "Captura Global ({mod} + C)",
      "cfg.clip_sub": "Comportamiento automático al copiar un enlace fuera de la aplicación",
      "cfg.clip_popup": "Mini-Popup Flotante",
      "cfg.clip_silent": "Modo Silencioso",
      "cfg.clip_off": "Desactivado",
      "cfg.quick_dir_title": "Carpeta Separada (Descargas Rápidas y Explorar)",
      "cfg.quick_dir_sub": "Mantiene tus descargas rápidas separadas de las carpetas de clientes",
      "cfg.pick_dir": "Cambiar Carpeta",
      "cfg.quick_fmt_title": "Formato Predeterminado (Modo Silencioso)",
      "cfg.quick_fmt_sub": "Usado cuando la captura silenciosa descarga automáticamente",
      "cfg.workers_title": "Descargas Simultáneas (Protección de SSD)",
      "cfg.workers_sub": "Limita escrituras simultáneas para no ralentizar el equipo",
      "cfg.workers_1": "1 (Ligero)",
      "cfg.workers_2": "2 (Equilibrado)",
      "cfg.tray_title": "Minimizar a la bandeja al cerrar",
      "cfg.tray_sub": "Mantiene la captura {mod}+C y las descargas activas en segundo plano",
      "cfg.fallback_title": "Extraer audio directo si no se reconoce la música",
      "cfg.fallback_sub": "Evita errores en Reels, TikTok y audios originales sin registro en Shazam",
      "cfg.mp3_title": "Calidad MP3",
      "cfg.mp3_sub": "Tasa de bits de conversión de audio (ID3v2.3 incluido)",
      "cfg.mp4_title": "Calidad Máxima MP4",
      "cfg.mp4_sub": "720p ahorra espacio y convierte más rápido; 1080p para Full HD",
      "cfg.mp4_720": "720p Rápido",
      "cfg.mp4_1080": "1080p Full HD",
      "cfg.lang_title": "Idioma",
      "cfg.lang_sub": "Idioma de la interfaz de la aplicación",
      "cfg.agy_title": "Modelo de Antigravity CLI (agy)",
      "cfg.agy_sub": "Opcional — deja vacío para usar el modelo rápido predeterminado",
      "cfg.agy_ph": "Ej: vacío = predeterminado automático",
      "cfg.save": "Guardar",
      "cfg.diag_title": "Salud del Sistema y Mantenimiento",
      "cfg.diag_sub": "Estado de los motores locales y limpieza segura de caché SSD/RAM",
      "cfg.diag_check": "Verificar",
      "cfg.diag_cleanup": "Limpiar Caché y RAM",
      "cfg.diag_hint": "Haz clic en Verificar para revisar agy, yt-dlp, ffmpeg y GPU.",
      "studio.mode_3x4": "Foto 3×4",
      "studio.mode_enhance": "Mejorar Lote",
      "studio.ai_hybrid": "Híbrido IA",
      "studio.ai_studio": "IA Estudio",
      "studio.ai_fast": "Rápido Rust",
      "studio.dest_default": "Estudio",
      "studio.bg_label": "Fondo:",
      "studio.bg_white": "Blanco",
      "studio.bg_gray": "Gris",
      "studio.bg_blue": "Azul",
      "studio.bg_orig": "Original",
      "studio.sheet_btn": "Imprimir",
      "studio.print_btn": "Imprimir",
      "studio.preset_label": "Preset:",
      "studio.preset_print": "Impresión",
      "studio.preset_backlit": "Contraluz",
      "studio.preset_natural": "Retrato",
      "studio.preset_doc": "Documento",
      "studio.upscale_2x": "2× si pequeña",
      "studio.drop_title": "Selecciona una o varias fotos (o carpeta completa)",
      "studio.drop_sub": "JPG, PNG, WebP, BMP, TIFF · Fidelidad facial preservada · Motor paralelo Rust",
      "studio.pick_files": "Seleccionar Fotos",
      "studio.pick_folder": "Carpeta",
      "studio.open_out": "Abrir Salida",
      "studio.clear": "Limpiar",
      "studio.empty": "Haz clic en Seleccionar Fotos para crear fotos 3×4 profesionales o mejorar lotes para imprimir.",
      "cfg.photo_dir_title": "Estudio de Fotos — Carpeta de Salida",
      "cfg.photo_dir_sub": "Destino predeterminado para fotos 3×4, hojas e imágenes mejoradas",
      "cfg.photo_ai_title": "Estudio — Motor Predeterminado",
      "cfg.photo_ai_sub": "Híbrido conserva 100% la fidelidad facial; IA Estudio cambia fondo vía agy; Rápido Rust es offline",
    },
  };

  function normalizeLang(raw) {
    if (!raw) return null;
    const s = String(raw).toLowerCase().replace("_", "-");
    if (s.startsWith("pt")) return "pt-BR";
    if (s.startsWith("es")) return "es";
    if (s.startsWith("en")) return "en";
    return null;
  }

  function detectInitialLang() {
    try {
      const saved = localStorage.getItem(STORAGE_KEY);
      if (saved && SUPPORTED.includes(saved)) return saved;
    } catch (_) {}

    const navLangs = Array.isArray(navigator.languages) && navigator.languages.length
      ? navigator.languages
      : [navigator.language || ""];
    for (const candidate of navLangs) {
      const norm = normalizeLang(candidate);
      if (norm) return norm;
    }
    return "pt-BR";
  }

  let currentLang = detectInitialLang();

  function interpolate(str, vars) {
    let out = String(str).replace(/\{mod\}/g, modKey).replace(/\{alt\}/g, altKey);
    if (vars && typeof vars === "object") {
      Object.keys(vars).forEach((k) => {
        out = out.replace(new RegExp(`\\{${k}\\}`, "g"), String(vars[k]));
      });
    }
    return out;
  }

  function t(key, vars) {
    const dict = DICTS[currentLang] || DICTS["pt-BR"];
    const fallback = DICTS["pt-BR"];
    const raw = dict[key] !== undefined ? dict[key] : (fallback[key] !== undefined ? fallback[key] : key);
    return interpolate(raw, vars);
  }

  function apply(root = document) {
    document.documentElement.lang = currentLang;

    root.querySelectorAll("[data-i18n]").forEach((el) => {
      const key = el.getAttribute("data-i18n");
      if (key) el.textContent = t(key);
    });
    root.querySelectorAll("[data-i18n-title]").forEach((el) => {
      const key = el.getAttribute("data-i18n-title");
      if (key) el.title = t(key);
    });
    root.querySelectorAll("[data-i18n-placeholder]").forEach((el) => {
      const key = el.getAttribute("data-i18n-placeholder");
      if (key) el.placeholder = t(key);
    });

    const langSelect = document.getElementById("langSelect");
    if (langSelect && langSelect.value !== currentLang) langSelect.value = currentLang;
    document.querySelectorAll("#cfgLang .seg-opt").forEach((b) => {
      b.classList.toggle("active", b.dataset.lang === currentLang);
    });
  }

  function setLang(lang) {
    const next = normalizeLang(lang) || "pt-BR";
    currentLang = next;
    try {
      localStorage.setItem(STORAGE_KEY, next);
    } catch (_) {}
    apply();
    window.dispatchEvent(new CustomEvent("lanapp:langchange", { detail: { lang: next } }));
    return next;
  }

  function getLang() {
    return currentLang;
  }

  window.LanI18n = {
    t,
    apply,
    setLang,
    getLang,
    isMac,
    modKey,
    altKey,
    SUPPORTED,
  };
})();
