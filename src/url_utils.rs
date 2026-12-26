use std::collections::HashSet;
use std::sync::OnceLock;
use std::time::Duration;

use regex::Regex;
use url::Url;

static LINK_RE: OnceLock<Regex> = OnceLock::new();
static GENERIC_URL_RE: OnceLock<Regex> = OnceLock::new();
static PLAYLIST_CHANNEL_RE: OnceLock<Regex> = OnceLock::new();
static MUSIC_NOISE_RE: OnceLock<Regex> = OnceLock::new();
static INLINE_URL_RE: OnceLock<Regex> = OnceLock::new();

fn link_re() -> &'static Regex {
    LINK_RE.get_or_init(|| {
        Regex::new(
            r"(?i)https?://(?:www\.|m\.|music\.|vm\.|vt\.|web\.|on\.)?(?:youtube\.com/(?:watch\?[^\s]*v=[\w\-]+|shorts/[\w\-]+|live/[\w\-]+|playlist\?[^\s]*list=[\w\-]+)|youtu\.be/[\w\-]+|instagram\.com/(?:[\w.\-]+/)?(?:reels?|p|tv|share)/[\w\-]+|instagr\.am/[\w\-/]+|facebook\.com/(?:reel|watch|share(?:/[rv])?|[\w\.\-]+/videos)/[^\s]+|fb\.watch/[\w\-]+|tiktok\.com/(?:@[\w\.\-]+/(?:video|photo)/\d+|t/[\w\-]+|v/\d+|share/video/\d+|embed/v2/\d+)|(?:vm|vt)\.tiktok\.com/[\w\-]+|soundcloud\.com/[\w\-/]+|kwai\.com/[^\s]+|(?:x|twitter)\.com/(?:i/web|[\w\-]+)/status/\d+|vimeo\.com/\d+|player\.vimeo\.com/video/\d+|dailymotion\.com/video/[\w\-]+|dai\.ly/[\w\-]+)[^\s]*",
        )
        .expect("LINK_RE valid")
    })
}

fn generic_url_re() -> &'static Regex {
    GENERIC_URL_RE.get_or_init(|| Regex::new(r#"(?i)https?://[^\s<>"']+"#).expect("GENERIC_URL_RE valid"))
}

fn playlist_channel_re() -> &'static Regex {
    PLAYLIST_CHANNEL_RE.get_or_init(|| {
        Regex::new(r"(?i)youtube\.com/(?:@[\w.\-]+|c/[\w.\-]+|channel/[\w\-]+|user/[\w.\-]+)/(?:videos|playlists|streams)")
            .expect("PLAYLIST_CHANNEL_RE valid")
    })
}

fn music_noise_re() -> &'static Regex {
    MUSIC_NOISE_RE.get_or_init(|| {
        Regex::new(
            r"(?i)[\(\[\{]\s*(?:official\s+(?:music\s+)?video|official\s+audio|official\s+lyric(?:s)?\s+video|official\s+visualizer|music\s+video|lyric(?:s)?(?:\s+video)?|clipe\s+oficial|v[ií]deo\s+oficial|[aá]udio\s+oficial|letra|visualizer|hd|4k|8k|mv|prod\.?[^\)\]\}]*)\s*[\)\]\}]",
        )
        .expect("MUSIC_NOISE_RE valid")
    })
}

fn inline_url_re() -> &'static Regex {
    INLINE_URL_RE.get_or_init(|| Regex::new(r#"(?i)https?://\S+"#).expect("INLINE_URL_RE valid"))
}

const SHORT_HOSTS: &[&str] = &[
    "fb.watch",
    "vm.tiktok.com",
    "vt.tiktok.com",
    "instagr.am",
    "on.soundcloud.com",
    "dai.ly",
];

fn eh_instagram_prefixo_reservado(url: &str) -> bool {
    const RESERVADOS: &[&str] = &[
        "explore",
        "accounts",
        "stories",
        "direct",
        "about",
        "developer",
        "legal",
        "privacy",
        "safety",
    ];
    let Ok(parsed) = Url::parse(url) else {
        return false;
    };
    let host = parsed.host_str().unwrap_or_default().to_ascii_lowercase();
    if !host.contains("instagram.com") {
        return false;
    }
    if let Some(first) = parsed.path_segments().and_then(|mut s| s.next()) {
        return RESERVADOS.contains(&first.to_ascii_lowercase().as_str());
    }
    false
}

pub fn normalizar_url(url: &str) -> String {
    let trimmed = url
        .trim()
        .trim_end_matches(|c: char| ".,;:!?)>]\"'".contains(c))
        .trim();

    if trimmed.is_empty() {
        return String::new();
    }

    if let Ok(mut parsed) = Url::parse(trimmed) {
        let filtered_pairs: Vec<(String, String)> = parsed
            .query_pairs()
            .filter(|(k, _)| {
                let kl = k.to_ascii_lowercase();
                kl != "si"
                    && kl != "fbclid"
                    && kl != "igshid"
                    && !kl.starts_with("utm_")
            })
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect();

        if parsed.query().is_some() {
            if filtered_pairs.is_empty() {
                parsed.set_query(None);
            } else {
                let mut serializer = parsed.query_pairs_mut();
                serializer.clear();
                for (k, v) in filtered_pairs {
                    serializer.append_pair(&k, &v);
                }
            }
        }
        return parsed.to_string();
    }

    trimmed.to_string()
}

pub fn extrair_links(texto: &str, permitir_genericos: bool) -> Vec<String> {
    if texto.is_empty() {
        return Vec::new();
    }
    let mut vistos = HashSet::new();
    let mut saida = Vec::new();

    for m in link_re().find_iter(texto) {
        let u = normalizar_url(m.as_str());
        if !u.is_empty() && !eh_instagram_prefixo_reservado(&u) && vistos.insert(u.clone()) {
            saida.push(u);
        }
    }

    if permitir_genericos {
        for m in generic_url_re().find_iter(texto) {
            let u = normalizar_url(m.as_str());
            if !u.is_empty() && vistos.insert(u.clone()) {
                saida.push(u);
            }
        }
    }

    saida
}

pub fn identificar_plataforma(url: &str) -> &'static str {
    let host = Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(|h| h.to_ascii_lowercase()))
        .unwrap_or_default();

    if host.contains("youtube.com") || host.contains("youtu.be") {
        "YouTube"
    } else if host.contains("instagram.com") || host.contains("instagr.am") {
        "Instagram"
    } else if host.contains("tiktok.com") {
        "TikTok"
    } else if host.contains("facebook.com") || host.contains("fb.watch") {
        "Facebook"
    } else if host.contains("soundcloud.com") {
        "SoundCloud"
    } else if host.contains("x.com") || host.contains("twitter.com") {
        "X"
    } else if host.contains("vimeo.com") {
        "Vimeo"
    } else if host.contains("dailymotion.com") || host == "dai.ly" || host.ends_with(".dai.ly") {
        "Dailymotion"
    } else if host.contains("kwai.com") {
        "Kwai"
    } else {
        "Web"
    }
}

pub fn eh_youtube(url: &str) -> bool {
    identificar_plataforma(url) == "YouTube"
}

pub fn eh_playlist(url: &str) -> bool {
    let low = url.to_ascii_lowercase();
    if low.contains("list=") || low.contains("/playlist") {
        return true;
    }
    let path_low = Url::parse(url)
        .map(|p| p.path().to_ascii_lowercase())
        .unwrap_or_else(|_| low.split('?').next().unwrap_or(&low).to_string());
    if path_low.contains("/sets/") || path_low.contains("/albums/") {
        return true;
    }
    playlist_channel_re().is_match(&low)
}

pub fn eh_link_curto(url: &str) -> bool {
    let low = url.to_ascii_lowercase();
    let host = Url::parse(&low)
        .ok()
        .and_then(|u| u.host_str().map(|h| h.trim_start_matches("www.").to_string()))
        .unwrap_or_default();

    if SHORT_HOSTS.iter().any(|h| host.contains(h)) {
        return true;
    }
    low.contains("/share/") || low.contains("/t/")
}

pub fn extrair_video_id(url: &str) -> Option<String> {
    let parsed = Url::parse(url).ok()?;
    let host = parsed.host_str()?.to_ascii_lowercase();

    if host.contains("youtu.be") {
        let seg = parsed.path_segments()?.next()?;
        if !seg.is_empty() {
            return Some(seg.to_string());
        }
    }

    if host.contains("youtube.com") {
        if let Some((_, v)) = parsed.query_pairs().find(|(k, _)| k == "v") {
            let v = v.trim();
            if !v.is_empty() {
                return Some(v.to_string());
            }
        }
        let segs: Vec<&str> = parsed.path_segments()?.collect();
        if segs.len() >= 2 && (segs[0] == "shorts" || segs[0] == "live" || segs[0] == "embed") {
            let id = segs[1].trim();
            if !id.is_empty() {
                return Some(id.to_string());
            }
        }
    }

    None
}

/// Sanitiza texto para nomes de arquivo/pasta compatível com `downloader.sanitizar_texto`
/// (remove acentos/emojis/símbolos, mantém ASCII alfanumérico, espaço e hífen, max 120 chars).
pub fn sanitizar_texto(texto: &str) -> String {
    let mut ascii = String::with_capacity(texto.len());
    for ch in texto.chars() {
        let mapped = fold_latin_char(ch);
        if mapped.is_ascii_alphanumeric() || mapped == ' ' || mapped == '-' {
            ascii.push(mapped);
        } else if mapped == '_' || mapped == '/' || mapped == '|' {
            ascii.push(' ');
        }
    }
    let collapsed: String = ascii.split_whitespace().collect::<Vec<_>>().join(" ");
    let truncated: String = collapsed.chars().take(120).collect();
    truncated.trim().to_string()
}

pub fn limpar_nome_arquivo(nome: &str) -> String {
    let s = sanitizar_texto(nome);
    if s.is_empty() {
        "arquivo".to_string()
    } else {
        s
    }
}

/// Detecta títulos genéricos de plataformas sociais (ex: "Video by usuario", "Reel by ...", "Áudio original").
pub fn eh_titulo_generico_plataforma(titulo: &str) -> bool {
    let t = titulo.trim();
    if t.is_empty() {
        return true;
    }
    let low = t.to_lowercase();
    const PREFIXES: &[&str] = &[
        "video by ",
        "reel by ",
        "post by ",
        "photo by ",
        "foto by ",
        "clip by ",
        "story by ",
        "instagram video",
        "instagram post",
        "instagram reel",
        "tiktok video",
        "facebook video",
        "facebook reel",
    ];
    if PREFIXES.iter().any(|p| low.starts_with(p)) {
        return true;
    }
    const EXACT: &[&str] = &[
        "video",
        "reel",
        "post",
        "photo",
        "foto",
        "watch",
        "shorts",
        "audio original",
        "áudio original",
        "original audio",
        "original sound",
        "som original",
        "na",
    ];
    EXACT.contains(&low.as_str())
}

/// Limpa títulos de música ou vídeo preservando leitura natural e o separador ` - `.
/// Quando `eh_musica` é `true`, também remove ruídos comuns como `(Official Video)`, `[Clipe Oficial]`, `(Lyrics)`, etc.
pub fn limpar_titulo_midia(raw: &str, eh_musica: bool) -> String {
    let without_urls = inline_url_re().replace_all(raw, " ");
    let mut normalized = String::with_capacity(without_urls.len());
    for ch in without_urls.chars() {
        match ch {
            '—' | '–' | '―' | '−' => normalized.push_str(" - "),
            '|' | '/' | '\\' | ':' => normalized.push(' '),
            '<' | '>' | '"' | '*' | '?' => {}
            '\r' | '\n' | '\t' => normalized.push(' '),
            _ if ch.is_control() => {}
            _ => {
                // Remove emojis/símbolos decorativos mantendo letras latinas/acentos, números e pontuação segura
                let mapped = fold_latin_char(ch);
                if mapped.is_ascii_alphanumeric()
                    || matches!(mapped, ' ' | '-' | '(' | ')' | '[' | ']' | '&' | '\'' | '.' | ',' | '!' | '+' | '#')
                {
                    normalized.push(mapped);
                }
            }
        }
    }

    let stage = if eh_musica {
        music_noise_re().replace_all(&normalized, " ").into_owned()
    } else {
        normalized
    };

    // Remove hashtags sobrando (mantendo texto antes) e limpa múltiplos espaços / hífens soltos
    let tokens: Vec<&str> = stage
        .split_whitespace()
        .filter(|tok| !tok.starts_with('#'))
        .collect();

    let mut out = tokens.join(" ");
    while out.contains("  ") {
        out = out.replace("  ", " ");
    }
    while out.contains(" - - ") {
        out = out.replace(" - - ", " - ");
    }
    out = out
        .trim_matches(|c: char| c == ' ' || c == '-' || c == '.' || c == ',')
        .to_string();

    truncate_word_boundary(&out, 110)
}

/// Separa `"Musica - Artista"` (quando presente) para gravação de tags ID3/metadata.
pub fn extrair_titulo_artista_par(texto: &str) -> Option<(String, String)> {
    let mut parts = texto.splitn(2, " - ");
    let first = parts.next()?.trim();
    let second = parts.next()?.trim();
    if first.is_empty() || second.is_empty() {
        return None;
    }
    Some((first.to_string(), second.to_string()))
}

fn truncate_word_boundary(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars {
        return s.to_string();
    }
    let head: String = s.chars().take(max_chars).collect();
    if let Some(pos) = head.rfind(' ') {
        if pos > max_chars / 2 {
            return head[..pos]
                .trim_matches(|c: char| c == ' ' || c == '-' || c == '.' || c == ',')
                .to_string();
        }
    }
    head.trim_matches(|c: char| c == ' ' || c == '-' || c == '.' || c == ',')
        .to_string()
}

fn fold_latin_char(ch: char) -> char {
    match ch {
        'á' | 'à' | 'â' | 'ã' | 'ä' | 'å' => 'a',
        'Á' | 'À' | 'Â' | 'Ã' | 'Ä' | 'Å' => 'A',
        'é' | 'è' | 'ê' | 'ë' => 'e',
        'É' | 'È' | 'Ê' | 'Ë' => 'E',
        'í' | 'ì' | 'î' | 'ï' => 'i',
        'Í' | 'Ì' | 'Î' | 'Ï' => 'I',
        'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
        'Ó' | 'Ò' | 'Ô' | 'Õ' | 'Ö' => 'O',
        'ú' | 'ù' | 'û' | 'ü' => 'u',
        'Ú' | 'Ù' | 'Û' | 'Ü' => 'U',
        'ç' => 'c',
        'Ç' => 'C',
        'ñ' => 'n',
        'Ñ' => 'N',
        'ý' | 'ÿ' => 'y',
        'Ý' => 'Y',
        _ => ch,
    }
}

pub async fn resolver_redirecionamento(url: &str, client: &reqwest::Client) -> String {
    if !eh_link_curto(url) {
        return url.to_string();
    }
    let ua = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

    if let Ok(resp) = client
        .head(url)
        .header("User-Agent", ua)
        .timeout(Duration::from_secs(6))
        .send()
        .await
    {
        let final_url = resp.url().as_str();
        if final_url.starts_with("http") {
            return final_url.to_string();
        }
    }

    if let Ok(resp) = client
        .get(url)
        .header("User-Agent", ua)
        .timeout(Duration::from_secs(6))
        .send()
        .await
    {
        let final_url = resp.url().as_str();
        if final_url.starts_with("http") {
            return final_url.to_string();
        }
    }

    url.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_extrair_links_e_normalizar() {
        let txt = "Olha esse som https://youtu.be/JGwWNGJdvx8?si=abc123! e https://www.instagram.com/reel/CxYz123/?utm_source=ig_web_copy_link.";
        let links = extrair_links(txt, false);
        assert_eq!(links.len(), 2);
        assert_eq!(links[0], "https://youtu.be/JGwWNGJdvx8");
        assert_eq!(links[1], "https://www.instagram.com/reel/CxYz123/");
    }

    #[test]
    fn test_eh_youtube_e_video_id() {
        assert!(eh_youtube("https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=10"));
        assert!(eh_youtube("https://youtu.be/dQw4w9WgXcQ"));
        assert!(!eh_youtube("https://www.instagram.com/reel/ABC/"));

        assert_eq!(
            extrair_video_id("https://www.youtube.com/watch?v=dQw4w9WgXcQ&list=PL123"),
            Some("dQw4w9WgXcQ".to_string())
        );
        assert_eq!(
            extrair_video_id("https://youtu.be/JGwWNGJdvx8?si=xyz"),
            Some("JGwWNGJdvx8".to_string())
        );
        assert_eq!(
            extrair_video_id("https://www.youtube.com/shorts/abcdef12345"),
            Some("abcdef12345".to_string())
        );
    }

    #[test]
    fn test_eh_playlist_e_link_curto() {
        assert!(eh_playlist("https://www.youtube.com/playlist?list=PL123"));
        assert!(eh_playlist("https://www.youtube.com/watch?v=abc&list=PL123"));
        assert!(eh_playlist("https://www.youtube.com/@artista/videos"));
        assert!(!eh_playlist("https://www.youtube.com/watch?v=abc"));

        assert!(eh_link_curto("https://vm.tiktok.com/ZM12345/"));
        assert!(eh_link_curto("https://fb.watch/abc123/"));
        assert!(eh_link_curto("https://www.facebook.com/share/r/12345/"));
        assert!(!eh_link_curto("https://www.youtube.com/watch?v=abc"));
    }

    #[test]
    fn test_limpar_nome_arquivo() {
        assert_eq!(
            limpar_nome_arquivo("Música Legal — João & Maria (Ao Vivo)! 🎵"),
            "Musica Legal Joao Maria Ao Vivo"
        );
        assert_eq!(limpar_nome_arquivo("🎵🔥✨"), "arquivo");
    }

    #[test]
    fn test_titulo_midia_e_genericos() {
        assert!(eh_titulo_generico_plataforma("Video by joaosilva"));
        assert!(eh_titulo_generico_plataforma("Reel by dj.maria"));
        assert!(eh_titulo_generico_plataforma("Áudio original"));
        assert!(!eh_titulo_generico_plataforma("Bohemian Rhapsody - Queen"));

        assert_eq!(
            limpar_titulo_midia("Shape of You — Ed Sheeran (Official Music Video) #pop 🎵", true),
            "Shape of You - Ed Sheeran"
        );
        assert_eq!(
            limpar_titulo_midia("Como Configurar OBS Studio 2026 | Tutorial Completo", false),
            "Como Configurar OBS Studio 2026 Tutorial Completo"
        );
        assert_eq!(
            extrair_titulo_artista_par("Evidencias - Chitaozinho e Xororo"),
            Some(("Evidencias".to_string(), "Chitaozinho e Xororo".to_string()))
        );
    }

    #[test]
    fn test_link_re_novos_padroes_e_negativos() {
        let positivos = [
            "https://on.soundcloud.com/AbCdEf123",
            "https://dai.ly/x8abc12",
            "https://www.instagram.com/fulano/reel/CxYz123/",
            "https://x.com/i/web/status/1234567890",
            "https://player.vimeo.com/video/123456789",
            "https://m.tiktok.com/v/123456789.html",
            "https://www.tiktok.com/share/video/123456789",
            "https://www.tiktok.com/embed/v2/123456789",
        ];
        for url in positivos {
            let encontrados = extrair_links(url, false);
            assert_eq!(encontrados.len(), 1, "esperava capturar: {url}");
        }

        let negativos = [
            "https://www.instagram.com/explore/tags/foo",
            "https://www.instagram.com/explore/reel/CxYz123/",
            "https://www.instagram.com/accounts/p/CxYz123/",
            "https://www.instagram.com/stories/user/123456789",
            "https://s.kw.ai/p/abc123",
        ];
        for url in negativos {
            let encontrados = extrair_links(url, false);
            assert!(encontrados.is_empty(), "nao deveria capturar: {url}, mas pegou {encontrados:?}");
        }
    }

    #[test]
    fn test_short_hosts_e_eh_playlist_path() {
        assert!(eh_link_curto("https://on.soundcloud.com/AbCdEf123"));
        assert!(eh_link_curto("https://dai.ly/x8abc12"));

        assert!(eh_playlist("https://soundcloud.com/user/sets/minha-playlist"));
        assert!(eh_playlist("https://soundcloud.com/user/albums/meu-album"));
        assert!(!eh_playlist("https://soundcloud.com/user/faixa?in=user/sets/minha-playlist"));
        assert!(!eh_playlist("https://soundcloud.com/user/faixa?in=user/albums/meu-album"));
    }

    #[test]
    fn test_identificar_plataforma_novas() {
        assert_eq!(identificar_plataforma("https://vimeo.com/123456789"), "Vimeo");
        assert_eq!(
            identificar_plataforma("https://player.vimeo.com/video/123456789"),
            "Vimeo"
        );
        assert_eq!(
            identificar_plataforma("https://www.dailymotion.com/video/x8abc12"),
            "Dailymotion"
        );
        assert_eq!(identificar_plataforma("https://dai.ly/x8abc12"), "Dailymotion");
        assert_eq!(identificar_plataforma("https://www.kwai.com/@user/video/123"), "Kwai");
        assert_eq!(
            identificar_plataforma("https://on.soundcloud.com/AbCdEf123"),
            "SoundCloud"
        );
    }
}
