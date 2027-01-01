//! Keeping a password so that only this Windows account on this PC can read it again. Windows
//! holds the key: what is kept is worth nothing on another PC, and nothing to whoever wrote
//! this app.

use std::io;

use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::Security::Cryptography::{
    CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
};
use zeroize::{Zeroize, Zeroizing};

/// Goes into every sealing: what another program sealed for this user is not taken for ours.
const OURS: &[u8] = b"gersang-multi-client passwords 1";

fn blob(bytes: &[u8]) -> CRYPT_INTEGER_BLOB {
    CRYPT_INTEGER_BLOB { cbData: bytes.len() as u32, pbData: bytes.as_ptr().cast_mut() }
}

/// Takes over what Windows has allocated, and wipes it there before it is given back.
fn taken(out: CRYPT_INTEGER_BLOB) -> Zeroizing<Vec<u8>> {
    // SAFETY: Windows wrote as many bytes there as it says, and they are ours until freed.
    let bytes = unsafe { std::slice::from_raw_parts_mut(out.pbData, out.cbData as usize) };
    let own = Zeroizing::new(bytes.to_vec());
    bytes.zeroize();
    // SAFETY: the memory is the one Windows allocated for this, freed once.
    unsafe { LocalFree(out.pbData.cast()) };
    own
}

/// `secret`, sealed for this Windows account.
pub fn seal(secret: &[u8]) -> io::Result<Vec<u8>> {
    let mut out = CRYPT_INTEGER_BLOB::default();
    // SAFETY: both inputs are only read, whatever their type says.
    let sealed = unsafe {
        CryptProtectData(
            &blob(secret),
            std::ptr::null(),
            &blob(OURS),
            std::ptr::null(),
            std::ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out,
        )
    };
    if sealed == 0 { Err(io::Error::last_os_error()) } else { Ok(taken(out).to_vec()) }
}

/// What was sealed as `sealed` by this Windows account on this PC.
pub fn open(sealed: &[u8]) -> io::Result<Zeroizing<Vec<u8>>> {
    let mut out = CRYPT_INTEGER_BLOB::default();
    // SAFETY: as above.
    let opened = unsafe {
        CryptUnprotectData(
            &blob(sealed),
            std::ptr::null_mut(),
            &blob(OURS),
            std::ptr::null(),
            std::ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out,
        )
    };
    if opened == 0 { Err(io::Error::last_os_error()) } else { Ok(taken(out)) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_secret_comes_back_and_is_nowhere_in_what_is_kept() {
        let secret = "비밀번호 !7x#Q".as_bytes();
        let sealed = seal(secret).unwrap();
        assert!(!sealed.windows(secret.len()).any(|part| part == secret));
        assert_eq!(open(&sealed).unwrap().as_slice(), secret);
        assert_ne!(seal(secret).unwrap(), sealed, "the same secret does not look the same twice");
        assert_eq!(open(&seal(b"").unwrap()).unwrap().as_slice(), b"");
    }

    #[test]
    fn what_was_changed_is_not_opened() {
        let mut sealed = seal(b"secret").unwrap();
        let middle = sealed.len() / 2;
        sealed[middle] ^= 1;
        assert!(open(&sealed).is_err());
        assert!(open(b"").is_err() && open(b"not sealed at all").is_err());
    }
}
