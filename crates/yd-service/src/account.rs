//! Хранение секретов (OAuth-токен, Client secret, метаданные токена и
//! API-ключ Google Диска) в системном хранилище учётных данных
//! (диспетчер учётных данных Windows / связка ключей macOS Keychain через
//! `keyring`). Секреты не пишутся в файлы и базу приложения.
//!
//! На macOS все секреты (`token`, `secret`, `meta`, `google_api_key`) хранятся
//! в одной записи Keychain (`yandex-oauth-bundle`) с кэшем в памяти: один
//! запрос к Keychain вместо четырёх и отсутствие повторных системных окон
//! пароля при чтении.

const SERVICE: &str = "diskorust";

/// Метаданные OAuth-токена (кроме самого токена): refresh-токен, время
/// истечения access-токена и время последнего обновления (Unix, секунды).
/// Хранятся в системном хранилище учётных данных; в файлы и state.db не попадают.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct TokenMeta {
    #[serde(default)]
    pub refresh_token: Option<String>,
    #[serde(default)]
    pub expires_at: Option<u64>,
    #[serde(default)]
    pub refreshed_at: Option<u64>,
}

#[cfg(target_os = "macos")]
mod imp {
    use super::{SERVICE, TokenMeta};
    use std::sync::{Mutex, OnceLock};

    const BUNDLE_USER: &str = "yandex-oauth-bundle";

    #[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
    struct Bundle {
        #[serde(default)]
        token: Option<String>,
        #[serde(default)]
        secret: Option<String>,
        #[serde(default)]
        meta: Option<TokenMeta>,
        #[serde(default)]
        google_api_key: Option<String>,
    }

    fn bundle_entry() -> Result<keyring::Entry, keyring::Error> {
        keyring::Entry::new(SERVICE, BUNDLE_USER)
    }

    fn cache() -> &'static Mutex<Option<Bundle>> {
        static CACHE: OnceLock<Mutex<Option<Bundle>>> = OnceLock::new();
        CACHE.get_or_init(|| Mutex::new(None))
    }

    fn read_bundle_locked(guard: &mut Option<Bundle>) -> Bundle {
        if let Some(b) = guard.as_ref() {
            return b.clone();
        }
        let loaded = bundle_entry()
            .ok()
            .and_then(|e| e.get_password().ok())
            .and_then(|raw| serde_json::from_str::<Bundle>(&raw).ok())
            .unwrap_or_default();
        *guard = Some(loaded.clone());
        loaded
    }

    fn write_bundle_locked(guard: &mut Option<Bundle>, b: Bundle) -> Result<(), String> {
        let empty = b.token.is_none()
            && b.secret.is_none()
            && b.meta.is_none()
            && b.google_api_key.is_none();
        if empty {
            if let Ok(e) = bundle_entry() {
                let _ = e.delete_credential();
            }
            *guard = Some(Bundle::default());
            return Ok(());
        }
        let raw = serde_json::to_string(&b).map_err(|e| format!("json: {e}"))?;
        bundle_entry()
            .map_err(|e| format!("keyring: {e}"))?
            .set_password(&raw)
            .map_err(|e| format!("keyring: {e}"))?;
        *guard = Some(b);
        Ok(())
    }

    pub fn load_google_api_key() -> Option<String> {
        let mut g = cache().lock().unwrap_or_else(|e| e.into_inner());
        read_bundle_locked(&mut g)
            .google_api_key
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    }

    pub fn save_google_api_key(key: &str) -> Result<(), String> {
        let mut g = cache().lock().unwrap_or_else(|e| e.into_inner());
        let mut b = read_bundle_locked(&mut g);
        b.google_api_key = Some(key.to_string());
        write_bundle_locked(&mut g, b)
    }

    pub fn delete_google_api_key() {
        let mut g = cache().lock().unwrap_or_else(|e| e.into_inner());
        let mut b = read_bundle_locked(&mut g);
        b.google_api_key = None;
        let _ = write_bundle_locked(&mut g, b);
    }

    pub fn load_secret() -> Option<String> {
        let mut g = cache().lock().unwrap_or_else(|e| e.into_inner());
        read_bundle_locked(&mut g)
            .secret
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    }

    pub fn save_secret(secret: &str) -> Result<(), String> {
        let mut g = cache().lock().unwrap_or_else(|e| e.into_inner());
        let mut b = read_bundle_locked(&mut g);
        b.secret = Some(secret.to_string());
        write_bundle_locked(&mut g, b)
    }

    pub fn delete_secret() {
        let mut g = cache().lock().unwrap_or_else(|e| e.into_inner());
        let mut b = read_bundle_locked(&mut g);
        b.secret = None;
        let _ = write_bundle_locked(&mut g, b);
    }

    pub fn load_token() -> Option<String> {
        let mut g = cache().lock().unwrap_or_else(|e| e.into_inner());
        read_bundle_locked(&mut g)
            .token
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
    }

    pub fn save_token(token: &str) -> Result<(), String> {
        let mut g = cache().lock().unwrap_or_else(|e| e.into_inner());
        let mut b = read_bundle_locked(&mut g);
        b.token = Some(token.to_string());
        write_bundle_locked(&mut g, b)
    }

    pub fn delete_token() {
        let mut g = cache().lock().unwrap_or_else(|e| e.into_inner());
        let mut b = read_bundle_locked(&mut g);
        b.token = None;
        let _ = write_bundle_locked(&mut g, b);
    }

    pub fn load_token_meta() -> Option<TokenMeta> {
        let mut g = cache().lock().unwrap_or_else(|e| e.into_inner());
        let meta = read_bundle_locked(&mut g).meta?;
        if meta.refresh_token.is_none() && meta.expires_at.is_none() && meta.refreshed_at.is_none()
        {
            None
        } else {
            Some(meta)
        }
    }

    pub fn save_token_meta(meta: &TokenMeta) -> Result<(), String> {
        let mut g = cache().lock().unwrap_or_else(|e| e.into_inner());
        let mut b = read_bundle_locked(&mut g);
        b.meta = Some(meta.clone());
        write_bundle_locked(&mut g, b)
    }

    pub fn delete_token_meta() {
        let mut g = cache().lock().unwrap_or_else(|e| e.into_inner());
        let mut b = read_bundle_locked(&mut g);
        b.meta = None;
        let _ = write_bundle_locked(&mut g, b);
    }
}

#[cfg(not(target_os = "macos"))]
mod imp {
    use super::{SERVICE, TokenMeta};

    const USER: &str = "yandex-disk-oauth-token";
    const SECRET_USER: &str = "yandex-oauth-client-secret";
    const META_USER: &str = "yandex-disk-oauth-meta";
    const GOOGLE_API_KEY_USER: &str = "google-drive-api-key";

    fn google_api_key_entry() -> Result<keyring::Entry, keyring::Error> {
        keyring::Entry::new(SERVICE, GOOGLE_API_KEY_USER)
    }

    pub fn load_google_api_key() -> Option<String> {
        let e = google_api_key_entry().ok()?;
        match e.get_password() {
            Ok(s) => {
                let s = s.trim().to_string();
                if s.is_empty() { None } else { Some(s) }
            }
            Err(_) => None,
        }
    }

    pub fn save_google_api_key(key: &str) -> Result<(), String> {
        google_api_key_entry()
            .map_err(|e| format!("keyring: {e}"))?
            .set_password(key)
            .map_err(|e| format!("keyring: {e}"))
    }

    pub fn delete_google_api_key() {
        if let Ok(e) = google_api_key_entry() {
            let _ = e.delete_credential();
        }
    }

    fn secret_entry() -> Result<keyring::Entry, keyring::Error> {
        keyring::Entry::new(SERVICE, SECRET_USER)
    }

    pub fn load_secret() -> Option<String> {
        let e = secret_entry().ok()?;
        match e.get_password() {
            Ok(s) => {
                let s = s.trim().to_string();
                if s.is_empty() { None } else { Some(s) }
            }
            Err(_) => None,
        }
    }

    pub fn save_secret(secret: &str) -> Result<(), String> {
        secret_entry()
            .map_err(|e| format!("keyring: {e}"))?
            .set_password(secret)
            .map_err(|e| format!("keyring: {e}"))
    }

    pub fn delete_secret() {
        if let Ok(e) = secret_entry() {
            let _ = e.delete_credential();
        }
    }

    fn entry() -> Result<keyring::Entry, keyring::Error> {
        keyring::Entry::new(SERVICE, USER)
    }

    pub fn load_token() -> Option<String> {
        let e = entry().ok()?;
        match e.get_password() {
            Ok(t) => {
                let t = t.trim().to_string();
                if t.is_empty() { None } else { Some(t) }
            }
            Err(_) => None,
        }
    }

    pub fn save_token(token: &str) -> Result<(), String> {
        entry()
            .map_err(|e| format!("keyring: {e}"))?
            .set_password(token)
            .map_err(|e| format!("keyring: {e}"))
    }

    pub fn delete_token() {
        if let Ok(e) = entry() {
            let _ = e.delete_credential();
        }
    }

    fn meta_entry() -> Result<keyring::Entry, keyring::Error> {
        keyring::Entry::new(SERVICE, META_USER)
    }

    pub fn load_token_meta() -> Option<TokenMeta> {
        let e = meta_entry().ok()?;
        let raw = e.get_password().ok()?;
        let meta: TokenMeta = serde_json::from_str(&raw).ok()?;
        if meta.refresh_token.is_none() && meta.expires_at.is_none() && meta.refreshed_at.is_none()
        {
            None
        } else {
            Some(meta)
        }
    }

    pub fn save_token_meta(meta: &TokenMeta) -> Result<(), String> {
        let raw = serde_json::to_string(meta).map_err(|e| format!("json: {e}"))?;
        meta_entry()
            .map_err(|e| format!("keyring: {e}"))?
            .set_password(&raw)
            .map_err(|e| format!("keyring: {e}"))
    }

    pub fn delete_token_meta() {
        if let Ok(e) = meta_entry() {
            let _ = e.delete_credential();
        }
    }
}

/// Прочитать сохранённый API-ключ Google Диска (None — не задан или
/// хранилище недоступно).
pub fn load_google_api_key() -> Option<String> {
    imp::load_google_api_key()
}

/// Сохранить API-ключ Google Диска в системное хранилище учётных данных.
pub fn save_google_api_key(key: &str) -> Result<(), String> {
    imp::save_google_api_key(key)
}

/// Удалить API-ключ Google Диска (нет записи — не ошибка).
pub fn delete_google_api_key() {
    imp::delete_google_api_key()
}

/// Прочитать сохранённый Client secret OAuth-приложения (None — не задан
/// или хранилище недоступно).
pub fn load_secret() -> Option<String> {
    imp::load_secret()
}

/// Сохранить Client secret OAuth-приложения в системное хранилище учётных данных.
pub fn save_secret(secret: &str) -> Result<(), String> {
    imp::save_secret(secret)
}

/// Удалить Client secret OAuth-приложения (нет записи — не ошибка).
pub fn delete_secret() {
    imp::delete_secret()
}

/// Прочитать сохранённый токен (None — не сохранён или недоступен).
pub fn load_token() -> Option<String> {
    imp::load_token()
}

/// Сохранить токен в системное хранилище учётных данных.
pub fn save_token(token: &str) -> Result<(), String> {
    imp::save_token(token)
}

/// Удалить сохранённый токен (нет записи — не ошибка).
pub fn delete_token() {
    imp::delete_token()
}

/// Прочитать метаданные токена (None — нет записи/пусто/ошибка хранилища).
pub fn load_token_meta() -> Option<TokenMeta> {
    imp::load_token_meta()
}

/// Сохранить метаданные токена в системное хранилище учётных данных.
pub fn save_token_meta(meta: &TokenMeta) -> Result<(), String> {
    imp::save_token_meta(meta)
}

/// Удалить метаданные токена (нет записи — не ошибка).
pub fn delete_token_meta() {
    imp::delete_token_meta()
}
