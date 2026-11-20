//! (19/10) SimFleet startup lock with the Windows account.
//!
//! Before showing the app, the Windows user is asked to verify:
//!   · Windows Hello (`UserConsentVerifier`): SECURE system dialog
//!     (PIN, fingerprint, face or password). SimFleet never sees the key.
//!   · Fallback if Hello isn't configured: Windows account password
//!     validated with `LogonUserW`. The key only lives in memory for the
//!     duration of the call; it isn't saved or written to logs.

use serde::Serialize;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LockInfo {
    /// Windows Hello available (PIN/biometrics configured).
    pub hello_available: bool,
    /// Windows user (only to show it on the lock screen).
    pub username: String,
}

/// Result of the Windows Hello verification.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum HelloOutcome {
    Verified,
    Canceled,
    /// Hello unavailable / not configured / disabled → use a password.
    Unavailable,
    /// Demasiados intentos fallidos.
    RetriesExhausted,
    Failed,
}

#[tauri::command]
pub async fn lock_info() -> Result<LockInfo, String> {
    let username = std::env::var("USERNAME").unwrap_or_default();
    let hello_available = tokio::task::spawn_blocking(hello_available)
        .await
        .unwrap_or(false);
    Ok(LockInfo {
        hello_available,
        username,
    })
}

#[tauri::command]
pub async fn lock_verify_hello(
    // (v8.3) `Window` and not `WebviewWindow`: with flightsim.to open the main
    // window has TWO webviews and Tauri rejects the command ("current webview
    // is not a WebviewWindow") → there was no way to unlock.
    window: tauri::Window,
    message: String,
) -> Result<HelloOutcome, String> {
    // The dialog is anchored to our window (otherwise, in desktop apps
    // it may open behind). The HWND is not Send: we pass the raw value.
    let raw_hwnd = window_handle(&window);
    tokio::task::spawn_blocking(move || verify_hello(raw_hwnd, &message))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn lock_verify_password(password: String) -> Result<bool, String> {
    let ok = tokio::task::spawn_blocking(move || verify_password(&password))
        .await
        .map_err(|e| e.to_string())?;
    if !ok {
        // Freno a intentos en bucle.
        tokio::time::sleep(std::time::Duration::from_millis(900)).await;
    }
    tracing::info!(target: "lock", "verificación por contraseña: {}", if ok { "ok" } else { "fallida" });
    Ok(ok)
}

#[cfg(windows)]
fn window_handle(window: &tauri::Window) -> isize {
    window.hwnd().map(|h| h.0 as isize).unwrap_or(0)
}

#[cfg(not(windows))]
fn window_handle(_window: &tauri::Window) -> isize {
    0
}

#[cfg(windows)]
fn init_com() {
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
    // S_FALSE / RPC_E_CHANGED_MODE are also fine: the thread already had COM.
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
}

#[cfg(windows)]
fn hello_available() -> bool {
    use windows::Security::Credentials::UI::{
        UserConsentVerifier, UserConsentVerifierAvailability,
    };
    init_com();
    match UserConsentVerifier::CheckAvailabilityAsync().and_then(|op| op.get()) {
        Ok(a) => a == UserConsentVerifierAvailability::Available,
        Err(e) => {
            tracing::warn!(target: "lock", "Windows Hello no disponible: {e}");
            false
        }
    }
}

#[cfg(windows)]
fn verify_hello(raw_hwnd: isize, message: &str) -> HelloOutcome {
    use windows::core::{factory, HSTRING};
    use windows::Security::Credentials::UI::{
        UserConsentVerificationResult as R, UserConsentVerifier,
    };
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::WinRT::IUserConsentVerifierInterop;

    init_com();
    let msg = HSTRING::from(message);
    let result = (|| -> windows::core::Result<R> {
        if raw_hwnd != 0 {
            let interop = factory::<UserConsentVerifier, IUserConsentVerifierInterop>()?;
            // The async operation's type is inferred from the `else` branch
            // (same IAsyncOperation the windowless API returns).
            let op = if false {
                UserConsentVerifier::RequestVerificationAsync(&msg)?
            } else {
                unsafe {
                    interop.RequestVerificationForWindowAsync(
                        HWND(raw_hwnd as *mut core::ffi::c_void),
                        &msg,
                    )?
                }
            };
            op.get()
        } else {
            UserConsentVerifier::RequestVerificationAsync(&msg)?.get()
        }
    })();
    match result {
        Ok(R::Verified) => HelloOutcome::Verified,
        Ok(R::Canceled) => HelloOutcome::Canceled,
        Ok(R::RetriesExhausted) => HelloOutcome::RetriesExhausted,
        Ok(R::DeviceNotPresent) | Ok(R::NotConfiguredForUser) | Ok(R::DisabledByPolicy) => {
            HelloOutcome::Unavailable
        }
        Ok(_) => HelloOutcome::Failed,
        Err(e) => {
            tracing::warn!(target: "lock", "Windows Hello falló: {e}");
            HelloOutcome::Failed
        }
    }
}

#[cfg(windows)]
fn verify_password(password: &str) -> bool {
    use windows::core::HSTRING;
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Security::{
        LogonUserW, LOGON32_LOGON_NETWORK, LOGON32_PROVIDER_DEFAULT,
    };
    if password.is_empty() {
        return false;
    }
    let user = HSTRING::from(std::env::var("USERNAME").unwrap_or_default());
    let pass = HSTRING::from(password);
    // "." = local account (also those linked to a Microsoft account);
    // otherwise, we try with the user's domain.
    let mut domains = vec![".".to_string()];
    if let Ok(d) = std::env::var("USERDOMAIN") {
        if !d.trim().is_empty() {
            domains.push(d);
        }
    }
    for d in domains {
        let dom = HSTRING::from(d);
        let mut token = HANDLE::default();
        let ok = unsafe {
            LogonUserW(
                &user,
                &dom,
                &pass,
                LOGON32_LOGON_NETWORK,
                LOGON32_PROVIDER_DEFAULT,
                &mut token,
            )
        }
        .is_ok();
        if ok {
            let _ = unsafe { CloseHandle(token) };
            return true;
        }
    }
    false
}

#[cfg(not(windows))]
fn hello_available() -> bool {
    false
}

#[cfg(not(windows))]
fn verify_hello(_raw_hwnd: isize, _message: &str) -> HelloOutcome {
    HelloOutcome::Unavailable
}

#[cfg(not(windows))]
fn verify_password(_password: &str) -> bool {
    true
}
