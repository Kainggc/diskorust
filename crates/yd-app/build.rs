//! Встраивание иконки и свойств версии в `diskorust.exe` (Windows-ресурсы).
//!
//! Манифест с `longPathAware` сюда не встраивается: GPUI уже поставляет свой
//! манифест (ресурс MANIFEST/1 в gpui.lib), а второй ресурс того же типа/ID
//! даёт CVT1100 при линковке. Длинные пути (>260) работают за счёт
//! verbatim-префикса `\\?\` на всех файловых операциях (`yd_core::fs_path`).

#[cfg(windows)]
fn version_u64() -> u64 {
    let ver = std::env::var("CARGO_PKG_VERSION").unwrap_or_default();
    let mut parts = ver.split('.').map(|s| {
        s.split(|c: char| !c.is_ascii_digit())
            .next()
            .unwrap_or("0")
            .parse::<u64>()
            .unwrap_or(0)
    });
    let major = parts.next().unwrap_or(0) & 0xffff;
    let minor = parts.next().unwrap_or(0) & 0xffff;
    let patch = parts.next().unwrap_or(0) & 0xffff;
    (major << 48) | (minor << 32) | (patch << 16)
}

#[cfg(windows)]
fn set_properties(res: &mut winresource::WindowsResource, description: &str, original: &str) {
    let ver = std::env::var("CARGO_PKG_VERSION").unwrap_or_default();
    res.set("FileDescription", description);
    res.set("ProductName", "Diskorust");
    res.set("CompanyName", "Redgitor Petrov");
    res.set("LegalCopyright", "GPL-3.0-only, Redgitor Petrov");
    res.set("OriginalFilename", original);
    res.set("InternalName", original.trim_end_matches(".exe"));
    res.set("FileVersion", &ver);
    res.set("ProductVersion", &ver);
    let v = version_u64();
    res.set_version_info(winresource::VersionInfo::FILEVERSION, v);
    res.set_version_info(winresource::VersionInfo::PRODUCTVERSION, v);
}

fn main() {
    println!("cargo:rerun-if-changed=../../assets/icon.ico");
    println!("cargo:rerun-if-env-changed=CARGO_PKG_VERSION");
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../../assets/icon.ico");
        set_properties(
            &mut res,
            "Diskorust — загрузка и выгрузка Яндекс.Диска",
            "diskorust.exe",
        );
        if let Err(e) = res.compile() {
            println!("cargo:warning=не удалось встроить ресурсы exe: {e}");
        }
    }
}
