//! Хранение OAuth-токена Яндекс.Диска в диспетчере учётных данных Windows
//! (через `keyring`). Токен не пишется в файлы и базу приложения.

const SERVICE: &str = "diskorust";
/// Прежнее имя службы в диспетчере учётных данных — для однократного переноса.
const LEGACY_SERVICE: &str = "yadirust";
const USER: &str = "yandex-disk-oauth-token";

const SECRET_USER: &str = "yandex-oauth-client-secret";

/// Прочитать запись из нового хранилища, а если её нет — из старого и перенести.
fn read_and_migrate(user: &str) -> Option<String> {
    if let Ok(e) = keyring::Entry::new(SERVICE, user)
        && let Ok(v) = e.get_password()
        && !v.trim().is_empty()
    {
        return Some(v);
    }
    let old = keyring::Entry::new(LEGACY_SERVICE, user).ok()?;
    let v = old.get_password().ok()?;
    if v.trim().is_empty() {
        return None;
    }
    if let Ok(new) = keyring::Entry::new(SERVICE, user) {
        let _ = new.set_password(&v);
        let _ = old.delete_credential();
    }
    Some(v)
}

fn delete_both(user: &str) {
    for service in [SERVICE, LEGACY_SERVICE] {
        if let Ok(e) = keyring::Entry::new(service, user) {
            let _ = e.delete_credential();
        }
    }
}

fn secret_entry() -> Result<keyring::Entry, keyring::Error> {
    keyring::Entry::new(SERVICE, SECRET_USER)
}

/// Прочитать сохранённый Client secret OAuth-приложения (None — не задан
/// или хранилище недоступно).
pub fn load_secret() -> Option<String> {
    let s = read_and_migrate(SECRET_USER)?;
    let s = s.trim().to_string();
    if s.is_empty() { None } else { Some(s) }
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
    delete_both(SECRET_USER);
}

fn entry() -> Result<keyring::Entry, keyring::Error> {
    keyring::Entry::new(SERVICE, USER)
}

/// Прочитать сохранённый токен (None — не сохранён или недоступен).
pub fn load_token() -> Option<String> {
    let t = read_and_migrate(USER)?;
    let t = t.trim().to_string();
    if t.is_empty() { None } else { Some(t) }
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
    delete_both(USER);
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
    let raw = read_and_migrate(META_USER)?;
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
    delete_both(META_USER);
}
