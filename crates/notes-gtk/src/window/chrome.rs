// SPDX-License-Identifier: GPL-3.0-or-later
//! Small native presentation helpers. They do not own editor or storage state.

use crate::i18n::tr;
use adw::prelude::*;

pub(super) fn install_style(window: &adw::ApplicationWindow) {
    let provider = gtk::CssProvider::new();
    provider.load_from_string(include_str!("style.css"));
    gtk::style_context_add_provider_for_display(
        &gtk::prelude::WidgetExt::display(window),
        &provider,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
}

pub(super) fn icon_button(icon: &str, label: &str) -> gtk::Button {
    let button = gtk::Button::builder()
        .icon_name(icon)
        .tooltip_text(tr(label))
        .focus_on_click(false)
        .build();
    button.add_css_class("flat");
    button.update_property(&[gtk::accessible::Property::Label(&tr(label))]);
    button
}

pub(super) fn menu_item(button: &gtk::Button) {
    button.add_css_class("flat");
    button.add_css_class("rs-menu-item");
    button.set_halign(gtk::Align::Fill);
    button.set_hexpand(true);
    if let Some(label) = button.child().and_downcast::<gtk::Label>() {
        label.set_xalign(0.0);
        label.set_wrap(true);
        label.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        label.set_max_width_chars(30);
    }
}

pub(super) fn popover_body() -> gtk::Box {
    let content = gtk::Box::new(gtk::Orientation::Vertical, 2);
    content.add_css_class("rs-popover-body");
    content.set_size_request(232, -1);
    content
}

pub(super) fn section(parent: &gtk::Box, title: &str) {
    let label = gtk::Label::new(Some(&tr(title)));
    label.set_xalign(0.0);
    label.add_css_class("rs-popover-section");
    parent.append(&label);
}

pub(super) fn separator(parent: &gtk::Box) {
    let separator = gtk::Separator::new(gtk::Orientation::Horizontal);
    separator.set_margin_top(6);
    separator.set_margin_bottom(6);
    parent.append(&separator);
}

pub(super) fn append_menu_items(
    parent: &gtk::Box,
    popover: &gtk::Popover,
    buttons: &[&gtk::Button],
) {
    for button in buttons {
        menu_item(button);
        parent.append(*button);
        let popover = popover.clone();
        button.connect_clicked(move |_| popover.popdown());
    }
}
