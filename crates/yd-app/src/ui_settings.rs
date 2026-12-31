//! Модальное окно «Настройки» и обработчики его полей: папка по умолчанию,
//! единицы, целостность, обновления, аккаунт (вход по коду / токен).

use crate::Root;
use crate::icon_image;
use crate::prelude::*;
use crate::theme::*;
use crate::util::*;

/// Основной репозиторий проекта.
const GITHUB_PROJECT_URL: &str = "https://github.com/redgitor/diskorust";
/// Форк с портом на macOS.
const GITHUB_MACOS_FORK_URL: &str = "https://github.com/Kainggc/diskorust";

impl Root {
    /// Начать вход по коду (device flow) из «Настроек».
    pub(crate) fn on_device_start(
        &mut self,
        _ev: &ClickEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.device_polling || self.device_start_slot.lock().unwrap().is_some() {
            return;
        }
        let svc = self.svc.clone();
        let slot = self.device_start_slot.clone();
        self.rt.spawn(async move {
            let res = svc.device_start().await.map_err(|e| e.to_string());
            *slot.lock().unwrap() = Some(res);
        });
        self.device_state = Some(DeviceState {
            state: "pending".into(),
            user_code: None,
            verification_url: None,
            message: Some("Запрос кода у Яндекса…".into()),
        });
        self.device_polling = true;
        self.device_last_poll = None;
        cx.notify();
    }

    pub(crate) fn on_save_token(
        &mut self,
        _: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let token = self.token_input.read(cx).value().trim().to_string();
        if token.is_empty() {
            self.push_log("Вставьте OAuth-токен Яндекс.Диска.");
            cx.notify();
            return;
        }
        let svc = self.svc.clone();
        let pending = self.pending_msg.clone();
        let account_slot = self.account_slot.clone();
        self.rt.spawn(async move {
            match svc.set_token(&token).await {
                Ok(info) => {
                    pending
                        .lock()
                        .unwrap()
                        .push(format!("Аккаунт подключён: {}", account_login(&info)));
                    *account_slot.lock().unwrap() = Some(Ok(Some(info)));
                }
                Err(e) => {
                    pending
                        .lock()
                        .unwrap()
                        .push(format!("Токен не принят: {e}"));
                }
            }
        });
        self.token_input
            .update(cx, |st, cx| st.set_value("", window, cx));
        cx.notify();
    }

    /// Сохранить ClientID и Client secret приложения OAuth (вход по коду).
    pub(crate) fn on_save_oauth_app(
        &mut self,
        _ev: &ClickEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = self.oauth_id_input.read(cx).value().trim().to_string();
        let secret = self.oauth_secret_input.read(cx).value().trim().to_string();
        let svc = self.svc.clone();
        let pending = self.pending_msg.clone();
        self.rt.spawn(async move {
            let res = svc.update_settings(&SettingsPatch {
                oauth_client_id: Some(id.clone()),
                oauth_client_secret: Some(secret.clone()),
                ..Default::default()
            });
            let m = match res {
                Ok(_) if id.is_empty() => "Данные OAuth-приложения очищены.".to_string(),
                Ok(_) => "Данные OAuth-приложения сохранены.".to_string(),
                Err(e) => format!("Ошибка: не удалось сохранить данные приложения: {e}"),
            };
            pending.lock().unwrap().push(m);
        });
        cx.notify();
    }

    /// Сохранить API-ключ Google Диска (в диспетчер учётных данных Windows).
    pub(crate) fn on_save_google_key(
        &mut self,
        _ev: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = self.google_key_input.read(cx).value().trim().to_string();
        if key.is_empty() {
            self.push_log("Вставьте API-ключ Google Диска.");
            cx.notify();
            return;
        }
        if key.chars().any(char::is_whitespace) {
            self.push_log("Ошибка: API-ключ Google не должен содержать пробелы.");
            cx.notify();
            return;
        }
        let svc = self.svc.clone();
        let pending = self.pending_msg.clone();
        self.rt.spawn(async move {
            let res = svc.update_settings(&SettingsPatch {
                google_api_key: Some(key),
                ..Default::default()
            });
            let m = match res {
                Ok(_) => "Google API-ключ сохранён.".to_string(),
                Err(e) => format!("Ошибка: не удалось сохранить API-ключ Google: {e}"),
            };
            pending.lock().unwrap().push(m);
        });
        self.google_key_input
            .update(cx, |st, cx| st.set_value("", window, cx));
        cx.notify();
    }

    /// Удалить сохранённый API-ключ Google Диска.
    pub(crate) fn on_clear_google_key(
        &mut self,
        _ev: &ClickEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let svc = self.svc.clone();
        let pending = self.pending_msg.clone();
        self.rt.spawn(async move {
            let res = svc.update_settings(&SettingsPatch {
                google_api_key: Some(String::new()),
                ..Default::default()
            });
            let m = match res {
                Ok(_) => "Google API-ключ удалён.".to_string(),
                Err(e) => format!("Ошибка: не удалось удалить API-ключ Google: {e}"),
            };
            pending.lock().unwrap().push(m);
        });
        cx.notify();
    }

    pub(crate) fn on_logout(
        &mut self,
        _: &ClickEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.svc.logout();
        self.account_connected = false;
        self.account_info = None;
        self.account_err = None;
        self.account_token_present = false;
        let msg = if cfg!(target_os = "macos") {
            "Аккаунт отключён, токен удалён из связки ключей macOS."
        } else {
            "Аккаунт отключён, токен удалён из Windows."
        };
        self.push_log(msg);
        cx.notify();
    }

    /// Переключить общую настройку «проверять хэши при скачивании».
    pub(crate) fn on_toggle_verify(&mut self, checked: bool, cx: &mut Context<Self>) {
        self.verify_setting = checked;
        let svc = self.svc.clone();
        let pending = self.pending_msg.clone();
        self.rt.spawn(async move {
            let res = svc.update_settings(&SettingsPatch {
                verify_after_download: Some(checked),
                ..Default::default()
            });
            let m = match res {
                Ok(_) => format!(
                    "Проверка хэшей при скачивании {}.",
                    if checked {
                        "включена"
                    } else {
                        "выключена"
                    }
                ),
                Err(e) => format!("Ошибка: {e}"),
            };
            pending.lock().unwrap().push(m);
        });
        cx.notify();
    }

    /// Переключить звук при успешном завершении задачи.
    pub(crate) fn on_toggle_notify_sound_complete(
        &mut self,
        checked: bool,
        cx: &mut Context<Self>,
    ) {
        self.notify_sound_complete_setting = checked;
        let svc = self.svc.clone();
        let pending = self.pending_msg.clone();
        self.rt.spawn(async move {
            let res = svc.update_settings(&SettingsPatch {
                notify_sound_complete: Some(checked),
                ..Default::default()
            });
            let m = match res {
                Ok(_) => format!(
                    "Звук при завершении задачи {}.",
                    if checked {
                        "включён"
                    } else {
                        "выключен"
                    }
                ),
                Err(e) => format!("Ошибка: {e}"),
            };
            pending.lock().unwrap().push(m);
        });
        cx.notify();
    }

    /// Переключить звук при ошибке задачи.
    pub(crate) fn on_toggle_notify_sound_error(&mut self, checked: bool, cx: &mut Context<Self>) {
        self.notify_sound_error_setting = checked;
        let svc = self.svc.clone();
        let pending = self.pending_msg.clone();
        self.rt.spawn(async move {
            let res = svc.update_settings(&SettingsPatch {
                notify_sound_error: Some(checked),
                ..Default::default()
            });
            let m = match res {
                Ok(_) => format!(
                    "Звук при ошибке {}.",
                    if checked {
                        "включён"
                    } else {
                        "выключен"
                    }
                ),
                Err(e) => format!("Ошибка: {e}"),
            };
            pending.lock().unwrap().push(m);
        });
        cx.notify();
    }

    /// Выбрать свой WAV-файл звука уведомлений (`error` — для ошибки).
    pub(crate) fn on_set_notify_sound_file(
        &mut self,
        error: bool,
        path: PathBuf,
        cx: &mut Context<Self>,
    ) {
        if error {
            self.notify_sound_file_error_setting = Some(path.clone());
        } else {
            self.notify_sound_file_complete_setting = Some(path.clone());
        }
        let svc = self.svc.clone();
        let pending = self.pending_msg.clone();
        let shown = path.display().to_string();
        self.rt.spawn(async move {
            let patch = if error {
                SettingsPatch {
                    notify_sound_file_error: Some(path.clone()),
                    ..Default::default()
                }
            } else {
                SettingsPatch {
                    notify_sound_file_complete: Some(path.clone()),
                    ..Default::default()
                }
            };
            let res = svc.update_settings(&patch);
            let m = match res {
                Ok(_) => format!(
                    "Звук при {}: {shown}",
                    if error {
                        "ошибке"
                    } else {
                        "завершении"
                    }
                ),
                Err(e) => format!("Ошибка: {e}"),
            };
            pending.lock().unwrap().push(m);
        });
        cx.notify();
    }

    /// Вернуть системный звук уведомлений (очистить свой WAV).
    pub(crate) fn on_clear_notify_sound_file(&mut self, error: bool, cx: &mut Context<Self>) {
        if error {
            self.notify_sound_file_error_setting = None;
        } else {
            self.notify_sound_file_complete_setting = None;
        }
        let svc = self.svc.clone();
        let pending = self.pending_msg.clone();
        self.rt.spawn(async move {
            let patch = if error {
                SettingsPatch {
                    notify_sound_file_error: Some(PathBuf::new()),
                    ..Default::default()
                }
            } else {
                SettingsPatch {
                    notify_sound_file_complete: Some(PathBuf::new()),
                    ..Default::default()
                }
            };
            let res = svc.update_settings(&patch);
            let m = match res {
                Ok(_) => format!(
                    "Звук при {}: системный.",
                    if error {
                        "ошибке"
                    } else {
                        "завершении"
                    }
                ),
                Err(e) => format!("Ошибка: {e}"),
            };
            pending.lock().unwrap().push(m);
        });
        cx.notify();
    }

    /// Проиграть звук уведомлений для проверки (`error` — звук ошибки).
    pub(crate) fn on_preview_notify_sound(&mut self, error: bool, cx: &mut Context<Self>) {
        let custom = if error {
            self.notify_sound_file_error_setting.as_deref()
        } else {
            self.notify_sound_file_complete_setting.as_deref()
        };
        crate::sound::play_notification(error, custom);
        self.push_log(if error {
            "Проверка звука ошибки."
        } else {
            "Проверка звука завершения."
        });
        cx.notify();
    }

    /// Переключить настройку «перезаписывать существующие файлы при выгрузке».
    pub(crate) fn on_toggle_overwrite_uploads(&mut self, checked: bool, cx: &mut Context<Self>) {
        self.overwrite_uploads_setting = checked;
        let svc = self.svc.clone();
        let pending = self.pending_msg.clone();
        self.rt.spawn(async move {
            let res = svc.update_settings(&SettingsPatch {
                overwrite_uploads: Some(checked),
                ..Default::default()
            });
            let m = match res {
                Ok(_) => format!(
                    "Перезапись при выгрузке по умолчанию {}.",
                    if checked {
                        "включена"
                    } else {
                        "выключена"
                    }
                ),
                Err(e) => format!("Ошибка: {e}"),
            };
            pending.lock().unwrap().push(m);
        });
        cx.notify();
    }

    /// Переключить режим конфиденциальности для скриншотов.
    pub(crate) fn on_toggle_privacy_mode(&mut self, checked: bool, cx: &mut Context<Self>) {
        self.privacy_mode = checked;
        let svc = self.svc.clone();
        let pending = self.pending_msg.clone();
        self.rt.spawn(async move {
            let res = svc.update_settings(&SettingsPatch {
                privacy_mode: Some(checked),
                ..Default::default()
            });
            let m = match res {
                Ok(_) => format!(
                    "Режим конфиденциальности {}.",
                    if checked {
                        "включён"
                    } else {
                        "выключен"
                    }
                ),
                Err(e) => format!("Ошибка: {e}"),
            };
            pending.lock().unwrap().push(m);
        });
        cx.notify();
    }

    /// Показывать/скрывать зону drag-n-drop в левой панели.
    pub(crate) fn on_toggle_show_drop_zone(&mut self, checked: bool, cx: &mut Context<Self>) {
        self.show_drop_zone = checked;
        let svc = self.svc.clone();
        let pending = self.pending_msg.clone();
        self.rt.spawn(async move {
            let res = svc.update_settings(&SettingsPatch {
                show_drop_zone: Some(checked),
                ..Default::default()
            });
            let m = match res {
                Ok(_) => format!(
                    "Зона drag-n-drop {}.",
                    if checked {
                        "включена"
                    } else {
                        "выключена"
                    }
                ),
                Err(e) => format!("Ошибка: {e}"),
            };
            pending.lock().unwrap().push(m);
        });
        cx.notify();
    }

    /// Переключить гео проверки подключения через сторонний ipwho.is.
    pub(crate) fn on_toggle_netcheck_geo(&mut self, checked: bool, cx: &mut Context<Self>) {
        self.netcheck_geo_setting = checked;
        let svc = self.svc.clone();
        let pending = self.pending_msg.clone();
        let conn_slot = self.conn.clone();
        self.rt.spawn(async move {
            let res = svc.update_settings(&SettingsPatch {
                netcheck_external_geo: Some(checked),
                ..Default::default()
            });
            let m = match res {
                Ok(_) => format!(
                    "Гео проверки подключения через ipwho.is {}.",
                    if checked {
                        "включено (IP отправляется стороннему сервису)"
                    } else {
                        "выключено"
                    }
                ),
                Err(e) => format!("Ошибка: {e}"),
            };
            pending.lock().unwrap().push(m);
            let r = svc.connection_info().await.map_err(|e| e.to_string());
            *conn_slot.lock().unwrap() = Some(r);
        });
        cx.notify();
    }

    /// Переключить настройку «проверять обновления при запуске».
    pub(crate) fn on_toggle_updates(&mut self, checked: bool, cx: &mut Context<Self>) {
        self.updates_on_start = checked;
        let svc = self.svc.clone();
        let pending = self.pending_msg.clone();
        self.rt.spawn(async move {
            let res = svc.update_settings(&SettingsPatch {
                check_updates_on_start: Some(checked),
                ..Default::default()
            });
            let m = match res {
                Ok(_) => format!(
                    "Проверка обновлений при запуске {}.",
                    if checked {
                        "включена"
                    } else {
                        "выключена"
                    }
                ),
                Err(e) => format!("Ошибка: {e}"),
            };
            pending.lock().unwrap().push(m);
        });
        cx.notify();
    }

    /// Переключить доступ к MCP-серверу (по умолчанию выключен).
    pub(crate) fn on_toggle_mcp_enabled(&mut self, checked: bool, cx: &mut Context<Self>) {
        self.mcp_enabled_setting = checked;
        let svc = self.svc.clone();
        let pending = self.pending_msg.clone();
        self.rt.spawn(async move {
            let res = svc.update_settings(&SettingsPatch {
                mcp_enabled: Some(checked),
                ..Default::default()
            });
            let m = match res {
                Ok(_) => format!(
                    "MCP-сервер {}.",
                    if checked {
                        "включён (изменения применяются сразу)"
                    } else {
                        "выключен"
                    }
                ),
                Err(e) => format!("Ошибка: {e}"),
            };
            pending.lock().unwrap().push(m);
        });
        cx.notify();
    }

    /// Переключить «Разрешать все папки» для MCP.
    pub(crate) fn on_toggle_mcp_allow_all_paths(&mut self, checked: bool, cx: &mut Context<Self>) {
        self.mcp_allow_all_paths_setting = checked;
        let svc = self.svc.clone();
        let pending = self.pending_msg.clone();
        self.rt.spawn(async move {
            let res = svc.update_settings(&SettingsPatch {
                mcp_allow_all_paths: Some(checked),
                ..Default::default()
            });
            let m = match res {
                Ok(_) => format!(
                    "MCP: любые локальные папки {}.",
                    if checked {
                        "разрешены"
                    } else {
                        "запрещены"
                    }
                ),
                Err(e) => format!("Ошибка: {e}"),
            };
            pending.lock().unwrap().push(m);
        });
        cx.notify();
    }

    /// Переключить режим записи MCP (--allow-write).
    pub(crate) fn on_toggle_mcp_write(&mut self, checked: bool, cx: &mut Context<Self>) {
        self.mcp_allow_write_setting = checked;
        let svc = self.svc.clone();
        let pending = self.pending_msg.clone();
        self.rt.spawn(async move {
            let res = svc.update_settings(&SettingsPatch {
                mcp_allow_write: Some(checked),
                ..Default::default()
            });
            let m = match res {
                Ok(_) => format!(
                    "Режим записи MCP {}.",
                    if checked {
                        "включён (20 инструментов)"
                    } else {
                        "выключен (только чтение, 8 инструментов)"
                    }
                ),
                Err(e) => format!("Ошибка: {e}"),
            };
            pending.lock().unwrap().push(m);
        });
        cx.notify();
    }

    /// Добавить разрешённую папку MCP из поля ввода.
    pub(crate) fn on_add_mcp_path(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self.mcp_path_input.read(cx).value().trim().to_string();
        let example_dir = if cfg!(windows) {
            "D:\\Render"
        } else {
            "/Users/you/Render"
        };
        if raw.is_empty() {
            self.push_log(format!(
                "Папка MCP: впишите полный путь, например {example_dir}."
            ));
            cx.notify();
            return;
        }
        let p = PathBuf::from(&raw);
        if !p.is_absolute() {
            self.push_log(format!(
                "Папка MCP: нужен абсолютный путь (например {example_dir})."
            ));
            cx.notify();
            return;
        }
        if p.components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            self.push_log("Папка MCP: путь не должен содержать «..».");
            cx.notify();
            return;
        }
        let key = p.to_string_lossy().to_lowercase();
        if self
            .mcp_allowed_paths_setting
            .iter()
            .any(|q| q.to_string_lossy().to_lowercase() == key)
        {
            self.push_log("Папка MCP уже добавлена.");
            cx.notify();
            return;
        }
        self.mcp_allowed_paths_setting.push(p);
        let list = self.mcp_allowed_paths_setting.clone();
        let svc = self.svc.clone();
        let pending = self.pending_msg.clone();
        self.rt.spawn(async move {
            let res = svc.update_settings(&SettingsPatch {
                mcp_allowed_paths: Some(list.clone()),
                ..Default::default()
            });
            let m = match res {
                Ok(_) => format!(
                    "Разрешённая папка MCP добавлена: {}",
                    list.last()
                        .map(|p| p.display().to_string())
                        .unwrap_or_default()
                ),
                Err(e) => format!("Ошибка: не удалось сохранить папку MCP: {e}"),
            };
            pending.lock().unwrap().push(m);
        });
        self.mcp_path_input
            .update(cx, |st, cx| st.set_value("", window, cx));
        cx.notify();
    }

    /// Убрать разрешённую папку MCP по индексу.
    pub(crate) fn on_remove_mcp_path(&mut self, index: usize, cx: &mut Context<Self>) {
        if index >= self.mcp_allowed_paths_setting.len() {
            return;
        }
        let removed = self.mcp_allowed_paths_setting.remove(index);
        let list = self.mcp_allowed_paths_setting.clone();
        let svc = self.svc.clone();
        let pending = self.pending_msg.clone();
        self.rt.spawn(async move {
            let res = svc.update_settings(&SettingsPatch {
                mcp_allowed_paths: Some(list),
                ..Default::default()
            });
            let m = match res {
                Ok(_) => format!("Разрешённая папка MCP убрана: {}", removed.display()),
                Err(e) => format!("Ошибка: не удалось убрать папку MCP: {e}"),
            };
            pending.lock().unwrap().push(m);
        });
        cx.notify();
    }

    /// Запустить фоновую проверку обновлений на GitHub Releases.
    pub(crate) fn spawn_update_check(&mut self) {
        if self.update_checking {
            return;
        }
        self.update_checking = true;
        let svc = self.svc.clone();
        let slot = self.update_slot.clone();
        self.rt.spawn(async move {
            let res = svc.check_updates().await.map_err(|e| e.to_string());
            *slot.lock().unwrap() = Some(res);
        });
    }

    /// Короткая строка-итог проверки обновлений для «Настроек».
    pub(crate) fn update_summary(&self) -> String {
        match &self.update_result {
            None if self.update_checking => "Проверяю…".to_string(),
            None => String::new(),
            Some(Ok(u)) if u.has_update => {
                format!("Доступна новая версия {} (у вас {}).", u.latest, u.current)
            }
            Some(Ok(u)) => format!("У вас последняя версия ({}).", u.current),
            Some(Err(e)) => format!("Не удалось проверить: {e}"),
        }
    }

    pub(crate) fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings_open = true;
        self.settings_tab = SettingsTab::General;
        let path = self.default_dir.display().to_string();
        self.settings_dir_input
            .update(cx, |st, cx| st.set_value(path, window, cx));
        cx.notify();
    }

    /// Начать перетаскивание окна «Настройки» за заголовок.
    pub(crate) fn start_settings_drag(&mut self, ev: &MouseDownEvent, cx: &mut Context<Self>) {
        self.settings_drag = Some((
            f32::from(ev.position.x),
            f32::from(ev.position.y),
            self.settings_offset_x,
            self.settings_offset_y,
        ));
        self.settings_dragged = false;
        cx.notify();
    }

    pub(crate) fn close_settings(&mut self, cx: &mut Context<Self>) {
        self.settings_open = false;
        cx.notify();
    }

    /// Применить общий лимит скорости из поля настроек (кнопка и Enter).
    pub(crate) fn apply_speed_limit(&mut self, cx: &mut Context<Self>) {
        let raw = self.speed_input.read(cx).value().trim().replace(',', ".");
        let mbps = match raw.parse::<f64>() {
            Ok(v) if v.is_finite() && (0.0..=10_000.0).contains(&v) => v,
            _ => {
                self.push_log(
                    "Лимит скорости: впишите число Мбит/с от 0 до 10 000 (0 — без ограничения).",
                );
                cx.notify();
                return;
            }
        };
        let n = (mbps * 1000.0).round() as u32;
        self.speed_limit_setting = n;
        let svc = self.svc.clone();
        let pending = self.pending_msg.clone();
        self.rt.spawn(async move {
            let res = svc.update_settings(&SettingsPatch {
                speed_limit_kbps: Some(n),
                ..Default::default()
            });
            let m = match res {
                Ok(_) => format!(
                    "Лимит скорости: {} (общий для всех передач).",
                    yd_core::settings::speed_limit_label(n)
                ),
                Err(e) => format!("Ошибка: {e}"),
            };
            pending.lock().unwrap().push(m);
        });
        cx.notify();
    }

    /// Применить число одновременных загрузок из поля настроек (кнопка и Enter).
    pub(crate) fn apply_concurrency(&mut self, cx: &mut Context<Self>) {
        let raw = self.conc_input.read(cx).value().trim().to_string();
        let n = match raw.parse::<usize>() {
            Ok(n) => n,
            Err(_) => {
                self.push_log("Одновременных загрузок: впишите целое число от 1 до 128.");
                cx.notify();
                return;
            }
        };
        if n == 0 || n > 128 {
            self.push_log("Одновременных загрузок: допустимо от 1 до 128.");
            cx.notify();
            return;
        }
        self.concurrency_setting = n;
        let svc = self.svc.clone();
        let pending = self.pending_msg.clone();
        self.rt.spawn(async move {
            let res = svc.update_settings(&SettingsPatch {
                concurrency: Some(n),
                ..Default::default()
            });
            let m = match res {
                Ok(r) => format!(
                    "Одновременных загрузок: {} (общий лимит для всех задач, действует сразу).",
                    r.settings.concurrency
                ),
                Err(e) => format!("Ошибка: {e}"),
            };
            pending.lock().unwrap().push(m);
        });
        cx.notify();
    }

    /// Применить максимум одновременно активных задач (1–8).
    pub(crate) fn apply_max_active_tasks(&mut self, cx: &mut Context<Self>) {
        let raw = self.max_tasks_input.read(cx).value().trim().to_string();
        let n = match raw.parse::<usize>() {
            Ok(n) => n,
            Err(_) => {
                self.push_log("Одновременно активных задач: впишите целое число от 1 до 8.");
                cx.notify();
                return;
            }
        };
        if !(1..=yd_core::settings::MAX_ACTIVE_TASKS_LIMIT).contains(&n) {
            self.push_log("Одновременно активных задач: допустимо от 1 до 8.");
            cx.notify();
            return;
        }
        self.max_tasks_setting = n;
        let svc = self.svc.clone();
        let pending = self.pending_msg.clone();
        self.rt.spawn(async move {
            let res = svc.update_settings(&SettingsPatch {
                max_active_tasks: Some(n),
                ..Default::default()
            });
            let m = match res {
                Ok(r) => format!(
                    "Одновременно активных задач: {} (действует сразу).",
                    r.settings.max_active_tasks
                ),
                Err(e) => format!("Ошибка: {e}"),
            };
            pending.lock().unwrap().push(m);
        });
        cx.notify();
    }

    pub(crate) fn on_save_default_dir(
        &mut self,
        _: &ClickEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let dest = self.settings_dir_input.read(cx).value().trim().to_string();
        if dest.is_empty() {
            self.push_log("Впишите путь к папке скачивания по умолчанию.");
            cx.notify();
            return;
        }
        let path = PathBuf::from(dest);
        let svc = self.svc.clone();
        let pending = self.pending_msg.clone();
        self.rt.spawn(async move {
            let res = svc.update_settings(&SettingsPatch {
                default_dest_dir: Some(path),
                ..Default::default()
            });
            let m = match res {
                Ok(r) => format!(
                    "Папка по умолчанию теперь: {}",
                    r.default_dest_dir.display()
                ),
                Err(e) => format!("Ошибка: {e}"),
            };
            pending.lock().unwrap().push(m);
        });
        cx.notify();
    }

    pub(crate) fn on_set_total_format(&mut self, fmt: ByteFormat, cx: &mut Context<Self>) {
        self.total_fmt = fmt;
        self.save_format(Some(fmt), None, cx);
    }

    pub(crate) fn on_set_files_format(&mut self, fmt: ByteFormat, cx: &mut Context<Self>) {
        self.files_fmt = fmt;
        self.save_format(None, Some(fmt), cx);
    }

    pub(crate) fn save_format(
        &self,
        total: Option<ByteFormat>,
        files: Option<ByteFormat>,
        cx: &mut Context<Self>,
    ) {
        let svc = self.svc.clone();
        let pending = self.pending_msg.clone();
        self.rt.spawn(async move {
            let res = svc.update_settings(&SettingsPatch {
                total_format: total,
                files_format: files,
                ..Default::default()
            });
            let m = match res {
                Ok(_) => "Единицы сохранены.".to_string(),
                Err(e) => format!("Ошибка: {e}"),
            };
            pending.lock().unwrap().push(m);
        });
        cx.notify();
    }

    pub(crate) fn render_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        match self.settings_tab {
            SettingsTab::Mcp => return self.render_settings_mcp(cx),
            SettingsTab::Appearance => return self.render_settings_appearance(cx),
            SettingsTab::Account => return self.render_settings_account(cx),
            SettingsTab::About => return self.render_settings_about(cx),
            SettingsTab::General => {}
        }
        let theme = active_theme();
        let dark = theme.is_dark();
        let pal = palette(theme);
        let panel_bg = if dark { pal.card } else { pal.detail };
        // Наведение на строку переключателя проверки хэшей — показываем подсказку.
        let hover_entity = cx.entity();
        let verify_hover_in = move |hovered: &bool, _w: &mut Window, cx_app: &mut App| {
            let hovered = *hovered;
            hover_entity.update(cx_app, |this, cx| {
                if this.verify_hover != hovered {
                    this.verify_hover = hovered;
                    cx.notify();
                }
            });
        };
        // Наведение на строку «Одновременных загрузок» — подсказка, когда сколько ставить.
        let conc_entity = cx.entity();
        let conc_hover_in = move |hovered: &bool, _w: &mut Window, cx_app: &mut App| {
            let hovered = *hovered;
            conc_entity.update(cx_app, |this, cx| {
                if this.conc_hover != hovered {
                    this.conc_hover = hovered;
                    cx.notify();
                }
            });
        };
        div()
            .id("settings-backdrop")
            .absolute()
            .top_0()
            .left_0()
            .w_full()
            .h_full()
            .bg(hsla(0., 0., 0., 0.45))
            .flex()
            .items_start()
            .justify_center()
            .on_mouse_move(cx.listener(
                |this, ev: &MouseMoveEvent, window, cx| {
                    if ev.pressed_button == Some(MouseButton::Left) {
                        if let Some((sx, sy, bx, by)) = this.settings_drag {
                            let dx = f32::from(ev.position.x) - sx;
                            let dy = f32::from(ev.position.y) - sy;
                            if dx.abs() + dy.abs() > 2.0 {
                                this.settings_dragged = true;
                            }
                            let vp = window.viewport_size();
                            let max_x = ((f32::from(vp.width) - 560.0) / 2.0 - 8.0).max(0.0);
                            let max_y = (f32::from(vp.height) - 160.0).max(48.0);
                            this.settings_offset_x = (bx + dx).clamp(-max_x, max_x);
                            this.settings_offset_y = (by + dy).clamp(8.0, max_y);
                            cx.notify();
                        }
                    } else if this.settings_drag.is_some() {
                        this.settings_drag = None;
                    }
                },
            ))
            .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                if this.settings_dragged {
                    this.settings_dragged = false;
                } else {
                    this.close_settings(cx);
                }
            }))
            .child(
                div()
                    .id("settings-panel")
                    .mt(px(self.settings_offset_y))
                    .ml(px(self.settings_offset_x))
                    .on_click(cx.listener(|_, _: &ClickEvent, _w, cx| cx.stop_propagation()))
                    .w(px(560.))
                    .max_w(relative(0.9))
                    .bg(panel_bg)
                    .text_color(pal.text)
                    .rounded(px(12.))
                    .border_1()
                    .border_color(pal.border)
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, ev: &MouseDownEvent, _w, cx| {
                                            this.start_settings_drag(ev, cx);
                                            cx.stop_propagation();
                                        }),
                                    )
                                    .child(
                                        div()
                                            .text_lg()
                                            .font_weight(FontWeight::BOLD)
                                            .child("Настройки"),
                                    ),
                            )
                            .child(
                                Button::new("settings-close")
                                    .ghost()
                                    .label("Закрыть")
                                    .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                        this.close_settings(cx)
                                    })),
                            ),
                    )
                    .child(self.render_settings_tabs(SettingsTab::General, cx))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(pal.muted)
                                    .child("Одновременные загрузки"),
                            )
                            .child(
                                div()
                                    .relative()
                                    .child(
                                        div()
                                            .id("conc-row")
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .gap_2()
                                            .on_hover(conc_hover_in)
                                            .child(
                                                div()
                                                    .id("conc-wrap")
                                                    .w(px(96.))
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        cx.listener(|_, _: &MouseDownEvent, _w, cx| {
                                                            cx.stop_propagation()
                                                        }),
                                                    )
                                                    .child(Input::new(&self.conc_input)),
                                            )
                                            .child(
                                                Button::new("settings-save-concurrency")
                                                    .label("Сохранить")
                                                    .on_click(cx.listener(
                                                        |this, _: &ClickEvent, _w, cx| {
                                                            this.apply_concurrency(cx)
                                                        },
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(pal.muted)
                                                    .child(format!(
                                                        "сейчас: {} (допустимо 1–128)",
                                                        self.concurrency_setting
                                                    )),
                                            ),
                                    )
                                    .child(if self.conc_hover {
                                        div()
                                            .absolute()
                                            .left(px(0.))
                                            .bottom(px(36.))
                                            .w(px(560.))
                                            .max_w(relative(0.95))
                                            .bg(pal.button_bg)
                                            .border_1()
                                            .border_color(pal.border)
                                            .rounded(px(8.))
                                            .px_3()
                                            .py_2()
                                            .text_xs()
                                            .text_color(pal.text)
                                            .whitespace_normal()
                                            .child("Один поток — отдельное соединение на файл. 16 (по умолчанию) — общий лимит одновременных передач файлов по всем задачам: оптимально для быстрого интернета и SSD/NVMe, после ~16 прироста почти нет — упираешься в сервер и лимиты соединений. 4–8 — если качаете на HDD (16 параллельных записей замедляют диск) или ловите таймауты/ответы 429. Больше 16 смысла нет. Одновременно работают не больше настроенного числа активных задач (по умолчанию 2), остальные ждут в очереди; две задачи в одну папку не мешают друг другу. Изменение действует сразу на все задачи: новые передачи берут новый лимит, идущие не прерываются.")
                                            .into_any_element()
                                    } else {
                                        div().into_any_element()
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(pal.muted)
                                    .child("Одновременно активных задач"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .id("max-tasks-wrap")
                                            .w(px(96.))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(|_, _: &MouseDownEvent, _w, cx| {
                                                    cx.stop_propagation()
                                                }),
                                            )
                                            .child(Input::new(&self.max_tasks_input)),
                                    )
                                    .child(
                                        Button::new("settings-save-max-active")
                                            .label("Сохранить")
                                            .on_click(cx.listener(
                                                |this, _: &ClickEvent, _w, cx| {
                                                    this.apply_max_active_tasks(cx)
                                                },
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(pal.muted)
                                            .child(format!(
                                                "сейчас: {} (допустимо 1–8)",
                                                self.max_tasks_setting
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(pal.muted)
                                    .whitespace_normal()
                                    .child("Остальные задачи ждут в очереди. 1 — для HDD/слабого интернета, 2 — по умолчанию, 3–4 — для быстрого SSD."),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(pal.muted)
                                    .child("Ограничение скорости, Мбит/с"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .w(px(96.))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(|_, _: &MouseDownEvent, _w, cx| {
                                                    cx.stop_propagation()
                                                }),
                                            )
                                            .child(Input::new(&self.speed_input)),
                                    )
                                    .child(
                                        Button::new("settings-save-speed")
                                            .label("Сохранить")
                                            .on_click(cx.listener(
                                                |this, _: &ClickEvent, _w, cx| {
                                                    this.apply_speed_limit(cx)
                                                },
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(pal.muted)
                                            .child(format!(
                                                "сейчас: {}",
                                                yd_core::settings::speed_limit_label(
                                                    self.speed_limit_setting
                                                )
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(pal.muted)
                                    .whitespace_normal()
                                    .child("Общий лимит на скачивание и выгрузку, Мбит/с (0 — без ограничения, можно дробное: 2.5). Действует сразу на все передачи."),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(pal.muted)
                                    .child("Целостность файлов"),
                            )
                            .child(
                                div()
                                    .relative()
                                    .child(
                                        div()
                                            .id("verify-row")
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .gap_2()
                                            .on_hover(verify_hover_in)
                                            .child(
                                                Checkbox::new("settings-verify")
                                                    .checked(self.verify_setting)
                                                    .label("Проверять хэши при скачивании (SHA-256 / MD5)")
                                                    .on_click(cx.listener(
                                                        |this, checked: &bool, _w, cx| {
                                                            this.on_toggle_verify(*checked, cx)
                                                        },
                                                    )),
                                            ),
                                    )
                                    .child(if self.verify_hover {
                                        div()
                                            .absolute()
                                            .left(px(0.))
                                            .bottom(px(30.))
                                            .w(px(452.))
                                            .max_w(relative(0.95))
                                            .bg(pal.button_bg)
                                            .border_1()
                                            .border_color(pal.border)
                                            .rounded(px(8.))
                                            .px_3()
                                            .py_2()
                                            .text_xs()
                                            .text_color(pal.text)
                                            .whitespace_normal()
                                            .child("Обычно проверка не мешает: хэш считается на лету при скачивании и почти не нагружает компьютер. Выключить стоит, если контрольная сумма в метаданных Яндекса устарела или неверна — тогда без проверки файл сохранится как есть; ещё — на очень слабом ПК ради экономии процессора.")
                                            .into_any_element()
                                    } else {
                                        div().into_any_element()
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(pal.muted)
                                    .child("Приватность"),
                            )
                            .child(
                                Checkbox::new("settings-netcheck-geo")
                                    .checked(self.netcheck_geo_setting)
                                    .label("Гео проверки подключения через сторонний сервис ipwho.is")
                                    .on_click(cx.listener(
                                        |this, checked: &bool, _w, cx| {
                                            this.on_toggle_netcheck_geo(*checked, cx)
                                        },
                                    )),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(pal.muted)
                                    .whitespace_normal()
                                    .child("Выключено по умолчанию: при «Проверить подключение» показывается только IP, который видит Яндекс, и ваш публичный IP не отправляется третьим лицам. Если включить — страна, город и провайдер определяются через ipwho.is, и ваш IP передаётся этому стороннему сервису."),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(pal.muted)
                                    .child("Папка скачивания по умолчанию"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .child(if self.privacy_mode {
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .h(px(32.))
                                            .flex()
                                            .items_center()
                                            .px_3()
                                            .rounded(px(8.))
                                            .border_1()
                                            .border_color(pal.field_border)
                                            .bg(pal.card)
                                            .text_xs()
                                            .text_color(pal.muted)
                                            .child(PRIVACY_PATH)
                                            .into_any_element()
                                    } else {
                                        div()
                                            .id("settings-dir-wrap")
                                            .flex_1()
                                            .min_w_0()
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(|_, _: &MouseDownEvent, _w, cx| {
                                                    cx.stop_propagation()
                                                }),
                                            )
                                            .child(Input::new(&self.settings_dir_input))
                                            .into_any_element()
                                    })
                                    .child(
                                        Button::new("settings-browse")
                                            .label("Обзор…")
                                            .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                                this.pick_folder(PickKind::SettingsDir);
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new("settings-save-dir")
                                            .primary()
                                            .label("Сохранить")
                                            .on_click(cx.listener(|this, ev: &ClickEvent, window, cx| {
                                                this.on_save_default_dir(ev, window, cx)
                                            })),
                                    ),
                            )

                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(pal.muted)
                                    .child("Выгрузка на Диск"),
                            )
                            .child(
                                Checkbox::new("settings-overwrite-uploads")
                                    .checked(self.overwrite_uploads_setting)
                                    .label("Перезаписывать существующие файлы при выгрузке по умолчанию")
                                    .on_click(cx.listener(
                                        |this, checked: &bool, _w, cx| {
                                            this.on_toggle_overwrite_uploads(*checked, cx)
                                        },
                                    )),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(pal.muted)
                                    .whitespace_normal()
                                    .child("Галочка в окне «Выгрузить на Диск» будет отмечена сразу. В самом окне её можно снять или поставить для отдельной выгрузки — это разовое значение, оно не меняет настройку."),
                            ),
                    )
            )
            .into_any_element()
    }

    /// Вкладка «MCP» в «Настройках»: включение сервера, режим записи,
    /// разрешённые локальные папки. Все переключатели действуют сразу.
    pub(crate) fn render_settings_mcp(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = active_theme();
        let dark = theme.is_dark();
        let pal = palette(theme);
        let panel_bg = if dark { pal.card } else { pal.detail };

        let mut paths_col = div().flex().flex_col().gap_1();
        let connect_snippet = if self.privacy_mode {
            mcp_connect_snippet_privacy()
        } else {
            mcp_connect_snippet()
        };
        let connect_copy = connect_snippet.clone();
        let skill_text = mcp_agent_skill(&connect_snippet);
        let skill_copy = skill_text.clone();
        let skill_save = skill_text.clone();
        if self.mcp_allowed_paths_setting.is_empty() {
            paths_col = paths_col.child(
                div()
                    .text_xs()
                    .text_color(pal.muted)
                    .whitespace_normal()
                    .child(
                        "Дополнительных папок нет — разрешена только папка загрузок по умолчанию.",
                    ),
            );
        } else {
            for (idx, path) in self.mcp_allowed_paths_setting.iter().enumerate() {
                paths_col = paths_col.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_xs()
                                .text_color(pal.text)
                                .child(if self.privacy_mode {
                                    PRIVACY_PATH.to_string()
                                } else {
                                    path.display().to_string()
                                }),
                        )
                        .child(
                            Button::new(format!("mcp-path-remove-{idx}"))
                                .label("Убрать")
                                .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                                    this.on_remove_mcp_path(idx, cx)
                                })),
                        ),
                );
            }
        }

        div()
            .id("settings-backdrop")
            .absolute()
            .top_0()
            .left_0()
            .w_full()
            .h_full()
            .bg(hsla(0., 0., 0., 0.45))
            .flex()
            .items_start()
            .justify_center()
            .on_mouse_move(cx.listener(
                |this, ev: &MouseMoveEvent, window, cx| {
                    if ev.pressed_button == Some(MouseButton::Left) {
                        if let Some((sx, sy, bx, by)) = this.settings_drag {
                            let dx = f32::from(ev.position.x) - sx;
                            let dy = f32::from(ev.position.y) - sy;
                            if dx.abs() + dy.abs() > 2.0 {
                                this.settings_dragged = true;
                            }
                            let vp = window.viewport_size();
                            let max_x = ((f32::from(vp.width) - 560.0) / 2.0 - 8.0).max(0.0);
                            let max_y = (f32::from(vp.height) - 160.0).max(48.0);
                            this.settings_offset_x = (bx + dx).clamp(-max_x, max_x);
                            this.settings_offset_y = (by + dy).clamp(8.0, max_y);
                            cx.notify();
                        }
                    } else if this.settings_drag.is_some() {
                        this.settings_drag = None;
                    }
                },
            ))
            .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                if this.settings_dragged {
                    this.settings_dragged = false;
                } else {
                    this.close_settings(cx);
                }
            }))
            .child(
                div()
                    .id("settings-panel")
                    .mt(px(self.settings_offset_y))
                    .ml(px(self.settings_offset_x))
                    .on_click(cx.listener(|_, _: &ClickEvent, _w, cx| cx.stop_propagation()))
                    .w(px(560.))
                    .max_w(relative(0.9))
                    .bg(panel_bg)
                    .text_color(pal.text)
                    .rounded(px(12.))
                    .border_1()
                    .border_color(pal.border)
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, ev: &MouseDownEvent, _w, cx| {
                                            this.start_settings_drag(ev, cx);
                                            cx.stop_propagation();
                                        }),
                                    )
                                    .child(
                                        div()
                                            .text_lg()
                                            .font_weight(FontWeight::BOLD)
                                            .child("Настройки"),
                                    ),
                            )
                            .child(
                                Button::new("settings-close")
                                    .ghost()
                                    .label("Закрыть")
                                    .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                        this.close_settings(cx)
                                    })),
                            ),
                    )
                    .child(self.render_settings_tabs(SettingsTab::Mcp, cx))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(
                                Checkbox::new("mcp-enabled")
                                    .checked(self.mcp_enabled_setting)
                                    .label("Включить MCP-сервер (подключение ИИ-агентов)")
                                    .on_click(cx.listener(|this, checked: &bool, _w, cx| {
                                        this.on_toggle_mcp_enabled(*checked, cx)
                                    })),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(pal.muted)
                                    .whitespace_normal()
                                    .child("По умолчанию выключен: пока галочка не стоит, ИИ-агент не увидит инструменты, а вызовы отклоняются. Переключатель действует сразу, перезапуск программы не нужен."),
                            )
                            .child(
                                Checkbox::new("mcp-write")
                                    .checked(self.mcp_allow_write_setting)
                                    .label("Разрешить изменение (режим --allow-write)")
                                    .on_click(cx.listener(|this, checked: &bool, _w, cx| {
                                        this.on_toggle_mcp_write(*checked, cx)
                                    })),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(pal.muted)
                                    .whitespace_normal()
                                    .child("Без этого режима доступны 8 инструментов только для чтения; с ним — 20: скачивание, выгрузка, публикация и снятие с публикации, проверка новых файлов и управление задачами. Агент может прочитать файлы и опубликовать их — включайте, только если доверяете агенту."),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(pal.muted)
                                    .child("Навык для агента"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(pal.muted)
                                    .whitespace_normal()
                                    .child("Сначала попробуйте этот способ: готовая инструкция SKILL.md — что умеет Diskorust, как подключить MCP-сервер, правила безопасности и частые запросы. Вставьте её агенту в чат или положите файл в папку навыков — агент сам разберётся, что делать."),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        Button::new("mcp-skill-copy")
                                            .label("Скопировать навык")
                                            .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                                                cx.write_to_clipboard(ClipboardItem::new_string(
                                                    skill_copy.clone(),
                                                ));
                                                this.push_log(
                                                    "Навык для агента скопирован в буфер.",
                                                );
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new("mcp-skill-save")
                                            .label("Сохранить SKILL.md…")
                                            .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                                                let text = skill_save.clone();
                                                let pending = this.pending_msg.clone();
                                                this.rt.spawn(async move {
                                                    if let Some(handle) = rfd::AsyncFileDialog::new()
                                                        .add_filter("Markdown", &["md"])
                                                        .set_file_name("SKILL.md")
                                                        .save_file()
                                                        .await
                                                    {
                                                        let path = handle.path();
                                                        let msg = match std::fs::write(path, text) {
                                                            Ok(_) => format!(
                                                                "Навык агента сохранён: {}",
                                                                path.display()
                                                            ),
                                                            Err(e) => format!(
                                                                "Ошибка: не удалось сохранить навык: {e}"
                                                            ),
                                                        };
                                                        pending.lock().unwrap().push(msg);
                                                    }
                                                });
                                                cx.notify();
                                            })),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(pal.muted)
                                    .child("Подключение агента вручную"),
                            )
                            .child(
                                div()
                                    .id("mcp-connect-snippet")
                                    .w_full()
                                    .min_w_0()
                                    .bg(if dark { pal.detail } else { pal.card })
                                    .border_1()
                                    .border_color(pal.border)
                                    .rounded(px(8.))
                                    .px_3()
                                    .py_2()
                                    .font_family(MONO_FONT)
                                    .text_xs()
                                    .text_color(pal.text)
                                    .whitespace_normal()
                                    .child(connect_snippet),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        Button::new("mcp-connect-copy")
                                            .label("Скопировать")
                                            .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                                                cx.write_to_clipboard(ClipboardItem::new_string(
                                                    connect_copy.clone(),
                                                ));
                                                this.push_log(
                                                    "Строка подключения MCP скопирована в буфер.",
                                                );
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_xs()
                                            .text_color(pal.muted)
                                            .whitespace_normal()
                                            .child(format!(
                                                "Запасной способ: если агент не смог сам настроить MCP по навыку — скопируйте строку и вставьте в config.yaml агента (например, Hermes). Путь к {MCP_BIN_NAME} уже подставлен."
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .child(
                                        Checkbox::new("mcp-allow-all-paths")
                                            .checked(self.mcp_allow_all_paths_setting)
                                            .label("Разрешать все папки")
                                            .on_click(cx.listener(
                                                |this, checked: &bool, _w, cx| {
                                                    this.on_toggle_mcp_allow_all_paths(*checked, cx)
                                                },
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(pal.muted)
                                            .whitespace_normal()
                                            .child("Агент сможет читать любые локальные файлы и скачивать в любую папку на этом компьютере (пути только абсолютные, без «..»). Список разрешённых папок ниже тогда не используется. Включайте, только если доверяете агенту."),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(pal.muted)
                                    .child("Разрешённые папки для скачивания и выгрузки"),
                            )
                            .child(paths_col)
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .id("mcp-path-wrap")
                                            .flex_1()
                                            .min_w_0()
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(|_, _: &MouseDownEvent, _w, cx| {
                                                    cx.stop_propagation()
                                                }),
                                            )
                                            .child(Input::new(&self.mcp_path_input)),
                                    )
                                    .child(
                                        Button::new("mcp-path-browse")
                                            .label("Обзор…")
                                            .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                                this.pick_folder(PickKind::McpAllowedDir);
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new("mcp-path-add")
                                            .primary()
                                            .label("Добавить")
                                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                                this.on_add_mcp_path(window, cx)
                                            })),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(pal.muted)
                                    .whitespace_normal()
                                    .child(if cfg!(windows) {
                                        "Локальные файлы для скачивания и выгрузки должны лежать только в этих папках или в папке загрузок по умолчанию. Путь — абсолютный, например D:\\Render; «..» не допускается. Список хранится в базе рядом с программой."
                                    } else {
                                        "Локальные файлы для скачивания и выгрузки должны лежать только в этих папках или в папке загрузок по умолчанию. Путь — абсолютный, например /Users/you/Render; «..» не допускается. Список хранится в базе данных приложения."
                                    }),
                            ),
                    ),
            )
            .into_any_element()
    }

    /// Ряд вкладок окна «Настройки» с подсветкой активной.
    pub(crate) fn render_settings_tabs(
        &self,
        active: SettingsTab,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .child({
                let b = Button::new("settings-tab-general").label("Основные");
                let b = if active == SettingsTab::General {
                    b.primary()
                } else {
                    b
                };
                b.on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                    this.settings_tab = SettingsTab::General;
                    cx.notify();
                }))
            })
            .child({
                let b = Button::new("settings-tab-appearance").label("Интерфейс");
                let b = if active == SettingsTab::Appearance {
                    b.primary()
                } else {
                    b
                };
                b.on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                    this.settings_tab = SettingsTab::Appearance;
                    cx.notify();
                }))
            })
            .child({
                let b = Button::new("settings-tab-account").label("Подключение");
                let b = if active == SettingsTab::Account {
                    b.primary()
                } else {
                    b
                };
                b.on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                    this.settings_tab = SettingsTab::Account;
                    cx.notify();
                }))
            })
            .child({
                let b = Button::new("settings-tab-mcp").label("MCP");
                let b = if active == SettingsTab::Mcp {
                    b.primary()
                } else {
                    b
                };
                b.on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                    this.settings_tab = SettingsTab::Mcp;
                    cx.notify();
                }))
            })
            .child({
                let b = Button::new("settings-tab-about").label("О программе");
                let b = if active == SettingsTab::About {
                    b.primary()
                } else {
                    b
                };
                b.on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                    this.settings_tab = SettingsTab::About;
                    cx.notify();
                }))
            })
            .into_any_element()
    }

    /// Вкладка «О программе»: название, версия, автор/лицензия и обновления.
    pub(crate) fn render_settings_about(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = active_theme();
        let dark = theme.is_dark();
        let pal = palette(theme);
        let panel_bg = if dark { pal.card } else { pal.detail };
        div()
            .id("settings-backdrop")
            .absolute()
            .top_0()
            .left_0()
            .w_full()
            .h_full()
            .bg(hsla(0., 0., 0., 0.45))
            .flex()
            .items_start()
            .justify_center()
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, window, cx| {
                if ev.pressed_button == Some(MouseButton::Left) {
                    if let Some((sx, sy, bx, by)) = this.settings_drag {
                        let dx = f32::from(ev.position.x) - sx;
                        let dy = f32::from(ev.position.y) - sy;
                        if dx.abs() + dy.abs() > 2.0 {
                            this.settings_dragged = true;
                        }
                        let vp = window.viewport_size();
                        let max_x = ((f32::from(vp.width) - 560.0) / 2.0 - 8.0).max(0.0);
                        let max_y = (f32::from(vp.height) - 160.0).max(48.0);
                        this.settings_offset_x = (bx + dx).clamp(-max_x, max_x);
                        this.settings_offset_y = (by + dy).clamp(8.0, max_y);
                        cx.notify();
                    }
                } else if this.settings_drag.is_some() {
                    this.settings_drag = None;
                }
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                if this.settings_dragged {
                    this.settings_dragged = false;
                } else {
                    this.close_settings(cx);
                }
            }))
            .child(
                div()
                    .id("settings-panel")
                    .mt(px(self.settings_offset_y))
                    .ml(px(self.settings_offset_x))
                    .on_click(cx.listener(|_, _: &ClickEvent, _w, cx| cx.stop_propagation()))
                    .w(px(560.))
                    .max_w(relative(0.9))
                    .bg(panel_bg)
                    .text_color(pal.text)
                    .rounded(px(12.))
                    .border_1()
                    .border_color(pal.border)
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, ev: &MouseDownEvent, _w, cx| {
                                            this.start_settings_drag(ev, cx);
                                            cx.stop_propagation();
                                        }),
                                    )
                                    .child(
                                        div()
                                            .text_lg()
                                            .font_weight(FontWeight::BOLD)
                                            .child("Настройки"),
                                    ),
                            )
                            .child(
                                Button::new("settings-close")
                                    .ghost()
                                    .label("Закрыть")
                                    .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                        this.close_settings(cx)
                                    })),
                            ),
                    )
                    .child(self.render_settings_tabs(SettingsTab::About, cx))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(pal.muted)
                                    .child("О программе"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_3()
                                    .child(
                                        img(icon_image())
                                            .w(px(96.))
                                            .h(px(96.))
                                            .rounded(px(20.)),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap_1()
                                            .child(
                                                div()
                                                    .text_lg()
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(pal.text)
                                                    .child("Diskorust"),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.accent_text)
                                                    .child(format!(
                                                        "Версия {}",
                                                        env!("CARGO_PKG_VERSION")
                                                    )),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(pal.muted)
                                    .whitespace_normal()
                                    .child("Портативный клиент для скачивания и выгрузки файлов Яндекс.Диска, Облака Mail.ru и публичных ссылок Google Диска."),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(pal.muted)
                                    .child("Автор: Redgitor Petrov · лицензия GPL-3.0"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(pal.muted)
                                    .child("Исходный код"),
                            )
                            .child(
                                div()
                                    .id("settings-github-project")
                                    .cursor_pointer()
                                    .text_xs()
                                    .text_color(pal.accent_text)
                                    .hover(|s| s.text_color(pal.text))
                                    .child(format!("GitHub проекта: {GITHUB_PROJECT_URL}"))
                                    .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                        this.open_url(GITHUB_PROJECT_URL.to_string(), cx);
                                    })),
                            )
                            .child(
                                div()
                                    .id("settings-github-macos-fork")
                                    .cursor_pointer()
                                    .text_xs()
                                    .text_color(pal.accent_text)
                                    .hover(|s| s.text_color(pal.text))
                                    .child(format!("macOS-форк: {GITHUB_MACOS_FORK_URL}"))
                                    .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                        this.open_url(GITHUB_MACOS_FORK_URL.to_string(), cx);
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(pal.muted)
                                    .child("Обновления"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        Button::new("settings-check-updates")
                                            .label(if self.update_checking {
                                                "Проверяю…"
                                            } else {
                                                "Проверить обновления"
                                            })
                                            .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                                this.spawn_update_check();
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        div()
                                            .min_w_0()
                                            .text_xs()
                                            .text_color(match &self.update_result {
                                                Some(Ok(u)) if u.has_update => pal.accent_text,
                                                Some(Err(_)) => pal.err,
                                                _ => pal.muted,
                                            })
                                            .child(self.update_summary()),
                                    ),
                            )
                            .child(if let Some(url) = self
                                .update_result
                                .as_ref()
                                .and_then(|r| r.as_ref().ok())
                                .filter(|u| u.has_update)
                                .map(|u| u.url.clone())
                            {
                                let u_open = url.clone();
                                div()
                                    .id("settings-release-link")
                                    .cursor_pointer()
                                    .text_xs()
                                    .text_color(pal.accent_text)
                                    .child(format!("Открыть страницу релиза: {url}"))
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                                        this.open_url(u_open.clone(), cx);
                                    }))
                                    .into_any_element()
                            } else {
                                div().into_any_element()
                            })
                            .child(
                                Checkbox::new("settings-updates-on-start")
                                    .checked(self.updates_on_start)
                                    .label("Проверять обновления при запуске (не чаще раза в сутки)")
                                    .on_click(cx.listener(|this, checked: &bool, _w, cx| {
                                        this.on_toggle_updates(*checked, cx)
                                    })),
                            ),
                    )

            )
            .into_any_element()
    }

    /// Вкладка «Интерфейс»: тема, единицы измерения, звуки уведомлений
    /// и режим конфиденциальности.
    pub(crate) fn render_settings_appearance(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = active_theme();
        let dark = theme.is_dark();
        let pal = palette(theme);
        let panel_bg = if dark { pal.card } else { pal.detail };
        div()
            .id("settings-backdrop")
            .absolute()
            .top_0()
            .left_0()
            .w_full()
            .h_full()
            .bg(hsla(0., 0., 0., 0.45))
            .flex()
            .items_start()
            .justify_center()
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, window, cx| {
                if ev.pressed_button == Some(MouseButton::Left) {
                    if let Some((sx, sy, bx, by)) = this.settings_drag {
                        let dx = f32::from(ev.position.x) - sx;
                        let dy = f32::from(ev.position.y) - sy;
                        if dx.abs() + dy.abs() > 2.0 {
                            this.settings_dragged = true;
                        }
                        let vp = window.viewport_size();
                        let max_x = ((f32::from(vp.width) - 560.0) / 2.0 - 8.0).max(0.0);
                        let max_y = (f32::from(vp.height) - 160.0).max(48.0);
                        this.settings_offset_x = (bx + dx).clamp(-max_x, max_x);
                        this.settings_offset_y = (by + dy).clamp(8.0, max_y);
                        cx.notify();
                    }
                } else if this.settings_drag.is_some() {
                    this.settings_drag = None;
                }
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                if this.settings_dragged {
                    this.settings_dragged = false;
                } else {
                    this.close_settings(cx);
                }
            }))
            .child(
                div()
                    .id("settings-panel")
                    .mt(px(self.settings_offset_y))
                    .ml(px(self.settings_offset_x))
                    .on_click(cx.listener(|_, _: &ClickEvent, _w, cx| cx.stop_propagation()))
                    .w(px(560.))
                    .max_w(relative(0.9))
                    .bg(panel_bg)
                    .text_color(pal.text)
                    .rounded(px(12.))
                    .border_1()
                    .border_color(pal.border)
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, ev: &MouseDownEvent, _w, cx| {
                                            this.start_settings_drag(ev, cx);
                                            cx.stop_propagation();
                                        }),
                                    )
                                    .child(
                                        div()
                                            .text_lg()
                                            .font_weight(FontWeight::BOLD)
                                            .child("Настройки"),
                                    ),
                            )
                            .child(
                                Button::new("settings-close")
                                    .ghost()
                                    .label("Закрыть")
                                    .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                        this.close_settings(cx)
                                    })),
                            ),
                    )
                    .child(self.render_settings_tabs(SettingsTab::Appearance, cx))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(pal.muted)
                                    .child("Тема оформления"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_2()
                                    .child({
                                        let b = Button::new("theme-light").label("Светлая");
                                        let b = if theme == ThemePreference::Light {
                                            b.primary()
                                        } else {
                                            b
                                        };
                                        b.on_click(cx.listener(
                                            |this, _: &ClickEvent, window, cx| {
                                                this.set_theme(ThemePreference::Light, window, cx)
                                            },
                                        ))
                                    })
                                    .child({
                                        let b = Button::new("theme-mint").label("Светлая мята");
                                        let b = if theme == ThemePreference::Mint {
                                            b.primary()
                                        } else {
                                            b
                                        };
                                        b.on_click(cx.listener(
                                            |this, _: &ClickEvent, window, cx| {
                                                this.set_theme(ThemePreference::Mint, window, cx)
                                            },
                                        ))
                                    })
                                    .child({
                                        let b = Button::new("theme-dark").label("Тёмная");
                                        let b = if theme == ThemePreference::Dark {
                                            b.primary()
                                        } else {
                                            b
                                        };
                                        b.on_click(cx.listener(
                                            |this, _: &ClickEvent, window, cx| {
                                                this.set_theme(ThemePreference::Dark, window, cx)
                                            },
                                        ))
                                    })
                                    .child({
                                        let b = Button::new("theme-neon").label("Тёмная неон");
                                        let b = if theme == ThemePreference::Neon {
                                            b.primary()
                                        } else {
                                            b
                                        };
                                        b.on_click(cx.listener(
                                            |this, _: &ClickEvent, window, cx| {
                                                this.set_theme(ThemePreference::Neon, window, cx)
                                            },
                                        ))
                                    })
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(pal.muted)
                                            .child(format!("сейчас: {}", theme.label())),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(pal.muted)
                                    .child("Единицы общего счётчика (скачано / осталось / объём)"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .child({
                                        let b = Button::new("total-gb").label("ГБ");
                                        let b = if self.total_fmt == ByteFormat::Gb {
                                            b.primary()
                                        } else {
                                            b
                                        };
                                        b.on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                            this.on_set_total_format(ByteFormat::Gb, cx)
                                        }))
                                    })
                                    .child({
                                        let b = Button::new("total-mb").label("МБ");
                                        let b = if self.total_fmt == ByteFormat::Mb {
                                            b.primary()
                                        } else {
                                            b
                                        };
                                        b.on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                            this.on_set_total_format(ByteFormat::Mb, cx)
                                        }))
                                    })
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(pal.muted)
                                            .child(format!("сейчас: {}", self.total_fmt.label())),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(pal.muted)
                                    .child("Единицы размеров файлов в списке"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .child({
                                        let b = Button::new("files-gb").label("ГБ");
                                        let b = if self.files_fmt == ByteFormat::Gb {
                                            b.primary()
                                        } else {
                                            b
                                        };
                                        b.on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                            this.on_set_files_format(ByteFormat::Gb, cx)
                                        }))
                                    })
                                    .child({
                                        let b = Button::new("files-mb").label("МБ");
                                        let b = if self.files_fmt == ByteFormat::Mb {
                                            b.primary()
                                        } else {
                                            b
                                        };
                                        b.on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                            this.on_set_files_format(ByteFormat::Mb, cx)
                                        }))
                                    })
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(pal.muted)
                                            .child(format!("сейчас: {}", self.files_fmt.label())),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(pal.muted)
                                    .child("Левая панель"),
                            )
                            .child(
                                Checkbox::new("settings-show-drop-zone")
                                    .checked(self.show_drop_zone)
                                    .label("Показывать зону drag-n-drop")
                                    .on_click(cx.listener(
                                        |this, checked: &bool, _w, cx| {
                                            this.on_toggle_show_drop_zone(*checked, cx)
                                        },
                                    )),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(pal.muted)
                                    .whitespace_normal()
                                    .child("Зона «Перетащите файлы или папки сюда» внизу левой панели для выгрузки на Яндекс.Диск. Если выгрузка не нужна, её можно скрыть — перетаскивание файлов в окно тоже отключится."),
                            ),
                    )
                    .child({
                        let complete_label = match &self.notify_sound_file_complete_setting {
                            Some(p) if self.privacy_mode => PRIVACY_PATH.to_string(),
                            Some(p) => p.display().to_string(),
                            None => "Системный звук".to_string(),
                        };
                        let error_label = match &self.notify_sound_file_error_setting {
                            Some(p) if self.privacy_mode => PRIVACY_PATH.to_string(),
                            Some(p) => p.display().to_string(),
                            None => "Системный звук".to_string(),
                        };
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(pal.muted)
                                    .child("Уведомления"),
                            )
                            .child(
                                Checkbox::new("settings-notify-sound-complete")
                                    .checked(self.notify_sound_complete_setting)
                                    .label("Звук при завершении задачи")
                                    .on_click(cx.listener(
                                        |this, checked: &bool, _w, cx| {
                                            this.on_toggle_notify_sound_complete(*checked, cx)
                                        },
                                    )),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(pal.muted)
                                    .child("Звук для завершения"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_xs()
                                            .text_color(pal.text)
                                            .child(complete_label),
                                    )
                                    .child(
                                        Button::new("settings-notify-complete-pick")
                                            .label(if cfg!(target_os = "macos") {
                                                "Выбрать звук…"
                                            } else {
                                                "Выбрать WAV…"
                                            })
                                            .on_click(cx.listener(
                                                |this, _: &ClickEvent, _w, cx| {
                                                    this.pick_sound_file(false);
                                                    cx.notify();
                                                },
                                            )),
                                    )
                                    .child(
                                        Button::new("settings-notify-complete-preview")
                                            .label("Проверить")
                                            .on_click(cx.listener(
                                                |this, _: &ClickEvent, _w, cx| {
                                                    this.on_preview_notify_sound(false, cx)
                                                },
                                            )),
                                    )
                                    .child(if self.notify_sound_file_complete_setting.is_some() {
                                        Button::new("settings-notify-complete-default")
                                            .label("Системный")
                                            .on_click(cx.listener(
                                                |this, _: &ClickEvent, _w, cx| {
                                                    this.on_clear_notify_sound_file(false, cx)
                                                },
                                            ))
                                            .into_any_element()
                                    } else {
                                        div().into_any_element()
                                    }),
                            )
                            .child(
                                Checkbox::new("settings-notify-sound-error")
                                    .checked(self.notify_sound_error_setting)
                                    .label("Звук при ошибке задачи")
                                    .on_click(cx.listener(
                                        |this, checked: &bool, _w, cx| {
                                            this.on_toggle_notify_sound_error(*checked, cx)
                                        },
                                    )),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(pal.muted)
                                    .child("Звук для ошибки"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_xs()
                                            .text_color(pal.text)
                                            .child(error_label),
                                    )
                                    .child(
                                        Button::new("settings-notify-error-pick")
                                            .label(if cfg!(target_os = "macos") {
                                                "Выбрать звук…"
                                            } else {
                                                "Выбрать WAV…"
                                            })
                                            .on_click(cx.listener(
                                                |this, _: &ClickEvent, _w, cx| {
                                                    this.pick_sound_file(true);
                                                    cx.notify();
                                                },
                                            )),
                                    )
                                    .child(
                                        Button::new("settings-notify-error-preview")
                                            .label("Проверить")
                                            .on_click(cx.listener(
                                                |this, _: &ClickEvent, _w, cx| {
                                                    this.on_preview_notify_sound(true, cx)
                                                },
                                            )),
                                    )
                                    .child(if self.notify_sound_file_error_setting.is_some() {
                                        Button::new("settings-notify-error-default")
                                            .label("Системный")
                                            .on_click(cx.listener(
                                                |this, _: &ClickEvent, _w, cx| {
                                                    this.on_clear_notify_sound_file(true, cx)
                                                },
                                            ))
                                            .into_any_element()
                                    } else {
                                        div().into_any_element()
                                    }),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(pal.muted)
                                    .whitespace_normal()
                                    .child(if cfg!(target_os = "macos") {
                                        "У каждого события свой звук: «Системный» — стандартный сигнал macOS (Glass/Basso), либо свой аудиофайл (например, из /System/Library/Sounds). Один звук на пачку событий; пауза, отмена и удаление без звука."
                                    } else {
                                        "У каждого события свой звук: «Системный» — стандартный сигнал Windows (разный для успеха и ошибки), либо свой WAV (например, из C:\\Windows\\Media). Один звук на пачку событий; пауза, отмена и удаление без звука."
                                    }),
                            )
                    })
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(pal.muted)
                                    .child("Для скриншотов"),
                            )
                            .child(
                                Checkbox::new("settings-privacy-mode")
                                    .checked(self.privacy_mode)
                                    .label("Режим конфиденциальности")
                                    .on_click(cx.listener(
                                        |this, checked: &bool, _w, cx| {
                                            this.on_toggle_privacy_mode(*checked, cx)
                                        },
                                    )),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(pal.muted)
                                    .whitespace_normal()
                                    .child("Подменяет в интерфейсе названия задач, ссылки, пути, имена файлов и папок, IP и гео, название аккаунта и путь к MCP-серверу нейтральными подписями. Файлы и настройки не меняются — только отображение."),
                            ),
                    ),
            )
            .into_any_element()
    }

    /// Вкладка «Подключение»: Яндекс.Диск (вход по коду / токен вручную) и
    /// Google Диск (API-ключ для публичных ссылок).
    pub(crate) fn render_settings_account(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = active_theme();
        let dark = theme.is_dark();
        let pal = palette(theme);
        let panel_bg = if dark { pal.card } else { pal.detail };
        let google_set = self.svc.google_api_key_set();
        let auth_method = if self.account_connected {
            self.svc.settings().account_auth_method.clone()
        } else {
            None
        };
        let (method_short, code_active, token_active) = match auth_method.as_deref() {
            Some("code") => ("вход по коду (вариант 1)", true, false),
            Some("token") => ("токен вручную (вариант 2)", false, true),
            _ => ("способ не указан", false, false),
        };
        let login = if self.privacy_mode {
            PRIVACY_ACCOUNT.to_string()
        } else {
            self.account_info
                .as_ref()
                .map(account_login)
                .unwrap_or_else(|| "аккаунт".into())
        };
        let usage = self
            .account_info
            .as_ref()
            .map(|i| {
                format!(
                    "занято {} из {}",
                    human_bytes(i.used_space),
                    human_bytes(i.total_space)
                )
            })
            .unwrap_or_default();
        let account_line = if usage.is_empty() {
            login.clone()
        } else {
            format!("{login} · {usage}")
        };
        // Маленькая статусная плашка (зелёная — подключено/сохранено, серая — нет).
        let pill = |label: &str, positive: bool| -> AnyElement {
            let mut p = div()
                .flex()
                .flex_row()
                .items_center()
                .gap_1()
                .px_2()
                .pt(px(1.))
                .pb(px(1.))
                .rounded_full()
                .border_1()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(if positive { pal.ok } else { pal.muted });
            if positive {
                p = p
                    .bg(pal.ok.opacity(0.12))
                    .border_color(pal.ok.opacity(0.45))
                    .child(div().w(px(6.)).h(px(6.)).rounded_full().bg(pal.ok));
            } else {
                p = p.bg(pal.muted.opacity(0.10)).border_color(pal.border);
            }
            p.child(label.to_string()).into_any_element()
        };
        let summary_row =
            |positive: bool, title: &str, status: AnyElement, sub: String| -> AnyElement {
                let check = div()
                    .flex_none()
                    .w(px(18.))
                    .h(px(18.))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_xs()
                    .font_weight(FontWeight::BOLD)
                    .bg(if positive {
                        pal.ok
                    } else {
                        pal.muted.opacity(0.20)
                    })
                    .text_color(if positive { pal.accent_fg } else { pal.muted })
                    .child(if positive { "✓" } else { "—" });
                div()
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap_2()
                    .child(check)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .min_w_0()
                            .flex_1()
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .flex_wrap()
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text)
                                            .child(title.to_string()),
                                    )
                                    .child(status),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(pal.muted)
                                    .whitespace_normal()
                                    .child(sub),
                            ),
                    )
                    .into_any_element()
            };
        // Ссылка: клик — открыть в браузере, ПКМ — скопировать в буфер.
        let link = |id: &'static str, text: &'static str, url: &'static str| {
            div()
                .id(id)
                .cursor_pointer()
                .text_color(pal.accent_text)
                .hover(|s| s.underline())
                .child(text)
                .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                    this.open_url(url.to_string(), cx)
                }))
                .context_menu(move |menu, _, _| {
                    menu.item(PopupMenuItem::new("Скопировать ссылку").on_click(
                        move |_, _window, cx: &mut App| {
                            cx.write_to_clipboard(ClipboardItem::new_string(url.to_string()));
                        },
                    ))
                })
        };
        // Секция «Аккаунт Яндекс.Диска».
        let account_section = {
            let mut col = div().flex().flex_col().gap_1().child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(pal.text)
                    .child("Аккаунт Яндекс.Диска"),
            );
            if self.account_connected {
                col =
                    col.child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .child(account_line.clone()),
                            )
                            .child(Button::new("account-logout").label("Выйти").on_click(
                                cx.listener(|this, ev: &ClickEvent, window, cx| {
                                    this.on_logout(ev, window, cx)
                                }),
                            )),
                    );
            } else if let Some(e) = &self.account_err {
                col = col.child(
                    div()
                        .text_xs()
                        .text_color(pal.err)
                        .child(if self.privacy_mode {
                            "Ошибка проверки аккаунта (подробности скрыты)".to_string()
                        } else {
                            e.clone()
                        }),
                );
            }
            col = col.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new("token-help")
                            .label("Как подключить аккаунт?")
                            .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                this.token_help_open = true;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("offline-help")
                            .label("Возможности без подключения")
                            .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                this.offline_help_open = true;
                                cx.notify();
                            })),
                    ),
            );
            // Вариант 1 — вход по коду (device flow). Активный способ
            // подсвечивается рамкой и плашкой, неиспользуемый — приглушается.
            let mut v1 = div().flex().flex_col().gap_2();
            let mut v1_title = div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .flex_wrap()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text)
                        .child("Вариант 1 — вход по коду (рекомендуется)"),
                );
            if code_active {
                v1_title = v1_title.child(pill("Активный способ", true));
            } else if token_active {
                v1_title = v1_title.child(pill("Не используется", false));
            }
            v1 = v1.child(v1_title);
            v1 = v1.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .id("oauth-id-wrap")
                            .flex_1()
                            .min_w_0()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|_, _: &MouseDownEvent, _w, cx| cx.stop_propagation()),
                            )
                            .child(Input::new(&self.oauth_id_input)),
                    )
                    .child(
                        div()
                            .id("oauth-secret-wrap")
                            .flex_1()
                            .min_w_0()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|_, _: &MouseDownEvent, _w, cx| cx.stop_propagation()),
                            )
                            .child(Input::new(&self.oauth_secret_input)),
                    )
                    .child(
                        Button::new("oauth-app-save")
                            .label("Сохранить")
                            .on_click(cx.listener(|this, ev: &ClickEvent, window, cx| {
                                this.on_save_oauth_app(ev, window, cx)
                            })),
                    ),
            );
            v1 = v1.child(
                div()
                    .text_xs()
                    .text_color(pal.muted)
                    .whitespace_normal()
                    .child("ClientID и Client secret приложения с oauth.yandex.ru (секрет — только если он включён в приложении; не обязателен)."),
            );
            let device_ui: AnyElement = match &self.device_state {
                Some(st) if st.state == "pending" && st.user_code.is_some() => div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p_3()
                    .bg(pal.card)
                    .border_1()
                    .border_color(pal.card_border)
                    .rounded(px(8.))
                    .child(
                        div()
                            .text_xs()
                            .text_color(pal.muted)
                            .child("Введите этот код на странице Яндекса:"),
                    )
                    .child({
                        let code = st.user_code.clone().unwrap_or_default();
                        let code_for_click = code.clone();
                        let code_for_menu = code.clone();
                        div()
                            .id("device-code")
                            .cursor_pointer()
                            .hover(|s| s.underline())
                            .text_2xl()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(code)
                            .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    code_for_click.clone(),
                                ));
                                this.push_log(format!("Скопировано в буфер: код {code_for_click}"));
                            }))
                            .context_menu(move |menu, _, _| {
                                let code = code_for_menu.clone();
                                menu.item(PopupMenuItem::new("Скопировать код").on_click(
                                    move |_, _window, cx: &mut App| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            code.clone(),
                                        ));
                                    },
                                ))
                            })
                    })
                    .child(
                        div()
                            .text_xs()
                            .text_color(pal.muted)
                            .child("Клик по коду или ПКМ — скопировать."),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .flex_wrap()
                            .child("Откройте")
                            .child(link(
                                "device-link",
                                "oauth.yandex.ru/device",
                                "https://oauth.yandex.ru/device",
                            ))
                            .child("и нажмите «Разрешить»."),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(pal.muted)
                            .whitespace_normal()
                            .child(
                                st.message
                                    .clone()
                                    .unwrap_or_else(|| "Ожидание подтверждения…".into()),
                            ),
                    )
                    .into_any_element(),
                _ => div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        Button::new("device-start")
                            .primary()
                            .label("Подключить по коду")
                            .on_click(cx.listener(|this, ev: &ClickEvent, window, cx| {
                                this.on_device_start(ev, window, cx)
                            })),
                    )
                    .child(if let Some(st) = &self.device_state {
                        if st.state == "error" {
                            div()
                                .text_xs()
                                .text_color(pal.err)
                                .whitespace_normal()
                                .child(st.message.clone().unwrap_or_default())
                        } else {
                            div()
                                .text_xs()
                                .text_color(pal.muted)
                                .whitespace_normal()
                                .child(
                                    "Появится код из 7 символов и ссылка oauth.yandex.ru/device.",
                                )
                        }
                    } else {
                        div()
                            .text_xs()
                            .text_color(pal.muted)
                            .whitespace_normal()
                            .child("Появится код из 7 символов и ссылка oauth.yandex.ru/device.")
                    })
                    .into_any_element(),
            };
            v1 = v1.child(device_ui);
            let v1 = if code_active {
                v1.p_2()
                    .bg(pal.accent.opacity(0.08))
                    .border_1()
                    .border_color(pal.accent.opacity(0.7))
                    .rounded(px(8.))
            } else if token_active {
                v1.p_2()
                    .border_1()
                    .border_color(pal.card_border)
                    .rounded(px(8.))
                    .opacity(0.85)
            } else {
                v1
            };
            col = col.child(v1);
            // Вариант 2 — токен вручную.
            let mut v2 = div().flex().flex_col().gap_2();
            let mut v2_title = div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .flex_wrap()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text)
                        .child("Вариант 2 — токен вручную (запасной)"),
                );
            if token_active {
                v2_title = v2_title.child(pill("Активный способ", true));
            } else if code_active {
                v2_title = v2_title.child(pill("Не используется", false));
            }
            v2 = v2.child(v2_title);
            v2 = v2.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .id("token-wrap")
                            .flex_1()
                            .min_w_0()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|_, _: &MouseDownEvent, _w, cx| cx.stop_propagation()),
                            )
                            .child(Input::new(&self.token_input)),
                    )
                    .child(
                        Button::new("account-save")
                            .primary()
                            .label("Сохранить токен")
                            .on_click(cx.listener(|this, ev: &ClickEvent, window, cx| {
                                this.on_save_token(ev, window, cx)
                            })),
                    ),
            );
            let v2 = if token_active {
                v2.p_2()
                    .bg(pal.accent.opacity(0.08))
                    .border_1()
                    .border_color(pal.accent.opacity(0.7))
                    .rounded(px(8.))
            } else if code_active {
                v2.p_2()
                    .border_1()
                    .border_color(pal.card_border)
                    .rounded(px(8.))
                    .opacity(0.85)
            } else {
                v2
            };
            col = col.child(v2);
            if self.account_token_present && !self.account_connected {
                let (warn_txt, del_label) = if cfg!(target_os = "macos") {
                    (
                        "В связке ключей macOS сохранён токен, но аккаунт сейчас не подключён.",
                        "Удалить токен из Keychain",
                    )
                } else {
                    (
                        "В Windows сохранён токен, но аккаунт сейчас не подключён.",
                        "Удалить токен из Windows",
                    )
                };
                col = col.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_xs()
                                .text_color(pal.warn)
                                .child(warn_txt),
                        )
                        .child(
                            Button::new("account-delete-token")
                                .label(del_label)
                                .on_click(cx.listener(|this, ev: &ClickEvent, window, cx| {
                                    this.on_logout(ev, window, cx)
                                })),
                        ),
                );
            }
            col.child(div().text_xs().text_color(pal.muted).child(
                match (self.account_connected, cfg!(target_os = "macos")) {
                    (true, true) => {
                        "Аккаунт подключён. Токен хранится в связке ключей macOS (Keychain)."
                    }
                    (false, true) => {
                        "Не подключено. Токен хранится в связке ключей macOS (Keychain)."
                    }
                    (true, false) => {
                        "Аккаунт подключён. Токен хранится в диспетчере учётных данных Windows."
                    }
                    (false, false) => {
                        "Не подключено. Токен хранится в диспетчере учётных данных Windows."
                    }
                },
            ))
        };
        // Вся секция «Аккаунт Яндекс.Диска» — отдельной карточкой, заметнее.
        let account_section = div()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .bg(if dark { pal.panel } else { pal.card })
            .border_1()
            .border_color(pal.card_border)
            .rounded(px(8.))
            .child(account_section);
        // Сводка «Что подключено» над карточками (вариант B макета).
        let ya_sub = if self.account_connected {
            let mut parts = vec![login.clone()];
            parts.push(method_short.to_string());
            if !usage.is_empty() {
                parts.push(usage.clone());
            }
            parts.join(" · ")
        } else {
            "Не подключён — войдите по коду или вставьте токен ниже".to_string()
        };
        let google_sub = if google_set {
            "Скачивание публичных ссылок · только чтение".to_string()
        } else {
            "API-ключ не задан — добавьте ключ ниже, чтобы скачивать ссылки drive.google.com"
                .to_string()
        };
        let summary_section = div()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .bg(pal.accent.opacity(0.08))
            .border_1()
            .border_color(pal.accent.opacity(0.45))
            .rounded(px(8.))
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(pal.muted)
                    .child("ЧТО ПОДКЛЮЧЕНО"),
            )
            .child(summary_row(
                self.account_connected,
                "Яндекс.Диск",
                pill(
                    if self.account_connected {
                        "Подключён"
                    } else {
                        "Не подключён"
                    },
                    self.account_connected,
                ),
                ya_sub,
            ))
            .child(summary_row(
                google_set,
                "Google Диск",
                pill(
                    if google_set {
                        "API-ключ сохранён"
                    } else {
                        "API-ключ не задан"
                    },
                    google_set,
                ),
                google_sub,
            ));
        // Секция «Google Диск» — под Яндексом, отдельной карточкой.
        let google_section = div()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .bg(if dark { pal.panel } else { pal.card })
            .border_1()
            .border_color(pal.card_border)
            .rounded(px(8.))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text)
                            .child("Google Диск"),
                    )
                    .child(pill(
                        if google_set {
                            "API-ключ сохранён"
                        } else {
                            "API-ключ не задан"
                        },
                        google_set,
                    ))
                    .child(div().flex_1())
                    .child(
                        Button::new("google-key-help")
                            .label("Как получить ключ?")
                            .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                this.google_help_open = true;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(pal.muted)
                    .whitespace_normal()
                    .child("Скачивание по публичным ссылкам drive.google.com: обычные файлы и папки. Нужен свой API-ключ Google Drive API (бесплатно). Документы Google (Документы, Таблицы, Презентации) и ярлыки пропускаются."),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .id("google-key-wrap")
                            .flex_1()
                            .min_w_0()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|_, _: &MouseDownEvent, _w, cx| cx.stop_propagation()),
                            )
                            .child(Input::new(&self.google_key_input)),
                    )
                    .child(
                        Button::new("google-key-save")
                            .label("Сохранить")
                            .on_click(cx.listener(|this, ev: &ClickEvent, window, cx| {
                                this.on_save_google_key(ev, window, cx)
                            })),
                    )
                    .child(if google_set {
                        Button::new("google-key-clear")
                            .label("Удалить")
                            .on_click(cx.listener(|this, ev: &ClickEvent, window, cx| {
                                this.on_clear_google_key(ev, window, cx)
                            }))
                            .into_any_element()
                    } else {
                        div().into_any_element()
                    }),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(pal.muted)
                    .whitespace_normal()
                    .child(if cfg!(target_os = "macos") {
                        "Ключ хранится в связке ключей macOS (Keychain), не в state.db. Пошаговая инструкция по созданию ключа — по кнопке «Как получить ключ?»."
                    } else {
                        "Ключ хранится в диспетчере учётных данных Windows, не в state.db. Пошаговая инструкция по созданию ключа — по кнопке «Как получить ключ?»."
                    }),
            );
        div()
            .id("settings-backdrop")
            .absolute()
            .top_0()
            .left_0()
            .w_full()
            .h_full()
            .bg(hsla(0., 0., 0., 0.45))
            .flex()
            .items_start()
            .justify_center()
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, window, cx| {
                if ev.pressed_button == Some(MouseButton::Left) {
                    if let Some((sx, sy, bx, by)) = this.settings_drag {
                        let dx = f32::from(ev.position.x) - sx;
                        let dy = f32::from(ev.position.y) - sy;
                        if dx.abs() + dy.abs() > 2.0 {
                            this.settings_dragged = true;
                        }
                        let vp = window.viewport_size();
                        let max_x = ((f32::from(vp.width) - 560.0) / 2.0 - 8.0).max(0.0);
                        let max_y = (f32::from(vp.height) - 160.0).max(48.0);
                        this.settings_offset_x = (bx + dx).clamp(-max_x, max_x);
                        this.settings_offset_y = (by + dy).clamp(8.0, max_y);
                        cx.notify();
                    }
                } else if this.settings_drag.is_some() {
                    this.settings_drag = None;
                }
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                if this.settings_dragged {
                    this.settings_dragged = false;
                } else {
                    this.close_settings(cx);
                }
            }))
            .child(
                div()
                    .id("settings-panel")
                    .mt(px(self.settings_offset_y))
                    .ml(px(self.settings_offset_x))
                    .on_click(cx.listener(|_, _: &ClickEvent, _w, cx| cx.stop_propagation()))
                    .w(px(560.))
                    .max_w(relative(0.9))
                    .bg(panel_bg)
                    .text_color(pal.text)
                    .rounded(px(12.))
                    .border_1()
                    .border_color(pal.border)
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, ev: &MouseDownEvent, _w, cx| {
                                            this.start_settings_drag(ev, cx);
                                            cx.stop_propagation();
                                        }),
                                    )
                                    .child(
                                        div()
                                            .text_lg()
                                            .font_weight(FontWeight::BOLD)
                                            .child("Настройки"),
                                    ),
                            )
                            .child(
                                Button::new("settings-close")
                                    .ghost()
                                    .label("Закрыть")
                                    .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                        this.close_settings(cx)
                                    })),
                            ),
                    )
                    .child(self.render_settings_tabs(SettingsTab::Account, cx))
                    .child(summary_section)
                    .child(account_section)
                    .child(google_section),
            )
            .into_any_element()
    }
}
