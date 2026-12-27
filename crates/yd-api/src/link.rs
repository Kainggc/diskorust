use crate::error::ApiError;
use url::Url;

/// Достать `public_key` из публичной ссылки Яндекс.Диска.
///
/// Понимает `https://disk.yandex.ru/d/<key>`, `https://yadi.sk/d/<key>`,
/// `https://disk.yandex.com/i/<key>` и т.п., а также «голый» ключ.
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
            if let Some(pos) = segs.iter().position(|x| *x == "d" || *x == "i") {
                if let Some(key) = segs.get(pos + 1) {
                    if !key.is_empty() {
                        return Ok((*key).to_string());
                    }
                }
            }
            Err(ApiError::BadLink(s.to_string()))
        }
        Err(_) => {
            // Не URL: принимаем как готовый ключ (base64-подобная строка).
            if !s.contains('/') && !s.contains(char::is_whitespace) && s.len() >= 6 {
                Ok(s.to_string())
            } else {
                Err(ApiError::BadLink(s.to_string()))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_common_links() {
        assert_eq!(
            extract_public_key("https://disk.yandex.ru/d/AbC123_xY").unwrap(),
            "AbC123_xY"
        );
        assert_eq!(
            extract_public_key("  https://yadi.sk/d/AbC123_xY  ").unwrap(),
            "AbC123_xY"
        );
        assert_eq!(
            extract_public_key("https://disk.yandex.com/d/AbC123_xY").unwrap(),
            "AbC123_xY"
        );
        assert_eq!(
            extract_public_key("https://disk.yandex.ru/i/AbC123_xY?utm=1").unwrap(),
            "AbC123_xY"
        );
    }

    #[test]
    fn accepts_bare_key() {
        assert_eq!(extract_public_key("AbC123_xYz9=").unwrap(), "AbC123_xYz9=");
    }

    #[test]
    fn rejects_garbage() {
        assert!(extract_public_key("").is_err());
        assert!(extract_public_key("https://example.com/d/abc").is_err());
        assert!(extract_public_key("https://disk.yandex.ru/client/disk").is_err());
        assert!(extract_public_key("две ссылки вместе").is_err());
    }
}
