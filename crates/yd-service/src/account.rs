//! Хранение OAuth-токена Яндекс.Диска в диспетчере учётных данных Windows
//! (через `keyring`). Токен не пишется в файлы и базу приложения.

const SERVICE: &str = "diskorust";
const USER: &str = "yandex-disk-oauth-token";
const SECRET_USER: &str = "yandex-oauth-client-secret";
const GOOGLE_API_KEY_USER: &str = "google-drive-api-key";

fn google_api_key_entry() -> Result<keyring::Entry, keyring::Error> {
    keyring::Entry::new(SERVICE, GOOGLE_API_KEY_USER)
}

/// Прочитать сохранённый API-ключ Google Диска (None — не задан или
/// хранилище недоступно).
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

/// Сохранить API-ключ Google Диска в диспетчер учётных данных.
pub fn save_google_api_key(key: &str) -> Result<(), String> {
    google_api_key_entry()
        .map_err(|e| format!("keyring: {e}"))?
        .set_password(key)
        .map_err(|e| format!("keyring: {e}"))
}

/// Удалить API-ключ Google Диска (нет записи — не ошибка).
pub fn delete_google_api_key() {
    if let Ok(e) = google_api_key_entry() {
        let _ = e.delete_credential();
    }
}

fn secret_entry() -> Result<keyring::Entry, keyring::Error> {
    keyring::Entry::new(SERVICE, SECRET_USER)
}

/// Прочитать сохранённый Client secret OAuth-приложения (None — не задан
/// или хранилище недоступно).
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

/// Сохранить Client secret OAuth-приложения в диспетчер учётных данных.
pub fn save_secret(secret: &str) -> Result<(), String> {
    secret_entry()
        .map_err(|e| format!("keyring: {e}"))?
        .set_password(secret)
        .map_err(|e| format!("keyring: {e}"))
}

/// Удалить Client secret OAuth-приложения (нет записи — не ошибка).
pub fn delete_secret() {
    if let Ok(e) = secret_entry() {
        let _ = e.delete_credential();
    }
}

fn entry() -> Result<keyring::Entry, keyring::Error> {
    keyring::Entry::new(SERVICE, USER)
}

/// Прочитать сохранённый токен (None — не сохранён или недоступен).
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

/// Сохранить токен в диспетчер учётных данных.
pub fn save_token(token: &str) -> Result<(), String> {
    entry()
        .map_err(|e| format!("keyring: {e}"))?
        .set_password(token)
        .map_err(|e| format!("keyring: {e}"))
}

/// Удалить сохранённый токен (нет записи — не ошибка).
pub fn delete_token() {
    if let Ok(e) = entry() {
        let _ = e.delete_credential();
    }
}

/// Метаданные OAuth-токена (кроме самого токена): refresh-токен, время
/// истечения access-токена и время последнего обновления (Unix, секунды).
/// Хранятся в диспетчере учётных данных Windows отдельной записью; в файлы и
/// state.db не попадают.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct TokenMeta {
    #[serde(default)]
    pub refresh_token: Option<String>,
    #[serde(default)]
    pub expires_at: Option<u64>,
    #[serde(default)]
    pub refreshed_at: Option<u64>,
}

const META_USER: &str = "yandex-disk-oauth-meta";

fn meta_entry() -> Result<keyring::Entry, keyring::Error> {
    keyring::Entry::new(SERVICE, META_USER)
}

/// Прочитать метаданные токена (None — нет записи/пусто/ошибка хранилища).
pub fn load_token_meta() -> Option<TokenMeta> {
    let e = meta_entry().ok()?;
    let raw = e.get_password().ok()?;
    let meta: TokenMeta = serde_json::from_str(&raw).ok()?;
    if meta.refresh_token.is_none() && meta.expires_at.is_none() && meta.refreshed_at.is_none() {
        None
    } else {
        Some(meta)
    }
}

/// Сохранить метаданные токена в диспетчер учётных данных.
pub fn save_token_meta(meta: &TokenMeta) -> Result<(), String> {
    let raw = serde_json::to_string(meta).map_err(|e| format!("json: {e}"))?;
    meta_entry()
        .map_err(|e| format!("keyring: {e}"))?
        .set_password(&raw)
        .map_err(|e| format!("keyring: {e}"))
}

/// Удалить метаданные токена (нет записи — не ошибка).
pub fn delete_token_meta() {
    if let Ok(e) = meta_entry() {
        let _ = e.delete_credential();
    }
}
