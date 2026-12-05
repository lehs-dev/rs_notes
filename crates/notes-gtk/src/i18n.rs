// SPDX-License-Identifier: GPL-3.0-or-later
//! System locale gettext lookup with English fallback.

#[cfg(target_os = "linux")]
unsafe extern "C" {
    fn bindtextdomain(
        domain: *const std::ffi::c_char,
        directory: *const std::ffi::c_char,
    ) -> *mut std::ffi::c_char;
}

/// Flatpak installs the catalog under /app, not the libc default /usr/share.
/// Host Cargo builds retain the system gettext lookup.
pub(crate) fn init() {
    #[cfg(target_os = "linux")]
    if option_env!("RS_NOTES_FLATPAK").is_some() {
        // SAFETY: both C strings are static, NUL-terminated and valid for
        // the entire process; the returned pointer is never dereferenced.
        // Called once at startup, before GTK creates any application UI.
        let result = unsafe { bindtextdomain(c"rs-notes".as_ptr(), c"/app/share/locale".as_ptr()) };
        if result.is_null() {
            eprintln!("RS Notes: translation catalog binding failed");
        }
    }
}

pub(crate) fn tr(message: &str) -> gtk::glib::GString {
    gtk::glib::dgettext(Some("rs-notes"), message)
}
