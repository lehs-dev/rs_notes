// SPDX-License-Identifier: GPL-3.0-or-later

use adw::prelude::*;
use notes_core::api::{AppSettings, Command, CoreMessage, Reply, RequestScope};
use std::time::Duration;

mod bridge;
mod editor;
mod i18n;
mod preferences;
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
            start_window(app);
        }
    });
    app.run()
}

/// Read preferences on the existing core worker before constructing translated
/// widgets. No settings-file I/O or blocking receive runs on the GTK thread.
fn start_window(app: &adw::Application) {
    let loading = adw::ApplicationWindow::builder()
        .application(app)
        .title("RS Notes")
        .default_width(600)
        .default_height(420)
        .build();
    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&adw::HeaderBar::new());
    let page = adw::StatusPage::builder()
        .title(i18n::tr("Starting RS Notes…"))
        .icon_name(APP_ID)
        .build();
    toolbar.set_content(Some(&page));
    loading.set_content(Some(&toolbar));
    loading.present();
    let bridge = match bridge::Bridge::start() {
        Ok(bridge) => bridge,
        Err(_) => {
            page.set_title(&i18n::tr("Could not start RS Notes"));
            page.set_description(Some(&i18n::tr(
                "Close this window and try again. Your notes have not been changed.",
            )));
            return;
        }
    };
    let mut bridge = Some(bridge);
    let mut settings_request = None;
    let app = app.clone();
    gtk::glib::timeout_add_local(Duration::from_millis(25), move || {
        let notices = match bridge.as_mut() {
            Some(bridge) => bridge.poll(),
            None => return gtk::glib::ControlFlow::Break,
        };
        let mut ready_settings = None;
        for notice in notices {
            let ready = match notice {
                bridge::Notice::Ready => {
                    settings_request = bridge.as_mut().and_then(|bridge| {
                        bridge.submit(RequestScope::App, Command::GetSettings).ok()
                    });
                    if settings_request.is_none() {
                        page.set_title(&i18n::tr("Could not load preferences"));
                        return gtk::glib::ControlFlow::Break;
                    }
                    None
                }
                bridge::Notice::Message(message) => match *message {
                    CoreMessage::Completed(completion)
                        if Some(completion.id) == settings_request =>
                    {
                        match completion.outcome {
                            Ok(Reply::Settings(settings)) => Some((settings, false)),
                            _ => Some((AppSettings::default(), true)),
                        }
                    }
                    _ => None,
                },
                bridge::Notice::Failed(_) | bridge::Notice::Closed => {
                    page.set_title(&i18n::tr("Could not start RS Notes"));
                    page.set_description(Some(&i18n::tr(
                        "Close this window and try again. Your notes have not been changed.",
                    )));
                    return gtk::glib::ControlFlow::Break;
                }
            };
            if ready.is_some() {
                ready_settings = ready;
            }
        }
        // A terminal notice later in this drained batch must win over an
        // earlier Settings completion; Bridge has already consumed it.
        if let Some((settings, failed)) = ready_settings {
            i18n::set_locale(settings.locale);
            if let Some(bridge) = bridge.take() {
                window::present(&app, bridge, settings);
            }
            loading.close();
            if failed && let Some(window) = app.active_window() {
                let alert = adw::AlertDialog::builder()
                    .heading(i18n::tr("Could not load preferences"))
                    .body(i18n::tr("Default preferences are in use. Existing settings have not been overwritten."))
                    .build();
                alert.add_response("close", &i18n::tr("Close"));
                alert.set_close_response("close");
                alert.present(Some(&window));
            }
            return gtk::glib::ControlFlow::Break;
        }
        gtk::glib::ControlFlow::Continue
    });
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
