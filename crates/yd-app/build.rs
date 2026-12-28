//! Встраивание иконки в `yadirust.exe` (Windows-ресурс ICON).
//!
//! Манифест с `longPathAware` сюда не встраивается: GPUI уже поставляет свой
//! манифест (ресурс MANIFEST/1 в gpui.lib), а второй ресурс того же типа/ID
//! даёт CVT1100 при линковке. Длинные пути (>260) работают за счёт
//! verbatim-префикса `\\?\` на всех файловых операциях (`yd_core::fs_path`).

fn main() {
    println!("cargo:rerun-if-changed=../../assets/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../../assets/icon.ico");
        if let Err(e) = res.compile() {
            println!("cargo:warning=не удалось встроить иконку: {e}");
        }
    }
}
