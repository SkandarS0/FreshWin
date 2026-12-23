use std::{
    fs::File,
    mem::{size_of, zeroed},
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr::{null, null_mut},
};

use windows_sys::Win32::{
    Foundation::{ERROR_NOT_ALL_ASSIGNED, GetLastError, HANDLE},
    Security::Authorization::{GetSecurityInfo, SE_FILE_OBJECT, SetSecurityInfo},
    Security::{
        ACCESS_ALLOWED_ACE, ACL, ACL_REVISION, ACL_SIZE_INFORMATION, AddAccessAllowedAce,
        CreateWellKnownSid, DACL_SECURITY_INFORMATION, EqualSid, GetAce, GetLengthSid,
        GetTokenInformation, InitializeAcl, LookupPrivilegeValueW, OWNER_SECURITY_INFORMATION,
        PROTECTED_DACL_SECURITY_INFORMATION, PSID, TOKEN_ADJUST_PRIVILEGES, TOKEN_ELEVATION,
        TOKEN_PRIVILEGES, TOKEN_QUERY, TokenElevation, TokenUser, WELL_KNOWN_SID_TYPE,
        WinBuiltinAdministratorsSid, WinLocalSystemSid,
    },
    System::SystemServices::ACCESS_ALLOWED_ACE_TYPE,
    System::Threading::{GetCurrentProcess, OpenProcessToken},
};

use crate::Win32Error;

/// A process token privilege supported by the filesystem layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Privilege {
    /// The `SeRestorePrivilege` privilege.
    Restore,
    /// The `SeBackupPrivilege` privilege.
    Backup,
}

fn process_token(access: u32) -> Result<OwnedHandle, Win32Error> {
    let mut token: HANDLE = null_mut();
    // SAFETY: The current process pseudo-handle is valid and `token` is writable.
    let result = unsafe { OpenProcessToken(GetCurrentProcess(), access, &mut token) };
    if result == 0 {
        return Err(Win32Error::last_error("OpenProcessToken"));
    }
    // SAFETY: `OpenProcessToken` returned a new owned token handle.
    Ok(unsafe { OwnedHandle::from_raw_handle(token) })
}

/// Returns whether the current process token is elevated.
///
/// # Errors
///
/// Returns an error if opening or querying the process token fails.
pub fn is_elevated() -> Result<bool, Win32Error> {
    let token = process_token(TOKEN_QUERY)?;
    let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 0 };
    let mut returned = 0;
    // SAFETY: `elevation` is writable and its size is supplied to the token query.
    let result = unsafe {
        GetTokenInformation(
            token.as_raw_handle() as HANDLE,
            TokenElevation,
            (&mut elevation as *mut TOKEN_ELEVATION).cast(),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut returned,
        )
    };
    if result == 0 {
        return Err(Win32Error::last_error(
            "GetTokenInformation(TokenElevation)",
        ));
    }
    Ok(elevation.TokenIsElevated != 0)
}

/// Enables a backup or restore privilege for the process token.
///
/// The privilege remains enabled for the process lifetime and can be inherited by child processes.
///
/// # Errors
///
/// Returns an error when the token cannot be opened, the privilege name cannot be looked up, or
/// Windows fails to adjust the token.
pub fn enable_privilege(privilege: Privilege) -> Result<bool, Win32Error> {
    let token = process_token(TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY)?;
    let name: Vec<u16> = match privilege {
        Privilege::Restore => "SeRestorePrivilege\0".encode_utf16().collect(),
        Privilege::Backup => "SeBackupPrivilege\0".encode_utf16().collect(),
    };
    // SAFETY: A zeroed LUID is a valid output buffer for `LookupPrivilegeValueW`.
    let mut luid = unsafe { zeroed() };
    // SAFETY: `name` is NUL terminated and `luid` is writable.
    let looked_up = unsafe { LookupPrivilegeValueW(null(), name.as_ptr(), &mut luid) };
    if looked_up == 0 {
        return Err(Win32Error::last_error("LookupPrivilegeValueW"));
    }
    let privileges = TOKEN_PRIVILEGES {
        PrivilegeCount: 1,
        Privileges: [windows_sys::Win32::Security::LUID_AND_ATTRIBUTES {
            Luid: luid,
            Attributes: windows_sys::Win32::Security::SE_PRIVILEGE_ENABLED,
        }],
    };
    // SAFETY: `privileges` contains one initialized entry and no previous-state buffer is requested.
    let adjusted = unsafe {
        windows_sys::Win32::Security::AdjustTokenPrivileges(
            token.as_raw_handle() as HANDLE,
            0,
            &privileges,
            0,
            null_mut(),
            null_mut(),
        )
    };
    if adjusted == 0 {
        return Err(Win32Error::last_error("AdjustTokenPrivileges"));
    }
    // SAFETY: `GetLastError` reads the calling thread's last-error value.
    let error = unsafe { GetLastError() };
    match error {
        0 => Ok(true),
        ERROR_NOT_ALL_ASSIGNED => Ok(false),
        code => Err(Win32Error::from_code("AdjustTokenPrivileges", code)),
    }
}

fn well_known_sid(kind: WELL_KNOWN_SID_TYPE) -> Result<Vec<u8>, Win32Error> {
    let mut sid = vec![0_u8; 68];
    let mut size = sid.len() as u32;
    // SAFETY: `sid` is writable storage and has the documented maximum size for a well-known SID.
    let result =
        unsafe { CreateWellKnownSid(kind, null_mut(), sid.as_mut_ptr().cast(), &mut size) };
    if result == 0 {
        return Err(Win32Error::last_error("CreateWellKnownSid"));
    }
    sid.truncate(size as usize);
    Ok(sid)
}

fn current_user_sid(token: &OwnedHandle) -> Result<Vec<u8>, Win32Error> {
    let mut needed = 0;
    // SAFETY: The first call requests the required buffer size and does not dereference a buffer.
    unsafe {
        GetTokenInformation(
            token.as_raw_handle() as HANDLE,
            TokenUser,
            null_mut(),
            0,
            &mut needed,
        );
    }
    if needed == 0 {
        return Err(Win32Error::last_error("GetTokenInformation(TokenUser)"));
    }
    let mut data = vec![0_u64; needed.div_ceil(size_of::<u64>() as u32) as usize];
    // SAFETY: `data` is suitably aligned and large enough for the returned token-user structure.
    let result = unsafe {
        GetTokenInformation(
            token.as_raw_handle() as HANDLE,
            TokenUser,
            data.as_mut_ptr().cast(),
            needed,
            &mut needed,
        )
    };
    if result == 0 {
        return Err(Win32Error::last_error("GetTokenInformation(TokenUser)"));
    }
    // SAFETY: The successful query populated `TOKEN_USER` at the start of the aligned buffer.
    let user = unsafe {
        &*data
            .as_ptr()
            .cast::<windows_sys::Win32::Security::TOKEN_USER>()
    };
    // SAFETY: The token SID is valid for the duration of this copy and GetLengthSid returns its size.
    let sid_len = unsafe { GetLengthSid(user.User.Sid) } as usize;
    if sid_len == 0 {
        return Err(Win32Error::last_error("GetLengthSid"));
    }
    // SAFETY: `User.Sid` points to at least `sid_len` bytes from the token query.
    Ok(unsafe { std::slice::from_raw_parts(user.User.Sid.cast::<u8>(), sid_len) }.to_vec())
}

fn sid_equals(left: PSID, right: &[u8]) -> bool {
    // SAFETY: Both pointers reference valid SID data for the duration of this comparison.
    unsafe { EqualSid(left, right.as_ptr().cast_mut().cast()) != 0 }
}

fn allowed_sids(elevated: bool) -> Result<Vec<Vec<u8>>, Win32Error> {
    let mut sids = vec![
        well_known_sid(WinBuiltinAdministratorsSid)?,
        well_known_sid(WinLocalSystemSid)?,
    ];
    if !elevated {
        sids.push(current_user_sid(&process_token(TOKEN_QUERY)?)?);
    }
    Ok(sids)
}

/// Protects an open journal file with a protected DACL for the allowed recovery identities.
///
/// The file handle must have `WRITE_DAC | WRITE_OWNER` access.
///
/// # Errors
///
/// Returns an error when the token, SID, ACL or security descriptor operation fails.
pub fn protect_journal(file: &File) -> Result<(), Win32Error> {
    let elevated = is_elevated()?;
    let sids = allowed_sids(elevated)?;
    let owner = if elevated {
        sids.first()
            .ok_or_else(|| Win32Error::from_code("CreateWellKnownSid", 87))?
    } else {
        sids.last()
            .ok_or_else(|| Win32Error::from_code("CreateWellKnownSid", 87))?
    };
    let acl_size = sids
        .iter()
        .map(|sid| {
            // SAFETY: `sid` is a valid SID returned by `CreateWellKnownSid` or `GetTokenInformation`.
            size_of::<ACCESS_ALLOWED_ACE>()
                + unsafe { GetLengthSid(sid.as_ptr().cast_mut().cast()) } as usize
                - size_of::<u32>()
        })
        .sum::<usize>()
        + size_of::<ACL>();
    let mut acl = vec![0_u8; acl_size];
    // SAFETY: `acl` is writable storage sized for its header and all allowed ACEs.
    let initialized = unsafe {
        InitializeAcl(
            acl.as_mut_ptr().cast::<ACL>(),
            acl_size as u32,
            ACL_REVISION,
        )
    };
    if initialized == 0 {
        return Err(Win32Error::last_error("InitializeAcl"));
    }
    for sid in &sids {
        // SAFETY: The ACL and SID buffers remain valid and the calculated ACL capacity fits each ACE.
        let added = unsafe {
            AddAccessAllowedAce(
                acl.as_mut_ptr().cast::<ACL>(),
                ACL_REVISION,
                windows_sys::Win32::Storage::FileSystem::FILE_ALL_ACCESS,
                sid.as_ptr().cast_mut().cast(),
            )
        };
        if added == 0 {
            return Err(Win32Error::last_error("AddAccessAllowedAce"));
        }
    }
    let handle = file.as_raw_handle() as HANDLE;
    // SAFETY: The handle refers to the open file and owner/DACL point to valid structures.
    let code = unsafe {
        SetSecurityInfo(
            handle,
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION
                | DACL_SECURITY_INFORMATION
                | PROTECTED_DACL_SECURITY_INFORMATION,
            owner.as_ptr().cast_mut().cast(),
            null_mut(),
            acl.as_mut_ptr().cast::<ACL>(),
            null_mut(),
        )
    };
    if code != 0 {
        return Err(Win32Error::from_code("SetSecurityInfo", code));
    }
    Ok(())
}

/// Checks the owner and write grants of an open journal handle.
///
/// The file handle must have `READ_CONTROL` access. Unrecognized ACE types are rejected.
///
/// # Errors
///
/// Returns an error when the security descriptor or process token cannot be queried.
pub fn is_trusted_journal(file: &File) -> Result<bool, Win32Error> {
    let elevated = is_elevated()?;
    let allowed = allowed_sids(elevated)?;
    let mut owner: PSID = null_mut();
    let mut dacl: *mut ACL = null_mut();
    let mut descriptor = null_mut();
    // SAFETY: Output pointers are writable and the handle remains open during the query.
    let code = unsafe {
        GetSecurityInfo(
            file.as_raw_handle() as HANDLE,
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            &mut owner,
            null_mut(),
            &mut dacl,
            null_mut(),
            &mut descriptor,
        )
    };
    if code != 0 {
        return Err(Win32Error::from_code("GetSecurityInfo", code));
    }
    if descriptor.is_null() || owner.is_null() || dacl.is_null() {
        if !descriptor.is_null() {
            // SAFETY: `descriptor` was allocated by `GetSecurityInfo` and must be released with LocalFree.
            unsafe { windows_sys::Win32::Foundation::LocalFree(descriptor) };
        }
        return Ok(false);
    }
    let owner_ok = owner_is_trusted(
        elevated,
        allowed.first().is_some_and(|sid| sid_equals(owner, sid)),
        allowed.get(2).is_some_and(|sid| sid_equals(owner, sid)),
    );
    let trusted = owner_ok && trusted_dacl(dacl, &allowed);
    // SAFETY: `descriptor` was allocated by `GetSecurityInfo` and must be released with LocalFree.
    unsafe { windows_sys::Win32::Foundation::LocalFree(descriptor) };
    Ok(trusted)
}

const fn owner_is_trusted(elevated: bool, is_administrator: bool, is_user: bool) -> bool {
    is_administrator || (!elevated && is_user)
}

fn trusted_dacl(dacl: *mut ACL, allowed: &[Vec<u8>]) -> bool {
    if dacl.is_null() {
        return false;
    }
    let mut information = ACL_SIZE_INFORMATION {
        AceCount: 0,
        AclBytesInUse: 0,
        AclBytesFree: 0,
    };
    // SAFETY: The ACL was returned by GetSecurityInfo and `information` is writable.
    let queried = unsafe {
        windows_sys::Win32::Security::GetAclInformation(
            dacl,
            (&mut information as *mut ACL_SIZE_INFORMATION).cast(),
            size_of::<ACL_SIZE_INFORMATION>() as u32,
            windows_sys::Win32::Security::AclSizeInformation,
        )
    };
    if queried == 0 {
        return false;
    }
    let mut entries = Vec::with_capacity(information.AceCount as usize);
    for index in 0..information.AceCount {
        let mut ace = null_mut();
        // SAFETY: `dacl` is valid and `ace` receives an ACE pointer for the given in-range index.
        if unsafe { GetAce(dacl, index, &mut ace) } == 0 || ace.is_null() {
            return false;
        }
        // SAFETY: Every ACL ACE begins with an ACE_HEADER whose first fields are type and flags.
        let ace_type = unsafe { *ace.cast::<u8>() };
        if u32::from(ace_type) == ACCESS_ALLOWED_ACE_TYPE {
            // SAFETY: The ACE type identifies the structure and Windows validates its storage in the ACL.
            let allowed_ace = unsafe { &*ace.cast::<ACCESS_ALLOWED_ACE>() };
            let sid = (&allowed_ace.SidStart as *const u32).cast_mut().cast();
            // SAFETY: The SID is part of the valid ACE returned by GetAce.
            let sid_len = unsafe { GetLengthSid(sid) } as usize;
            // SAFETY: The ACE SID is validated by Windows as part of this ACL.
            let sid = unsafe { std::slice::from_raw_parts(sid.cast::<u8>(), sid_len) }.to_vec();
            entries.push(AceGrant::Allowed {
                mask: allowed_ace.Mask,
                sid,
            });
        } else if ace_type == 1 {
            entries.push(AceGrant::Denied);
        } else {
            entries.push(AceGrant::Unrecognized);
        }
    }
    trust_policy(true, true, &entries, allowed)
}

#[derive(Debug, PartialEq, Eq)]
enum AceGrant {
    Allowed { mask: u32, sid: Vec<u8> },
    Denied,
    Unrecognized,
}

fn trust_policy(
    owner_allowed: bool,
    dacl_present: bool,
    entries: &[AceGrant],
    allowed: &[Vec<u8>],
) -> bool {
    if !owner_allowed || !dacl_present {
        return false;
    }
    let dangerous = windows_sys::Win32::Storage::FileSystem::FILE_WRITE_DATA
        | windows_sys::Win32::Storage::FileSystem::FILE_APPEND_DATA
        | windows_sys::Win32::Storage::FileSystem::FILE_WRITE_EA
        | windows_sys::Win32::Storage::FileSystem::FILE_WRITE_ATTRIBUTES
        | windows_sys::Win32::Storage::FileSystem::DELETE
        | windows_sys::Win32::Storage::FileSystem::WRITE_DAC
        | windows_sys::Win32::Storage::FileSystem::WRITE_OWNER
        | 0x4000_0000
        | 0x1000_0000;
    entries.iter().all(|entry| match entry {
        AceGrant::Allowed { mask, sid } => {
            mask & dangerous == 0 || allowed.iter().any(|candidate| candidate == sid)
        }
        AceGrant::Denied => true,
        AceGrant::Unrecognized => false,
    })
}

#[cfg(test)]
mod tests {
    use std::{
        fs::OpenOptions,
        os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
        ptr::null_mut,
    };

    use windows_sys::Win32::Security::{
        Authorization::{SE_FILE_OBJECT, SetSecurityInfo},
        DACL_SECURITY_INFORMATION,
    };

    use super::{AceGrant, is_trusted_journal, owner_is_trusted, trust_policy};

    #[test]
    fn owner_policy_depends_on_elevation() {
        for elevated in [false, true] {
            assert!(owner_is_trusted(elevated, true, false));
            assert_eq!(owner_is_trusted(elevated, false, true), !elevated);
            assert!(!owner_is_trusted(elevated, false, false));
        }
    }

    #[test]
    fn journal_trust_policy_rejects_bad_owners_and_unrecognized_aces() {
        let current = vec![1, 2, 3];
        let allowed = vec![current.clone()];
        let write_grant = AceGrant::Allowed {
            mask: 2,
            sid: current,
        };
        let other_writer = AceGrant::Allowed {
            mask: 2,
            sid: vec![4, 5, 6],
        };
        let read_grant = AceGrant::Allowed {
            mask: 1,
            sid: vec![4, 5, 6],
        };
        assert!(trust_policy(true, true, &[write_grant], &allowed));
        assert!(!trust_policy(false, true, &[], &allowed));
        assert!(!trust_policy(true, false, &[], &allowed));
        assert!(!trust_policy(true, true, &[other_writer], &allowed));
        assert!(trust_policy(true, true, &[read_grant], &allowed));
        assert!(trust_policy(true, true, &[AceGrant::Denied], &allowed));
        assert!(!trust_policy(
            true,
            true,
            &[AceGrant::Unrecognized],
            &allowed
        ));
    }

    #[test]
    fn null_dacl_is_untrusted() -> Result<(), Box<dyn std::error::Error>> {
        let directory = tempfile::tempdir()?;
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .access_mode(0x0006_0003)
            .open(directory.path().join("journal"))?;
        // SAFETY: The file handle is valid, and a null DACL is explicitly requested.
        let result = unsafe {
            SetSecurityInfo(
                file.as_raw_handle(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
            )
        };
        assert_eq!(result, 0);
        assert!(!is_trusted_journal(&file)?);
        Ok(())
    }
}
