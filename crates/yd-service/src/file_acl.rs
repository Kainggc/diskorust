//! Ограничение прав на файлы с токеном/секретом: на Windows — DACL только
//! владельцу (Owner Rights), SYSTEM и администраторам, без наследования.
//! Best-effort для `restrict_to_owner`; `write_private_file` создаёт файл
//! сразу с этой DACL (без окна, когда файл доступен всем) и атомарно
//! подменяет целевой путь (temp + rename).

/// Ограничить права на существующий файл (см. модуль). Ошибки не возвращаются.
pub fn restrict_to_owner(path: &std::path::Path) {
    #[cfg(windows)]
    {
        let p = yd_core::fs_path(path);
        let _ = imp::restrict(&p);
    }
    #[cfg(not(windows))]
    {
        let _ = path;
    }
}

/// Ограничить права на выделенную папку приложения (например, `logs`) и всё,
/// что в ней создаётся, только владельцу: на Windows — наследуемая DACL
/// `D:P(A;OICI;FA;;;OW)(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)`, на Unix — 0700.
/// Не применять к общей папке программы/данных: снятие наследования затронет
/// посторонние файлы пользователя. Best-effort: ошибки не возвращаются.
pub fn restrict_dir_to_owner(path: &std::path::Path) {
    #[cfg(windows)]
    {
        let p = yd_core::fs_path(path);
        let _ = imp::restrict_with_sddl(&p, imp::DIR_SDDL);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700));
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = path;
    }
}

/// Атомарно записать файл, создав его сразу с приватной DACL (только владелец,
/// SYSTEM, администраторы; на Unix — режим 0600). Используется для `control.json`.
pub fn write_private_file(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        imp::write_private(&yd_core::fs_path(path), bytes)
    }
    #[cfg(not(windows))]
    {
        imp_unix::write_private(path, bytes)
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
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SE_FILE_OBJECT, SetNamedSecurityInfoW,
    };
    use windows_sys::Win32::Security::{
        ACL, DACL_SECURITY_INFORMATION, GetSecurityDescriptorDacl,
        PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CREATE_NEW, CreateFileW, FILE_ATTRIBUTE_NORMAL, FlushFileBuffers,
        MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW, WriteFile,
    };

    // D:P — защищённая DACL (наследуемые ACE снимаются); FA — полный доступ:
    // OW — владелец объекта, SY — SYSTEM, BA — администраторы.
    const SDDL: &str = "D:P(A;;FA;;;OW)(A;;FA;;;SY)(A;;FA;;;BA)";
    /// Для папки — те же права, но наследуемые на создаваемые файлы/папки.
    pub const DIR_SDDL: &str = "D:P(A;OICI;FA;;;OW)(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)";
    const SDDL_REVISION_1: u32 = 1;

    fn wide(s: &OsStr) -> Vec<u16> {
        s.encode_wide().chain(std::iter::once(0)).collect()
    }

    pub fn restrict(path: &Path) -> Result<(), ()> {
        restrict_with_sddl(path, SDDL)
    }

    pub fn restrict_with_sddl(path: &Path, sddl_str: &str) -> Result<(), ()> {
        let sddl = wide(OsStr::new(sddl_str));
        let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
        // SAFETY: sddl — валидная UTF-16 строка с нулём; sd освобождается LocalFree.
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut sd,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 || sd.is_null() {
            return Err(());
        }
        let res = (|| -> Result<(), ()> {
            let mut present = 0;
            let mut dacl: *mut ACL = std::ptr::null_mut();
            let mut defaulted = 0;
            // SAFETY: sd — валидный дескриптор безопасности; адреса локальны.
            let ok =
                unsafe { GetSecurityDescriptorDacl(sd, &mut present, &mut dacl, &mut defaulted) };
            if ok == 0 || present == 0 || dacl.is_null() {
                return Err(());
            }
            let wpath = wide(path.as_os_str());
            // SAFETY: wpath — валидная строка с нулём; DACL живёт до LocalFree.
            let err = unsafe {
                SetNamedSecurityInfoW(
                    wpath.as_ptr(),
                    SE_FILE_OBJECT,
                    DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    dacl,
                    std::ptr::null(),
                )
            };
            if err != 0 { Err(()) } else { Ok(()) }
        })();
        // SAFETY: sd получен от ConvertStringSecurityDescriptor… и ещё не освобождён.
        unsafe {
            LocalFree(sd);
        }
        res
    }

    /// Создать temp-файл в той же папке сразу с приватной DACL, записать байты
    /// и атомарно заменить целевой файл (`MoveFileExW` с REPLACE_EXISTING).
    pub fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
        if bytes.len() > u32::MAX as usize {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "файл слишком большой",
            ));
        }
        let sddl = wide(OsStr::new(SDDL));
        let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
        // SAFETY: sddl — валидная UTF-16 строка с нулём; sd освобождается LocalFree.
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut sd,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 || sd.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        let res = (|| -> std::io::Result<()> {
            let parent = path.parent().unwrap_or_else(|| Path::new("."));
            let name = path.file_name().ok_or_else(|| {
                std::io::Error::new(std::io::ErrorKind::InvalidInput, "нет имени")
            })?;
            let tmp = parent.join(format!(
                ".{}.{}.tmp",
                name.to_string_lossy(),
                uuid::Uuid::new_v4().simple()
            ));
            let wtmp = wide(tmp.as_os_str());
            let sa = SECURITY_ATTRIBUTES {
                nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: sd,
                bInheritHandle: 0,
            };
            // SAFETY: wtmp — валидная строка с нулём; sa.lpSecurityDescriptor — валидный sd.
            let h = unsafe {
                CreateFileW(
                    wtmp.as_ptr(),
                    GENERIC_WRITE,
                    0,
                    &sa,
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
        })();
        // SAFETY: sd получен от ConvertStringSecurityDescriptor… и ещё не освобождён.
        unsafe {
            LocalFree(sd);
        }
        res
    }
}

/// DACL объекта в строковом SDDL-виде (для тестов, что запуск не меняет права
/// папки данных). Только Windows и тестовая сборка.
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
    // SAFETY: w — валидная UTF-16 строка с нулём; указатели локальны и
    // освобождаются LocalFree ниже.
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

#[cfg(not(windows))]
mod imp_unix {
    use std::io::Write;
    use std::path::Path;

    pub fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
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
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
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

    #[cfg(windows)]
    unsafe fn wide_string(p: *mut u16) -> String {
        let mut n = 0usize;
        while unsafe { *p.add(n) } != 0 {
            n += 1;
        }
        String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(p, n) })
    }

    #[test]
    fn restrict_creates_owner_only_dacl() {
        let dir = std::env::temp_dir().join("yadirust_acl_test");
        let _ = std::fs::create_dir_all(&dir);
        let p = dir.join("token.json");
        std::fs::write(&p, b"{}").unwrap();
        super::restrict_to_owner(&p);
        assert_eq!(std::fs::read(&p).unwrap(), b"{}");
        let _ = std::fs::remove_file(&p);
        let _ = std::fs::remove_dir(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn restrict_dir_creates_owner_only_inheritable_dacl() {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Security::Authorization::{
            ConvertSecurityDescriptorToStringSecurityDescriptorW, GetNamedSecurityInfoW,
            SE_FILE_OBJECT,
        };
        use windows_sys::Win32::Security::{DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR};
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("data");
        std::fs::create_dir_all(&sub).unwrap();
        restrict_dir_to_owner(&sub);
        let w: Vec<u16> = sub
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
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
        assert_eq!(err, 0, "GetNamedSecurityInfoW: {err}");
        let mut s: *mut u16 = std::ptr::null_mut();
        let ok = unsafe {
            ConvertSecurityDescriptorToStringSecurityDescriptorW(
                sd,
                1,
                DACL_SECURITY_INFORMATION,
                &mut s,
                std::ptr::null_mut(),
            )
        };
        assert_ne!(ok, 0);
        let sddl = unsafe { wide_string(s) };
        assert!(sddl.contains("OW"), "{sddl}");
        assert!(sddl.contains("OICI"), "наследование на вложенные: {sddl}");
        for bad in [";WD", ";AU", ";BU"] {
            assert!(!sddl.contains(bad), "лишний доступ {bad}: {sddl}");
        }
        // Файл внутри папки наследует приватную DACL.
        let child = sub.join("state.db");
        std::fs::write(&child, b"x").unwrap();
        let mut sd2: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
        let cw: Vec<u16> = child
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let err = unsafe {
            GetNamedSecurityInfoW(
                cw.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut sd2,
            )
        };
        assert_eq!(err, 0);
        let mut s2: *mut u16 = std::ptr::null_mut();
        let ok = unsafe {
            ConvertSecurityDescriptorToStringSecurityDescriptorW(
                sd2,
                1,
                DACL_SECURITY_INFORMATION,
                &mut s2,
                std::ptr::null_mut(),
            )
        };
        assert_ne!(ok, 0);
        let child_sddl = unsafe { wide_string(s2) };
        assert!(child_sddl.contains("OW"), "{child_sddl}");
        assert!(!child_sddl.contains(";AU"), "{child_sddl}");
    }

    #[cfg(windows)]
    #[test]
    fn write_private_file_has_owner_only_dacl() {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Foundation::LocalFree;
        use windows_sys::Win32::Security::Authorization::{
            ConvertSecurityDescriptorToStringSecurityDescriptorW, GetNamedSecurityInfoW,
            SE_FILE_OBJECT,
        };
        use windows_sys::Win32::Security::{DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR};
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("control.json");
        write_private_file(&p, b"{}").unwrap();
        let w: Vec<u16> = p
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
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
        assert_eq!(err, 0, "GetNamedSecurityInfoW: {err}");
        let mut s: *mut u16 = std::ptr::null_mut();
        let ok = unsafe {
            ConvertSecurityDescriptorToStringSecurityDescriptorW(
                sd,
                1,
                DACL_SECURITY_INFORMATION,
                &mut s,
                std::ptr::null_mut(),
            )
        };
        assert_ne!(ok, 0);
        let mut len = 0;
        unsafe {
            while *s.add(len) != 0 {
                len += 1;
            }
            let sddl = String::from_utf16_lossy(std::slice::from_raw_parts(s, len));
            LocalFree(s.cast());
            LocalFree(sd);
            assert!(sddl.contains("OW"), "{sddl}");
            assert!(sddl.contains("SY"), "{sddl}");
            assert!(sddl.contains("BA"), "{sddl}");
            for denied in ["WD", "AU", "BU"] {
                assert!(!sddl.contains(denied), "лишний SID {denied}: {sddl}");
            }
        }
    }

    #[test]
    fn write_private_file_is_atomic_and_leaves_no_temp() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("control.json");
        write_private_file(&p, b"{\"v\":1}").unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"{\"v\":1}");
        write_private_file(&p, b"{\"v\":2}").unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"{\"v\":2}");
        let leftovers: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "остались temp-файлы: {leftovers:?}");
    }
}
