//! Every control of `ui::steam_style` in one window, with the font and the
//! colors of the Steam Desktop theme: `cargo run -p ui --example steam_controls`.

use egui::{Color32, Frame, Rect, Ui, UiBuilder, pos2};
use ui::steam_style::{self as s, Action, List, Look};
use ui::{CustomFonts, Theme, WeightPreset, WidgetStyle, widgets as w};

fn main() -> eframe::Result {
    let viewport = egui::ViewportBuilder::default().with_title(i18n::BRAND).with_inner_size([1268.0, 1000.0]);
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    ui::native::run("steam-controls", options, Box::new(|cc| {
        macro_rules! face {
            ($name:literal) => {
                Some(include_bytes!(concat!("../../../docs/examples/steam-desktop/assets/fonts/NotoSans-", $name, ".ttf")).to_vec())
            };
        }
        let fonts = CustomFonts { light: face!("Light"), regular: face!("Regular"), medium: face!("Medium"), bold: face!("Bold"), mono: None };
        ui::install_fonts_for_theme(&cc.egui_ctx, cfg!(target_os = "linux"), WeightPreset::Balanced, Some(&fonts));
        Ok(Box::new(Controls { theme: theme(), ..Default::default() }))
    }))
}

fn theme() -> Theme {
    let c = |r, g, b| Color32::from_rgb(r, g, b);
    Theme { bg: c(0x17, 0x1d, 0x25), chrome: c(0x17, 0x1d, 0x25), text: s::TEXT, text_dim: s::TEXT_DIM, radius: 2, widget_style: WidgetStyle::Steam, ..Default::default() }
}

#[derive(Default)]
struct Controls {
    theme: Theme,
    on: [bool; 6],
    pick: usize,
    text: [String; 4],
    size: f32,
    dialog: Option<bool>,
}

impl eframe::App for Controls {
    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        self.theme.apply(ui.ctx());
        let all = ui.max_rect();
        ui.painter().rect_filled(all, 0.0, self.theme.bg);
        for (from, to, part) in [(24.0, 600.0, 0), (640.0, all.width() - 24.0, 1)] {
            let area = Rect::from_min_max(all.min + egui::vec2(from, 8.0), pos2(all.left() + to, all.bottom() - 8.0));
            let mut ui = ui.new_child(UiBuilder::new().id_salt(part).max_rect(area));
            if part == 0 { self.small(&mut ui) } else { self.cards(&mut ui) }
        }
        self.show_dialog(ui);
    }
}

impl Controls {
    fn small(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            for title in ["Steam", "View", "Friends"] {
                s::title_menu(ui, title, None, 26.0, |ui| {
                    s::menu_item(ui, &format!("First entry of {title}"));
                    s::menu_line(ui);
                    s::menu_check(ui, "Online", true);
                    s::menu_check(ui, "Away", false);
                });
            }
        });
        let looks = [("Grey", Look::Grey), ("Blue", Look::Blue), ("Green", Look::Green), ("Red", Look::Red), ("Card", Look::Card), ("Bare", Look::Bare)];
        for enabled in [true, false] {
            ui.add_enabled_ui(enabled, |ui| {
                ui.horizontal(|ui| {
                    for (name, look) in looks {
                        s::button_sized(ui, name, look, 32.0, 14.0, 80.0);
                    }
                });
            });
        }
        ui.horizontal(|ui| {
            let game = s::button(ui, "Menu of a game", Look::Grey);
            s::menu_under(&game, 4, |ui| {
                s::menu_action(ui, "Play", Action::Play);
                s::menu_item(ui, "Add to Favorites");
                s::submenu(ui, "Add to", |ui| s::menu_item(ui, "New collection..."));
                s::submenu(ui, "Manage", |ui| {
                    s::menu_item(ui, "Add desktop shortcut");
                    ui.add_enabled_ui(false, |ui| s::menu_item(ui, "Mark as Private"));
                    s::menu_line(ui);
                    s::menu_item(ui, "Uninstall");
                });
                s::menu_line(ui);
                s::menu_item(ui, "Properties...");
            });
            let order = s::button(ui, "List of the library", Look::Grey);
            s::drop_list(&order, List::SORT, |ui| {
                for (i, label) in ["Alphabetical", "Friends Playing", "Hours Played"].into_iter().enumerate() {
                    s::drop_row(ui, List::SORT, label, i == 0);
                }
            });
            for (label, danger) in [("Dialog", false), ("Dangerous dialog", true)] {
                if s::button(ui, label, Look::Grey).clicked() {
                    self.dialog = Some(danger);
                }
            }
        });
        for action in [Action::Play, Action::Install, Action::Pause, Action::Stop] {
            ui.scope(|ui| {
                ui.set_width(150.0);
                s::menu_action(ui, &format!("{action:?}"), action);
            });
        }
        ui.horizontal(|ui| {
            s::icon_button(ui, ui::icons::GEAR, "Manage", false, 0, 32.0);
            s::icon_button(ui, ui::icons::INFO, "One line of help", true, 0, 32.0);
            s::icon_button(ui, ui::icons::BELL, "", false, 3, 32.0).on_hover_ui(|ui| {
                ui.label("Rich help");
                ui.label("• has more than one text");
            });
            s::segments(ui, &mut self.pick, &[(0, "Small"), (1, "Default"), (2, "Large")]);
        });
        ui.horizontal(|ui| {
            for (i, label) in ["All", "Installed"].into_iter().enumerate() {
                if s::chip(ui, label, None, self.pick == i, None).clicked() {
                    self.pick = i;
                }
            }
            s::check_small(ui, &mut self.on[0], "Small box");
            ui.add_enabled_ui(false, |ui| s::check_small(ui, &mut true, "dead"));
        });
        ui.horizontal(|ui| {
            s::check(ui, &mut self.on[0], "Check box");
            s::check(ui, &mut self.on[1], "another");
            ui.add_enabled_ui(false, |ui| s::check(ui, &mut true, "dead"));
            for i in 0..2 {
                if s::radio(ui, self.pick == i, format!("Choice {}", i + 1)).clicked() {
                    self.pick = i;
                }
            }
        });
        s::field(ui, "Enter a name", &mut self.text[0], false);
        s::input(ui, &mut self.text[1], "A hint in italics", 300.0, false);
        s::search(ui, &mut self.text[2], "Search by name", 244.0, 32.0);
        s::library_scroll_bar(ui);
        egui::ScrollArea::vertical().max_height(120.0).auto_shrink([false, false]).show(ui, |ui| {
            for i in 0..40 {
                ui.label(format!("Line {i} beside the scroll bar of the library"));
            }
        });
    }

    fn cards(&mut self, ui: &mut Ui) {
        ui.add_space(20.0);
        s::page_title(ui, "Interface");
        s::setting(ui, "Language", "Select the language that is used (needs a restart).", |ui| s::choose(ui, &mut self.pick, &[(0, "English"), (1, "French"), (2, "Simplified Chinese")]));
        s::setting_switch(ui, "24-hour clock", "Show times in the 24-hour format, whatever the settings of the system say about it. This line wraps.", &mut self.on[2]);
        s::setting_switch(ui, "A setting of one line", "", &mut self.on[3]);
        s::setting(ui, "Friend code", "123456", |ui| s::card_button(ui, "Add Friends"));
        ui.add_enabled_ui(false, |ui| s::setting_switch(ui, "Dead setting", "Its text is grey.", &mut true));
        let shown = format!("{:.0} %", self.size * 100.0);
        s::setting_slider(ui, "Size", "", &shown, &mut self.size, 0.0..=1.0, 0.05, Some(0.5), Some(["Smaller", "Larger"]));
        s::group_title(ui, "Advanced settings");
        s::note(ui, "A text about the whole group stands under its title.");
        s::setting_switch(ui, "Smooth scrolling", "", &mut self.on[4]);
        s::card(ui, |ui| s::field(ui, "Launch options", &mut self.text[3], false));
        egui::ScrollArea::vertical().max_height(100.0).auto_shrink([false, false]).show(ui, |ui| {
            for i in 0..40 {
                ui.label(format!("Line {i} beside the scroll bar of a page"));
            }
        });
    }

    fn show_dialog(&mut self, ui: &mut Ui) {
        let Some(danger) = self.dialog else { return };
        let done = w::modal(ui.ctx(), egui::Id::unique("dialog")).show(ui.ctx(), |ui| {
            ui.set_width(600.0);
            let corner = ui.max_rect().right_top() + egui::vec2(24.0, -24.0);
            let closed = s::close_cross(ui, corner);
            s::dialog_title(ui, "New collection", danger);
            s::dialog_text(ui, "A text of a dialog wraps at the width of the dialog and is lighter than the labels of a page.");
            Frame::new().show(ui, |ui| s::field(ui, "Name of this collection", &mut self.text[0], false));
            let main = if danger { ("Remove", Look::Red, true) } else { ("Create collection", Look::Blue, !self.text[0].is_empty()) };
            s::dialog_buttons(ui, &[main, ("Cancel", Look::Grey, true)]).is_some() || closed
        });
        if done.inner {
            self.dialog = None;
        }
    }
}
