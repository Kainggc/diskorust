//! Портативные права на файлы данных.
//!
//! Файлы `state.db`, `control.json` и папка `logs` не привязываются к SID
//! пользователя: после переустановки Windows (или переноса на другой ПК)
//! owner-only DACL старого аккаунта не пустил бы нового пользователя к базе.
//! Новые файлы наследуют права папки данных; старые owner-only DACL от 0.9.x
//! при запуске возвращаются к наследованию (`restore_inherited_acl`).
//! Атомарная запись `control.json` (temp + rename) сохраняется.

/// Вернуть файлу/папке наследование прав от родительского каталога (Windows).
/// Best-effort: если файл не существует или нет прав — тихо ничего не делает.
/// На не-Windows — no-op (целевая платформа Windows).
pub fn restore_inherited_acl(path: &std::path::Path) {
    #[cfg(windows)]
    {
        let p = yd_core::fs_path(path);
        if let Some(parent) = p.parent() {
            let _ = imp::restore_inherited(&p, parent);
        }
    }
    #[cfg(not(windows))]
    {
        let _ = path;
    }
}

/// Атомарно записать файл (temp в той же папке + rename), с обычными
/// наследуемыми от папки правами. Используется для `control.json`.
pub fn write_atomic_file(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        imp::write_atomic(&yd_core::fs_path(path), bytes)
    }
    #[cfg(not(windows))]
    {
        imp_unix::write_atomic(path, bytes)
    }
}

/// Сравнивать только ACE-права, без служебных флагов SDDL (AI/P и т.п.).
#[cfg(all(windows, test))]
pub(crate) fn dacl_aces(sddl: &str) -> &str {
    sddl.find('(').map(|i| &sddl[i..]).unwrap_or(sddl)
}

/// DACL объекта в строковом SDDL-виде (для тестов, что запуск не меняет права
/// папки данных и что старые приватные DACL возвращаются к наследованию).
#[cfg(all(windows, test))]
pub(crate) fn dacl_sddl(path: &std::path::Path) -> Option<String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Authorization::{
        ConvertSecurityDescriptorToStringSecurityDescriptorW, GetNamedSecurityInfoW, SE_FILE_OBJECT,
    };
    use windows_sys::Win32::Security::{DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR};
    let w: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    // SAFETY: w — валидная UTF-16 строка с нулём; sd освобождается ниже.
    let err = unsafe {
        GetNamedSecurityInfoW(
            w.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut sd,
        )
    };
    if err != 0 || sd.is_null() {
        return None;
    }
    let mut s: *mut u16 = std::ptr::null_mut();
    // SAFETY: sd — валидный дескриптор безопасности.
    let ok = unsafe {
        ConvertSecurityDescriptorToStringSecurityDescriptorW(
            sd,
            1,
            DACL_SECURITY_INFORMATION,
            &mut s,
            std::ptr::null_mut(),
        )
    };
    let out = if ok != 0 && !s.is_null() {
        let mut n = 0usize;
        while unsafe { *s.add(n) } != 0 {
            n += 1;
        }
        // SAFETY: s указывает на строку из n UTF-16 единиц.
        Some(String::from_utf16_lossy(unsafe {
            std::slice::from_raw_parts(s, n)
        }))
    } else {
        None
    };
    // SAFETY: s и sd получены от системных функций и больше не нужны.
    unsafe {
        if !s.is_null() {
            LocalFree(s as *mut _);
        }
        LocalFree(sd);
    }
    out
}

/// Выставить файлу приватную owner-only DACL (как в 0.9.9) — только для теста
/// миграции старых файлов.
#[cfg(all(windows, test))]
pub(crate) fn apply_private_dacl_for_test(path: &std::path::Path) {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SE_FILE_OBJECT, SetNamedSecurityInfoW,
    };
    use windows_sys::Win32::Security::{
        ACL, DACL_SECURITY_INFORMATION, GetSecurityDescriptorDacl,
        PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR,
    };
    const SDDL: &str = "D:P(A;;FA;;;OW)(A;;FA;;;SY)(A;;FA;;;BA)";
    let sddl: Vec<u16> = SDDL.encode_utf16().chain(std::iter::once(0)).collect();
    let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    let ok = unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            1,
            &mut sd,
            std::ptr::null_mut(),
        )
    };
    assert_ne!(
        ok,
        0,
        "ConvertStringSecurityDescriptor: {}",
        std::io::Error::last_os_error()
    );
    let mut present = 0;
    let mut dacl: *mut ACL = std::ptr::null_mut();
    let mut defaulted = 0;
    let ok = unsafe { GetSecurityDescriptorDacl(sd, &mut present, &mut dacl, &mut defaulted) };
    assert_ne!(ok, 0);
    let w: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let err = unsafe {
        SetNamedSecurityInfoW(
            w.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            dacl,
            std::ptr::null(),
        )
    };
    assert_eq!(err, 0, "SetNamedSecurityInfoW: {err}");
    unsafe {
        LocalFree(sd);
    }
}

#[cfg(windows)]
mod imp {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use windows_sys::Win32::Foundation::{
        CloseHandle, GENERIC_WRITE, INVALID_HANDLE_VALUE, LocalFree,
    };
    use windows_sys::Win32::Security::Authorization::{
        GetNamedSecurityInfoW, SE_FILE_OBJECT, SetNamedSecurityInfoW,
    };
    use windows_sys::Win32::Security::{
        ACL, DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, UNPROTECTED_DACL_SECURITY_INFORMATION,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CREATE_NEW, CreateFileW, FILE_ATTRIBUTE_NORMAL, FlushFileBuffers,
        MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW, WriteFile,
    };

    fn wide(s: &OsStr) -> Vec<u16> {
        s.encode_wide().chain(std::iter::once(0)).collect()
    }

    /// Восстановить наследование DACL от родительского каталога.
    pub fn restore_inherited(path: &Path, parent: &Path) -> Result<(), ()> {
        let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
        let mut dacl: *mut ACL = std::ptr::null_mut();
        let wparent = wide(parent.as_os_str());
        // SAFETY: wparent — валидная UTF-16 строка с нулём; sd освобождается ниже.
        let err = unsafe {
            GetNamedSecurityInfoW(
                wparent.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut dacl,
                std::ptr::null_mut(),
                &mut sd,
            )
        };
        if err != 0 || sd.is_null() || dacl.is_null() {
            if !sd.is_null() {
                unsafe {
                    LocalFree(sd);
                }
            }
            return Err(());
        }
        let wpath = wide(path.as_os_str());
        // SAFETY: wpath — валидная строка с нулём; DACL принадлежит sd и жив на время вызова.
        let err = unsafe {
            SetNamedSecurityInfoW(
                wpath.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION | UNPROTECTED_DACL_SECURITY_INFORMATION,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                dacl,
                std::ptr::null_mut(),
            )
        };
        // SAFETY: sd получен от GetNamedSecurityInfoW и больше не нужен.
        unsafe {
            LocalFree(sd);
        }
        if err == 0 { Ok(()) } else { Err(()) }
    }

    /// Создать temp-файл в той же папке, записать байты и атомарно заменить
    /// целевой файл (`MoveFileExW` с REPLACE_EXISTING). Права файла — обычные,
    /// наследуемые от папки данных (портативно после переустановки Windows).
    pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
        if bytes.len() > u32::MAX as usize {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "файл слишком большой",
            ));
        }
        let parent = path.parent().unwrap_or_else(|| Path::new("."));
        let name = path
            .file_name()
            .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "нет имени"))?;
        let tmp = parent.join(format!(
            ".{}.{}.tmp",
            name.to_string_lossy(),
            uuid::Uuid::new_v4().simple()
        ));
        let wtmp = wide(tmp.as_os_str());
        // SAFETY: wtmp — валидная строка с нулём; обычные атрибуты для портативности.
        let h = unsafe {
            CreateFileW(
                wtmp.as_ptr(),
                GENERIC_WRITE,
                0,
                std::ptr::null(),
                CREATE_NEW,
                FILE_ATTRIBUTE_NORMAL,
                std::ptr::null_mut(),
            )
        };
        if h == INVALID_HANDLE_VALUE {
            return Err(std::io::Error::last_os_error());
        }
        let write_res = (|| -> std::io::Result<()> {
            let mut written: u32 = 0;
            // SAFETY: h — открытый дескриптор, bytes валиден на время вызова.
            let ok = unsafe {
                WriteFile(
                    h,
                    bytes.as_ptr().cast(),
                    bytes.len() as u32,
                    &mut written,
                    std::ptr::null_mut(),
                )
            };
            if ok == 0 || written as usize != bytes.len() {
                return Err(std::io::Error::last_os_error());
            }
            // SAFETY: h — открытый дескриптор файла.
            if unsafe { FlushFileBuffers(h) } == 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        })();
        // SAFETY: h открыт выше и больше не используется.
        unsafe {
            CloseHandle(h);
        }
        if let Err(e) = write_res {
            let _ = std::fs::remove_file(yd_core::fs_path(&tmp));
            return Err(e);
        }
        let wtarget = wide(path.as_os_str());
        // SAFETY: wtmp/wtarget — валидные UTF-16 строки с нулём; h закрыт.
        let moved = unsafe {
            MoveFileExW(
                wtmp.as_ptr(),
                wtarget.as_ptr(),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        };
        if moved == 0 {
            let e = std::io::Error::last_os_error();
            let _ = std::fs::remove_file(yd_core::fs_path(&tmp));
            return Err(e);
        }
        Ok(())
    }
}

#[cfg(not(windows))]
mod imp_unix {
    use std::io::Write;
    #[cfg(unix)]
    use std::os::unix::fs::OpenOptionsExt;
    use std::path::Path;

    pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
        let parent = path.parent().unwrap_or_else(|| Path::new("."));
        let name = path.file_name().ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::InvalidInput, "нет имени файла")
        })?;
        let tmp = parent.join(format!(
            ".{}.{}.tmp",
            name.to_string_lossy(),
            uuid::Uuid::new_v4().simple()
        ));
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        opts.mode(0o600);
        let mut f = opts.open(&tmp)?;
        let res = (|| -> std::io::Result<()> {
            f.write_all(bytes)?;
            f.sync_all()?;
            drop(f);
            std::fs::rename(&tmp, path)
        })();
        if res.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        res
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_atomic_file_is_atomic_and_leaves_no_temp() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("control.json");
        write_atomic_file(&p, b"{\"v\":1}").unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"{\"v\":1}");
        write_atomic_file(&p, b"{\"v\":2}").unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"{\"v\":2}");
        let leftovers: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "остались temp-файлы: {leftovers:?}");
    }

    #[cfg(windows)]
    #[test]
    fn write_atomic_file_inherits_folder_dacl() {
        let dir = tempfile::tempdir().unwrap();
        let probe = dir.path().join("probe.txt");
        std::fs::write(&probe, b"x").unwrap();
        let target = dir.path().join("control.json");
        write_atomic_file(&target, b"{}").unwrap();
        assert_eq!(
            dacl_aces(&dacl_sddl(&target).unwrap()),
            dacl_aces(&dacl_sddl(&probe).unwrap()),
            "права control.json должны наследоваться от папки, а не быть owner-only"
        );
    }

    #[cfg(windows)]
    #[test]
    fn restore_inherited_acl_removes_private_dacl() {
        let dir = tempfile::tempdir().unwrap();
        let probe = dir.path().join("probe.txt");
        std::fs::write(&probe, b"x").unwrap();
        let old = dir.path().join("state.db");
        std::fs::write(&old, b"{}").unwrap();
        apply_private_dacl_for_test(&old);
        let private = dacl_sddl(&old).unwrap();
        assert!(private.contains("OW"), "ожидали owner-only DACL: {private}");
        assert_ne!(dacl_aces(&private), dacl_aces(&dacl_sddl(&probe).unwrap()));
        restore_inherited_acl(&old);
        assert_eq!(
            dacl_aces(&dacl_sddl(&old).unwrap()),
            dacl_aces(&dacl_sddl(&probe).unwrap()),
            "после восстановления наследования ACE-права совпадают с обычным файлом папки"
        );
    }
}
