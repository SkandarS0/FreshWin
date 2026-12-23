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
        CreateWellKnownSid, DACL_SECURITY_INFORMATION, GetAce, GetLengthSid, GetTokenInformation,
        InitializeAcl, LookupPrivilegeValueW, OWNER_SECURITY_INFORMATION,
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

fn well_known_sid(kind: WELL_KNOWN_SID_TYPE) -> Result<Vec<u32>, Win32Error> {
    let mut sid = vec![0_u32; 17];
    let mut size = std::mem::size_of_val(sid.as_slice()) as u32;
    // SAFETY: `sid` is writable storage and has the documented maximum size for a well-known SID.
    let result =
        unsafe { CreateWellKnownSid(kind, null_mut(), sid.as_mut_ptr().cast(), &mut size) };
    if result == 0 {
        return Err(Win32Error::last_error("CreateWellKnownSid"));
    }
    sid.truncate(size.div_ceil(size_of::<u32>() as u32) as usize);
    Ok(sid)
}

fn current_user_sid(token: &OwnedHandle) -> Result<Vec<u32>, Win32Error> {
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
    if sid_len == 0 || !sid_len.is_multiple_of(size_of::<u32>()) {
        return Err(Win32Error::last_error("GetLengthSid"));
    }
    let mut sid = vec![0_u32; sid_len / size_of::<u32>()];
    // SAFETY: The SID is `sid_len` bytes long, and `sid` has enough aligned storage for that size.
    unsafe {
        std::ptr::copy_nonoverlapping(
            user.User.Sid.cast::<u8>(),
            sid.as_mut_ptr().cast::<u8>(),
            sid_len,
        );
    }
    Ok(sid)
}

fn sid_bytes(sid: &[u32]) -> &[u8] {
    // SAFETY: `u32` storage is initialized and aligned; viewing its bytes preserves the SID data.
    unsafe { std::slice::from_raw_parts(sid.as_ptr().cast::<u8>(), std::mem::size_of_val(sid)) }
}

struct JournalSids {
    administrator: Vec<u32>,
    system: Vec<u32>,
    user: Vec<u32>,
}

fn journal_sids() -> Result<JournalSids, Win32Error> {
    Ok(JournalSids {
        administrator: well_known_sid(WinBuiltinAdministratorsSid)?,
        system: well_known_sid(WinLocalSystemSid)?,
        user: current_user_sid(&process_token(TOKEN_QUERY)?)?,
    })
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
    let sids = journal_sids()?;
    let owner = if elevated {
        &sids.administrator
    } else {
        &sids.user
    };
    let mut allowed: Vec<&[u32]> = vec![&sids.administrator, &sids.system];
    if !elevated {
        allowed.push(&sids.user);
    }
    let acl_size = allowed
        .iter()
        .map(|sid| size_of::<ACCESS_ALLOWED_ACE>() + sid_bytes(sid).len() - size_of::<u32>())
        .sum::<usize>()
        + size_of::<ACL>();
    let mut acl = vec![0_u32; acl_size.div_ceil(size_of::<u32>())];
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
    for sid in &allowed {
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
    let sids = journal_sids()?;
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
    if descriptor.is_null() {
        return Ok(false);
    }
    let owner_sid = if owner.is_null() {
        None
    } else {
        sid_from_ptr(owner)
    };
    let entries = if dacl.is_null() {
        None
    } else {
        acl_entries(dacl)
    };
    let trusted = trust_policy(
        elevated,
        owner_sid.as_deref(),
        entries.as_deref(),
        &sids.administrator,
        &sids.system,
        &sids.user,
    );
    // SAFETY: `descriptor` was allocated by `GetSecurityInfo` and must be released with LocalFree.
    unsafe { windows_sys::Win32::Foundation::LocalFree(descriptor) };
    Ok(trusted)
}

fn sid_from_ptr(sid: PSID) -> Option<Vec<u32>> {
    // SAFETY: `sid` is supplied by a successful Windows security query.
    let sid_len = unsafe { GetLengthSid(sid) } as usize;
    if sid_len == 0 || !sid_len.is_multiple_of(size_of::<u32>()) {
        return None;
    }
    let mut aligned = vec![0_u32; sid_len / size_of::<u32>()];
    // SAFETY: The valid SID has `sid_len` bytes, and `aligned` has sufficient aligned storage.
    unsafe {
        std::ptr::copy_nonoverlapping(sid.cast::<u8>(), aligned.as_mut_ptr().cast::<u8>(), sid_len);
    }
    Some(aligned)
}

fn acl_entries(dacl: *mut ACL) -> Option<Vec<AceGrant>> {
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
        return None;
    }
    let mut entries = Vec::with_capacity(information.AceCount as usize);
    for index in 0..information.AceCount {
        let mut ace = null_mut();
        // SAFETY: `dacl` is valid and `ace` receives an ACE pointer for the given in-range index.
        if unsafe { GetAce(dacl, index, &mut ace) } == 0 || ace.is_null() {
            return None;
        }
        // SAFETY: Every ACL ACE begins with an ACE_HEADER whose first fields are type and flags.
        let ace_type = unsafe { *ace.cast::<u8>() };
        if u32::from(ace_type) == ACCESS_ALLOWED_ACE_TYPE {
            // SAFETY: The ACE type identifies the structure and Windows validates its storage in the ACL.
            let allowed_ace = unsafe { &*ace.cast::<ACCESS_ALLOWED_ACE>() };
            let sid = (&allowed_ace.SidStart as *const u32).cast_mut().cast();
            let sid = sid_from_ptr(sid)?;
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
    Some(entries)
}

#[derive(Debug, PartialEq, Eq)]
enum AceGrant {
    Allowed { mask: u32, sid: Vec<u32> },
    Denied,
    Unrecognized,
}

fn trust_policy(
    elevated: bool,
    owner: Option<&[u32]>,
    entries: Option<&[AceGrant]>,
    administrator: &[u32],
    system: &[u32],
    user: &[u32],
) -> bool {
    let Some(owner) = owner else {
        return false;
    };
    let Some(entries) = entries else {
        return false;
    };
    let owner_allowed = sid_bytes(owner) == sid_bytes(administrator)
        || (!elevated && sid_bytes(owner) == sid_bytes(user));
    if !owner_allowed {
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
            mask & dangerous == 0
                || sid_bytes(sid) == sid_bytes(administrator)
                || sid_bytes(sid) == sid_bytes(system)
                || (!elevated && sid_bytes(sid) == sid_bytes(user))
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

    use super::{AceGrant, is_trusted_journal, protect_journal, trust_policy};

    #[test]
    fn journal_trust_policy_accounts_for_elevation_owner_and_grants() {
        let administrator = vec![1, 2];
        let system = vec![3, 4];
        let current_user = vec![5, 6];
        let other = vec![7, 8];
        let write_grant = AceGrant::Allowed {
            mask: 2,
            sid: current_user.clone(),
        };
        let other_writer = AceGrant::Allowed {
            mask: 2,
            sid: other.clone(),
        };
        let read_grant = AceGrant::Allowed {
            mask: 1,
            sid: other,
        };
        let trusted_owner = Some(administrator.as_slice());

        assert!(trust_policy(
            false,
            trusted_owner,
            Some(std::slice::from_ref(&write_grant)),
            &administrator,
            &system,
            &current_user,
        ));
        assert!(!trust_policy(
            true,
            trusted_owner,
            Some(std::slice::from_ref(&write_grant)),
            &administrator,
            &system,
            &current_user,
        ));
        assert!(!trust_policy(
            true,
            Some(current_user.as_slice()),
            Some(std::slice::from_ref(&AceGrant::Denied)),
            &administrator,
            &system,
            &current_user,
        ));
        assert!(trust_policy(
            false,
            Some(current_user.as_slice()),
            Some(std::slice::from_ref(&AceGrant::Denied)),
            &administrator,
            &system,
            &current_user,
        ));
        assert!(!trust_policy(
            false,
            Some(&[9]),
            Some(&[]),
            &administrator,
            &system,
            &current_user,
        ));
        assert!(!trust_policy(
            false,
            trusted_owner,
            None,
            &administrator,
            &system,
            &current_user,
        ));
        assert!(!trust_policy(
            false,
            None,
            Some(&[]),
            &administrator,
            &system,
            &current_user,
        ));
        assert!(!trust_policy(
            false,
            trusted_owner,
            Some(std::slice::from_ref(&other_writer)),
            &administrator,
            &system,
            &current_user,
        ));
        assert!(trust_policy(
            true,
            trusted_owner,
            Some(std::slice::from_ref(&read_grant)),
            &administrator,
            &system,
            &current_user,
        ));
        assert!(trust_policy(
            true,
            trusted_owner,
            Some(std::slice::from_ref(&AceGrant::Denied)),
            &administrator,
            &system,
            &current_user,
        ));
        assert!(!trust_policy(
            true,
            trusted_owner,
            Some(std::slice::from_ref(&AceGrant::Unrecognized)),
            &administrator,
            &system,
            &current_user,
        ));
    }

    #[test]
    fn null_dacl_is_untrusted() -> Result<(), Box<dyn std::error::Error>> {
        let directory = tempfile::tempdir()?;
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .access_mode(0x000f_0003)
            .open(directory.path().join("journal"))?;
        protect_journal(&file)?;
        assert!(is_trusted_journal(&file)?);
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
