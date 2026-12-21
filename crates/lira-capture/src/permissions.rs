//! Permisos de TCC: grabación de pantalla/audio del sistema y micrófono.
use std::ffi::{c_char, c_void};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Permission {
    Screen,
    Microphone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthStatus {
    Granted,
    Denied,
    /// El sistema aún no ha preguntado; el aviso aparece al abrir el stream.
    NotDetermined,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PermissionStatus {
    pub screen: AuthStatus,
    pub microphone: AuthStatus,
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGPreflightScreenCaptureAccess() -> bool;
    fn CGRequestScreenCaptureAccess() -> bool;
}

#[link(name = "AVFoundation", kind = "framework")]
unsafe extern "C" {
    static AVMediaTypeAudio: *const c_void;
}

#[link(name = "objc")]
unsafe extern "C" {
    fn objc_getClass(name: *const c_char) -> *const c_void;
    fn sel_registerName(name: *const c_char) -> *const c_void;
    fn objc_msgSend();
}

/// `[AVCaptureDevice authorizationStatusForMediaType:AVMediaTypeAudio]`.
fn microphone_status() -> AuthStatus {
    // Sin dependencias de objc2: un único mensaje con firma fija (NSInteger de retorno).
    type Send = unsafe extern "C" fn(*const c_void, *const c_void, *const c_void) -> isize;
    let status = unsafe {
        let class = objc_getClass(c"AVCaptureDevice".as_ptr());
        let sel = sel_registerName(c"authorizationStatusForMediaType:".as_ptr());
        let send: Send = std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
        send(class, sel, AVMediaTypeAudio)
    };
    // AVAuthorizationStatus: 0 NotDetermined, 1 Restricted, 2 Denied, 3 Authorized.
    match status {
        3 => AuthStatus::Granted,
        0 => AuthStatus::NotDetermined,
        _ => AuthStatus::Denied,
    }
}

pub fn check() -> PermissionStatus {
    let screen = if unsafe { CGPreflightScreenCaptureAccess() } {
        AuthStatus::Granted
    } else {
        AuthStatus::Denied
    };
    PermissionStatus {
        screen,
        microphone: microphone_status(),
    }
}

/// Error si falta algún permiso. Sin permiso de pantalla pide acceso
/// (abre el aviso o Ajustes); macOS solo lo aplica tras reiniciar la app.
pub fn ensure() -> Result<(), crate::CaptureError> {
    let s = check();
    if s.screen != AuthStatus::Granted {
        unsafe { CGRequestScreenCaptureAccess() };
        return Err(crate::CaptureError::PermissionDenied(Permission::Screen));
    }
    if s.microphone == AuthStatus::Denied {
        return Err(crate::CaptureError::PermissionDenied(
            Permission::Microphone,
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn check_links_and_does_not_crash() {
        // El resultado depende de la máquina; basta con que el FFI responda.
        let _ = super::check();
    }
}
