//! Версия и описание в свойствах `diskorust.exe`-спутников (Windows-ресурсы).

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

fn main() {
    println!("cargo:rerun-if-env-changed=CARGO_PKG_VERSION");
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let ver = std::env::var("CARGO_PKG_VERSION").unwrap_or_default();
        let mut res = winresource::WindowsResource::new();
        res.set(
            "FileDescription",
            "Diskorust MCP — сервер инструментов для ИИ-агента",
        );
        res.set("ProductName", "Diskorust");
        res.set("CompanyName", "Redgitor Petrov");
        res.set("LegalCopyright", "GPL-3.0-only, Redgitor Petrov");
        res.set("OriginalFilename", "diskorust-mcp.exe");
        res.set("InternalName", "diskorust-mcp");
        res.set("FileVersion", &ver);
        res.set("ProductVersion", &ver);
        let v = version_u64();
        res.set_version_info(winresource::VersionInfo::FILEVERSION, v);
        res.set_version_info(winresource::VersionInfo::PRODUCTVERSION, v);
        if let Err(e) = res.compile() {
            println!("cargo:warning=не удалось встроить ресурсы exe: {e}");
        }
    }
}
