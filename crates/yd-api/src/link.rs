use crate::error::ApiError;
use url::Url;

/// Достать `public_key` из публичной ссылки Яндекс.Диска.
///
/// Понимает `https://disk.yandex.ru/d/<key>`, `https://yadi.sk/d/<key>`,
/// `https://disk.yandex.com/i/<key>` и т.п., а также «голый» ключ.
///
/// **Важно (проверено на живом API, 28.12.2026):** короткий ключ сам по себе
/// (`AbCdEfGhIjKlMn`) API больше не принимает — 404 `DiskNotFoundError`.
/// Работает полная публичная ссылка (`public_key=https://disk.yandex.ru/d/…`)
/// или «непрозрачный» ключ из ответа API (`…==`). Поэтому из ссылки
/// возвращается нормализованный URL (без query/fragment), а «голый» короткий
/// ключ превращается в `https://disk.yandex.ru/d/<ключ>`.
pub fn extract_public_key(input: &str) -> Result<String, ApiError> {
    let s = input.trim();
    if s.is_empty() {
        return Err(ApiError::BadLink(input.to_string()));
    }

    match Url::parse(s) {
        Ok(url) => {
            let host = url.host_str().unwrap_or("").to_ascii_lowercase();
            let allowed = host == "yadi.sk"
                || host == "yandex.ru"
                || host.ends_with(".yandex.ru")
                || host.ends_with(".yandex.com")
                || host.ends_with(".yandex.by")
                || host.ends_with(".yandex.kz")
                || host.ends_with(".yandex.ua");
            if !allowed {
                return Err(ApiError::BadLink(s.to_string()));
            }
            let segs: Vec<&str> = url
                .path_segments()
                .map(|p| p.filter(|x| !x.is_empty()).collect())
                .unwrap_or_default();
            if let Some(pos) = segs.iter().position(|x| *x == "d" || *x == "i")
                && let Some(key) = segs.get(pos + 1)
                && !key.is_empty()
            {
                let mut normalized = url.clone();
                normalized.set_query(None);
                normalized.set_fragment(None);
                return Ok(normalized.to_string());
            }
            Err(ApiError::BadLink(s.to_string()))
        }
        Err(_) => {
            // Не URL: «непрозрачный» ключ из ответа API (…==) — как есть;
            // короткий ключ — превращаем в полную ссылку.
            if !s.contains('/') && !s.contains(char::is_whitespace) && s.len() >= 6 {
                if s.contains('=') {
                    Ok(s.to_string())
                } else {
                    Ok(format!("https://disk.yandex.ru/d/{s}"))
                }
            } else {
                Err(ApiError::BadLink(s.to_string()))
            }
        }
    }
}

/// Куда указывает публичная ссылка.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PublicSource {
    Yandex {
        key: String,
    },
    /// `weblink` Облака Mail.ru (например `1111/AbCdEfGhIj` или с вложенным путём).
    MailRu {
        weblink: String,
    },
    /// Google Диск: ID файла или папки из публичной ссылки
    /// (`drive.google.com/file/d/…`, `/drive/folders/…`, `docs.google.com/…/d/…`).
    GoogleDrive {
        file_id: String,
    },
}

/// Определить провайдера публичной ссылки: Яндекс.Диск, Облако Mail.ru или
/// Google Диск.
///
/// Понимает ссылки `cloud.mail.ru/public/<weblink>` (в т.ч. с percent-encoding
/// и вложенными путями), «голые» weblink вида `Ab12/Xy34/...`, ссылки Google
/// Диска/Документов и все форматы Яндекс.Диска (см. [`extract_public_key`]).
pub fn detect_public_link(input: &str) -> Result<PublicSource, ApiError> {
    let s = input.trim();
    if s.is_empty() {
        return Err(ApiError::BadLink(input.to_string()));
    }
    if let Ok(url) = Url::parse(s) {
        let host = url.host_str().unwrap_or("").to_ascii_lowercase();
        if let Some(id) = google_drive_id(&url, &host) {
            return Ok(PublicSource::GoogleDrive { file_id: id });
        }
        if host == "drive.google.com"
            || host == "docs.google.com"
            || host == "drive.usercontent.google.com"
        {
            return Err(ApiError::BadLink(s.to_string()));
        }
        if host == "cloud.mail.ru" || host == "www.cloud.mail.ru" {
            if let Some(pos) = url.path().find("/public/") {
                let rest = url.path()[pos + "/public/".len()..].trim_matches('/');
                if !rest.is_empty() {
                    return Ok(PublicSource::MailRu {
                        weblink: percent_decode(rest),
                    });
                }
            }
            return Err(ApiError::BadLink(s.to_string()));
        }
    }
    match extract_public_key(s) {
        Ok(key) => Ok(PublicSource::Yandex { key }),
        Err(e) => {
            if looks_like_mailru_weblink(s) {
                Ok(PublicSource::MailRu {
                    weblink: s.to_string(),
                })
            } else {
                Err(e)
            }
        }
    }
}

/// Достать Google ID файла/папки из ссылки Google Диска или Документов.
fn google_drive_id(url: &Url, host: &str) -> Option<String> {
    if host != "drive.google.com"
        && host != "docs.google.com"
        && host != "drive.usercontent.google.com"
    {
        return None;
    }
    let segs: Vec<&str> = url
        .path_segments()
        .map(|p| p.filter(|x| !x.is_empty()).collect())
        .unwrap_or_default();
    // /file/d/<id>/view, /drive/folders/<id>, /drive/u/0/folders/<id>,
    // docs.google.com/document/d/<id>/edit
    for marker in ["folders", "d"] {
        if let Some(pos) = segs.iter().position(|x| *x == marker)
            && let Some(id) = segs.get(pos + 1)
            && is_google_id(id)
        {
            return Some((*id).to_string());
        }
    }
    // /open?id=<id>, /uc?id=<id>, drive.usercontent.google.com/download?id=<id>
    for (k, v) in url.query_pairs() {
        if k == "id" && is_google_id(&v) {
            return Some(v.into_owned());
        }
    }
    None
}

fn is_google_id(s: &str) -> bool {
    (5..=200).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let Ok(hex) = std::str::from_utf8(&b[i + 1..i + 3])
            && let Ok(v) = u8::from_str_radix(hex, 16)
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Голый weblink Mail.ru: `XXXX/YYYY[/...]` (первый сегмент 3–6 alnum).
fn looks_like_mailru_weblink(s: &str) -> bool {
    if s.contains(char::is_whitespace) || s.contains("://") {
        return false;
    }
    let mut parts = s.split('/');
    let (Some(a), Some(b)) = (parts.next(), parts.next()) else {
        return false;
    };
    (3..=6).contains(&a.len()) && a.chars().all(|c| c.is_ascii_alphanumeric()) && !b.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_common_links_to_normalized_url() {
        // Short key alone now 404s on the API; the full public URL is passed as public_key.
        assert_eq!(
            extract_public_key("https://disk.yandex.ru/d/AbC123_xY").unwrap(),
            "https://disk.yandex.ru/d/AbC123_xY"
        );
        assert_eq!(
            extract_public_key("  https://yadi.sk/d/AbC123_xY  ").unwrap(),
            "https://yadi.sk/d/AbC123_xY"
        );
        assert_eq!(
            extract_public_key("https://disk.yandex.com/d/AbC123_xY").unwrap(),
            "https://disk.yandex.com/d/AbC123_xY"
        );
        // query/fragment отбрасываются
        assert_eq!(
            extract_public_key("https://disk.yandex.ru/i/AbC123_xY?utm=1#x").unwrap(),
            "https://disk.yandex.ru/i/AbC123_xY"
        );
    }

    #[test]
    fn accepts_bare_keys() {
        // «Непрозрачный» ключ из ответа API — как есть.
        assert_eq!(extract_public_key("AbC123_xYz9=").unwrap(), "AbC123_xYz9=");
        // Короткий ключ → полная ссылка (иначе API отвечает 404).
        assert_eq!(
            extract_public_key("AbCdEfGhIjKlMn").unwrap(),
            "https://disk.yandex.ru/d/AbCdEfGhIjKlMn"
        );
    }

    #[test]
    fn rejects_garbage() {
        assert!(extract_public_key("").is_err());
        assert!(extract_public_key("https://example.com/d/abc").is_err());
        assert!(extract_public_key("https://disk.yandex.ru/client/disk").is_err());
        assert!(extract_public_key("две ссылки вместе").is_err());
    }

    #[test]
    fn detects_mailru_links() {
        assert_eq!(
            detect_public_link("https://cloud.mail.ru/public/1111/AbCdEfGhIj").unwrap(),
            PublicSource::MailRu {
                weblink: "1111/AbCdEfGhIj".into()
            }
        );
        assert_eq!(
            detect_public_link("https://cloud.mail.ru/public/1111/AbCdEfGhIj/").unwrap(),
            PublicSource::MailRu {
                weblink: "1111/AbCdEfGhIj".into()
            }
        );
        // вложенный путь с кириллицей в percent-encoding
        assert_eq!(
            detect_public_link(
                "https://cloud.mail.ru/public/1111/AbCdEfGhIj/%D0%9F%D0%97_2026.docx?x=1"
            )
            .unwrap(),
            PublicSource::MailRu {
                weblink: "1111/AbCdEfGhIj/ПЗ_2026.docx".into()
            }
        );
        // «голый» weblink
        assert_eq!(
            detect_public_link("1111/AbCdEfGhIj").unwrap(),
            PublicSource::MailRu {
                weblink: "1111/AbCdEfGhIj".into()
            }
        );
    }

    #[test]
    fn detects_yandex_links() {
        assert_eq!(
            detect_public_link("https://disk.yandex.ru/d/AbC123_xY").unwrap(),
            PublicSource::Yandex {
                key: "https://disk.yandex.ru/d/AbC123_xY".into()
            }
        );
        assert_eq!(
            detect_public_link("https://yadi.sk/i/AbC123_xY").unwrap(),
            PublicSource::Yandex {
                key: "https://yadi.sk/i/AbC123_xY".into()
            }
        );
        assert_eq!(
            detect_public_link("AbC123_xYz9=").unwrap(),
            PublicSource::Yandex {
                key: "AbC123_xYz9=".into()
            }
        );
    }

    #[test]
    fn detects_google_drive_links() {
        let id = "1AbCdEfGhIjKlMnOpQrStUvWxYz01234";
        for link in [
            format!("https://drive.google.com/file/d/{id}/view?usp=sharing"),
            format!("https://drive.google.com/drive/folders/{id}?usp=sharing"),
            format!("https://drive.google.com/drive/u/0/folders/{id}"),
            format!("https://drive.google.com/open?id={id}"),
            format!("https://drive.google.com/uc?export=download&id={id}"),
            format!("https://drive.usercontent.google.com/download?id={id}&export=download"),
            format!("https://docs.google.com/document/d/{id}/edit"),
            format!("https://docs.google.com/spreadsheets/d/{id}/edit#gid=0"),
        ] {
            assert_eq!(
                detect_public_link(&link).unwrap(),
                PublicSource::GoogleDrive {
                    file_id: id.to_string()
                },
                "ссылка: {link}"
            );
        }
        assert!(detect_public_link("https://drive.google.com/drive/my-drive").is_err());
        assert!(detect_public_link("https://drive.google.com/file/d/abc/view").is_err());
    }

    #[test]
    fn rejects_unknown_hosts() {
        assert!(detect_public_link("https://example.com/public/abc").is_err());
        assert!(detect_public_link("https://cloud.mail.ru/client/disk").is_err());
        assert!(detect_public_link("").is_err());
    }
}
