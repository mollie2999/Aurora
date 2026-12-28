//! The music page of the settings.

use super::*;
use crate::music::{Settings as Music, player};

pub fn show(ui: &mut Ui) {
    let was = player().settings.clone();
    let mut now = was.clone();
    volume(ui, &mut now);
    s::setting_switch(ui, t!("Pause music when a game or program launches"), "", &mut now.pause_for_games);
    s::setting_switch(ui, t!("Pause music when voice chatting"), "", &mut now.pause_for_calls);
    s::setting_switch(ui, t!("Download high quality audio files"), "", &mut now.high_quality);
    if now != was {
        player().change(now);
    }
}

/// The slider with a speaker before it, as only this page has it.
fn volume(ui: &mut Ui, music: &mut Music) {
    s::card(ui, |ui| {
        ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
        let (row, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 18.0), egui::Sense::hover());
        let y = row.top() + 9.0;
        s::line(ui.painter(), pos2(row.left(), y), egui::Align::Min, t!("Volume"), w::font(14.0), s::TEXT);
        s::line(ui.painter(), pos2(row.right(), y), egui::Align::Max, &music.volume.to_string(), w::font(14.0), s::TEXT);
        ui.add_space(6.0);
        let (row, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 24.0), egui::Sense::hover());
        let speaker = if music.volume == 0 { g::SPEAKER_MUTE } else { g::SPEAKER };
        g::paint(ui, Rect::from_center_size(pos2(row.left() + 10.0, row.center().y), egui::Vec2::splat(20.0)), speaker, s::TEXT_DIM);
        let mut at = f32::from(music.volume);
        let place = row.with_min_x(row.left() + 32.0);
        let slid = ui.scope_builder(egui::UiBuilder::new().max_rect(place), |ui| s::slider(ui, &mut at, 0.0..=100.0, 10.0, None)).inner;
        if slid.changed() {
            music.volume = at as u8;
        }
    });
}
