//! `yd-app` — GUI на Rust + GPUI (`gpui-kit`).
//!
//! Сейчас это каркас: окно с заглушкой. Вьюхи и экраны появятся после
//! утверждения макета (этап 1 плана), реализация — этапы 7–8.

use gpui_kit::component::label::Label;
use gpui_kit::*;

struct Root;

impl Render for Root {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(Label::new("YaDisk Rust — каркас приложения"))
    }
}

fn main() {
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(|cx| {
            gpui_kit::init(cx);
            gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| cx.new(|_| Root))
                .detach_and_log_err(cx);
        });
}
