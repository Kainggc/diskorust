//! Отрисовка левой панели: список задач (карточки, стрелки паузы, ПКМ-меню).

use crate::Root;
use crate::prelude::*;
use crate::theme::*;
use crate::util::*;

/// Круглая кнопка управления всеми задачами — в стиле кнопок карточек.
fn queue_round_button(
    id: &'static str,
    aria: &'static str,
    tip: &'static str,
    icon_svg: &'static [u8],
    pal: &Pal,
    dark: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let (btn_bg, btn_border, icon_fg, hover_bg, hover_border) = if dark {
        (
            pal.accent,
            pal.accent,
            pal.accent_fg,
            pal.accent.opacity(0.85),
            pal.accent,
        )
    } else {
        (
            pal.button_bg,
            pal.field_border,
            pal.text,
            pal.button_hover,
            pal.accent_text,
        )
    };
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(aria)
        .tooltip(move |window, cx| {
            gpui_kit::component::tooltip::Tooltip::new(tip).build(window, cx)
        })
        .cursor_pointer()
        .flex_none()
        .w(px(30.))
        .h(px(30.))
        .rounded_full()
        .border_1()
        .border_color(btn_border)
        .bg(btn_bg)
        .flex()
        .items_center()
        .justify_center()
        .hover(move |s| s.bg(hover_bg).border_color(hover_border))
        .child(
            Icon::default()
                .data(icon_svg)
                .with_size(px(15.))
                .text_color(icon_fg),
        )
        .on_click(on_click)
        .into_any_element()
}

impl Root {
    pub(crate) fn render_master(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = active_theme();
        let dark = theme.is_dark();
        let pal = palette(theme);
        let mut list = div()
            .id("task-list")
            .flex()
            .flex_col()
            .gap_1()
            .flex_initial()
            .min_h_0()
            .overflow_y_scroll();
        if self.tasks.is_empty() {
            list = list.child(
                div()
                    .p_4()
                    .text_color(pal.muted)
                    .child("Задач пока нет. Вставьте ссылку в шапке и нажмите «Скачать»."),
            );
        }
        for (i, t) in self.tasks.iter().enumerate() {
            let sel_id = t.id.clone();
            let selected = self.selected.as_deref() == Some(t.id.as_str());
            let pct = t.progress_fraction() * 100.0;
            let status = t.status;
            let sc = task_status_color(status, pal);
            let title = if self.privacy_mode {
                format!("Задача {}", i + 1)
            } else {
                task_title(t)
            };
            let click =
                cx.listener(move |this, _: &ClickEvent, _w, cx| this.select(sel_id.clone(), cx));

            // Плашка типа задачи: скачивание — стрелка вниз, выгрузка — вверх.
            // В «Светлой мяте» и «Тёмной неон» это контрастные залитые бейджи с трафаретными
            // стрелками (в «Светлой мяте» — глубокий бирюзовый и мята, в «Тёмной неон» —
            // бирюзовый и розовый).
            let is_upload_task = t.kind == yd_core::TaskKind::Upload;
            let (badge_bg, badge_fg, badge_svg) = if is_upload_task {
                if pal.tray_badge_icons {
                    (
                        pal.upload_badge_bg,
                        pal.upload_badge_fg,
                        ICON_UPLOAD_TRAY_SVG,
                    )
                } else {
                    (pal.upload_badge_bg, pal.upload_badge_fg, ICON_UP_SVG)
                }
            } else if pal.tray_badge_icons {
                (
                    pal.download_badge_bg,
                    pal.download_badge_fg,
                    ICON_DOWNLOAD_TRAY_SVG,
                )
            } else {
                (pal.download_badge_bg, pal.download_badge_fg, ICON_DOWN_SVG)
            };
            let badge = div()
                .flex_none()
                .w(px(22.))
                .h(px(22.))
                .rounded(px(7.))
                .bg(badge_bg)
                .flex()
                .items_center()
                .justify_center()
                .child(
                    Icon::default()
                        .data(badge_svg)
                        .with_size(px(if pal.tray_badge_icons { 14. } else { 12. }))
                        .text_color(badge_fg),
                );

            // Строка 1: текст статуса — только там, где он не читается по кнопке
            // (у «качается» и «паузы» состояние показывает иконка ⏸/▶).
            let show_status = !matches!(status, TaskStatus::Running | TaskStatus::Paused);
            let status_label = if status == TaskStatus::Queued {
                match self.queue.waiting.iter().position(|id| id == &t.id) {
                    Some(pos) => format!("в очереди · {}-й", pos + 1),
                    None => "в очереди".to_string(),
                }
            } else {
                task_status_text(status, t.kind == yd_core::TaskKind::Upload).to_string()
            };
            let mut line = div().flex().flex_row().items_center().gap_2().child(badge);
            if show_status {
                line = line.child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .whitespace_nowrap()
                        .text_color(sc)
                        .child(status_label),
                );
            }
            line = line.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(pal.text)
                    .child(title.clone()),
            );
            // Автопроверка новых файлов включена: значок обновления + интервал
            // рядом с названием задачи (видно в левой панели).
            if t.auto_rescan_enabled {
                line = line.child(
                    div()
                        .flex_none()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(2.))
                        .h(px(18.))
                        .px(px(5.))
                        .rounded(px(9.))
                        .bg(pal.mark_bg)
                        .child(
                            Icon::default()
                                .data(ICON_REFRESH_SVG)
                                .with_size(px(12.))
                                .text_color(pal.mark_fg),
                        )
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.mark_fg)
                                .child(format!("{}м", t.auto_rescan_interval_minutes.max(1))),
                        ),
                );
            }
            line = line.child(
                div()
                    .text_xs()
                    .text_color(pal.muted)
                    .child(format!("{}%", pct as i32)),
            );

            let body = div()
                .flex()
                .flex_col()
                .gap_1()
                .flex_1()
                .min_w_0()
                .child(line)
                .child(
                    Progress::new(SharedString::from(format!("p-{i}")))
                        .value(pct)
                        .color(sc),
                )
                .child({
                    // Объём в списке — всегда в ГБ; справа у активных — скорость.
                    let speed = if t.status.is_active() {
                        match self.list_spec.get(&t.id) {
                            Some((_, _, bps)) if *bps > 0.0 => {
                                let v = bps * 8.0 / 1_000_000.0;
                                if v >= 100.0 {
                                    format!("{v:.0} Мбит/с")
                                } else {
                                    format!("{v:.1} Мбит/с")
                                }
                            }
                            _ => String::new(),
                        }
                    } else {
                        String::new()
                    };
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .text_xs()
                        .text_color(pal.muted)
                        .child(div().flex_1().min_w_0().truncate().child(format!(
                            "{} / {} файлов · {} / {}",
                            t.done_files,
                            t.total_files,
                            fmt_gb(t.done_bytes),
                            fmt_gb(t.total_bytes)
                        )))
                        .child(div().whitespace_nowrap().child(speed))
                });

            let mut row = div()
                .id(SharedString::from(format!("task-row-{i}")))
                .cursor_pointer()
                .p_2()
                .rounded(px(9.))
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .hover(|s| s.bg(pal.card))
                .on_click(click)
                .child(body);

            // Круглая кнопка «пауза / продолжить» (утверждённый вариант B):
            // тёмная тема — жёлтая заливка с тёмной иконкой, светлая — белая с рамкой.
            let is_active = matches!(
                status,
                TaskStatus::Queued
                    | TaskStatus::Scanning
                    | TaskStatus::Running
                    | TaskStatus::Verifying
            );
            if is_active || status == TaskStatus::Paused {
                let tid = t.id.clone();
                let tname = title.clone();
                let resume = status == TaskStatus::Paused;
                let icon_svg: &'static [u8] = if resume {
                    ICON_PLAY_SVG
                } else {
                    ICON_PAUSE_SVG
                };
                let (btn_bg, btn_border, icon_fg, hover_bg, hover_border) = if dark {
                    (
                        pal.accent,
                        pal.accent,
                        pal.accent_fg,
                        pal.accent.opacity(0.85),
                        pal.accent,
                    )
                } else {
                    (
                        pal.button_bg,
                        pal.field_border,
                        pal.text,
                        pal.button_hover,
                        pal.accent_text,
                    )
                };
                let toggle = div()
                    .id(SharedString::from(format!("task-toggle-{i}")))
                    .role(Role::Button)
                    .aria_label(SharedString::from(if resume {
                        "Продолжить"
                    } else {
                        "Пауза"
                    }))
                    .cursor_pointer()
                    .flex_none()
                    .w(px(30.))
                    .h(px(30.))
                    .rounded_full()
                    .border_1()
                    .border_color(btn_border)
                    .bg(btn_bg)
                    .flex()
                    .items_center()
                    .justify_center()
                    .hover(move |s| s.bg(hover_bg).border_color(hover_border))
                    .child(
                        Icon::default()
                            .data(icon_svg)
                            .with_size(px(15.))
                            .text_color(icon_fg),
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                        cx.stop_propagation();
                        let tid = tid.clone();
                        let ok = if resume {
                            format!("Продолжено: {tname}")
                        } else {
                            format!("Пауза: {tname}")
                        };
                        this.act(ok, move |svc| async move {
                            if resume {
                                svc.resume(&tid).await.map_err(|e| e.to_string())
                            } else {
                                svc.pause(&tid).await.map_err(|e| e.to_string())
                            }
                        });
                        cx.notify();
                    }));
                row = row.child(toggle);
            }

            row = if selected {
                row.bg(pal.selected_bg)
                    .border_1()
                    .border_color(pal.selected_border)
            } else {
                row.bg(pal.panel)
            };
            // Контекстное меню по ПКМ: все действия задачи без перехода в деталь.
            let row = {
                let menu_ent = cx.entity();
                let m_id = t.id.clone();
                let m_title = title.clone();
                let m_upload = is_upload_task;
                let m_published = self.public_links.contains_key(&t.id);
                let m_pub_url = self
                    .public_links
                    .get(&t.id)
                    .and_then(|v| v.first())
                    .map(|l| l.url.clone());
                let m_dir = t.dest_dir.clone();
                let m_flags = self.task_flags.get(&t.id).copied().unwrap_or_default();
                let m_status = status;
                let m_waiting_pos = self.queue.waiting.iter().position(|id| id == &t.id);
                row.context_menu(move |mut menu, _, _| {
                    let e = menu_ent.clone();
                    let id = m_id.clone();
                    let name = m_title.clone();
                    if m_status == TaskStatus::Queued {
                        if matches!(m_waiting_pos, Some(p) if p > 0) {
                            let (e1, id1, name1) = (e.clone(), id.clone(), name.clone());
                            menu = menu.item(PopupMenuItem::new("В начало очереди").on_click(
                                move |_, _w, cx: &mut App| {
                                    let (e1, id1, name1) = (e1.clone(), id1.clone(), name1.clone());
                                    e1.update(cx, |this, cx| {
                                        this.act(
                                            format!("В начало очереди: {name1}"),
                                            move |svc| async move {
                                                svc.promote_task(&id1)
                                                    .map_err(|err| err.to_string())
                                            },
                                        );
                                        cx.notify();
                                    });
                                },
                            ));
                        }
                        let (e1, id1, name1) = (e.clone(), id.clone(), name.clone());
                        menu = menu.item(PopupMenuItem::new("Запустить сейчас").on_click(
                            move |_, _w, cx: &mut App| {
                                let (e1, id1, name1) = (e1.clone(), id1.clone(), name1.clone());
                                e1.update(cx, |this, cx| {
                                    this.confirm_start_now = Some((id1, name1));
                                    cx.notify();
                                });
                            },
                        ));
                    }
                    if m_status.is_active() {
                        let (e1, id1, name1) = (e.clone(), id.clone(), name.clone());
                        menu = menu.item(PopupMenuItem::new("Пауза").on_click(
                            move |_, _w, cx: &mut App| {
                                let (e1, id1, name1) = (e1.clone(), id1.clone(), name1.clone());
                                e1.update(cx, |this, cx| {
                                    this.act(format!("Пауза: {name1}"), move |svc| async move {
                                        svc.pause(&id1).await.map_err(|err| err.to_string())
                                    });
                                    cx.notify();
                                });
                            },
                        ));
                    }
                    let menu_resume = (m_status == TaskStatus::Paused
                        || m_status == TaskStatus::Failed)
                        || (m_status == TaskStatus::Completed && !m_upload && m_flags.can_resume);
                    if menu_resume {
                        let (e1, id1, name1) = (e.clone(), id.clone(), name.clone());
                        let resume_label = if m_status == TaskStatus::Completed {
                            "Докачать"
                        } else {
                            "Продолжить"
                        };
                        menu = menu.item(PopupMenuItem::new(resume_label).on_click(
                            move |_, _w, cx: &mut App| {
                                let (e1, id1, name1) = (e1.clone(), id1.clone(), name1.clone());
                                e1.update(cx, |this, cx| {
                                    this.act(
                                        format!("Продолжено: {name1}"),
                                        move |svc| async move {
                                            svc.resume(&id1).await.map_err(|err| err.to_string())
                                        },
                                    );
                                    cx.notify();
                                });
                            },
                        ));
                    }
                    if !m_upload
                        && matches!(
                            m_status,
                            TaskStatus::Completed
                                | TaskStatus::Paused
                                | TaskStatus::Failed
                                | TaskStatus::Running
                        )
                    {
                        let (e1, id1, name1) = (e.clone(), id.clone(), name.clone());
                        menu = menu.item(PopupMenuItem::new("Проверить новые файлы").on_click(
                            move |_, _w, cx: &mut App| {
                                let (e1, id1, name1) = (e1.clone(), id1.clone(), name1.clone());
                                e1.update(cx, |this, cx| {
                                    this.rescan_task(id1, name1, cx);
                                });
                            },
                        ));
                    }
                    if !m_status.is_active()
                        && !m_upload
                        && !matches!(m_status, TaskStatus::Queued | TaskStatus::Scanning)
                    {
                        let e1 = e.clone();
                        let dir = m_dir.clone();
                        menu = menu.item(PopupMenuItem::new("Открыть папку").on_click(
                            move |_, _w, cx: &mut App| {
                                let (e1, dir) = (e1.clone(), dir.clone());
                                e1.update(cx, |this, cx| {
                                    this.open_folder(dir, cx);
                                });
                            },
                        ));
                    }
                    let has_done = m_flags.has_done;
                    if !m_status.is_active() && !m_upload && has_done {
                        let (e1, id1, name1) = (e.clone(), id.clone(), name.clone());
                        menu = menu.item(PopupMenuItem::new("Проверить хэши").on_click(
                            move |_, _w, cx: &mut App| {
                                let (e1, id1, name1) = (e1.clone(), id1.clone(), name1.clone());
                                e1.update(cx, |this, cx| {
                                    this.act(
                                        format!("Проверка хэшей запущена: {name1}"),
                                        move |svc| async move {
                                            svc.verify(&id1).await.map_err(|err| err.to_string())
                                        },
                                    );
                                    cx.notify();
                                });
                            },
                        ));
                    }
                    if m_upload && m_status == TaskStatus::Completed {
                        let (e1, id1) = (e.clone(), id.clone());
                        menu = menu.item(PopupMenuItem::new("Получить ссылку").on_click(
                            move |_, _w, cx: &mut App| {
                                let (e1, id1) = (e1.clone(), id1.clone());
                                e1.update(cx, |this, cx| {
                                    this.request_publish(id1, cx);
                                });
                            },
                        ));
                        let e2 = e.clone();
                        let dir = m_dir.clone();
                        menu = menu.item(PopupMenuItem::new("Открыть папку").on_click(
                            move |_, _w, cx: &mut App| {
                                let (e2, dir) = (e2.clone(), dir.clone());
                                e2.update(cx, |this, cx| {
                                    this.open_folder(dir, cx);
                                });
                            },
                        ));
                        if let Some(url) = &m_pub_url {
                            let e3 = e.clone();
                            let u = url.clone();
                            menu = menu.item(PopupMenuItem::new("Открыть ссылку").on_click(
                                move |_, _w, cx: &mut App| {
                                    let (e3, u) = (e3.clone(), u.clone());
                                    e3.update(cx, |this, cx| {
                                        this.open_url(u, cx);
                                    });
                                },
                            ));
                        }
                        if m_published {
                            let (e1, id1) = (e.clone(), id.clone());
                            menu = menu.item(PopupMenuItem::new("Снять с публикации").on_click(
                                move |_, _w, cx: &mut App| {
                                    let (e1, id1) = (e1.clone(), id1.clone());
                                    e1.update(cx, |this, cx| {
                                        this.request_unpublish(id1, cx);
                                    });
                                },
                            ));
                        }
                    }
                    let (e1, id1, name1) = (e.clone(), id.clone(), name.clone());
                    menu = menu.item(PopupMenuItem::new("Удалить").on_click(
                        move |_, _w, cx: &mut App| {
                            let (e1, id1, name1) = (e1.clone(), id1.clone(), name1.clone());
                            e1.update(cx, |this, cx| {
                                this.confirm_delete = Some((id1, name1, false));
                                cx.notify();
                            });
                        },
                    ));
                    if !m_upload {
                        let (e1, id1, name1) = (e.clone(), id.clone(), name.clone());
                        menu = menu.item(PopupMenuItem::new("Удалить вместе с файлами").on_click(
                            move |_, _w, cx: &mut App| {
                                let (e1, id1, name1) = (e1.clone(), id1.clone(), name1.clone());
                                e1.update(cx, |this, cx| {
                                    this.confirm_delete = Some((id1, name1, true));
                                    cx.notify();
                                });
                            },
                        ));
                    }
                    menu
                })
            };
            list = list.child(row);
        }
        let drop_big = self.tasks.len() <= 2;
        let show_drop = self.show_drop_zone;
        let tasks_wrap = {
            let wrap = div().flex().flex_col().min_h_0().px_2().pb_2();
            let wrap = if show_drop {
                wrap.flex_initial()
            } else {
                wrap.flex_1()
            };
            wrap.child(list)
        };
        let mut panel = div()
            .w_full()
            .h_full()
            .min_w_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(pal.panel)
            .child(
                div()
                    .px_4()
                    .pt_3()
                    .pb_2()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.muted)
                                    .child(format!("ЗАДАЧИ · {}", self.tasks.len())),
                            )
                            .child(div().flex_1())
                            .child(
                                if !self.queue.active.is_empty() || !self.queue.waiting.is_empty() {
                                    div()
                                        .text_xs()
                                        .text_color(pal.muted)
                                        .child(format!(
                                            "в работе {} · в очереди {}",
                                            self.queue.active.len(),
                                            self.queue.waiting.len()
                                        ))
                                        .into_any_element()
                                } else {
                                    div().into_any_element()
                                },
                            ),
                    )
                    .child(self.render_queue_all_controls(cx)),
            )
            .child(tasks_wrap);
        if show_drop {
            // Сюда перетаскивают файлы/папки из проводника (или клик — выбрать вручную).
            // Гибкая зона: растёт на свободную высоту (задача 0–2 — с крупным значком),
            // при большом списке сжимается до 116 px и не пропадает.
            panel = panel.child(
                div()
                    .id("drop-hint")
                    .cursor_pointer()
                    .mx_2()
                    .mb_2()
                    .px_3()
                    .flex_grow(1.0)
                    .flex_shrink_0()
                    .flex_basis(px(116.0))
                    .min_h(px(116.0))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_1()
                    .rounded(px(10.))
                    .border_1()
                    .border_dashed()
                    .border_color(pal.field_border)
                    .bg(pal.card)
                    .text_xs()
                    .text_color(pal.muted)
                    .hover(|s| s.border_color(pal.accent_text))
                    .on_click(
                        cx.listener(|this, _: &ClickEvent, _w, cx| this.open_upload(None, cx)),
                    )
                    .child(
                        Icon::default()
                            .data(ICON_UPLOAD_TRAY_SVG)
                            .with_size(px(if drop_big { 44. } else { 34. }))
                            .text_color(pal.muted),
                    )
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text)
                            .child("Перетащите файлы или папки сюда"),
                    )
                    .child("Выгрузка (Только на Яндекс.Диск)")
                    .child("или нажмите, чтобы выбрать"),
            );
        }
        panel.into_any_element()
    }

    /// Круглые кнопки «пауза / продолжить» для всех задач — в том же стиле,
    /// что и у карточек, с подписью «для всех задач» рядом.
    fn render_queue_all_controls(&self, cx: &mut Context<Self>) -> AnyElement {
        let has_running = !self.queue.active.is_empty() || !self.queue.waiting.is_empty();
        let has_paused = self.tasks.iter().any(|t| t.status == TaskStatus::Paused);
        if !has_running && !has_paused {
            return div().into_any_element();
        }
        let theme = active_theme();
        let dark = theme.is_dark();
        let pal = palette(theme);
        let mut row = div().flex().flex_row().items_center().gap_2().flex_wrap();
        if has_running {
            row = row.child(queue_round_button(
                "queue-pause-all",
                "Пауза для всех задач",
                "Пауза всех: остановить активные и ожидающие задачи (недокачанные файлы сохранятся)",
                ICON_PAUSE_SVG,
                &pal,
                dark,
                cx.listener(|this, _: &ClickEvent, _w, cx| this.pause_all_tasks(cx)),
            ));
        }
        if has_paused {
            row = row.child(queue_round_button(
                "queue-resume-all",
                "Продолжить для всех задач",
                "Продолжить все: запустить все задачи, стоящие на паузе",
                ICON_PLAY_SVG,
                &pal,
                dark,
                cx.listener(|this, _: &ClickEvent, _w, cx| this.resume_all_tasks(cx)),
            ));
        }
        row = row.child(
            div()
                .text_xs()
                .text_color(pal.muted)
                .child("для всех задач"),
        );
        row.into_any_element()
    }
}
