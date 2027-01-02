//! Модальные окна: подтверждение удаления, «Возможности без подключения»,
//! «Как подключить аккаунт?».

use crate::Root;
use crate::prelude::*;
use crate::theme::*;
use crate::util::*;
use gpui_kit::component::scroll::{Scrollbar, ScrollbarMode};

impl Root {
    /// Модалка подтверждения удаления задачи.
    pub(crate) fn render_confirm(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = active_theme();
        let dark = theme.is_dark();
        let pal = palette(theme);
        let panel_bg = if dark { pal.card } else { pal.detail };
        let Some((id, name, with_files)) = self.confirm_delete.clone() else {
            return div().into_any_element();
        };
        let display_name = if self.privacy_mode {
            self.privacy_task_label(&id)
        } else {
            name
        };
        let delete_info = if with_files {
            let task = self.tasks.iter().find(|t| t.id == id);
            let mut parts: Vec<String> = Vec::new();
            if let Some(t) = task {
                if t.status.is_active() || t.status == TaskStatus::Queued {
                    parts.push(
                        "Задача сейчас выполняется или ждёт в очереди — она будет остановлена."
                            .to_string(),
                    );
                }
                parts.push(
                    "С диска будут удалены скачанные файлы этой задачи и недокачанные .part-файлы. Файлы, отмеченные «не скачивать», не удаляются.".to_string(),
                );
            } else {
                parts.push(
                    "Скачанные файлы этой задачи и недокачанные .part-файлы будут удалены с диска."
                        .to_string(),
                );
            }
            parts.push(
                "Другие файлы и сама папка скачивания не затрагиваются. Действие необратимо."
                    .to_string(),
            );
            parts.join(" ")
        } else {
            "Скачанные файлы останутся на диске — удаляется только задача из списка. Недокачанные .part-файлы этой задачи будут удалены.".to_string()
        };
        div()
            .id("confirm-backdrop")
            .absolute()
            .top_0()
            .left_0()
            .w_full()
            .h_full()
            .bg(hsla(0., 0., 0., 0.45))
            .flex()
            .items_center()
            .justify_center()
            .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                this.confirm_delete = None;
                cx.notify();
            }))
            .child(
                div()
                    .id("confirm-panel")
                    .on_click(cx.listener(|_, _: &ClickEvent, _w, cx| cx.stop_propagation()))
                    .w(px(480.))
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
                            .text_lg()
                            .font_weight(FontWeight::BOLD)
                            .child(if with_files {
                                "Удалить задачу вместе с файлами?"
                            } else {
                                "Удалить задачу?"
                            }),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(pal.text)
                            .whitespace_normal()
                            .child(if with_files {
                                format!(
                                    "Точно удалить задачу «{display_name}» вместе со скачанными файлами?"
                                )
                            } else {
                                format!("Точно удалить задачу «{display_name}»?")
                            }),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(pal.muted)
                            .whitespace_normal()
                            .child(delete_info),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_end()
                            .gap_2()
                            .child(
                                Button::new("confirm-cancel")
                                    .label("Отмена")
                                    .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                        this.confirm_delete = None;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("confirm-remove")
                                    .danger()
                                    .label(if with_files {
                                        "Удалить с файлами"
                                    } else {
                                        "Удалить"
                                    })
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                                        if let Some((id, name, with_files)) =
                                            this.confirm_delete.take()
                                        {
                                            if with_files {
                                                let ok =
                                                    format!("Удалено вместе с файлами: {name}");
                                                this.act(ok, move |svc| async move {
                                                    svc.remove_with_files(&id)
                                                        .await
                                                        .map(|_| ())
                                                        .map_err(|e| e.to_string())
                                                });
                                            } else {
                                                let ok = format!(
                                                    "Удалено из списка: {name} — скачанные файлы остались на диске"
                                                );
                                                this.act(ok, move |svc| async move {
                                                    svc.remove(&id)
                                                        .await
                                                        .map_err(|e| e.to_string())
                                                });
                                            }
                                        }
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .into_any_element()
    }

    /// Подтверждение «Запустить сейчас»: выбрать активную задачу для паузы,
    /// чтобы освободить слот (или запустить сразу, если слот свободен).
    pub(crate) fn render_start_now_confirm(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = active_theme();
        let dark = theme.is_dark();
        let pal = palette(theme);
        let panel_bg = if dark { pal.card } else { pal.detail };
        let Some((task_id, name)) = self.confirm_start_now.clone() else {
            return div().into_any_element();
        };
        let display_name = if self.privacy_mode {
            self.privacy_task_label(&task_id)
        } else {
            self.tasks
                .iter()
                .find(|t| t.id.as_str() == task_id.as_str())
                .map(task_title)
                .unwrap_or_else(|| name.clone())
        };
        let active_titles: Vec<(String, String)> = self
            .queue
            .active
            .iter()
            .map(|aid| {
                let tname = self
                    .tasks
                    .iter()
                    .find(|t| &t.id == aid)
                    .map(|t| {
                        if self.privacy_mode {
                            self.privacy_task_label(aid)
                        } else {
                            task_title(t)
                        }
                    })
                    .unwrap_or_else(|| format!("Задача {}", &aid[..aid.len().min(8)]));
                (aid.clone(), tname)
            })
            .collect();
        let mut buttons = div()
            .flex()
            .flex_row()
            .items_center()
            .justify_end()
            .gap_2()
            .flex_wrap()
            .child(
                Button::new("start-now-cancel")
                    .label("Отмена")
                    .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                        this.confirm_start_now = None;
                        cx.notify();
                    })),
            );
        if active_titles.is_empty() {
            let id1 = task_id.clone();
            let ok = format!("Запущено сейчас: {display_name}");
            buttons = buttons.child(
                Button::new("start-now-run")
                    .primary()
                    .label("Запустить сейчас")
                    .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                        this.confirm_start_now = None;
                        let id1 = id1.clone();
                        this.act(ok.clone(), move |svc| async move {
                            svc.start_now_task(&id1, None)
                                .map(|_| ())
                                .map_err(|e| e.to_string())
                        });
                        cx.notify();
                    })),
            );
        } else {
            for (aid, atitle) in active_titles {
                let id1 = task_id.clone();
                let preempt = Some(aid.clone());
                let ok = format!("Запущено сейчас: {display_name} (приостановлена: {atitle})");
                let short_title = if atitle.chars().count() > 32 {
                    format!("{}…", atitle.chars().take(31).collect::<String>())
                } else {
                    atitle.clone()
                };
                let btn_id = SharedString::from(format!("start-now-preempt-{aid}"));
                buttons = buttons.child(
                    Button::new(btn_id)
                        .primary()
                        .label(format!("Приостановить «{short_title}»"))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                            this.confirm_start_now = None;
                            let id1 = id1.clone();
                            let preempt = preempt.clone();
                            let ok = ok.clone();
                            this.act(ok, move |svc| async move {
                                svc.start_now_task(&id1, preempt.as_deref())
                                    .map(|_| ())
                                    .map_err(|e| e.to_string())
                            });
                            cx.notify();
                        })),
                );
            }
        }
        let hint = if self.queue.active.is_empty() {
            "Свободный слот есть — задача запустится сразу.".to_string()
        } else {
            "Чтобы запустить её немедленно, выберите активную задачу, которую приостановить (её можно будет продолжить позже).".to_string()
        };
        div()
            .id("start-now-backdrop")
            .absolute()
            .top_0()
            .left_0()
            .w_full()
            .h_full()
            .bg(hsla(0., 0., 0., 0.45))
            .flex()
            .items_center()
            .justify_center()
            .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                this.confirm_start_now = None;
                cx.notify();
            }))
            .child(
                div()
                    .id("start-now-panel")
                    .on_click(cx.listener(|_, _: &ClickEvent, _w, cx| cx.stop_propagation()))
                    .w(px(520.))
                    .max_w(relative(0.92))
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
                            .text_lg()
                            .font_weight(FontWeight::BOLD)
                            .child("Запустить задачу сейчас?"),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(pal.text)
                            .whitespace_normal()
                            .child(format!("Задача «{display_name}» стоит в очереди.")),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(pal.muted)
                            .whitespace_normal()
                            .child(hint),
                    )
                    .child(buttons),
            )
            .into_any_element()
    }

    pub(crate) fn render_offline_help(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = active_theme();
        let dark = theme.is_dark();
        let pal = palette(theme);
        let panel_bg = if dark { pal.card } else { pal.detail };
        let item = |ok: bool, text: &str| {
            div()
                .flex()
                .flex_row()
                .items_start()
                .gap_2()
                .child(
                    div()
                        .whitespace_nowrap()
                        .text_color(if ok { pal.ok } else { pal.muted })
                        .child(if ok { "✓" } else { "—" }),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .whitespace_normal()
                        .child(text.to_string()),
                )
        };
        div()
            .id("offline-backdrop")
            .absolute()
            .top_0()
            .left_0()
            .w_full()
            .h_full()
            .bg(hsla(0., 0., 0., 0.45))
            .flex()
            .items_center()
            .justify_center()
            .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                this.offline_help_open = false;
                cx.notify();
            }))
            .child(
                div()
                    .id("offline-panel")
                    .on_click(cx.listener(|_, _: &ClickEvent, _w, cx| cx.stop_propagation()))
                    .w(px(560.))
                    .max_w(relative(0.92))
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
                            .justify_between()
                            .child(
                                div()
                                    .text_base()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("Что можно делать без подключения аккаунта"),
                            )
                            .child(
                                Button::new("offline-close")
                                    .label("Закрыть")
                                    .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                        this.offline_help_open = false;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .text_xs()
                            .text_color(pal.text)
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("Работает без аккаунта"),
                            )
                            .child(item(
                                true,
                                "Скачивание по публичной ссылке Яндекс.Диска (disk.yandex.ru/d/…, yadi.sk/…) — пофайлово, с докачкой, паузой/продолжением и многопоточностью (16 соединений).",
                            ))
                            .child(item(
                                true,
                                "Скачивание по публичной ссылке Облака Mail.ru (cloud.mail.ru/public/…).",
                            ))
                            .child(item(
                                true,
                                "Скачивание по публичной ссылке Google Диска (drive.google.com/…, файлы и папки) — нужен свой API-ключ Google в «Настройки» → «Подключение».",
                            ))
                            .child(item(
                                true,
                                "Проверка хэшей скачанных файлов, выбор папки сохранения, очередь задач, скорость и журнал — всё локально.",
                            ))
                            .child(
                                div()
                                    .mt_2()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("Требует подключённого аккаунта Яндекс.Диска"),
                            )
                            .child(item(
                                false,
                                "Выгрузка файлов и папок на свой Диск (drag-n-drop или «Загрузить на Диск…»).",
                            ))
                            .child(item(
                                false,
                                "Просмотр и создание папок на своём Диске.",
                            ))
                            .child(item(
                                false,
                                "Публичная ссылка на выгруженное и снятие с публикации.",
                            ))
                            .child(
                                div()
                                    .mt_2()
                                    .text_color(pal.muted)
                                    .whitespace_normal()
                                    .child("Аккаунт нужен только для операций с твоим Диском. Скачивание по публичным ссылкам работает и без него — подключение можно сделать позже в этой же секции."),
                            ),
                    ),
            )
            .into_any_element()
    }

    pub(crate) fn render_help_modal(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = active_theme();
        let dark = theme.is_dark();
        let pal = palette(theme);
        let panel_bg = if dark { pal.card } else { pal.detail };
        let link = |id: &'static str, text: &'static str, url: &'static str| {
            div()
                .id(id)
                .cursor_pointer()
                .whitespace_normal()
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
        let copy_link = |id: &'static str, text: &'static str, url: &'static str| {
            div()
                .id(id)
                .cursor_pointer()
                .whitespace_normal()
                .text_color(pal.accent_text)
                .hover(|s| s.underline())
                .child(text)
                .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(url.to_string()));
                    this.push_log(format!("Скопировано в буфер: {text}"));
                }))
                .context_menu(move |menu, _, _| {
                    menu.item(PopupMenuItem::new("Скопировать ссылку").on_click(
                        move |_, _window, cx: &mut App| {
                            cx.write_to_clipboard(ClipboardItem::new_string(url.to_string()));
                        },
                    ))
                })
        };
        let step = |n: &str, text: &str| {
            div()
                .flex()
                .flex_row()
                .items_start()
                .gap_1()
                .child(div().whitespace_nowrap().child(format!("{n}.")))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .whitespace_normal()
                        .child(text.to_string()),
                )
        };
        let hdr = |n: usize, title: &'static str| {
            let open = self.help_sec[n];
            div()
                .id(SharedString::from(format!("help-sec-{n}")))
                .cursor_pointer()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .p_2()
                .rounded(px(6.))
                .bg(pal.panel)
                .border_1()
                .border_color(pal.border)
                .hover(|s| s.bg(pal.card))
                .child(if open { "▾" } else { "▸" })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title.to_string()),
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                    this.help_sec[n] = !this.help_sec[n];
                    cx.notify();
                }))
        };

        // 1. Подключение: создание приложения.
        let mut sec0 = div().flex().flex_col().gap_1().pl_2().pr_1();
        sec0 = sec0
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .flex_wrap()
                    .child("Войдите в Яндекс и откройте страницу создания приложения:")
                    .child(link(
                        "help-link-new",
                        "oauth.yandex.ru/client/new",
                        "https://oauth.yandex.ru/client/new",
                    )),
            )
            .child(
                div()
                    .whitespace_normal()
                    .child("На вопрос «Какое приложение хотите создать?» выберите «Для авторизации пользователей» (не «Для доступа к API или отладки»). Окно верификации (Госуслуги) можно закрыть — она не обязательна; на странице разрешения будет пометка «Сервис не верифицирован» — это нормально, токен она выдавать не мешает. Название — любое (например, Diskorust), платформа — «Веб-сервисы», поле «Suggest Hostname» можно оставить пустым."),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .flex_wrap()
                    .child("В «Redirect URI» укажите:")
                    .child(copy_link(
                        "help-link-redirect",
                        "https://oauth.yandex.ru/verification_code",
                        "https://oauth.yandex.ru/verification_code",
                    ))
                    .child("(клик или ПКМ по ссылке — скопировать)."),
            )
            .child(
                div()
                    .whitespace_normal()
                    .child("На шаге «Права доступа к данным пользователей» откройте «Дополнительные» и в поле «Название доступа» введите по очереди (выберите из подсказок выпадающего списка):"),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .flex_wrap()
                    .child(copy_link("help-scope-read", "cloud_api:disk.read", "cloud_api:disk.read"))
                    .child("— чтение всего Диска;")
                    .child(copy_link("help-scope-write", "cloud_api:disk.write", "cloud_api:disk.write"))
                    .child("— запись в любом месте Диска;")
                    .child(copy_link("help-scope-info", "cloud_api:disk.info", "cloud_api:disk.info"))
                    .child("— информация о Диске."),
            )
            .child(
                div()
                    .whitespace_normal()
                    .child("Нажмите «Продолжить», затем на шаге проверки — «Все верно, создать приложение»."),
            )
            .child(step(
                "3",
                "Скопируйте ClientID созданного приложения (в списке приложений или на его странице), а если в кабинете показан Client secret — то и его.",
            ));

        // 2. Вариант 1 — вход по коду.
        let mut sec1 = div().flex().flex_col().gap_1().pl_2().pr_1();
        sec1 = sec1
            .child(step(
                "а",
                "В секции «Приложение OAuth (для входа по коду)» в окне «Настройки» впишите ClientID (и Client secret, если он включён в приложении) и нажмите «Сохранить».",
            ))
            .child(step(
                "б",
                "В секции «Аккаунт Яндекс.Диска» нажмите «Подключить по коду» — появится код из 7 символов и ссылка oauth.yandex.ru/device.",
            ))
            .child(step(
                "в",
                if cfg!(target_os = "macos") {
                    "Откройте ссылку, введите код и нажмите «Разрешить» — аккаунт подключится сам, токен сохранится в связке ключей macOS (Keychain)."
                } else {
                    "Откройте ссылку, введите код и нажмите «Разрешить» — аккаунт подключится сам, токен сохранится в диспетчере учётных данных Windows."
                },
            ))
            .child(
                div()
                    .text_color(pal.muted)
                    .whitespace_normal()
                    .child("Если Яндекс сообщит, что вход по коду для приложения не включён, — используйте вариант 2."),
            );

        // 3. Вариант 2 — токен вручную.
        let mut sec2 = div().flex().flex_col().gap_1().pl_2().pr_1();
        sec2 = sec2
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child("1. Откройте в браузере ссылку (клик или ПКМ — скопировать, затем подставьте свой ClientID вместо ВАШ_CLIENT_ID):")
                    .child(copy_link(
                        "help-link-auth",
                        "oauth.yandex.ru/authorize?response_type=token&client_id=ВАШ_CLIENT_ID",
                        "https://oauth.yandex.ru/authorize?response_type=token&client_id=ВАШ_CLIENT_ID",
                    ))
                    .child("и нажмите «Разрешить»."),
            )
            .child(step(
                "2",
                "После разрешения браузер вернёт на oauth.yandex.ru/verification_code — в адресной строке после access_token= появится токен. Скопируйте его (до символа &) и вставьте в поле в секции «Аккаунт Яндекс.Диска», затем нажмите «Сохранить токен».",
            ))
            .child(
                div()
                    .text_color(pal.muted)
                    .whitespace_normal()
                    .child(if cfg!(target_os = "macos") {
                        "Токен хранится в связке ключей macOS (Keychain), а не в файлах программы; удалить его можно кнопкой «Удалить токен из Keychain». Если Яндекс перестал принимать токен (истёк срок, смена пароля) — получите новый тем же способом."
                    } else {
                        "Токен хранится в диспетчере учётных данных Windows, а не в файлах программы; удалить его можно кнопкой «Удалить токен из Windows». Если Яндекс перестал принимать токен (истёк срок, смена пароля) — получите новый тем же способом."
                    }),
            );

        // 4. Безопасность и риски.
        let mut sec3 = div().flex().flex_col().gap_1().pl_2().pr_1();
        sec3 = sec3
            .child(
                div()
                    .whitespace_normal()
                    .child(if cfg!(target_os = "macos") {
                        "Оба способа дают одинаковый по правам токен (cloud_api:disk.write и т.д.), хранится он одинаково — в связке ключей macOS (Keychain), и отзывается одинаково (кнопка «Выйти» в сессии аккаунта или смена пароля в Яндексе)."
                    } else {
                        "Оба способа дают одинаковый по правам токен (cloud_api:disk.write и т.д.), хранится он одинаково — в диспетчере учётных данных Windows, и отзывается одинаково (кнопка «Выйти» в сессии аккаунта или смена пароля в Яндексе)."
                    }),
            )
            .child(
                div()
                    .whitespace_normal()
                    .child("Вариант 1 (код) безопаснее: токен идёт напрямую от Яндекса к программе по HTTPS, ты его не видишь и не копируешь — он не попадает в адресную строку, историю браузера, буфер обмена и на скриншоты. Код из 7 символов одноразовый и живёт несколько минут."),
            )
            .child(
                div()
                    .whitespace_normal()
                    .child("Вариант 2 (вручную) менее безопасен: токен виден в адресной строке и проходит через буфер обмена — может остаться в истории браузера или попасть в запись экрана; проще ошибиться при копировании."),
            )
            .child(
                div()
                    .whitespace_normal()
                    .child(if cfg!(target_os = "macos") {
                        "Если у приложения включён Client secret, он хранится в связке ключей macOS (Keychain, там же, где токен), а не в файлах программы; сам по себе доступ к Диску секрет не даёт. Если секрет не включён в приложении — вписывать его не нужно."
                    } else {
                        "Если у приложения включён Client secret, он хранится в диспетчере учётных данных Windows (там же, где токен), а не в файлах программы; сам по себе доступ к Диску секрет не даёт. Если секрет не включён в приложении — вписывать его не нужно."
                    }),
            )
            .child(
                div()
                    .whitespace_normal()
                    .child("Если токен попал к постороннему — у него будет доступ к твоему Диску, пока токен не отозван."),
            );

        let mut body = div()
            .id("help-scroll")
            .flex()
            .flex_col()
            .gap_2()
            .overflow_y_scroll()
            .max_h(px(520.))
            .text_xs()
            .text_color(pal.text);
        body = body.child(hdr(0, "1. Подключение — создание приложения"));
        if self.help_sec[0] {
            body = body.child(sec0);
        }
        body = body.child(hdr(1, "2. Вариант 1 — вход по коду (рекомендуется)"));
        if self.help_sec[1] {
            body = body.child(sec1);
        }
        body = body.child(hdr(2, "3. Вариант 2 — токен вручную (запасной)"));
        if self.help_sec[2] {
            body = body.child(sec2);
        }
        body = body.child(hdr(3, "4. Безопасность и риски способов"));
        if self.help_sec[3] {
            body = body.child(sec3);
        }

        div()
            .id("help-backdrop")
            .absolute()
            .top_0()
            .left_0()
            .w_full()
            .h_full()
            .bg(hsla(0., 0., 0., 0.45))
            .flex()
            .items_center()
            .justify_center()
            .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                this.token_help_open = false;
                cx.notify();
            }))
            .child(
                div()
                    .id("help-panel")
                    .on_click(cx.listener(|_, _: &ClickEvent, _w, cx| cx.stop_propagation()))
                    .w(px(640.))
                    .max_w(relative(0.92))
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
                            .justify_between()
                            .child(
                                div()
                                    .text_base()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("Как подключить аккаунт Яндекс.Диска"),
                            )
                            .child(Button::new("help-close").label("Закрыть").on_click(
                                cx.listener(|this, _: &ClickEvent, _w, cx| {
                                    this.token_help_open = false;
                                    cx.notify();
                                }),
                            )),
                    )
                    .child(body),
            )
            .into_any_element()
    }

    /// Подробная инструкция «Как получить API-ключ Google Диска?» —
    /// пошагово по текущему интерфейсу Google Cloud Console.
    pub(crate) fn render_google_help_modal(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = active_theme();
        let dark = theme.is_dark();
        let pal = palette(theme);
        let panel_bg = if dark { pal.card } else { pal.detail };
        // Ссылка: клик — открыть в браузере, ПКМ — скопировать.
        let link = |id: &'static str, text: &'static str, url: &'static str| {
            div()
                .id(id)
                .cursor_pointer()
                .whitespace_normal()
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
        // Значение для копирования (клик или ПКМ): пишется в буфер и журнал.
        let copy_value = |id: &'static str, text: &'static str| {
            div()
                .id(id)
                .cursor_pointer()
                .whitespace_normal()
                .text_color(pal.accent_text)
                .hover(|s| s.underline())
                .child(text)
                .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
                    this.push_log(format!("Скопировано в буфер: {text}"));
                }))
                .context_menu(move |menu, _, _| {
                    menu.item(PopupMenuItem::new("Скопировать").on_click(
                        move |_, _window, cx: &mut App| {
                            cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
                        },
                    ))
                })
        };
        let step = |n: &str, text: &str| {
            div()
                .flex()
                .flex_row()
                .items_start()
                .gap_1()
                .child(div().whitespace_nowrap().child(format!("{n}.")))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .whitespace_normal()
                        .child(text.to_string()),
                )
        };
        let section = |title: &'static str| {
            div()
                .flex()
                .flex_col()
                .gap_1()
                .p_2()
                .rounded(px(8.))
                .bg(pal.panel)
                .border_1()
                .border_color(pal.border)
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text)
                        .child(title.to_string()),
                )
        };

        let sec1 = section("1. Создайте проект в Google Cloud (если его ещё нет)")
            .child(
                div()
                    .whitespace_normal()
                    .child("Откройте страницу Credentials в Google Cloud Console и войдите в свой Google-аккаунт:"),
            )
            .child(link(
                "google-help-credentials",
                "console.cloud.google.com/apis/credentials",
                "https://console.cloud.google.com/apis/credentials",
            ))
            .child(step(
                "1",
                "Нажмите синюю «Create project» (или сверху слева «Select a project» → «New project»). Название — любое, например diskorust → «Create».",
            ))
            .child(step(
                "2",
                "Через несколько секунд откроется страница Welcome с проектом. Если не открылась — выберите проект в «Select a project».",
            ))
            .child(
                div()
                    .text_color(pal.muted)
                    .whitespace_normal()
                    .child("Розовый баннер «Start your Free Trial» и кнопку «Start free» игнорируйте или закройте — для API-ключа платный аккаунт и карта не нужны. Кнопки про Gemini, VM, BigQuery на странице проекта тоже не нужны."),
            );

        let sec2 = section("2. Включите Google Drive API")
            .child(
                div()
                    .whitespace_normal()
                    .child("На странице проекта нажмите плитку «APIs & Services» (блок Quick access), затем слева «Library». Либо сразу откройте страницу Google Drive API:"),
            )
            .child(link(
                "google-help-library",
                "console.cloud.google.com/apis/library/drive.googleapis.com",
                "https://console.cloud.google.com/apis/library/drive.googleapis.com",
            ))
            .child(
                div()
                    .whitespace_normal()
                    .child("Если открыли Library вручную — введите в поиск:"),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .child(copy_value("google-help-drive-api", "Google Drive API"))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .whitespace_normal()
                            .child("— откройте его и нажмите «Enable»."),
                    ),
            )
            .child(
                div()
                    .text_color(pal.muted)
                    .whitespace_normal()
                    .child("Сверху слева должен быть выбран ваш проект (например, diskorust). На странице Google Drive API нажмите «Enable» — API включится сразу."),
            );

        let sec3 = section("3. Создайте API-ключ")
            .child(
                div()
                    .whitespace_normal()
                    .child("Слева откройте раздел Credentials, затем вверху «+ Create credentials» → «API key». Ссылка на Credentials:"),
            )
            .child(link(
                "google-help-credentials-2",
                "console.cloud.google.com/apis/credentials",
                "https://console.cloud.google.com/apis/credentials",
            ))
            .child(
                div()
                    .whitespace_normal()
                    .child("В окне «Create API key» заполните так:"),
            )
            .child(step(
                "1",
                "Name — любое (можно оставить «API key 1» или назвать diskorust).",
            ))
            .child(step(
                "2",
                "«Select API restrictions»: нажмите на список «No APIs selected» и выберите Google Drive API — значение можно скопировать строкой ниже.",
            ))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .child("Скопировать:")
                    .child(copy_value("google-help-select-drive", "Google Drive API")),
            )
            .child(
                div()
                    .text_color(pal.muted)
                    .whitespace_normal()
                    .child("Если Google Drive API нет в списке — он ещё не включён: нажмите ссылку «API Library», включите Google Drive API (шаг 2) и снова откройте «Credentials → + Create credentials → API key»."),
            )
            .child(step(
                "3",
                "Application restrictions — оставьте «None» (для портативной программы ограничения по сайтам/IP не нужны).",
            ))
            .child(step(
                "4",
                "Синий блок про «Service account required» / Gemini можно игнорировать — это не про Diskorust.",
            ))
            .child(step(
                "5",
                "Нажмите «Create». Появится ключ вида AIza… — нажмите «Copy» (скопируйте его целиком).",
            ));

        let sec4 = section("4. Вставьте ключ в Diskorust")
            .child(step(
                "1",
                "Закройте это окно кнопкой «Закрыть» (настройки останутся открыты).",
            ))
            .child(step(
                "2",
                "В «Настройки» → «Подключение» → карточка «Google Диск» вставьте скопированный ключ в поле и нажмите «Сохранить».",
            ))
            .child(step(
                "3",
                if cfg!(target_os = "macos") {
                    "Статус должен стать «API-ключ сохранён». Ключ хранится в связке ключей macOS (Keychain), а не в state.db, и сохраняется после перезапуска программы. Удалить его можно кнопкой «Удалить»."
                } else {
                    "Статус должен стать «API-ключ сохранён». Ключ хранится в диспетчере учётных данных Windows, а не в state.db, и сохраняется после перезапуска программы. Удалить его можно кнопкой «Удалить»."
                },
            ));

        let sec5 = section("5. Что можно скачивать и возможные ошибки")
            .child(
                div()
                    .whitespace_normal()
                    .child("Поддерживаются только публичные ссылки Google Диска, открытые «для всех, у кого есть ссылка»: файлы (drive.google.com/file/d/…) и папки (drive.google.com/drive/folders/…). Приватные файлы и доступ по email не поддерживаются — они не найдутся (ошибка «файл или папка не найдены»)."),
            )
            .child(
                div()
                    .whitespace_normal()
                    .child("Обычные файлы качаются с докачкой, паузой/продолжением, проверкой MD5 и многопоточностью; папки обходятся рекурсивно, работают «Проверить новые файлы» и автопроверка. Документы Google (Документы, Таблицы, Презентации) и ярлыки пропускаются; если корень ссылки — такой документ или ярлык, задача завершится понятной ошибкой."),
            )
            .child(
                div()
                    .whitespace_normal()
                    .child("«API-ключ Google не принят» — проверьте, что ключ скопирован целиком, Google Drive API включён в этом же проекте и в «API restrictions» выбран Google Drive API. Ключ можно пересоздать: APIs & Services → Credentials → ваш ключ → удалить и создать новый."),
            )
            .child(
                div()
                    .whitespace_normal()
                    .child("«Google временно ограничил скачивание этого файла (квота Google)» — это ограничение Google на конкретный популярный файл, ключ тут не поможет; попробуйте скачать позже (обычно в течение суток)."),
            )
            .child(
                div()
                    .whitespace_normal()
                    .child("Лимиты Google Drive API для одного пользователя с запасом покрывают обычное скачивание; ключ можно не ограничивать по IP/сайтам. Не публикуйте ключ и не пересылайте его посторонним — при утечке удалите ключ в консоли и создайте новый."),
            );

        let scroll_handle = &self.google_help_scroll;
        let body = div()
            .id("google-help-scroll")
            .relative()
            .w_full()
            .max_h(px(540.))
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(
                div()
                    .id("google-help-scroll-area")
                    .size_full()
                    .flex()
                    .flex_col()
                    .overflow_y_scroll()
                    .track_scroll(scroll_handle)
                    .child(
                        div()
                            .id("google-help-content")
                            .flex_none()
                            .h_auto()
                            .min_h_full()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .pr_3()
                            .text_xs()
                            .text_color(pal.text)
                            .child(sec1)
                            .child(sec2)
                            .child(sec3)
                            .child(sec4)
                            .child(sec5),
                    ),
            )
            .child(
                div().absolute().inset_0().child(
                    Scrollbar::vertical(scroll_handle)
                        .id("google-help-scrollbar")
                        .mode(ScrollbarMode::Always)
                        .styles(|styles| {
                            styles
                                .track(|s| s.bg(pal.border_soft).width(px(10.)))
                                .thumb(|s| {
                                    s.bg(pal.muted).width(px(6.)).inset(px(2.)).radius(px(3.))
                                })
                                .thumb_hover(|s| {
                                    s.bg(pal.accent_text)
                                        .width(px(8.))
                                        .inset(px(1.))
                                        .radius(px(4.))
                                })
                                .thumb_active(|s| {
                                    s.bg(pal.accent).width(px(8.)).inset(px(1.)).radius(px(4.))
                                })
                        })
                        .viewport_from_layout(),
                ),
            );

        div()
            .id("google-help-backdrop")
            .absolute()
            .top_0()
            .left_0()
            .w_full()
            .h_full()
            .bg(hsla(0., 0., 0., 0.45))
            .flex()
            .items_center()
            .justify_center()
            .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                this.google_help_open = false;
                cx.notify();
            }))
            .child(
                div()
                    .id("google-help-panel")
                    .on_click(cx.listener(|_, _: &ClickEvent, _w, cx| cx.stop_propagation()))
                    .w(px(640.))
                    .max_w(relative(0.92))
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
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .text_base()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("Как получить API-ключ Google Диска"),
                            )
                            .child(Button::new("google-help-close").label("Закрыть").on_click(
                                cx.listener(|this, _: &ClickEvent, _w, cx| {
                                    this.google_help_open = false;
                                    cx.notify();
                                }),
                            )),
                    )
                    .child(body),
            )
            .into_any_element()
    }
}
