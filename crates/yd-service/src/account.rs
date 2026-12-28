//! Хранение OAuth-токена Яндекс.Диска в диспетчере учётных данных Windows
//! (через `keyring`). Токен не пишется в файлы и базу приложения.

const SERVICE: &str = "yadirust";
const USER: &str = "yandex-disk-oauth-token";

const SECRET_USER: &str = "yandex-oauth-client-secret";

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
            if t.is_empty() {
                None
            } else {
                Some(t)
            }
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
