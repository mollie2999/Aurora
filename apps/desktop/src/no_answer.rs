//! The window of a start that finds an Aurora which runs but takes no link: it
//! hangs, or nothing on this computer could be listened on.

use crate::app::{Prefs, lcd_subpixel_enabled, use_language};
use egui::{Align, Layout, Margin, Ui};
use i18n::t;
use ui::{Theme, widgets as w};

const SIZE: [f32; 2] = [480.0, 190.0];

/// Say so, until the window is closed.
pub fn show() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(i18n::BRAND)
            .with_inner_size(SIZE)
            .with_resizable(false)
            .with_icon(std::sync::Arc::new(ui::brand::window_icon(64))),
        persist_window: false,
        ..Default::default()
    };
    // The name of the app, for its settings. They are only read here, because
    // they belong to the copy that runs: nothing is saved, no memory either.
    ui::native::run("SteamInRust", options, Box::new(|cc| Ok(Box::new(NoAnswer::new(cc)))))
}

struct NoAnswer {
    theme: Theme,
}

impl NoAnswer {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let prefs: Prefs = cc.storage.and_then(|s| eframe::get_value(s, "prefs")).unwrap_or_default();
        use_language(&prefs);
        let dir = client::store::config_dir();
        let mut themes = themes::ThemeManager::new(dir.join("themes"), dir.join("theme-data"));
        themes.scan();
        let _ = themes.activate(prefs.active_theme_id.as_deref());
        let (theme, fonts) = themes.resolved.map(|r| (r.theme, r.custom_fonts)).unwrap_or_default();
        ui::install_fonts_for_theme(&cc.egui_ctx, lcd_subpixel_enabled(&theme), theme.weight_preset, fonts.as_ref());
        theme.apply(&cc.egui_ctx);
        Self { theme }
    }
}

impl eframe::App for NoAnswer {
    fn persist_egui_memory(&self) -> bool {
        false
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let close = egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(self.theme.chrome).inner_margin(Margin::same(24)))
            .show(ui, |ui| message(ui, &self.theme))
            .inner;
        if close || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

/// Whether the button was pressed.
fn message(ui: &mut Ui, t: &Theme) -> bool {
    ui.label(w::text_bold(t!("Aurora is not responding"), 19.0, t.text));
    ui.add_space(8.0);
    let seconds = crate::links::CLAIM_PATIENCE.as_secs();
    let text = t!("Aurora is already running, but it has not answered for {seconds} seconds. End that process, then try again.", seconds = seconds);
    ui.add(egui::Label::new(w::text(text, 14.0, t.text_dim)).wrap());
    ui.with_layout(Layout::bottom_up(Align::Max), |ui| {
        let ok = w::button(ui, t, None, t!("OK"), w::Kind::Primary, w::Size::Md);
        w::autofocus(&ok, true);
        ok.clicked()
    })
    .inner
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_message_fits_its_window_in_every_look() {
        for style in [ui::WidgetStyle::default(), ui::WidgetStyle::Steam] {
            let theme = Theme { widget_style: style, ..Default::default() };
            let ctx = egui::Context::default();
            ui::install_fonts(&ctx);
            theme.apply(&ctx);
            let all = egui::Rect::from_min_size(egui::Pos2::ZERO, SIZE.into());
            let mut texts = Vec::new();
            for i in 0..2 {
                let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(all), time: Some(i as f64), ..Default::default() }, |ui| {
                    egui::CentralPanel::default().frame(egui::Frame::new().inner_margin(Margin::same(24))).show(ui, |ui| assert!(!message(ui, &theme)));
                });
                out.textures_delta.clear();
                texts = out.shapes.into_iter().filter_map(|s| if let egui::Shape::Text(t) = s.shape { Some((t.visual_bounding_rect(), t.galley.text().to_owned())) } else { None }).collect();
            }
            assert_eq!(texts.len(), 3, "{texts:?}");
            assert!(texts.iter().all(|(rect, _)| all.contains_rect(*rect)) && texts[1].1.contains("20 seconds"), "{texts:?}");
            assert!(texts.windows(2).all(|two| two[0].0.bottom() <= two[1].0.top()), "{texts:?}");
        }
    }
}
