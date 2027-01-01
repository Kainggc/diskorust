//! Отрисовка шапки окна и нижней панели журнала.

use crate::Root;
use crate::icon_image;
use crate::prelude::*;
use crate::theme::*;
use crate::util::*;

impl Root {
    pub(crate) fn render_header(&self, cx: &mut Context<Self>) -> AnyElement {
        let pal = palette(active_theme());
        // Вся шапка — одна панель: логотип и название, поле ссылки с кнопками,
        // затем растяжка и «Настройки» (подключение — в полоске журнала).
        let mut header = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            // Логотип выровнен по левому краю карточек задач в списке слева:
            // у списка px_2 (8 px), поэтому левый отступ шапки тоже 8 px.
            .pl(px(8.))
            .pr(px(16.))
            .h(px(56.))
            .w_full()
            .min_w_0()
            .bg(pal.panel)
            .border_b_1()
            .border_color(pal.border)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(
                        img(icon_image())
                            .w(px(36.))
                            .h(px(36.))
                            .rounded(px(9.)),
                    )
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::BOLD)
                            .text_color(pal.text)
                            .whitespace_nowrap()
                            .child("Diskorust"),
                    ),
            )
            .child(
                div()
                    .id("url-wrap")
                    .w(px(390.))
                    .min_w_0()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|_, _: &MouseDownEvent, _w, cx| cx.stop_propagation()),
                    )
                    .child(if self.privacy_mode {
                        div()
                            .w_full()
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
                            .child(PRIVACY_URL)
                            .into_any_element()
                    } else {
                        Input::new(&self.url_input).into_any_element()
                    }),
            )
            .child(
                Button::new("dest-browse")
                    .label("Куда сохранить…")
                    .tooltip("Папка, куда скачается следующая ссылка. По умолчанию — папка из настроек. Сбросить выбор — крестик рядом с путём.")
                    .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                        this.pick_folder(PickKind::TaskDest);
                        cx.notify();
                    })),
            );
        if let Some(d) = &self.dest_choice {
            header = header.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .max_w(px(220.))
                    .child(
                        div()
                            .id("dest-path")
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .text_color(pal.muted)
                            .tooltip({
                                let full = if self.privacy_mode {
                                    PRIVACY_PATH.to_string()
                                } else {
                                    d.display().to_string()
                                };
                                move |window, cx| {
                                    gpui_kit::component::tooltip::Tooltip::new(full.clone())
                                        .build(window, cx)
                                }
                            })
                            .child(if self.privacy_mode {
                                format!("→ {PRIVACY_PATH}")
                            } else {
                                format!("→ {}", ellipsize_start(&d.display().to_string(), 30))
                            }),
                    )
                    .child(
                        Button::new("dest-reset")
                            .ghost()
                            .label("×")
                            .tooltip("Сбросить выбранную папку — скачивать в папку по умолчанию")
                            .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                this.dest_choice = None;
                                cx.notify();
                            })),
                    ),
            );
        }
        header = header
            .child(Button::new("add").primary().label("Скачать").on_click(
                cx.listener(|this, _ev: &ClickEvent, window, cx| this.on_add(window, cx)),
            ))
            .child(
                Button::new("upload")
                    .label("Выгрузить на Диск…")
                    .on_click(cx.listener(|this, _ev: &ClickEvent, _window, cx| {
                        this.open_upload(None, cx);
                    })),
            );
        if self.sound_playing {
            header = header.child(
                Button::new("stop-sound")
                    .label("Выключить звук")
                    .tooltip("Остановить звук уведомления")
                    .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                        crate::sound::stop_notification();
                        this.sound_playing = false;
                        cx.notify();
                    })),
            );
        }
        header
            .child(div().flex_1())
            .child(Button::new("settings").ghost().label("Настройки").on_click(
                cx.listener(|this, _: &ClickEvent, window, cx| this.open_settings(window, cx)),
            ))
            .into_any_element()
    }

    /// Сворачиваемый журнал действий внизу окна (новые записи сверху).
    /// В его полоске — информация о подключении; перепроверка и показ IP —
    /// по правой кнопке мыши, чтобы не мешать клику по полоске (свернуть/развернуть).
    pub(crate) fn render_log(&self, cx: &mut Context<Self>) -> AnyElement {
        let pal = palette(active_theme());
        let open = self.log_open;
        let conn_text = if self.privacy_mode {
            "Подключение к ЯД: скрыто".to_string()
        } else {
            match self.conn.lock().unwrap().as_ref() {
                None => "Подключение к ЯД: проверка…".to_string(),
                Some(Ok(c)) => {
                    let mut t = c.summary_ru();
                    if self.show_ip.get() {
                        t.push_str(&format!(" · IP {}", c.ip));
                    }
                    t
                }
                Some(Err(_)) => "Подключение к ЯД: не удалось определить".to_string(),
            }
        };
        let show_ip_label = if self.show_ip.get() {
            "Скрыть IP"
        } else {
            "Показать IP"
        };
        let conn_entity = cx.entity();
        let header = div()
            .id("log-header")
            .cursor_pointer()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .px_4()
            .py_2()
            .hover(|s| s.bg(pal.card))
            .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| this.toggle_log(cx)))
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(pal.muted)
                    .child(format!("ЖУРНАЛ · {}", self.log.len())),
            )
            .child(div().flex_1())
            .child(
                div()
                    .id("conn")
                    .px_2()
                    .py_1()
                    .rounded(px(8.))
                    .text_xs()
                    .text_color(pal.muted)
                    .truncate()
                    .hover(|s| s.text_color(pal.text))
                    .child(conn_text)
                    .context_menu(move |menu, _, _| {
                        let ent = conn_entity.clone();
                        let ent_ip = conn_entity.clone();
                        menu.item(PopupMenuItem::new("Проверить подключение").on_click(
                            move |_, _window, cx: &mut App| {
                                ent.update(cx, |this, cx| {
                                    this.request_connection();
                                    cx.notify();
                                });
                            },
                        ))
                        .item(PopupMenuItem::new(show_ip_label).on_click(
                            move |_, _, cx: &mut App| {
                                ent_ip.update(cx, |this, cx| this.toggle_show_ip(cx));
                            },
                        ))
                    }),
            )
            .child(div().text_xs().text_color(pal.muted).child(if open {
                "Свернуть"
            } else {
                "Развернуть"
            }));
        let mut panel = div()
            .w_full()
            .flex()
            .flex_col()
            .bg(pal.panel)
            .border_t_1()
            .border_color(pal.border)
            .child(header);
        if open {
            let mut list = div()
                .id("log-list")
                .flex()
                .flex_col()
                .h(px(self.log_height))
                .w_full()
                .overflow_y_scroll()
                .px_4()
                .pb_2();
            if self.log.is_empty() {
                list = list.child(div().text_xs().text_color(pal.muted).child("Пока пусто."));
            }
            for e in &self.log {
                let log_text = if self.privacy_mode {
                    if e.error {
                        "Ошибка (подробности скрыты)".to_string()
                    } else {
                        "Событие журнала (подробности скрыты)".to_string()
                    }
                } else {
                    e.text.clone()
                };
                list = list.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_start()
                        .gap_2()
                        .py_1()
                        .child(
                            div()
                                .w(px(56.))
                                .flex_none()
                                .font_family("Consolas")
                                .text_xs()
                                .text_color(pal.muted)
                                .child(e.time.clone()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_xs()
                                .whitespace_normal()
                                .text_color(if e.error { pal.err } else { pal.text })
                                .child(log_text),
                        ),
                );
            }
            // Полоса-разделитель над журналом: тянется мышью, высота запоминается.
            panel = panel
                .child(
                    div()
                        .id("log-resize")
                        .w_full()
                        .h(px(6.))
                        .cursor_row_resize()
                        .bg(pal.panel)
                        .border_b_1()
                        .border_color(pal.border)
                        .hover(|s| s.bg(pal.accent_text))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, ev: &MouseDownEvent, _w, cx| {
                                this.log_drag = Some((f32::from(ev.position.y), this.log_height));
                                cx.stop_propagation();
                            }),
                        ),
                )
                .child(list);
        }
        panel.into_any_element()
    }
}
