// SPDX-License-Identifier: GPL-3.0-or-later

use adw::prelude::*;

const APP_ID: &str = "io.github.lehs_dev.rs_notes";

fn main() -> gtk::glib::ExitCode {
    let app = adw::Application::builder().application_id(APP_ID).build();
    app.connect_activate(|app| {
        if let Some(window) = app.active_window() {
            window.present();
            return;
        }

        // A native smoke-test window only. Product UI belongs to later tasks.
        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title("RS Notes")
            .default_width(480)
            .default_height(320)
            .build();
        window.present();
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
