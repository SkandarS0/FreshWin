use std::{io, os::windows::ffi::OsStrExt, path::Path, ptr::null_mut};

use windows_sys::Win32::{
    Foundation::LocalFree,
    Security::{
        ACL,
        Authorization::{GetNamedSecurityInfoW, SE_FILE_OBJECT, SetNamedSecurityInfoW},
        DACL_SECURITY_INFORMATION, GROUP_SECURITY_INFORMATION, GetSecurityDescriptorControl,
        OWNER_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR,
        PSID, SE_DACL_PROTECTED, UNPROTECTED_DACL_SECURITY_INFORMATION,
    },
};

use super::wide_path;

pub(crate) fn copy_security(source: &Path, destination: &Path, owner: bool) -> io::Result<()> {
    let mut source = security_path(source)?;
    let mut destination = security_path(destination)?;
    let mut owner_sid: PSID = null_mut();
    let mut group_sid: PSID = null_mut();
    let mut dacl: *mut ACL = null_mut();
    let mut descriptor: PSECURITY_DESCRIPTOR = null_mut();
    let read_information = DACL_SECURITY_INFORMATION
        | if owner {
            OWNER_SECURITY_INFORMATION | GROUP_SECURITY_INFORMATION
        } else {
            0
        };
    // SAFETY: The object name is NUL-terminated and all output pointers refer to writable storage.
    let status = unsafe {
        GetNamedSecurityInfoW(
            source.as_mut_ptr(),
            SE_FILE_OBJECT,
            read_information,
            &mut owner_sid,
            &mut group_sid,
            &mut dacl,
            null_mut(),
            &mut descriptor,
        )
    };
    if status != 0 {
        return Err(io::Error::from_raw_os_error(status as i32));
    }
    let _descriptor = SecurityDescriptor(descriptor);
    let mut control = 0;
    let mut revision = 0;
    // SAFETY: GetNamedSecurityInfoW returned the allocated descriptor kept alive by the guard.
    let got_control =
        unsafe { GetSecurityDescriptorControl(descriptor, &mut control, &mut revision) };
    if got_control == 0 {
        return Err(io::Error::last_os_error());
    }
    let protection = if control & SE_DACL_PROTECTED != 0 {
        PROTECTED_DACL_SECURITY_INFORMATION
    } else {
        UNPROTECTED_DACL_SECURITY_INFORMATION
    };
    let write_information = DACL_SECURITY_INFORMATION
        | protection
        | if owner {
            OWNER_SECURITY_INFORMATION | GROUP_SECURITY_INFORMATION
        } else {
            0
        };
    // SAFETY: The destination is NUL-terminated and the DACL and SIDs remain valid until the
    // allocated source security descriptor is freed.
    let status = unsafe {
        SetNamedSecurityInfoW(
            destination.as_mut_ptr(),
            SE_FILE_OBJECT,
            write_information,
            owner_sid,
            group_sid,
            dacl,
            null_mut(),
        )
    };
    if status != 0 {
        Err(io::Error::from_raw_os_error(status as i32))
    } else {
        Ok(())
    }
}

fn security_path(path: &Path) -> io::Result<Vec<u16>> {
    let units: Vec<u16> = path.as_os_str().encode_wide().collect();
    let verbatim_unc: Vec<u16> = "\\\\?\\UNC\\".encode_utf16().collect();
    if units.starts_with(&verbatim_unc) {
        let mut standard_unc: Vec<u16> = "\\\\".encode_utf16().collect();
        standard_unc.extend_from_slice(&units[verbatim_unc.len()..]);
        standard_unc.push(0);
        Ok(standard_unc)
    } else {
        wide_path(path)
    }
}

struct SecurityDescriptor(PSECURITY_DESCRIPTOR);

impl Drop for SecurityDescriptor {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: GetNamedSecurityInfoW allocated this descriptor and LocalFree releases it.
            unsafe { LocalFree(self.0) };
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{error::Error, path::Path};

    use super::security_path;

    #[test]
    fn security_api_path_uses_unprefixed_unc_form() -> Result<(), Box<dyn Error>> {
        let path = Path::new(r"\\?\UNC\server\share\folder\file.txt");
        let wide = security_path(path)?;
        let path = String::from_utf16(&wide[..wide.len() - 1])?;
        assert_eq!(path, r"\\server\share\folder\file.txt");
        Ok(())
    }
}
