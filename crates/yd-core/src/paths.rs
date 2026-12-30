//! Пути для локальных файлов: verbatim-префикс Windows для длинных путей
//! (обход лимита 260 символов), ключ сравнения без учёта регистра и обрезка
//! имён под суффикс `.part`.

use std::path::{Path, PathBuf};

/// Максимальная длина одного компонента локального имени в единицах UTF-16.
/// Не 255, а 250: суффикс `.part` добавляет 5 единиц и тоже должен помещаться.
pub const MAX_LOCAL_NAME_UNITS: usize = 250;

/// Длина строки в единицах UTF-16 (как считает NTFS/FAT).
pub fn utf16_units(s: &str) -> usize {
    s.encode_utf16().count()
}

/// Обрезать строку до `max` единиц UTF-16, не разрывая символ.
pub fn truncate_utf16(s: &str, max: usize) -> String {
    let mut out = String::new();
    let mut used = 0usize;
    for ch in s.chars() {
        let w = ch.len_utf16();
        if used + w > max {
            break;
        }
        out.push(ch);
        used += w;
    }
    out
}

/// Обрезать имя файла до `max` единиц UTF-16, по возможности сохранив
/// расширение (`длинное_имя.mp4` → `…mp4`); хвостовые точки/пробелы снимаются.
pub fn truncate_name_utf16(name: &str, max: usize) -> String {
    if utf16_units(name) <= max {
        return name.to_string();
    }
    if max == 0 {
        return String::new();
    }
    let path = Path::new(name);
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .filter(|e| !e.is_empty())
        .map(|e| format!(".{e}"))
        .unwrap_or_default();
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or(name);
    let ext_units = utf16_units(&ext);
    let keep_ext = !ext.is_empty() && ext_units + 1 < max;
    let stem_max = if keep_ext { max - ext_units } else { max };
    let mut stem_cut = truncate_utf16(stem, stem_max);
    let trimmed = stem_cut.trim_end_matches(['.', ' ']).trim_end().len();
    stem_cut.truncate(trimmed);
    if stem_cut.is_empty() {
        stem_cut = truncate_utf16("file", stem_max);
    }
    let mut out = if keep_ext {
        format!("{stem_cut}{ext}")
    } else {
        let cut = truncate_utf16(name, max);
        cut.trim_end_matches(['.', ' ']).trim_end().to_string()
    };
    if utf16_units(&out) > max {
        out = truncate_utf16(&out, max)
            .trim_end_matches(['.', ' '])
            .trim_end()
            .to_string();
    }
    if out.is_empty() {
        out = truncate_utf16("file", max);
    }
    out
}

/// Длина строки в единицах файловой системы для одного компонента пути:
/// на Windows — единицы UTF-16 (NTFS/FAT), на macOS/Unix — байты UTF-8 (APFS/ext4).
pub fn local_name_len(s: &str) -> usize {
    if cfg!(windows) {
        utf16_units(s)
    } else {
        s.len()
    }
}

/// Обрезать строку до `max` единиц текущей файловой системы (UTF-16 на Windows,
/// байты UTF-8 на macOS/Unix), не разрывая символ.
pub fn truncate_local_units(s: &str, max: usize) -> String {
    if cfg!(windows) {
        return truncate_utf16(s, max);
    }
    let mut out = String::new();
    let mut used = 0usize;
    for ch in s.chars() {
        let w = ch.len_utf8();
        if used + w > max {
            break;
        }
        out.push(ch);
        used += w;
    }
    out
}

/// Обрезать имя файла до `max` единиц текущей файловой системы (UTF-16 на Windows,
/// байты UTF-8 на macOS/Unix), по возможности сохранив расширение.
pub fn truncate_local_name(name: &str, max: usize) -> String {
    if cfg!(windows) {
        return truncate_name_utf16(name, max);
    }
    if name.len() <= max {
        return name.to_string();
    }
    if max == 0 {
        return String::new();
    }
    let path = Path::new(name);
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .filter(|e| !e.is_empty())
        .map(|e| format!(".{e}"))
        .unwrap_or_default();
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or(name);
    let ext_len = ext.len();
    let keep_ext = !ext.is_empty() && ext_len + 1 < max;
    let stem_max = if keep_ext { max - ext_len } else { max };
    let mut stem_cut = truncate_local_units(stem, stem_max);
    let trimmed = stem_cut.trim_end_matches(['.', ' ']).trim_end().len();
    stem_cut.truncate(trimmed);
    if stem_cut.is_empty() {
        stem_cut = truncate_local_units("file", stem_max);
    }
    let mut out = if keep_ext {
        format!("{stem_cut}{ext}")
    } else {
        let cut = truncate_local_units(name, max);
        cut.trim_end_matches(['.', ' ']).trim_end().to_string()
    };
    if out.len() > max {
        out = truncate_local_units(&out, max)
            .trim_end_matches(['.', ' '])
            .trim_end()
            .to_string();
    }
    if out.is_empty() {
        out = truncate_local_units("file", max);
    }
    out
}

/// Ключ сравнения локальных путей: на Windows и macOS (APFS по умолчанию
/// регистронезависим) без учёта регистра; на Windows также приводятся
/// разделители. Используется для поиска коллизий имён (`File.mp4` и `file.mp4`).
pub fn path_key(path: &Path) -> String {
    let s = path.to_string_lossy();
    if cfg!(windows) {
        s.replace('/', "\\").to_lowercase()
    } else if cfg!(target_os = "macos") {
        s.to_lowercase()
    } else {
        s.into_owned()
    }
}

#[cfg(windows)]
fn normalize_lexical(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    // Выше корня — оставляем как есть (для абсолютных путей не бывает).
                    out.push(c.as_os_str());
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Путь для передачи в `std::fs`/`tokio::fs` на Windows: абсолютный
/// verbatim-путь `\\?\C:\…` или `\\?\UNC\server\share\…`, который обходит
/// ограничение MAX_PATH (260 символов) без манифеста. На других ОС — как есть.
///
/// В базе, UI и логах хранятся обычные пути; в verbatim их переводят только
/// на границе файловых операций (функции `fs_path`).
pub fn fs_path(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        use std::ffi::OsString;
        use std::os::windows::ffi::{OsStrExt, OsStringExt};
        use std::path::{Component, Prefix};
        let abs = if path.is_absolute() {
            path.to_path_buf()
        } else {
            std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
        };
        let abs = normalize_lexical(&abs);
        let mut comps = abs.components();
        let Some(Component::Prefix(prefix)) = comps.next() else {
            return abs;
        };
        let wide: Vec<u16> = abs.as_os_str().encode_wide().collect();
        match prefix.kind() {
            Prefix::VerbatimDisk(_) | Prefix::VerbatimUNC(_, _) | Prefix::Verbatim(_) => abs,
            Prefix::UNC(_, _) => {
                let mut out = Vec::with_capacity(wide.len() + 8);
                out.extend(r"\\?\UNC\".encode_utf16());
                // Пропускаем ведущие "\\" у UNC-пути.
                out.extend_from_slice(&wide[2..]);
                PathBuf::from(OsString::from_wide(&out))
            }
            Prefix::Disk(_) => {
                let mut out = Vec::with_capacity(wide.len() + 4);
                out.extend(r"\\?\".encode_utf16());
                out.extend_from_slice(&wide);
                PathBuf::from(OsString::from_wide(&out))
            }
            _ => abs,
        }
    }
    #[cfg(not(windows))]
    {
        path.to_path_buf()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncate_keeps_extension_and_utf16_limit() {
        let long = format!("{}.mp4", "a".repeat(300));
        let cut = truncate_name_utf16(&long, MAX_LOCAL_NAME_UNITS);
        assert_eq!(utf16_units(&cut), MAX_LOCAL_NAME_UNITS);
        assert!(cut.ends_with(".mp4"));
        assert!(cut.starts_with("aaa"));
        // Эмодзи занимает 2 единицы UTF-16 и не должен разрываться.
        let emoji = "😀".repeat(200);
        let cut_e = truncate_utf16(&emoji, 15);
        assert_eq!(utf16_units(&cut_e), 14);
        assert_eq!(cut_e.chars().count(), 7);
        assert_eq!(truncate_name_utf16("файл.bin", 250), "файл.bin");
    }

    #[test]
    fn truncate_without_extension_and_trailing_dots() {
        let long = format!("{}.", "x".repeat(300));
        let cut = truncate_name_utf16(&long, MAX_LOCAL_NAME_UNITS);
        assert!(utf16_units(&cut) <= MAX_LOCAL_NAME_UNITS);
        assert!(!cut.ends_with('.'));
        assert_eq!(truncate_name_utf16("abc.verylongextension", 8), "abc.very");
    }

    #[cfg(windows)]
    #[test]
    fn fs_path_adds_verbatim_prefix() {
        assert_eq!(
            fs_path(Path::new(r"C:\Temp\файл.txt")),
            PathBuf::from(r"\\?\C:\Temp\файл.txt")
        );
        assert_eq!(
            fs_path(Path::new(r"\\server\share\dir\f.txt")),
            PathBuf::from(r"\\?\UNC\server\share\dir\f.txt")
        );
        let already = PathBuf::from(r"\\?\C:\Temp\f.txt");
        assert_eq!(fs_path(&already), already);
        let cleaned = fs_path(Path::new(r"C:\Temp\dir\..\f.txt"));
        assert_eq!(cleaned, PathBuf::from(r"\\?\C:\Temp\f.txt"));
    }

    #[cfg(windows)]
    #[test]
    fn path_key_is_case_insensitive_on_windows() {
        assert_eq!(
            path_key(Path::new(r"C:\Out\File.MP4")),
            path_key(Path::new(r"c:\out\file.mp4"))
        );
        assert_eq!(
            path_key(Path::new("Dir/File.txt")),
            path_key(Path::new("dir\\file.txt"))
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn path_key_is_case_insensitive_on_macos() {
        assert_eq!(
            path_key(Path::new("/Users/Test/Out/File.MP4")),
            path_key(Path::new("/users/test/out/file.mp4"))
        );
    }

    #[test]
    fn truncate_local_name_fits_fs_limit_and_keeps_extension() {
        let long = format!("{}.mp4", "ф".repeat(300));
        let cut = truncate_local_name(&long, MAX_LOCAL_NAME_UNITS);
        assert!(local_name_len(&cut) <= MAX_LOCAL_NAME_UNITS);
        assert!(utf16_units(&cut) <= MAX_LOCAL_NAME_UNITS);
        assert!(cut.ends_with(".mp4"));
    }

    #[test]
    fn long_path_create_write_rename_roundtrip() {
        let root = std::env::temp_dir().join(format!("diskorust-longpath-{}", std::process::id()));
        let mut deep = root.clone();
        for i in 0..10 {
            deep.push(format!("segment-{i:02}-{}", "д".repeat(24)));
        }
        let parent = fs_path(&deep);
        std::fs::create_dir_all(&parent).expect("create_dir_all длинного пути");
        let fname = truncate_local_name(&format!("{}.mp4", "ф".repeat(300)), MAX_LOCAL_NAME_UNITS);
        let target = deep.join(&fname);
        // 250 единиц имени + ".part" = 255 — на пределе NTFS (UTF-16) / APFS (UTF-8).
        let part = target.with_file_name(format!(
            "{}.part",
            target.file_name().unwrap().to_string_lossy()
        ));
        std::fs::write(fs_path(&part), b"long-path-data").expect("write .part");
        std::fs::rename(fs_path(&part), fs_path(&target)).expect("rename длинного пути");
        let meta = std::fs::metadata(fs_path(&target)).expect("metadata длинного пути");
        assert_eq!(meta.len(), 14);
        assert!(!fs_path(&part).exists());
        std::fs::remove_dir_all(fs_path(&root)).expect("remove_dir_all длинного дерева");
    }
}
