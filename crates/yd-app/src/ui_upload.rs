//! Окно «Выгрузка на Диск» и его обработчики: выбор файлов/папок, браузер
//! папок на Диске, создание папки, запуск выгрузки.

use crate::Root;
use crate::prelude::*;
use crate::theme::*;
use crate::util::*;

impl Root {
    /// Открыть окно «Выгрузка на Диск». `picks` — уже выбранные пути
    /// (например, перетащенные из проводника).
    pub(crate) fn open_upload(&mut self, picks: Option<Vec<PathBuf>>, cx: &mut Context<Self>) {
        let mut v: Vec<PathBuf> = Vec::new();
        if let Some(ps) = picks {
            for p in ps {
                if !v.contains(&p) {
                    v.push(p);
                }
            }
        }
        self.upload_open = true;
        self.upload_picks = v;
        self.upload_dest = "/".to_string();
        self.upload_cur_dir = "/".to_string();
        self.upload_picker_open = false;
        self.upload_folders = None;
        self.upload_folders_err = None;
        self.upload_new_open = false;
        self.upload_folders_big = false;
        self.upload_overwrite = self.svc.settings().overwrite_uploads;
        cx.notify();
    }

    /// Системный диалог выбора файлов или папки (асинхронно; результат подхватит тикер).
    pub(crate) fn pick_upload(&self, folder: bool) {
        let slot = self.upload_browse.clone();
        self.rt.spawn(async move {
            let picked = if folder {
                rfd::AsyncFileDialog::new()
                    .pick_folder()
                    .await
                    .map(|h| vec![h.path().to_path_buf()])
            } else {
                rfd::AsyncFileDialog::new()
                    .pick_files()
                    .await
                    .map(|hs| hs.into_iter().map(|h| h.path().to_path_buf()).collect())
            };
            if let Some(v) = picked
                && !v.is_empty()
            {
                *slot.lock().unwrap() = Some(v);
            }
        });
    }

    /// Запросить список подпапок папки на своём Диске (в фоне; результат подхватит тикер).
    pub(crate) fn request_upload_dir(&self, path: &str) {
        let svc = self.svc.clone();
        let slot = self.upload_remote_slot.clone();
        let path = path.to_string();
        self.rt.spawn(async move {
            let res = svc
                .list_remote(&path, 500, 0)
                .await
                .map(|meta| {
                    let mut dirs: Vec<String> = meta
                        .embedded
                        .map(|l| l.items)
                        .unwrap_or_default()
                        .into_iter()
                        .filter(|it| it.is_dir())
                        .filter_map(|it| it.name)
                        .collect();
                    dirs.sort_by_key(|s| s.to_lowercase());
                    dirs
                })
                .map_err(|e| {
                    if e.to_string().contains("не подключён") {
                        "Аккаунт не подключён: вставьте токен в «Настройках».".to_string()
                    } else {
                        format!("список папок: {e}")
                    }
                });
            *slot.lock().unwrap() = Some((path, res));
        });
    }

    /// Перейти в папку в браузере папок на Диске.
    pub(crate) fn upload_goto(&mut self, dir: String, cx: &mut Context<Self>) {
        self.upload_cur_dir = dir.clone();
        self.upload_picker_open = true;
        self.upload_folders = None;
        self.upload_folders_err = None;
        self.upload_new_open = false;
        self.request_upload_dir(&dir);
        cx.notify();
    }

    /// Свернуть/раскрыть браузер папок на Диске.
    pub(crate) fn toggle_upload_picker(&mut self, cx: &mut Context<Self>) {
        if self.upload_picker_open {
            self.upload_picker_open = false;
            self.upload_new_open = false;
            cx.notify();
            return;
        }
        let dir = self.upload_dest.clone();
        self.upload_cur_dir = dir.clone();
        self.upload_picker_open = true;
        self.upload_folders = None;
        self.upload_folders_err = None;
        self.upload_new_open = false;
        self.request_upload_dir(&dir);
        cx.notify();
    }

    /// Создать новую папку внутри текущей на Диске (реальный `create_folder`),
    /// после успеха войти в неё.
    pub(crate) fn create_upload_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self.upload_new_input.read(cx).value().trim().to_string();
        let name: String = raw
            .chars()
            .filter(|c| !matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
            .collect();
        let name = name.trim().to_string();
        if name.is_empty() {
            self.push_log("Ошибка: введите название новой папки.");
            cx.notify();
            return;
        }
        let dir = if self.upload_cur_dir == "/" {
            format!("/{name}")
        } else {
            format!("{}/{name}", self.upload_cur_dir)
        };
        self.upload_new_input
            .update(cx, |st, cx| st.set_value("", window, cx));
        let svc = self.svc.clone();
        let slot = self.upload_mkdir_slot.clone();
        self.rt.spawn(async move {
            let res = svc
                .create_remote_folder(&dir)
                .await
                .map_err(|e| e.to_string());
            *slot.lock().unwrap() = Some((dir, res));
        });
        cx.notify();
    }

    /// Запустить выгрузку из окна «Выгрузка на Диск».
    pub(crate) fn submit_upload(&mut self, cx: &mut Context<Self>) {
        if self.upload_picks.is_empty() {
            self.push_log("Ошибка: выберите файлы или папку для выгрузки.");
            cx.notify();
            return;
        }
        let paths = std::mem::take(&mut self.upload_picks);
        let dest = self.upload_dest.clone();
        let overwrite = self.upload_overwrite;
        let first = paths
            .first()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "файлы".to_string());
        self.upload_open = false;
        self.upload_picker_open = false;
        self.upload_new_open = false;
        let ok = format!("Выгрузка запущена: {first} → {dest}");
        self.act(ok, move |svc| async move {
            svc.create_upload(CreateUploadRequest {
                paths,
                dest_dir: dest,
                overwrite: Some(overwrite),
                concurrency: None,
            })
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
        });
        cx.notify();
    }

    /// Окно «Выгрузка на Диск»: что выгрузить (файлы/папки), папка на Диске
    /// (браузер папок), «Перезаписывать существующие файлы», «Отмена / Выгрузить».
    pub(crate) fn render_upload(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = active_theme();
        let dark = theme.is_dark();
        let pal = palette(theme);
        let panel_bg = if dark { pal.card } else { pal.detail };

        let mut panel = div()
            .id("upload-panel")
            .on_click(cx.listener(|_, _: &ClickEvent, _w, cx| cx.stop_propagation()))
            .w(px(560.))
            .max_w(relative(0.92))
            .max_h(relative(0.94))
            .overflow_y_scroll()
            .bg(panel_bg)
            .text_color(pal.text)
            .rounded(px(12.))
            .border_1()
            .border_color(pal.border)
            .p_4()
            .flex()
            .flex_col()
            .gap_3();

        // Заголовок + закрыть.
        panel = panel.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .text_lg()
                        .font_weight(FontWeight::BOLD)
                        .child("Выгрузка на Диск"),
                )
                .child(
                    Button::new("upload-close")
                        .ghost()
                        .label("✕")
                        .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                            this.upload_open = false;
                            this.upload_picker_open = false;
                            this.upload_new_open = false;
                            cx.notify();
                        })),
                ),
        );

        // Что выгрузить.
        let mut block = div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Что выгрузить"),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new("upload-pick-files")
                            .label("Выбрать файлы…")
                            .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                this.pick_upload(false);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("upload-pick-folder")
                            .label("Выбрать папку…")
                            .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                this.pick_upload(true);
                                cx.notify();
                            })),
                    ),
            );
        if !self.upload_picks.is_empty() {
            let mut chips = div().flex().flex_row().flex_wrap().gap_1();
            for (i, p) in self.upload_picks.iter().enumerate() {
                chips = chips.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .rounded(px(7.))
                        .border_1()
                        .border_color(pal.card_border)
                        .bg(pal.card)
                        .px_2()
                        .py_1()
                        .text_xs()
                        .child(
                            div()
                                .max_w(px(360.))
                                .truncate()
                                .child(if self.privacy_mode {
                                    if yd_core::fs_path(p).is_dir() {
                                        format!("Папка {}", i + 1)
                                    } else {
                                        format!("Файл {}", i + 1)
                                    }
                                } else {
                                    p.display().to_string()
                                }),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("upload-pick-x-{i}")))
                                .cursor_pointer()
                                .text_color(pal.muted)
                                .hover(|s| s.text_color(pal.err))
                                .child("✕")
                                .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                                    if i < this.upload_picks.len() {
                                        this.upload_picks.remove(i);
                                    }
                                    cx.notify();
                                })),
                        ),
                );
            }
            block = block.child(chips);
        }
        block = block.child(
            div()
                .text_xs()
                .text_color(pal.muted)
                .whitespace_normal()
                .child(
                    "Можно выбрать и файлы, и папки — папки обходятся целиком вместе с подпапками.",
                ),
        );
        panel = panel.child(block);

        // Папка на Диске (браузер папок твоего Диска).
        let mut dest_block = div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Папка на Диске"),
            )
            .child(
                div()
                    .id("upload-dest")
                    .cursor_pointer()
                    .w_full()
                    .h(px(32.))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(pal.field_border)
                    .bg(pal.card)
                    .hover(|s| s.border_color(pal.accent_text))
                    .child(div().text_color(pal.warn).child("▰"))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(if self.privacy_mode {
                                PRIVACY_PATH.to_string()
                            } else {
                                self.upload_dest.clone()
                            }),
                    )
                    .child(div().text_xs().text_color(pal.muted).child(
                        if self.upload_picker_open {
                            "свернуть ▴"
                        } else {
                            "изменить ▾"
                        },
                    ))
                    .on_click(
                        cx.listener(|this, _: &ClickEvent, _w, cx| this.toggle_upload_picker(cx)),
                    ),
            );
        if self.upload_picker_open {
            let mut pk = div().flex().flex_col().gap_1();
            // Хлебные крошки.
            let mut crumbs = div()
                .flex()
                .flex_row()
                .items_center()
                .gap_1()
                .flex_wrap()
                .text_xs()
                .text_color(pal.muted)
                .child("Папка:");
            crumbs =
                crumbs.child(
                    div()
                        .id("upload-crumb-root")
                        .cursor_pointer()
                        .text_color(pal.accent_text)
                        .hover(|s| s.underline())
                        .child("/")
                        .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                            this.upload_goto("/".into(), cx)
                        })),
                );
            let mut acc = String::new();
            for (ci, seg) in self
                .upload_cur_dir
                .split('/')
                .filter(|s| !s.is_empty())
                .enumerate()
            {
                acc.push('/');
                acc.push_str(seg);
                let target = acc.clone();
                crumbs = crumbs.child(div().child("/")).child(
                    div()
                        .id(SharedString::from(format!("upload-crumb-{ci}")))
                        .cursor_pointer()
                        .text_color(pal.accent_text)
                        .hover(|s| s.underline())
                        .child(if self.privacy_mode {
                            format!("Папка {}", ci + 1)
                        } else {
                            seg.to_string()
                        })
                        .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                            this.upload_goto(target.clone(), cx)
                        })),
                );
            }
            if self.upload_cur_dir == self.upload_dest {
                crumbs = crumbs.child(div().text_color(pal.ok).child("✓ выбрана"));
            }
            pk = pk.child(crumbs);

            // Список подпапок.
            let mut list = div()
                .id("upload-folder-list")
                .flex()
                .flex_col()
                .max_h(if self.upload_folders_big {
                    px(420.)
                } else {
                    px(180.)
                })
                .overflow_y_scroll()
                .rounded(px(8.))
                .border_1()
                .border_color(pal.card_border)
                .bg(pal.card);
            if self.upload_cur_dir != "/" {
                let up = parent_dir(&self.upload_cur_dir);
                list = list.child(
                    div()
                        .id("upload-up")
                        .cursor_pointer()
                        .px_3()
                        .py_2()
                        .text_sm()
                        .text_color(pal.muted)
                        .hover(|s| s.bg(pal.button_hover))
                        .child(".. наверх")
                        .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                            this.upload_goto(up.clone(), cx)
                        })),
                );
            }
            if let Some(err) = self.upload_folders_err.clone() {
                list = list.child(
                    div()
                        .px_3()
                        .py_3()
                        .text_xs()
                        .text_color(pal.err)
                        .whitespace_normal()
                        .child(if self.privacy_mode {
                            "Ошибка загрузки списка папок (подробности скрыты)".to_string()
                        } else {
                            err
                        }),
                );
            } else if let Some(folders) = self.upload_folders.clone() {
                if folders.is_empty() {
                    list = list.child(
                        div()
                            .px_3()
                            .py_3()
                            .text_xs()
                            .text_color(pal.muted)
                            .whitespace_normal()
                            .child("Подпапок нет — можно выбрать эту папку или создать новую."),
                    );
                }
                for (list_index, name) in folders.into_iter().enumerate() {
                    let dir = if self.upload_cur_dir == "/" {
                        format!("/{name}")
                    } else {
                        format!("{}/{name}", self.upload_cur_dir)
                    };
                    let is_chosen = dir == self.upload_dest;
                    let mut row =
                        div()
                            .id(SharedString::from(format!("upload-dir-{dir}")))
                            .cursor_pointer()
                            .px_3()
                            .py_2()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .text_sm()
                            .hover(|s| s.bg(pal.button_hover))
                            .child(div().text_color(pal.warn).child("▰"))
                            .child(div().flex_1().min_w_0().truncate().child(
                                if self.privacy_mode {
                                    format!("Папка {}", list_index + 1)
                                } else {
                                    name
                                },
                            ));
                    if is_chosen {
                        row = row.child(div().text_xs().text_color(pal.ok).child("✓ выбрана"));
                    }
                    let dir2 = dir.clone();
                    list = list.child(row.on_click(cx.listener(
                        move |this, _: &ClickEvent, _w, cx| this.upload_goto(dir2.clone(), cx),
                    )));
                }
            } else {
                list = list.child(
                    div()
                        .px_3()
                        .py_3()
                        .text_xs()
                        .text_color(pal.muted)
                        .child("Загрузка списка папок…"),
                );
            }
            pk = pk.child(list);

            // Новая папка.
            if self.upload_new_open {
                pk = pk.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .pt_1()
                        .child(
                            div()
                                .id("upload-new-wrap")
                                .flex_1()
                                .min_w_0()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|_, _: &MouseDownEvent, _w, cx| {
                                        cx.stop_propagation()
                                    }),
                                )
                                .child(Input::new(&self.upload_new_input)),
                        )
                        .child(
                            Button::new("upload-new-create")
                                .primary()
                                .label("Создать")
                                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                    this.create_upload_folder(window, cx)
                                })),
                        )
                        .child(
                            Button::new("upload-new-cancel")
                                .ghost()
                                .label("Отмена")
                                .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                    this.upload_new_open = false;
                                    cx.notify();
                                })),
                        ),
                );
            }
            pk = pk.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .pt_1()
                    .child(
                        Button::new("upload-new-open")
                            .ghost()
                            .label("+ Новая папка…")
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.upload_new_open = true;
                                this.upload_new_input
                                    .update(cx, |st, cx| st.set_value("", window, cx));
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("upload-list-size")
                            .ghost()
                            .label(if self.upload_folders_big {
                                "Свернуть список ▴"
                            } else {
                                "Развернуть список ▾"
                            })
                            .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                this.upload_folders_big = !this.upload_folders_big;
                                cx.notify();
                            })),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("upload-picker-cancel")
                            .label("Отмена")
                            .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                this.upload_picker_open = false;
                                this.upload_new_open = false;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("upload-picker-choose")
                            .primary()
                            .label("Выбрать эту папку")
                            .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                this.upload_dest = this.upload_cur_dir.clone();
                                this.upload_picker_open = false;
                                this.upload_new_open = false;
                                let msg = format!("Папка на Диске: {}", this.upload_dest);
                                this.push_log(msg);
                                cx.notify();
                            })),
                    ),
            );
            dest_block = dest_block.child(pk);
        }
        dest_block = dest_block.child(
            div()
                .text_xs()
                .text_color(pal.muted)
                .whitespace_normal()
                .child("Папки берутся из твоего Диска. Зайди в нужную папку и нажми «Выбрать эту папку» — или создай новую (папка создаётся на Диске сразу)."),
        );
        panel = panel.child(dest_block);

        // Перезапись.
        let ow = self.upload_overwrite;
        panel = panel.child(
            Checkbox::new("upload-overwrite")
                .checked(ow)
                .label("Перезаписывать существующие файлы на Диске")
                .on_click(cx.listener(|this, checked: &bool, _w, cx| {
                    this.upload_overwrite = *checked;
                    cx.notify();
                })),
        );

        // Превью.
        let preview = if self.upload_picks.is_empty() {
            "Ничего не выбрано — выберите файлы или папку.".to_string()
        } else {
            let parts: Vec<String> = self
                .upload_picks
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    if self.privacy_mode {
                        if yd_core::fs_path(p).is_dir() {
                            format!("папка «Папка {}»", i + 1)
                        } else {
                            format!("файл «Файл {}»", i + 1)
                        }
                    } else {
                        let name = p
                            .file_name()
                            .map(|n| n.to_string_lossy().to_string())
                            .unwrap_or_else(|| p.display().to_string());
                        if yd_core::fs_path(p).is_dir() {
                            format!("папка «{name}»")
                        } else {
                            format!("файл «{name}»")
                        }
                    }
                })
                .collect();
            format!(
                "Будет выгружено: {} → {}",
                parts.join(", "),
                if self.privacy_mode {
                    PRIVACY_PATH
                } else {
                    &self.upload_dest
                }
            )
        };
        panel = panel.child(
            div()
                .text_xs()
                .text_color(pal.muted)
                .whitespace_normal()
                .px_3()
                .py_2()
                .rounded(px(8.))
                .border_1()
                .border_dashed()
                .border_color(pal.card_border)
                .bg(pal.card)
                .child(preview),
        );

        // Кнопки.
        panel = panel.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_end()
                .gap_2()
                .child(
                    Button::new("upload-cancel")
                        .label("Отмена")
                        .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                            this.upload_open = false;
                            this.upload_picker_open = false;
                            this.upload_new_open = false;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("upload-submit")
                        .primary()
                        .label("Выгрузить")
                        .on_click(
                            cx.listener(|this, _: &ClickEvent, _w, cx| this.submit_upload(cx)),
                        ),
                ),
        );

        div()
            .id("upload-backdrop")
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
                this.upload_open = false;
                this.upload_picker_open = false;
                this.upload_new_open = false;
                cx.notify();
            }))
            .child(panel)
            .into_any_element()
    }
}
