use snekbox_core::{Result, SnekBoxError};
use uuid::Uuid;

#[cfg(windows)]
mod platform {
    use super::*;
    use std::{io, ptr, slice};
    use windows_sys::Win32::{
        Foundation::ERROR_NOT_FOUND,
        Security::Credentials::{
            CredDeleteW, CredFree, CredReadW, CredWriteW, CREDENTIALW,
            CRED_MAX_CREDENTIAL_BLOB_SIZE, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC,
        },
    };

    fn target(id: Uuid) -> Vec<u16> {
        format!("SnekBox/Deploy/{id}")
            .encode_utf16()
            .chain([0])
            .collect()
    }

    fn vault_error() -> SnekBoxError {
        SnekBoxError::Service(format!(
            "Không truy cập được kho mật khẩu Windows ({}).",
            io::Error::last_os_error()
        ))
    }

    pub fn read(id: Uuid) -> Result<String> {
        let target = target(id);
        let mut data = ptr::null_mut();
        if unsafe { CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut data) } == 0 {
            return Err(vault_error());
        }
        let credential = unsafe { &*data };
        let bytes = if credential.CredentialBlobSize == 0 {
            Vec::new()
        } else {
            unsafe {
                slice::from_raw_parts(
                    credential.CredentialBlob,
                    credential.CredentialBlobSize as usize,
                )
            }
            .to_vec()
        };
        unsafe { CredFree(data.cast()) };
        String::from_utf8(bytes).map_err(|_| {
            SnekBoxError::Validation("Mật khẩu trong kho Windows không hợp lệ.".into())
        })
    }

    pub fn write(id: Uuid, secret: &str) -> Result<()> {
        if secret.len() > CRED_MAX_CREDENTIAL_BLOB_SIZE as usize {
            return Err(SnekBoxError::Validation(
                "Mật khẩu vượt giới hạn của kho Windows.".into(),
            ));
        }
        let mut target = target(id);
        let mut blob = secret.as_bytes().to_vec();
        let mut credential = CREDENTIALW {
            TargetName: target.as_mut_ptr(),
            Type: CRED_TYPE_GENERIC,
            CredentialBlob: blob.as_mut_ptr(),
            CredentialBlobSize: blob.len() as u32,
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            ..CREDENTIALW::default()
        };
        if unsafe { CredWriteW(&mut credential, 0) } == 0 {
            return Err(vault_error());
        }
        Ok(())
    }

    pub fn remove(id: Uuid) -> Result<()> {
        let target = target(id);
        if unsafe { CredDeleteW(target.as_ptr(), CRED_TYPE_GENERIC, 0) } != 0
            || io::Error::last_os_error().raw_os_error() == Some(ERROR_NOT_FOUND as i32)
        {
            return Ok(());
        }
        Err(vault_error())
    }
}

#[cfg(not(windows))]
mod platform {
    use super::*;

    pub fn read(_: Uuid) -> Result<String> {
        Err(SnekBoxError::Service(
            "Kho mật khẩu Deploy hiện hỗ trợ Windows.".into(),
        ))
    }

    pub fn write(_: Uuid, _: &str) -> Result<()> {
        read(Uuid::nil()).map(|_| ())
    }

    pub fn remove(_: Uuid) -> Result<()> {
        write(Uuid::nil(), "")
    }
}

pub(crate) use platform::{read, remove, write};
