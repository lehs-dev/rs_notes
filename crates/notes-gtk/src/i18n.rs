// SPDX-License-Identifier: GPL-3.0-or-later
//! System locale gettext lookup, English fallback. Packaging installs
//! rs-notes.mo in the standard locale directory; no user text is translated.
pub(crate) fn tr(message: &str) -> gtk::glib::GString {
    gtk::glib::dgettext(Some("rs-notes"), message)
}
