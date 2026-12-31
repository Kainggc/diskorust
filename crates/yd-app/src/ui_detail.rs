//! Отрисовка правой панели: деталь задачи — статистика, файлы (дерево
//! папок с галками «не скачивать», окно «Показать ещё»), ряд действий.

use crate::Root;
use crate::prelude::*;
use crate::snapshot::*;
use crate::theme::*;
use crate::util::*;

/// Подсказка у поля интервала автопроверки.
const AUTO_RESCAN_HINT: &str = "1–2 мин — слишком часто: на большой папке риск ограничений Яндекса (429). Лучше 15 минут и больше.";
/// Предупреждение под полем, когда выбран слишком частый интервал.
const AUTO_RESCAN_FREQ_WARNING: &str = "Слишком частый интервал: на большой публичной папке программа будет почти непрерывно обходить список файлов и может получить ограничение частоты запросов (429). Для больших папок лучше 15 минут и больше.";

impl Root {
    /// Перепроверить публичную ссылку задачи на новые файлы (в фоне).
    /// Активная задача на время обхода приостанавливается, затем продолжается.
    pub(crate) fn rescan_task(&mut self, id: String, name: String, cx: &mut Context<Self>) {
        self.push_log(format!("Проверяю новые файлы: {name}…"));
        let svc = self.svc.clone();
        let pending = self.pending_msg.clone();
        self.rt.spawn(async move {
            let m = match svc.rescan_download(&id).await {
                Ok(r) if r.added_files > 0 => format!(
                    "Новые файлы: {name} — добавлено {}, скачивание запущено.",
                    r.added_files
                ),
                Ok(_) => format!("Проверка новых файлов: {name} — новых файлов нет."),
                Err(e) => format!("Ошибка: проверка новых файлов: {e}"),
            };
            pending.lock().unwrap().push(m);
        });
        cx.notify();
    }

    /// Включить/выключить автопроверку новых файлов у задачи (в фоне).
    pub(crate) fn set_auto_rescan_task(
        &mut self,
        id: String,
        name: String,
        enabled: bool,
        interval: u32,
        cx: &mut Context<Self>,
    ) {
        let interval = interval.clamp(
            yd_core::AUTO_RESCAN_MIN_MINUTES,
            yd_core::AUTO_RESCAN_MAX_MINUTES,
        );
        let ok_msg = if enabled {
            format!("Автопроверка новых файлов: {name} — каждые {interval} мин.")
        } else {
            format!("Автопроверка новых файлов выключена: {name}.")
        };
        let svc = self.svc.clone();
        let pending = self.pending_msg.clone();
        let tx = self.snap_tx.clone();
        self.rt.spawn(async move {
            match svc.set_auto_rescan(&id, enabled, Some(interval)) {
                Ok(_) => pending.lock().unwrap().push(ok_msg),
                Err(e) => pending
                    .lock()
                    .unwrap()
                    .push(format!("Ошибка: автопроверка: {e}")),
            }
            let _ = tx.send(());
        });
        cx.notify();
    }

    /// Применить введённый интервал автопроверки (Enter или потеря фокуса).
    pub(crate) fn apply_auto_interval(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sel) = self.selected.clone() else {
            return;
        };
        if self.auto_min_task.as_deref() != Some(sel.as_str()) {
            return;
        }
        let Some(detail) = self.detail.as_ref() else {
            return;
        };
        if detail.task.id != sel
            || detail.task.kind != TaskKind::Download
            || !matches!(detail.task.source, yd_core::TaskSource::PublicLink { .. })
            || detail.task.status == TaskStatus::Canceled
        {
            return;
        }
        let t = detail.task.clone();
        let raw = self.auto_min_input.read(cx).value().trim().to_string();
        let parsed = raw.parse::<u32>().ok();
        let interval = match parsed {
            Some(v)
                if (yd_core::AUTO_RESCAN_MIN_MINUTES..=yd_core::AUTO_RESCAN_MAX_MINUTES)
                    .contains(&v) =>
            {
                v
            }
            _ => {
                self.push_log(format!(
                    "Интервал автопроверки: введите число от {} до {} минут.",
                    yd_core::AUTO_RESCAN_MIN_MINUTES,
                    yd_core::AUTO_RESCAN_MAX_MINUTES
                ));
                let cur = t
                    .auto_rescan_interval_minutes
                    .clamp(
                        yd_core::AUTO_RESCAN_MIN_MINUTES,
                        yd_core::AUTO_RESCAN_MAX_MINUTES,
                    )
                    .to_string();
                self.auto_min_input
                    .update(cx, |st, cx| st.set_value(cur, window, cx));
                return;
            }
        };
        if interval == t.auto_rescan_interval_minutes {
            return;
        }
        self.auto_min_input
            .update(cx, |st, cx| st.set_value(interval.to_string(), window, cx));
        self.set_auto_rescan_task(
            t.id.clone(),
            crate::util::task_title(&t),
            t.auto_rescan_enabled,
            interval,
            cx,
        );
    }

    /// Инлайн-панель «Автопроверка новых файлов» под рядом действий (вариант Б):
    /// видно, включена ли она, интервал и когда следующая проверка.
    pub(crate) fn render_auto_rescan(
        &self,
        t: &Task,
        name: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let pal = palette(active_theme());
        let enabled = t.auto_rescan_enabled;
        let interval = t
            .auto_rescan_interval_minutes
            .clamp(
                yd_core::AUTO_RESCAN_MIN_MINUTES,
                yd_core::AUTO_RESCAN_MAX_MINUTES,
            )
            .max(1);
        let id_toggle = t.id.clone();
        let name_toggle = name.to_string();
        let status = if enabled {
            match t.auto_rescan_next_at {
                Some(next) => {
                    let secs = next - now_ms() / 1000;
                    if secs <= 0 {
                        "включена · вот-вот проверка".to_string()
                    } else {
                        format!("включена · следующая через {} мин", (secs + 59) / 60)
                    }
                }
                None => "включена".to_string(),
            }
        } else {
            "выключена".to_string()
        };
        let panel_bg = if enabled {
            pal.accent.opacity(0.06)
        } else {
            pal.card
        };
        let panel_border = if enabled {
            pal.accent.opacity(0.55)
        } else {
            pal.card_border
        };
        div()
            .id("auto-rescan-panel")
            .flex()
            .flex_col()
            .gap_1()
            .rounded(px(10.))
            .border_1()
            .border_color(panel_border)
            .bg(panel_bg)
            .px_3()
            .py_2()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(
                        Icon::default()
                            .data(ICON_REFRESH_SVG)
                            .with_size(px(14.))
                            .text_color(if enabled { pal.accent_text } else { pal.muted }),
                    )
                    .child(
                        Checkbox::new("auto-rescan-enabled")
                            .checked(enabled)
                            .label("Автопроверка новых файлов")
                            .on_click(cx.listener(
                                move |this, checked: &bool, _w, cx| {
                                    let cur = this
                                        .auto_min_input
                                        .read(cx)
                                        .value()
                                        .trim()
                                        .parse::<u32>()
                                        .ok()
                                        .map(|v| {
                                            v.clamp(
                                                yd_core::AUTO_RESCAN_MIN_MINUTES,
                                                yd_core::AUTO_RESCAN_MAX_MINUTES,
                                            )
                                        })
                                        .unwrap_or(interval);
                                    this.set_auto_rescan_task(
                                        id_toggle.clone(),
                                        name_toggle.clone(),
                                        *checked,
                                        cur,
                                        cx,
                                    );
                                },
                            )),
                    )
                    .child(div().flex_1())
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .whitespace_nowrap()
                            .text_color(if enabled { pal.accent_text } else { pal.muted })
                            .child(status),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .text_xs()
                    .text_color(pal.muted)
                    .child("каждые")
                    .child(
                        div()
                            .id("auto-min-wrap")
                            .w(px(72.))
                            // Клик по полю не должен всплывать к корню (там
                            // снимается фокус — иначе в поле нельзя печатать).
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|_, _: &MouseDownEvent, _w, cx| {
                                    cx.stop_propagation()
                                }),
                            )
                            .tooltip(move |window, cx| {
                                gpui_kit::component::tooltip::Tooltip::new(AUTO_RESCAN_HINT)
                                    .build(window, cx)
                            })
                            .child(Input::new(&self.auto_min_input)),
                    )
                    .child("мин")
                    .child({
                        let id_p = t.id.clone();
                        let name_p = name.to_string();
                        let enabled_p = enabled;
                        let mut presets = div().flex().flex_row().items_center().gap_1();
                        for p in [5u32, 15, 30, 60] {
                            let id_click = id_p.clone();
                            let name_click = name_p.clone();
                            let b = Button::new(SharedString::from(format!(
                                "auto-preset-{p}"
                            )))
                            .label(format!("{p} мин"));
                            let b = if enabled_p && interval == p {
                                b.primary()
                            } else {
                                b
                            };
                            presets = presets.child(b.on_click(cx.listener(
                                move |this, _: &ClickEvent, _w, cx| {
                                    // Готовый вариант сразу включает
                                    // автопроверку с выбранным интервалом.
                                    this.set_auto_rescan_task(
                                        id_click.clone(),
                                        name_click.clone(),
                                        true,
                                        p,
                                        cx,
                                    );
                                },
                            )));
                        }
                        presets
                    }),
            )
            .child(if interval <= 2 {
                div()
                    .text_xs()
                    .text_color(pal.err)
                    .whitespace_normal()
                    .child(AUTO_RESCAN_FREQ_WARNING)
                    .into_any_element()
            } else {
                div().into_any_element()
            })
            .child(
                div()
                    .text_xs()
                    .text_color(pal.muted)
                    .whitespace_normal()
                    .child("Обходит ссылку в фоне и докачивает только новые файлы; скачанные не трогает. Активная загрузка на время обхода приостанавливается и продолжается сама."),
            )
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render_actions(
        &self,
        status: TaskStatus,
        id: &str,
        name: &str,
        has_done: bool,
        can_resume: bool,
        is_upload: bool,
        open_dir: PathBuf,
        pub_url: Option<String>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let pal = palette(active_theme());
        let active = matches!(
            status,
            TaskStatus::Queued | TaskStatus::Scanning | TaskStatus::Running | TaskStatus::Verifying
        );
        // Проверять хэши есть смысл только когда уже есть готовые файлы.
        let can_verify = !active && has_done;
        let has_pub_links = pub_url.is_some();
        let mut row = div().flex().flex_row().items_center().gap_2();
        let name = name.to_string();

        if active {
            let id = id.to_string();
            let name = name.clone();
            row = row.child(
                Button::new("act-pause")
                    .label("Пауза")
                    .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                        let id = id.clone();
                        let ok = format!("Пауза: {name}");
                        this.act(ok, move |svc| async move {
                            svc.pause(&id).await.map_err(|e| e.to_string())
                        });
                        cx.notify();
                    })),
            );
        }
        if status == TaskStatus::Queued {
            let wait_pos = self.queue.waiting.iter().position(|x| x == id);
            if matches!(wait_pos, Some(p) if p > 0) {
                let id1 = id.to_string();
                let name1 = name.clone();
                row = row.child(
                    Button::new("act-promote")
                        .label("В начало очереди")
                        .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                            let id1 = id1.clone();
                            let name1 = name1.clone();
                            this.act(
                                format!("В начало очереди: {name1}"),
                                move |svc| async move {
                                    svc.promote_task(&id1).map_err(|e| e.to_string())
                                },
                            );
                            cx.notify();
                        })),
                );
            }
            let id1 = id.to_string();
            let name1 = name.clone();
            row = row.child(
                Button::new("act-start-now")
                    .label("Запустить сейчас")
                    .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                        this.confirm_start_now = Some((id1.clone(), name1.clone()));
                        cx.notify();
                    })),
            );
        }
        if (status == TaskStatus::Paused || status == TaskStatus::Failed || can_resume) && !active {
            let id = id.to_string();
            let name = name.clone();
            row = row.child(
                Button::new("act-resume")
                    .primary()
                    .label(if status == TaskStatus::Completed {
                        "Докачать"
                    } else {
                        "Продолжить"
                    })
                    .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                        let id = id.clone();
                        let ok = format!("Продолжено: {name}");
                        this.act(ok, move |svc| async move {
                            svc.resume(&id).await.map_err(|e| e.to_string())
                        });
                        cx.notify();
                    })),
            );
        }
        // Перепроверка ссылки на новые файлы: у задачи скачивания, когда она
        // не в очереди/обходе; активная на время проверки приостанавливается.
        if !is_upload
            && matches!(
                status,
                TaskStatus::Completed
                    | TaskStatus::Paused
                    | TaskStatus::Failed
                    | TaskStatus::Running
            )
        {
            let id = id.to_string();
            let name = name.clone();
            // Как в макете: «Проверить новые файлы» — акцентная кнопка-подсветка
            // (цветной фон 20%, рамка и текст цвета темы, не залитая primary).
            let rescan_style = ButtonCustomVariant::new(cx)
                .color(pal.accent)
                .foreground(pal.text)
                .hover(pal.accent.opacity(0.30))
                .active(pal.accent.opacity(0.38));
            row = row.child(
                Button::new("act-rescan")
                    .custom(rescan_style)
                    .label("Проверить новые файлы")
                    .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                        this.rescan_task(id.clone(), name.clone(), cx)
                    })),
            );
        }
        // «Открыть папку» — справа от «Продолжить», для скачанных (файлы уже на диске).
        if !active && !is_upload && !matches!(status, TaskStatus::Queued | TaskStatus::Scanning) {
            let dir = open_dir.clone();
            row = row.child(
                Button::new("act-open-folder")
                    .label("Открыть папку")
                    .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                        this.open_folder(dir.clone(), cx)
                    })),
            );
        }
        if can_verify {
            let id = id.to_string();
            let name = name.clone();
            row = row.child(Button::new("act-verify").label("Проверить хэши").on_click(
                cx.listener(move |this, _: &ClickEvent, _w, cx| {
                    let id = id.clone();
                    let ok = format!("Проверка хэшей запущена: {name}");
                    this.act(ok, move |svc| async move {
                        svc.verify(&id).await.map_err(|e| e.to_string())
                    });
                    cx.notify();
                }),
            ));
        }
        // Публичная ссылка у завершённой выгрузки — в том же ряду, перед «Удалить».
        if is_upload && status == TaskStatus::Completed {
            let pid = id.to_string();
            row = row.child(
                Button::new("publish-task")
                    .label("Получить ссылку")
                    .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                        this.request_publish(pid.clone(), cx);
                    })),
            );
            let dir_up = open_dir.clone();
            row = row.child(
                Button::new("act-open-folder-upload")
                    .label("Открыть папку")
                    .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                        this.open_folder(dir_up.clone(), cx)
                    })),
            );
            if let Some(url) = &pub_url {
                let u = url.clone();
                row = row.child(
                    Button::new("act-open-link")
                        .label("Открыть ссылку")
                        .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                            this.open_url(u.clone(), cx)
                        })),
                );
            }
            if has_pub_links {
                let uid = id.to_string();
                row = row.child(
                    Button::new("unpublish-task")
                        .label("Снять с публикации")
                        .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                            this.request_unpublish(uid.clone(), cx);
                        })),
                );
            }
        }
        let id = id.to_string();
        row = row.child(
            Button::new("act-remove")
                .danger()
                .label("Удалить")
                .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                    this.confirm_delete = Some((id.clone(), name.clone(), false));
                    cx.notify();
                })),
        );
        row.into_any_element()
    }

    pub(crate) fn render_detail(&self, cx: &mut Context<Self>) -> AnyElement {
        let pal = palette(active_theme());
        let tf = self.total_fmt;
        let ff = self.files_fmt;
        let Some(detail) = &self.detail else {
            return div()
                .w_full()
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(pal.detail)
                .child(
                    div()
                        .text_color(pal.muted)
                        .child(if self.selected.is_some() {
                            "Загрузка…"
                        } else {
                            "Выберите задачу слева или добавьте новую ссылку."
                        }),
                )
                .into_any_element();
        };
        let t = &detail.task;
        let pct = t.progress_fraction() * 100.0;
        let status = t.status;
        let sc = task_status_color(status, pal);
        let remaining = t.total_bytes.saturating_sub(t.done_bytes);
        let speed_text = self
            .speed_mbits()
            .map(format_speed_mbps)
            .unwrap_or_else(|| "—".to_string());
        let avg_speed_text = t
            .average_speed_bps()
            .map(|bps| format_speed_mbps(bps * 8.0 / 1_000_000.0))
            .unwrap_or_else(|| "—".to_string());
        let dest = t.dest_dir.clone();
        let link_url = task_url(t);
        let title_text = task_title(t);
        let privacy = self.privacy_mode;
        let display_title = if privacy {
            self.privacy_task_label(&t.id)
        } else {
            title_text.clone()
        };
        let display_url = if privacy {
            PRIVACY_URL.to_string()
        } else {
            source_short(&link_url)
        };
        let display_dest = if privacy {
            PRIVACY_PATH.to_string()
        } else {
            dest.display().to_string()
        };
        let is_upload = t.kind == yd_core::TaskKind::Upload;
        let status_label = if status == TaskStatus::Queued {
            match self.queue.waiting.iter().position(|id| id == &t.id) {
                Some(pos) => format!("в очереди · {}-й", pos + 1),
                None => "в очереди".to_string(),
            }
        } else {
            task_status_text(status, is_upload).to_string()
        };

        let mut col = div()
            .w_full()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .gap_2()
            .p_4()
            .overflow_hidden()
            .bg(pal.detail)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_lg()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(pal.text)
                                            .child(display_title.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .whitespace_nowrap()
                                            .text_color(sc)
                                            .child(status_label),
                                    ),
                            )
                            .child(match &t.source {
                                yd_core::TaskSource::LocalPaths { dest_dir, .. } => div()
                                    .text_xs()
                                    .text_color(pal.muted)
                                    .truncate()
                                    .child(if privacy {
                                        format!("На Диск: {PRIVACY_PATH}")
                                    } else {
                                        format!("На Диск: {dest_dir}")
                                    })
                                    .into_any_element(),
                                _ => div()
                                    .id("open-link")
                                    .cursor_pointer()
                                    .text_xs()
                                    .text_color(pal.muted)
                                    .truncate()
                                    .hover(|s| s.text_color(pal.accent_text))
                                    .child(display_url)
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                                        this.open_url(link_url.clone(), cx)
                                    }))
                                    .into_any_element(),
                            }),
                    )
                    .child(if privacy {
                        div().into_any_element()
                    } else {
                        let id = t.id.clone();
                        let title = title_text.clone();
                        Button::new("rename-task")
                            .ghost()
                            .label("Переименовать")
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.open_rename(id.clone(), title.clone(), window, cx)
                            }))
                            .into_any_element()
                    }),
            );
        if !self.privacy_mode
            && self.rename_open
            && self.rename_target.as_deref() == Some(t.id.as_str())
        {
            col = col.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .id("rename-wrap")
                            .flex_1()
                            .min_w_0()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|_, _: &MouseDownEvent, _w, cx| cx.stop_propagation()),
                            )
                            .child(Input::new(&self.rename_input)),
                    )
                    .child(
                        Button::new("rename-save")
                            .primary()
                            .label("Сохранить")
                            .on_click(cx.listener(|this, ev: &ClickEvent, window, cx| {
                                this.on_rename_save(ev, window, cx)
                            })),
                    )
                    .child(
                        Button::new("rename-cancel")
                            .label("Отмена")
                            .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                this.rename_open = false;
                                this.rename_target = None;
                                cx.notify();
                            })),
                    ),
            );
        }
        col = col
            .child(Progress::new("detail-progress").value(pct).color(sc))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .child(div().flex_1())
                    .child(div().text_sm().text_color(pal.muted).child(format!(
                        "{}% · {} из {}",
                        pct as i32,
                        tf.format_counter(t.done_bytes),
                        tf.format_counter(t.total_bytes)
                    ))),
            );

        // Карточки-статистика как в макете C.
        let stat = |value: String, label: &str| {
            div()
                .flex()
                .flex_col()
                .gap_1()
                .flex_1()
                .min_w_0()
                .bg(pal.card)
                .border_1()
                .border_color(pal.card_border)
                .rounded(px(10.))
                .px_3()
                .py_2()
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text)
                        .truncate()
                        .child(value),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(pal.muted)
                        .whitespace_nowrap()
                        .child(label.to_string()),
                )
        };
        col = col
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap_2()
                    .child(stat(
                        tf.format_counter(t.done_bytes),
                        if is_upload {
                            "выгружено"
                        } else {
                            "скачано"
                        },
                    ))
                    .child(stat(tf.format_counter(remaining), "осталось"))
                    .child(stat(
                        format!("{} из {}", t.done_files, t.total_files),
                        "файлов скачано",
                    ))
                    .child(stat(speed_text, "скорость"))
                    .child(stat(avg_speed_text, "средняя скорость")),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .text_color(pal.muted)
                            .whitespace_nowrap()
                            .child("Папка:"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(pal.text)
                            .whitespace_normal()
                            .child(display_dest.clone()),
                    ),
            );
        if let Some(e) = &t.error {
            col = col.child(div().text_sm().text_color(pal.err).child(if privacy {
                "Ошибка (подробности скрыты)".to_string()
            } else {
                e.clone()
            }));
        }
        let has_done = !is_upload && detail.files.iter().any(|f| f.status == FileStatus::Done);
        // Завершённая задача, из которой файлы вернули в очередь: показать «Докачать».
        let can_resume = !is_upload
            && detail.files.iter().any(|f| {
                matches!(
                    f.status,
                    FileStatus::Pending | FileStatus::Paused | FileStatus::Failed
                )
            });
        col = col.child(
            self.render_actions(
                status,
                &t.id,
                &title_text,
                has_done,
                can_resume,
                is_upload,
                dest.clone(),
                self.public_links
                    .get(&t.id)
                    .and_then(|v| v.first())
                    .map(|l| l.url.clone()),
                cx,
            ),
        );
        if !is_upload
            && matches!(t.source, yd_core::TaskSource::PublicLink { .. })
            && status != TaskStatus::Canceled
        {
            col = col.child(self.render_auto_rescan(t, &title_text, cx));
        }
        // Публичная ссылка для завершённой выгрузки: «Получить ссылку» (в буфер) /
        // «Снять с публикации»; ссылки кликабельны, ПКМ — скопировать.
        if is_upload && status == TaskStatus::Completed {
            let mut pblock = div().flex().flex_col().gap_1();
            if let Some(links) = self.public_links.get(&t.id) {
                for (i, l) in links.iter().enumerate() {
                    let url = l.url.clone();
                    pblock = pblock.child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .text_xs()
                            .child(div().whitespace_nowrap().text_color(pal.muted).child(
                                if privacy {
                                    PRIVACY_PATH.to_string()
                                } else {
                                    l.path.clone()
                                },
                            ))
                            .child(
                                div()
                                    .id(SharedString::from(format!("publink-{i}")))
                                    .cursor_pointer()
                                    .text_color(pal.accent_text)
                                    .hover(|s| s.underline())
                                    .min_w_0()
                                    .truncate()
                                    .child(if privacy {
                                        PRIVACY_URL.to_string()
                                    } else {
                                        l.url.clone()
                                    })
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                                        this.open_url(url.clone(), cx)
                                    }))
                                    .context_menu({
                                        let u = l.url.clone();
                                        move |menu, _, _| {
                                            let u = u.clone();
                                            menu.item(
                                                PopupMenuItem::new("Скопировать ссылку").on_click(
                                                    move |_, _window, cx: &mut App| {
                                                        cx.write_to_clipboard(
                                                            ClipboardItem::new_string(u.clone()),
                                                        );
                                                    },
                                                ),
                                            )
                                        }
                                    }),
                            )
                            .child(
                                div()
                                    .whitespace_nowrap()
                                    .text_color(pal.muted)
                                    .child("клик — открыть, ПКМ — скопировать"),
                            ),
                    );
                }
            } else {
                pblock = pblock.child(
                    div()
                        .text_xs()
                        .text_color(pal.muted)
                        .whitespace_normal()
                        .child("Публичная ссылка на выгруженную папку или файл: нажмите «Получить ссылку» — она скопируется в буфер."),
                );
            }
            col = col.child(pblock);
        }
        // Файлы: карточка-таблица (путь, размер, прогресс, скорость, статус).
        let mut rows = div()
            .id("files")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        // Окно файлов (до `DETAIL_WINDOW`, дальше — «Показать ещё»): в detail.files
        // уже только окно, а не весь список задачи.
        let shown = detail.files.len();
        let root = common_root(&detail.files, shown);
        // Пропущенные файлы: панель «Скачивать: …» с кнопкой «Все». Счётчики —
        // из задачи (пропущенные не входят в total_files/total_bytes), поэтому
        // панель верна и при окне файлов; «Все» возвращает ВСЕ пропущенные
        // файлы задачи (индексы ищет движок, а не окно детали).
        if !is_upload && t.skipped_files > 0 {
            let live = t.total_files;
            let all_files = t.total_files + t.skipped_files;
            let live_bytes = t.total_bytes;
            let tid_all = t.id.clone();
            col = col.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .mb_2()
                    .text_xs()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text)
                            .child(format!(
                                "Скачивать: {} из {} файлов · {}",
                                live,
                                all_files,
                                ff.format_size(live_bytes)
                            )),
                    )
                    .child(div().flex_1())
                    .child(Button::new("files-all").label("Все").on_click(cx.listener(
                        move |this, _: &ClickEvent, _w, cx| {
                            this.unskip_all(tid_all.clone(), cx);
                        },
                    ))),
            );
        }
        if !detail.files.is_empty() {
            // Шапка таблицы.
            rows = rows.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_1()
                    .bg(pal.card)
                    .border_b_1()
                    .border_color(pal.border_soft)
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(pal.muted)
                    .child(if is_upload {
                        div().into_any_element()
                    } else {
                        div().w(px(22.)).into_any_element()
                    })
                    .child(div().flex_1().min_w_0().child("ПУТЬ"))
                    .child(div().w(px(84.)).flex().justify_end().child("РАЗМЕР"))
                    .child(div().w(px(150.)).child("ПРОГРЕСС"))
                    .child(div().w(px(84.)).flex().justify_end().child("СКОРОСТЬ"))
                    .child(div().w(px(92.)).flex().justify_end().child("СТАТУС")),
            );
        } else {
            rows = rows.child(
                div()
                    .px_3()
                    .py_3()
                    .text_color(pal.muted)
                    .child("Список файлов ещё не получен (идёт обход)."),
            );
        }
        let display_rows = build_file_rows(
            &detail.files,
            shown,
            is_upload,
            root,
            &self.collapsed_dirs,
            &t.id,
        );
        let mut dir_seq = 0usize;
        for item in &display_rows {
            let (f, depth) = match item {
                FileListRow::Dir {
                    path,
                    name,
                    depth,
                    files: dpos,
                } => {
                    let d_key = format!("{}|{}", t.id, path);
                    let is_col = self.collapsed_dirs.contains(&d_key);
                    let d_files: Vec<&yd_core::FileEntry> =
                        dpos.iter().map(|p| &detail.files[*p]).collect();
                    let total_sz: u64 = d_files.iter().map(|f| f.size).sum();
                    let done_sz: u64 = d_files.iter().map(|f| f.bytes_done.min(f.size)).sum();
                    let frac = if total_sz > 0 {
                        done_sz as f32 / total_sz as f32
                    } else {
                        0.0
                    };
                    let skippable: Vec<u32> = d_files
                        .iter()
                        .filter(|f| f.status != FileStatus::Done)
                        .map(|f| f.idx)
                        .collect();
                    let skipped_idx: Vec<u32> = d_files
                        .iter()
                        .filter(|f| f.status == FileStatus::Skipped)
                        .map(|f| f.idx)
                        .collect();
                    let some_skipped = !skipped_idx.is_empty();
                    let all_skipped = !skippable.is_empty() && skipped_idx.len() == skippable.len();
                    let all_done = d_files.iter().all(|f| f.status == FileStatus::Done);
                    let (st_text, st_color) = if all_done {
                        ("готово", pal.ok)
                    } else if all_skipped {
                        ("пропущен", pal.muted)
                    } else if d_files.iter().any(|f| f.status == FileStatus::Downloading) {
                        ("качается", pal.run)
                    } else if d_files.iter().any(|f| f.status == FileStatus::Failed) {
                        ("ошибка", pal.err)
                    } else {
                        ("—", pal.muted)
                    };
                    let (chk_bg, chk_bd, chk_fg, chk_txt) = if all_done {
                        (pal.border, pal.muted, pal.muted, "✓")
                    } else if some_skipped && !all_skipped {
                        (pal.detail, pal.accent_text, pal.accent_text, "−")
                    } else if all_skipped {
                        (pal.detail, pal.muted, pal.accent_fg, "")
                    } else {
                        (pal.accent, pal.accent, pal.accent_fg, "✓")
                    };
                    let chk_el = div()
                        .w(px(15.))
                        .h(px(15.))
                        .rounded(px(4.))
                        .border_1()
                        .border_color(chk_bd)
                        .bg(chk_bg)
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_xs()
                        .text_color(chk_fg)
                        .child(chk_txt);
                    let cell = if skippable.is_empty() {
                        div()
                            .w(px(22.))
                            .flex()
                            .justify_center()
                            .opacity(0.4)
                            .child(chk_el)
                            .into_any_element()
                    } else {
                        let tid = t.id.clone();
                        let (idx_set, target) = if some_skipped {
                            (skipped_idx.clone(), false)
                        } else {
                            (skippable.clone(), true)
                        };
                        div()
                            .id(SharedString::from(format!("dir-chk-{}-{}", t.id, path)))
                            .cursor_pointer()
                            .w(px(22.))
                            .flex()
                            .justify_center()
                            .child(chk_el)
                            .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                                this.set_files_skipped(tid.clone(), idx_set.clone(), target, cx);
                            }))
                            .into_any_element()
                    };
                    let mut bar = div()
                        .w(px(100.))
                        .h(px(4.))
                        .rounded(px(2.))
                        .bg(pal.border)
                        .overflow_hidden();
                    if frac > 0.0 {
                        bar = bar.child(
                            div()
                                .h_full()
                                .w(relative(frac.clamp(0.0, 1.0)))
                                .bg(pal.muted)
                                .rounded(px(2.)),
                        );
                    }
                    let toggle_key = d_key.clone();
                    let arrow_el = div()
                        .id(SharedString::from(format!("dir-tog-{}-{}", t.id, path)))
                        .cursor_pointer()
                        .w(px(14.))
                        .text_xs()
                        .text_color(pal.muted)
                        .child(if is_col { "▸" } else { "▾" })
                        .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                            if !this.collapsed_dirs.remove(&toggle_key) {
                                this.collapsed_dirs.insert(toggle_key.clone());
                            }
                            cx.notify();
                        }));
                    let dir_row = div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .pl(px(12. + 22. * (*depth as f32)))
                        .pr(px(12.))
                        .py_2()
                        .border_b_1()
                        .border_color(pal.border_soft)
                        .child(cell)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_1()
                                .child(arrow_el)
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(if all_skipped { pal.muted } else { pal.text })
                                        .child(if privacy {
                                            dir_seq += 1;
                                            format!("Папка {dir_seq}")
                                        } else {
                                            name.clone()
                                        }),
                                ),
                        )
                        .child(
                            div()
                                .w(px(84.))
                                .flex()
                                .justify_end()
                                .text_xs()
                                .text_color(pal.muted)
                                .whitespace_nowrap()
                                .child(ff.format_size(total_sz)),
                        )
                        .child(
                            div()
                                .w(px(150.))
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_1()
                                .child(bar)
                                .child(
                                    div()
                                        .w(px(36.))
                                        .flex()
                                        .justify_end()
                                        .text_xs()
                                        .text_color(pal.muted)
                                        .child(format!("{}%", (frac * 100.0).round() as i32)),
                                ),
                        )
                        .child(
                            div()
                                .w(px(84.))
                                .flex()
                                .justify_end()
                                .text_xs()
                                .text_color(pal.muted)
                                .child("—"),
                        )
                        .child(
                            div()
                                .w(px(92.))
                                .flex()
                                .justify_end()
                                .text_xs()
                                .text_color(st_color)
                                .child(st_text),
                        );
                    // ПКМ по папке: «Не скачивать папку» / «Скачать папку».
                    if !skippable.is_empty() {
                        let menu_ent = cx.entity();
                        let mid = t.id.clone();
                        let (idx_set, target) = if some_skipped {
                            (skipped_idx.clone(), false)
                        } else {
                            (skippable.clone(), true)
                        };
                        let label = if some_skipped {
                            "Скачать папку"
                        } else {
                            "Не скачивать папку"
                        };
                        rows = rows.child(dir_row.context_menu(move |mut menu, _, _| {
                            let (e1, id1, set1) = (menu_ent.clone(), mid.clone(), idx_set.clone());
                            menu = menu.item(PopupMenuItem::new(label).on_click(
                                move |_, _w, cx: &mut App| {
                                    let (e1, id1, set1) = (e1.clone(), id1.clone(), set1.clone());
                                    e1.update(cx, |this, cx| {
                                        this.set_files_skipped(id1, set1, target, cx);
                                    });
                                },
                            ));
                            menu
                        }));
                    } else {
                        rows = rows.child(dir_row);
                    }
                    continue;
                }
                FileListRow::File { pos, depth } => (&detail.files[*pos], *depth),
            };
            let disp: String = if privacy {
                format!("Файл {}", f.idx + 1)
            } else if is_upload {
                // У выгрузки показываем путь на Диске (локальный — в «Папка:»).
                f.remote_path.clone()
            } else if depth > 0 {
                f.local_rel
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| f.local_rel.display().to_string())
            } else {
                match root {
                    Some(r) => f
                        .local_rel
                        .strip_prefix(r)
                        .unwrap_or(&f.local_rel)
                        .display()
                        .to_string(),
                    None => f.local_rel.display().to_string(),
                }
            };
            // Прогресс файла: доля байт и цвет по статусу.
            let frac = if f.size > 0 {
                f.bytes_done.min(f.size) as f32 / f.size as f32
            } else if f.status == FileStatus::Done {
                1.0
            } else {
                0.0
            };
            let pct_text = if f.status == FileStatus::Pending {
                "—".to_string()
            } else {
                format!("{}%", (frac * 100.0).round() as i32)
            };
            let bar_color = file_status_color(f.status, pal);
            let speed_text = if matches!(f.status, FileStatus::Downloading | FileStatus::Uploading)
            {
                match self.file_speed.get(&f.idx) {
                    Some(s) if s.bps > 0.0 => {
                        let v = s.bps * 8.0 / 1_000_000.0;
                        if v >= 100.0 {
                            format!("{v:.0} Мбит/с")
                        } else {
                            format!("{v:.1} Мбит/с")
                        }
                    }
                    _ => "—".to_string(),
                }
            } else {
                "—".to_string()
            };
            let mut bar = div()
                .w(px(100.))
                .h(px(4.))
                .rounded(px(2.))
                .bg(pal.border)
                .overflow_hidden();
            if frac > 0.0 {
                bar = bar.child(
                    div()
                        .h_full()
                        .w(relative(frac.clamp(0.0, 1.0)))
                        .bg(bar_color)
                        .rounded(px(2.)),
                );
            }
            let skipped_file = matches!(f.status, FileStatus::Skipped | FileStatus::AlreadyExists);
            let mut row_el = div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .pl(px(12. + 22. * (depth as f32)))
                .pr(px(12.))
                .py_2()
                .border_b_1()
                .border_color(pal.border_soft);
            // Галочка: отмечен = скачивать (у скачанных заблокирована).
            if !is_upload {
                let checked = !skipped_file;
                let done = f.status == FileStatus::Done;
                let mut chk = div()
                    .w(px(15.))
                    .h(px(15.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(if checked { pal.accent_text } else { pal.muted })
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_xs()
                    .text_color(if done { pal.muted } else { pal.accent_fg })
                    .child(if checked { "✓" } else { "" });
                if checked {
                    chk = chk.bg(if done { pal.border } else { pal.accent });
                }
                if done {
                    chk = chk.opacity(0.4);
                }
                let cell = div().w(px(22.)).flex().justify_center().child(chk);
                let cell = if done {
                    cell.into_any_element()
                } else {
                    let tid = t.id.clone();
                    let idx = f.idx;
                    let target = !skipped_file;
                    cell.id(SharedString::from(format!("file-chk-{}", f.idx)))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                            this.set_files_skipped(tid.clone(), vec![idx], target, cx);
                        }))
                        .into_any_element()
                };
                row_el = row_el.child(cell);
            }
            row_el = row_el
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_family("Consolas")
                        .text_xs()
                        .text_color(if skipped_file { pal.muted } else { pal.text })
                        .child(disp),
                )
                .child(
                    div()
                        .w(px(84.))
                        .flex()
                        .justify_end()
                        .text_xs()
                        .text_color(pal.muted)
                        .whitespace_nowrap()
                        .child(ff.format_size(f.size)),
                )
                .child(
                    div()
                        .w(px(150.))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .child(bar)
                        .child(
                            div()
                                .w(px(36.))
                                .flex()
                                .justify_end()
                                .text_xs()
                                .text_color(pal.muted)
                                .child(pct_text),
                        ),
                )
                .child(
                    div()
                        .w(px(84.))
                        .flex()
                        .justify_end()
                        .text_xs()
                        .text_color(pal.muted)
                        .whitespace_nowrap()
                        .child(speed_text),
                )
                .child(
                    div()
                        .w(px(92.))
                        .flex()
                        .justify_end()
                        .text_xs()
                        .whitespace_nowrap()
                        .text_color(file_status_color(f.status, pal))
                        .child(file_status_text(f.status)),
                );
            if !is_upload && f.status != FileStatus::Done {
                // ПКМ по файлу: «Не скачивать» / «Скачать» (как в торрент-клиенте).
                let menu_ent = cx.entity();
                let mid = t.id.clone();
                let idx = f.idx;
                let target = !skipped_file;
                let is_skipped = skipped_file;
                rows = rows.child(row_el.context_menu(move |mut menu, _, _| {
                    let label = if is_skipped {
                        "Скачать"
                    } else {
                        "Не скачивать"
                    };
                    let (e1, id1) = (menu_ent.clone(), mid.clone());
                    menu = menu.item(PopupMenuItem::new(label).on_click(
                        move |_, _w, cx: &mut App| {
                            let (e1, id1) = (e1.clone(), id1.clone());
                            e1.update(cx, |this, cx| {
                                this.set_files_skipped(id1, vec![idx], target, cx);
                            });
                        },
                    ));
                    menu
                }));
            } else {
                rows = rows.child(row_el);
            }
            if let Some(e) = &f.error {
                rows = rows.child(div().px_3().pb_1().text_xs().text_color(pal.err).child(
                    if privacy {
                        "Ошибка (подробности скрыты)".to_string()
                    } else {
                        e.clone()
                    },
                ));
            }
        }
        // Показано окно, но файлов больше — «Показать ещё» (+400, до 4000).
        if (detail.total as usize) > shown {
            let remaining = detail.total as usize - shown;
            rows = rows.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .text_xs()
                    .text_color(pal.muted)
                    .child(format!(
                        "…и ещё {remaining} файлов (показаны {shown} из {})",
                        detail.total
                    ))
                    .child(if self.detail_window < DETAIL_WINDOW_MAX {
                        Button::new("files-more")
                            .label("Показать ещё")
                            .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                this.more_files(cx);
                            }))
                            .into_any_element()
                    } else {
                        div().into_any_element()
                    }),
            );
        }
        col.child(
            div()
                .pt_1()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(pal.muted)
                .child("ФАЙЛЫ"),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .overflow_hidden()
                .border_1()
                .border_color(pal.card_border)
                .rounded(px(10.))
                .child(rows),
        )
        .into_any_element()
    }
}
