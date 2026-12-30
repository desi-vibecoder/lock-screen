use crate::config::{AuthConfig, AuthMode};
use anyhow::{anyhow, Context, Result};
use argon2::password_hash::{rand_core::OsRng, PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::Argon2;
use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int, c_void};
use std::ptr;
use std::sync::mpsc::{self, Receiver};
use std::thread;
use zeroize::Zeroizing;

#[derive(Debug, Clone)]
pub enum AuthOutcome {
    Success,
    Failure(String),
}

pub fn hash_pin(pin: &str) -> Result<String> {
    if pin.is_empty() {
        return Err(anyhow!("PIN cannot be empty"));
    }
    let salt = SaltString::generate(&mut OsRng);
    let hash = Argon2::default()
        .hash_password(pin.as_bytes(), &salt)
        .map_err(|e| anyhow!("failed to hash PIN: {e}"))?;
    Ok(hash.to_string())
}

pub fn verify_pin_hash(pin: &str, encoded_hash: &str) -> Result<bool> {
    let parsed =
        PasswordHash::new(encoded_hash).map_err(|e| anyhow!("invalid pin_hash in config: {e}"))?;
    Ok(Argon2::default()
        .verify_password(pin.as_bytes(), &parsed)
        .is_ok())
}

pub fn spawn_verify(auth: AuthConfig, secret: Zeroizing<String>) -> Receiver<AuthOutcome> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let outcome = verify_secret(&auth, &secret);
        drop(secret);
        let _ = tx.send(outcome);
    });
    rx
}

fn verify_secret(auth: &AuthConfig, secret: &str) -> AuthOutcome {
    if secret.is_empty() {
        return AuthOutcome::Failure("Enter Passcode".to_string());
    }

    match auth.mode {
        AuthMode::Pin => verify_pin_mode(auth, secret),
        AuthMode::Pam => match verify_pam(&auth.pam_service, secret) {
            Ok(true) => AuthOutcome::Success,
            Ok(false) => AuthOutcome::Failure("Incorrect Passcode".to_string()),
            Err(err) => AuthOutcome::Failure(format!("Auth error: {err}")),
        },
        AuthMode::PinOrPam => {
            let is_numeric_pin = secret.bytes().all(|b| b.is_ascii_digit())
                && (auth.pin_length == 0 || secret.len() == auth.pin_length);
            if is_numeric_pin {
                if let Some(hash) = auth.pin_hash.as_deref() {
                    if let Ok(true) = verify_pin_hash(secret, hash) {
                        return AuthOutcome::Success;
                    }
                }
            }
            match verify_pam(&auth.pam_service, secret) {
                Ok(true) => AuthOutcome::Success,
                Ok(false) => AuthOutcome::Failure("Incorrect Passcode".to_string()),
                Err(err) => AuthOutcome::Failure(format!("Auth error: {err}")),
            }
        }
    }
}

fn verify_pin_mode(auth: &AuthConfig, secret: &str) -> AuthOutcome {
    let Some(hash) = auth.pin_hash.as_deref() else {
        return AuthOutcome::Failure("No pin_hash configured".to_string());
    };
    match verify_pin_hash(secret, hash) {
        Ok(true) => AuthOutcome::Success,
        Ok(false) => AuthOutcome::Failure("Incorrect Passcode".to_string()),
        Err(err) => AuthOutcome::Failure(format!("{err}")),
    }
}

pub fn current_username() -> Result<String> {
    let uid = unsafe { libc::geteuid() };
    let mut buf_size = unsafe { libc::sysconf(libc::_SC_GETPW_R_SIZE_MAX) };
    if buf_size < 0 {
        buf_size = 16384;
    }
    let mut buf = vec![0u8; buf_size as usize];
    let mut pwd = std::mem::MaybeUninit::<libc::passwd>::uninit();
    let mut result: *mut libc::passwd = ptr::null_mut();

    let rc = unsafe {
        libc::getpwuid_r(
            uid,
            pwd.as_mut_ptr(),
            buf.as_mut_ptr() as *mut c_char,
            buf.len(),
            &mut result,
        )
    };
    if rc != 0 || result.is_null() {
        return Err(anyhow!("failed to look up current user for uid {uid}"));
    }
    let pwd = unsafe { pwd.assume_init() };
    if pwd.pw_name.is_null() {
        return Err(anyhow!("current user record has null username"));
    }
    let name = unsafe { CStr::from_ptr(pwd.pw_name) }
        .to_str()
        .context("username is not valid UTF-8")?;
    Ok(name.to_string())
}

// --- Minimal audited Linux-PAM FFI ---

const PAM_SUCCESS: c_int = 0;
const PAM_PROMPT_ECHO_OFF: c_int = 1;
const PAM_PROMPT_ECHO_ON: c_int = 2;
const PAM_CONV_ERR: c_int = 19;
const PAM_SILENT: c_int = 0x8000;

#[repr(C)]
struct PamMessage {
    msg_style: c_int,
    msg: *const c_char,
}

#[repr(C)]
struct PamResponse {
    resp: *mut c_char,
    resp_retcode: c_int,
}

type PamConvFn = Option<
    unsafe extern "C" fn(
        num_msg: c_int,
        msg: *mut *const PamMessage,
        resp: *mut *mut PamResponse,
        appdata_ptr: *mut c_void,
    ) -> c_int,
>;

#[repr(C)]
struct PamConv {
    conv: PamConvFn,
    appdata_ptr: *mut c_void,
}

#[repr(C)]
struct PamHandle {
    _private: [u8; 0],
}

#[link(name = "pam")]
extern "C" {
    fn pam_start(
        service_name: *const c_char,
        user: *const c_char,
        pam_conversation: *const PamConv,
        pamh: *mut *mut PamHandle,
    ) -> c_int;
    fn pam_authenticate(pamh: *mut PamHandle, flags: c_int) -> c_int;
    fn pam_acct_mgmt(pamh: *mut PamHandle, flags: c_int) -> c_int;
    fn pam_end(pamh: *mut PamHandle, pam_status: c_int) -> c_int;
}

struct ConvData {
    password: Zeroizing<Vec<u8>>,
}

unsafe extern "C" fn pam_conversation(
    num_msg: c_int,
    msg: *mut *const PamMessage,
    resp: *mut *mut PamResponse,
    appdata_ptr: *mut c_void,
) -> c_int {
    if num_msg <= 0 || msg.is_null() || resp.is_null() || appdata_ptr.is_null() {
        return PAM_CONV_ERR;
    }
    let data = &*(appdata_ptr as *const ConvData);
    let count = num_msg as usize;
    let responses = libc::calloc(count, std::mem::size_of::<PamResponse>()) as *mut PamResponse;
    if responses.is_null() {
        return PAM_CONV_ERR;
    }

    for i in 0..count {
        let m_ptr = *msg.add(i);
        if m_ptr.is_null() {
            cleanup_responses(responses, count);
            return PAM_CONV_ERR;
        }
        let style = (*m_ptr).msg_style;
        if style == PAM_PROMPT_ECHO_OFF || style == PAM_PROMPT_ECHO_ON {
            let len = data.password.len();
            let buf = libc::malloc(len + 1) as *mut u8;
            if buf.is_null() {
                cleanup_responses(responses, count);
                return PAM_CONV_ERR;
            }
            ptr::copy_nonoverlapping(data.password.as_ptr(), buf, len);
            *buf.add(len) = 0;
            (*responses.add(i)).resp = buf as *mut c_char;
            (*responses.add(i)).resp_retcode = 0;
        }
    }

    *resp = responses;
    PAM_SUCCESS
}

unsafe fn cleanup_responses(responses: *mut PamResponse, count: usize) {
    for i in 0..count {
        let r = (*responses.add(i)).resp;
        if !r.is_null() {
            let len = libc::strlen(r);
            ptr::write_bytes(r as *mut u8, 0, len);
            libc::free(r as *mut c_void);
        }
    }
    libc::free(responses as *mut c_void);
}

fn verify_pam(service: &str, password: &str) -> Result<bool> {
    let username = current_username()?;
    let service_c = CString::new(service).context("PAM service name contains NUL byte")?;
    let user_c = CString::new(username).context("username contains NUL byte")?;
    if password.as_bytes().contains(&0) {
        return Ok(false);
    }

    let mut conv_data = ConvData {
        password: Zeroizing::new(password.as_bytes().to_vec()),
    };
    let conv = PamConv {
        conv: Some(pam_conversation),
        appdata_ptr: (&mut conv_data as *mut ConvData) as *mut c_void,
    };

    let mut pamh: *mut PamHandle = ptr::null_mut();
    let start_rc = unsafe { pam_start(service_c.as_ptr(), user_c.as_ptr(), &conv, &mut pamh) };
    if start_rc != PAM_SUCCESS || pamh.is_null() {
        return Err(anyhow!("pam_start({service}) failed with code {start_rc}"));
    }

    let auth_rc = unsafe { pam_authenticate(pamh, PAM_SILENT) };
    let final_rc = if auth_rc == PAM_SUCCESS {
        unsafe { pam_acct_mgmt(pamh, PAM_SILENT) }
    } else {
        auth_rc
    };
    unsafe {
        pam_end(pamh, final_rc);
    }

    Ok(final_rc == PAM_SUCCESS)
}

pub fn lockout_duration_secs(
    failed_attempts: u32,
    max_failed_attempts: u32,
    base_seconds: u64,
) -> Option<u64> {
    if max_failed_attempts == 0 || base_seconds == 0 || failed_attempts < max_failed_attempts {
        return None;
    }
    let excess = (failed_attempts - max_failed_attempts).min(6);
    let secs = base_seconds.saturating_mul(1u64 << excess).min(300);
    Some(secs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn argon2_pin_hash_and_verify() {
        let hash = hash_pin("258042").unwrap();
        assert!(hash.starts_with("$argon2"));
        assert!(verify_pin_hash("258042", &hash).unwrap());
        assert!(!verify_pin_hash("123456", &hash).unwrap());
    }

    #[test]
    fn lockout_exponential_backoff_caps_at_300() {
        assert_eq!(lockout_duration_secs(4, 5, 5), None);
        assert_eq!(lockout_duration_secs(5, 5, 5), Some(5));
        assert_eq!(lockout_duration_secs(6, 5, 5), Some(10));
        assert_eq!(lockout_duration_secs(7, 5, 5), Some(20));
        assert_eq!(lockout_duration_secs(20, 5, 5), Some(300));
    }

    #[test]
    fn pin_mode_rejects_missing_hash() {
        let cfg = AuthConfig {
            mode: AuthMode::Pin,
            pin_hash: None,
            ..Default::default()
        };
        match verify_secret(&cfg, "1234") {
            AuthOutcome::Failure(msg) => assert!(msg.contains("pin_hash")),
            AuthOutcome::Success => panic!("expected failure"),
        }
    }
}
