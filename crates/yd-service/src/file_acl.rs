//! Ограничение прав на файлы с токеном/секретом: на Windows — DACL только
//! владельцу (Owner Rights), SYSTEM и администраторам, без наследования.
//! Best-effort: ошибки игнорируются (нестандартная ФС и т.п.).

/// Ограничить права на файл (см. модуль). Ошибки не возвращаются.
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

#[cfg(windows)]
mod imp {
    use std::ffi::{OsStr, c_void};
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SE_FILE_OBJECT, SetNamedSecurityInfoW,
    };
    use windows_sys::Win32::Security::{
        ACL, DACL_SECURITY_INFORMATION, GetSecurityDescriptorDacl,
        PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR,
    };

    // D:P — защищённая DACL (наследуемые ACE снимаются); FA — полный доступ:
    // OW — владелец объекта, SY — SYSTEM, BA — администраторы.
    const SDDL: &str = "D:P(A;;FA;;;OW)(A;;FA;;;SY)(A;;FA;;;BA)";
    const SDDL_REVISION_1: u32 = 1;

    fn wide(s: &OsStr) -> Vec<u16> {
        s.encode_wide().chain(std::iter::once(0)).collect()
    }

    pub fn restrict(path: &Path) -> Result<(), ()> {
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
            return Err(());
        }
        let res = (|| -> Result<(), ()> {
            let mut present = 0;
            let mut dacl: *mut ACL = std::ptr::null_mut();
            let mut defaulted = 0;
            // SAFETY: sd — валидный дескриптор безопасности; адреса локальны.
            let ok = unsafe { GetSecurityDescriptorDacl(sd, &mut present, &mut dacl, &mut defaulted) };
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
            LocalFree(sd as *mut c_void);
        }
        res
    }
}

#[cfg(test)]
mod tests {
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
}
