use std::collections::HashSet;
use std::sync::OnceLock;
use std::time::Duration;

use regex::Regex;
use url::Url;

static LINK_RE: OnceLock<Regex> = OnceLock::new();
static GENERIC_URL_RE: OnceLock<Regex> = OnceLock::new();
static PLAYLIST_CHANNEL_RE: OnceLock<Regex> = OnceLock::new();

fn link_re() -> &'static Regex {
    LINK_RE.get_or_init(|| {
        Regex::new(
            r"(?i)https?://(?:www\.|m\.|music\.|vm\.|vt\.|web\.)?(?:youtube\.com/(?:watch\?[^\s]*v=[\w\-]+|shorts/[\w\-]+|live/[\w\-]+|playlist\?[^\s]*list=[\w\-]+)|youtu\.be/[\w\-]+|instagram\.com/(?:reels?|p|tv|share)/[\w\-]+|instagr\.am/[\w\-/]+|facebook\.com/(?:reel|watch|share(?:/[rv])?|[\w\.\-]+/videos)/[^\s]+|fb\.watch/[\w\-]+|tiktok\.com/(?:@[\w\.\-]+/(?:video|photo)/\d+|t/[\w\-]+)|(?:vm|vt)\.tiktok\.com/[\w\-]+|soundcloud\.com/[\w\-/]+|kwai\.com/[^\s]+|(?:x|twitter)\.com/[\w\-]+/status/\d+|vimeo\.com/\d+|dailymotion\.com/video/[\w\-]+)[^\s]*",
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

const SHORT_HOSTS: &[&str] = &["fb.watch", "vm.tiktok.com", "vt.tiktok.com", "instagr.am"];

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
        if !u.is_empty() && vistos.insert(u.clone()) {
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
    } else {
        "Web"
    }
}

pub fn eh_youtube(url: &str) -> bool {
    identificar_plataforma(url) == "YouTube"
}

pub fn eh_playlist(url: &str) -> bool {
    let low = url.to_ascii_lowercase();
    if low.contains("list=")
        || low.contains("/playlist")
        || low.contains("/sets/")
        || low.contains("/albums/")
    {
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
    let ua = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36";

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
}
