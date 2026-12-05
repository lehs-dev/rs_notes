// SPDX-License-Identifier: GPL-3.0-or-later

use adw::prelude::*;

mod bridge;
mod editor;
mod i18n;
mod recovery_view;
mod state;
mod window;

const APP_ID: &str = "io.github.lehs_dev.rs_notes";

fn main() -> gtk::glib::ExitCode {
    i18n::init();
    let app = adw::Application::builder().application_id(APP_ID).build();
    app.connect_activate(|app| {
        if let Some(window) = app.active_window() {
            window.present();
        } else {
            window::present(app);
        }
    });
    app.run()
}

#[cfg(test)]
mod tests {
    use super::APP_ID;

    #[test]
    fn bootstrap_application_id_matches_td001_and_is_valid() {
        assert_eq!(APP_ID, "io.github.lehs_dev.rs_notes");
        assert!(gtk::gio::Application::id_is_valid(APP_ID));
    }
}

#[cfg(test)]
mod coordinator_tests;
