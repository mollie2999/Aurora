//! The controls of the soundtrack player: on the page of an album and under
//! the button that the title row gets while one is loaded.

use super::glyphs::{self, Glyph};
use crate::music::{Player, Repeat, player};
use egui::{Align, Color32, CornerRadius, Rect, Response, Role, Sense, Ui, Vec2, WidgetInfo, pos2, vec2};
use extensions::Action;
use i18n::t;
use model::{AppId, art};
use ui::steam_style as s;
use ui::widgets as w;

/// The buttons share this width, the one in the middle half as wide again as the others.
const BUTTONS: f32 = 250.0;
const GAP: f32 = 10.0;
/// What is off, on and under the pointer.
const OFF: Color32 = Color32::from_rgba_premultiplied(0x4d, 0x4d, 0x4d, 0x4d);
const ON: Color32 = Color32::from_rgba_premultiplied(0xcc, 0xcc, 0xcc, 0xcc);

/// "3:05", "1:02:09".
pub fn length(seconds: f64) -> String {
    let s = seconds.max(0.0) as u64;
    match s / 3600 {
        0 => format!("{}:{:02}", s / 60, s % 60),
        h => format!("{h}:{:02}:{:02}", s / 60 % 60, s % 60),
    }
}

/// The pictures of an album, the best one first.
pub fn covers(app: AppId, album: Option<&model::Album>) -> Vec<String> {
    album.and_then(|a| a.cover.as_deref()).map(|hash| art::icon(app, hash)).into_iter().chain([art::header(app)]).collect()
}

fn button(ui: &Ui, rect: Rect, name: &str, glyph: Glyph, size: f32, on: bool) -> Response {
    let resp = ui.interact(rect, ui.scope_id().with(("music", name)), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
    let color = if resp.hovered() { Color32::WHITE } else if on { ON } else { OFF };
    glyphs::paint(ui, Rect::from_center_size(rect.center(), Vec2::splat(size)), glyph, color);
    s::focus(ui, &resp, rect, 2.0);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Shuffle, back, play or pause, on, repeat, around `center`. With another
/// album than the one that is loaded only the one in the middle shows. True
/// when that one is to begin.
pub fn buttons(ui: &Ui, player: &mut Player, center: egui::Pos2, loaded: bool) -> bool {
    let part = (BUTTONS - 4.0 * GAP) / 5.5;
    let large = Rect::from_center_size(center, vec2(1.5 * part, 46.0));
    let plays = loaded && player.playing;
    let (name, glyph) = if plays { (t!("Pause"), glyphs::SONG_PAUSE) } else { (t!("Play"), glyphs::SONG_PLAY) };
    let pressed = button(ui, large, name, glyph, 36.0, true).clicked();
    if !loaded {
        return pressed;
    }
    let beside = |n: f32| Rect::from_center_size(center + vec2(n.signum() * (0.75 * part + (n.abs() - 0.5) * part + n.abs() * GAP), 0.0), vec2(part, 38.0));
    if button(ui, beside(-2.0), t!("Shuffle"), glyphs::SONG_SHUFFLE, 22.0, player.shuffle).clicked() {
        player.set_shuffle(!player.shuffle);
    }
    if button(ui, beside(-1.0), t!("Previous track"), glyphs::SONG_BACK, 22.0, true).clicked() {
        player.previous();
    }
    if pressed {
        player.toggle();
    }
    if button(ui, beside(1.0), t!("Next track"), glyphs::SONG_NEXT, 22.0, true).clicked() {
        player.next();
    }
    let (name, glyph, next) = match player.repeat {
        Repeat::Off => (t!("Repeat"), glyphs::SONG_REPEAT, Repeat::All),
        Repeat::All => (t!("Repeat"), glyphs::SONG_REPEAT, Repeat::One),
        Repeat::One => (t!("Repeat"), glyphs::SONG_REPEAT_ONE, Repeat::Off),
    };
    if button(ui, beside(2.0), name, glyph, 22.0, player.repeat != Repeat::Off).clicked() {
        player.repeat = next;
    }
    false
}

/// A bar without a grip. Where it was let go, from 0 to 1.
fn bar(ui: &Ui, rect: Rect, name: &str, value: f32) -> (Response, Option<f32>) {
    let resp = ui.interact(rect, ui.scope_id().with(("music-bar", name)), Sense::click_and_drag());
    let held = resp.interact_pointer_pos().map(|at| ((at.x - rect.left()) / rect.width()).clamp(0.0, 1.0));
    let shown = held.filter(|_| resp.dragged() || resp.is_pointer_button_down_on()).unwrap_or(value.clamp(0.0, 1.0));
    resp.widget_info(|| WidgetInfo::slider(true, f64::from(shown), name));
    let track = Rect::from_center_size(rect.center(), vec2(rect.width(), 6.0));
    let p = ui.painter();
    p.rect_filled(track, CornerRadius::same(3), Color32::from_white_alpha(0x2a));
    p.rect_filled(track.with_max_x(track.left() + track.width() * shown), CornerRadius::same(3), s::BLUE);
    s::focus(ui, &resp, rect, 3.0);
    let mut set = held;
    if resp.has_focus() {
        let filter = egui::EventFilter { horizontal_arrows: true, ..Default::default() };
        ui.memory_mut(|m| m.set_focus_lock_filter(resp.id, filter));
        let keys = ui.input(|i| i.num_presses(egui::Key::ArrowRight) as f32 - i.num_presses(egui::Key::ArrowLeft) as f32);
        if keys != 0.0 {
            set = Some((value + 0.05 * keys).clamp(0.0, 1.0));
        }
    }
    (resp.on_hover_cursor(egui::CursorIcon::PointingHand), set)
}

/// The time and the bar with the place in the track. The track goes on from
/// where the bar is let go.
pub fn position(ui: &Ui, player: &mut Player, rect: Rect) {
    let (at, all) = (player.position(), player.track().map_or(0.0, |t| t.seconds).max(0.1));
    s::line(ui.painter(), pos2(rect.left() + 5.0, rect.center().y), Align::Min, &length(at), w::font(12.0), s::TEXT);
    let (resp, set) = bar(ui, rect.with_min_x(rect.left() + 5.0 + 28.0 + 6.0), t!("Position"), (at / all) as f32);
    if let Some(to) = set.filter(|_| resp.clicked() || resp.drag_stopped() || resp.has_focus() && !resp.dragged()) {
        player.seek(f64::from(to) * all);
    }
    if player.playing {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
    }
}

/// The speaker, which mutes, and the bar with the volume.
pub fn volume(ui: &Ui, player: &mut Player, rect: Rect) {
    let volume = player.volume();
    let speaker = Rect::from_center_size(pos2(rect.left() + 14.0, rect.center().y), Vec2::splat(28.0));
    let (name, glyph) = if volume == 0 { (t!("Unmute"), glyphs::SPEAKER_MUTE) } else { (t!("Mute"), glyphs::SPEAKER) };
    if button(ui, speaker, name, glyph, 18.0, true).clicked() {
        player.toggle_mute();
    }
    let (_, set) = bar(ui, rect.with_min_x(speaker.right() + 6.0), t!("Volume"), f32::from(volume) / 100.0);
    if let Some(to) = set {
        // Steam's steps.
        player.set_volume((to * 50.0).round() as u8 * 2);
    }
}

/// The button of the title row, 40 points wide, and what it opens. Call it
/// only while something is loaded.
pub fn title_button(ui: &mut Ui, state: &client::State, rect: Rect, actions: &mut Vec<Action>) {
    let plays = player().playing;
    let name = t!("Show soundtrack controls");
    let resp = ui.interact(rect, ui.scope_id().with("soundtrack"), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
    let k = ui.ctx().animate_bool_with_time(resp.id.with("over"), resp.hovered(), 0.15);
    let (rest, over) = if plays { (s::hex(0xad66bb), s::hex(0xc089cb)) } else { (Color32::from_rgba_unmultiplied(0x67, 0x70, 0x7b, 0x33), s::MENU) };
    ui.painter().rect_filled(rect, CornerRadius::same(2), w::mix(rest, over, k));
    let color = if plays { Color32::WHITE } else { w::mix(s::TEXT_DIM, s::hex(0xb8bcbf), k) };
    glyphs::paint(ui, Rect::from_center_size(rect.center(), Vec2::splat(16.0)), glyphs::NOTE, color);
    s::focus(ui, &resp, rect, 2.0);
    let resp = s::tip_under(resp.on_hover_cursor(egui::CursorIcon::PointingHand), name);
    // A click on one of the controls leaves it open.
    egui::Popup::menu(&resp).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).gap(0.0).show(|ui| {
        if panel(ui, state, &mut player()) {
            let album = player().app.map(|id| id.to_string());
            actions.push(Action::Navigate { page: "library".into(), arg: album });
            ui.close();
        }
    });
}

/// The controls with the album under them. True when that was clicked.
fn panel(ui: &mut Ui, state: &client::State, player: &mut Player) -> bool {
    let Some(app) = player.app else {
        ui.close();
        return false;
    };
    let (rect, _) = ui.allocate_exact_size(vec2(408.0, 224.0), Sense::hover());
    let inner = rect.shrink(12.0);
    let row = |top: f32, height: f32| Rect::from_min_size(inner.min + vec2(2.0, top), vec2(inner.width() - 4.0, height));
    position(ui, player, row(2.0, 38.0));
    buttons(ui, player, row(44.0, 48.0).center(), true);
    volume(ui, player, row(94.0, 38.0));
    let place = Rect::from_min_size(inner.min + vec2(0.0, 136.0), vec2(inner.width(), 64.0));
    let resp = ui.interact(place, ui.scope_id().with("album"), Sense::click());
    let owned = state.apps.as_ref().and_then(|a| a.get(&app));
    let name = owned.map_or("", |a| a.name.as_str());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
    if resp.hovered() {
        ui.painter().rect_filled(place.expand2(vec2(12.0, 0.0)), CornerRadius::ZERO, s::hex(0xdcdedf));
    }
    let color = if resp.hovered() { s::MENU } else { s::TEXT };
    let cover = Rect::from_min_size(place.min, Vec2::splat(64.0));
    let urls = covers(app, owned.and_then(|a| a.album.as_ref()));
    if !w::paint_cover_first(ui, cover, &urls.iter().map(String::as_str).collect::<Vec<_>>(), CornerRadius::ZERO) {
        ui.painter().rect_filled(cover, CornerRadius::ZERO, s::hex(0x23262e));
    }
    let p = ui.painter();
    let track = player.track().map_or("", |t| t.name.as_str());
    for (y, text, color) in [(-11.0, name, color), (11.0, track, color.gamma_multiply(0.7))] {
        let text = s::cut(p, text, w::font(16.0), color, 300.0);
        s::galley(p, pos2(cover.right() + 10.0, place.center().y + y), Align::Min, text, color);
    }
    s::focus(ui, &resp, place, 0.0);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_length_has_hours_only_when_there_are_any() {
        assert_eq!([0.0, 65.9, 600.0, 3729.0].map(length), ["0:00", "1:05", "10:00", "1:02:09"]);
    }

    /// One frame with `add`: the glyphs are pictures, so only the rest shows.
    fn frame(egui: &egui::Context, events: Vec<egui::Event>, mut add: impl FnMut(&mut Ui)) -> Vec<String> {
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Default::default(), vec2(600.0, 400.0))), events, ..Default::default() };
        let mut out = egui.run_ui(input, |ui| add(ui));
        out.textures_delta.clear();
        out.shapes.iter().filter_map(|s| if let egui::Shape::Text(t) = &s.shape { Some(t.galley.job.text.clone()) } else { None }).collect()
    }

    fn click(egui: &egui::Context, at: egui::Pos2, mut add: impl FnMut(&mut Ui)) {
        let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        for events in [vec![], vec![egui::Event::PointerMoved(at)], vec![button(true)], vec![button(false)]] {
            frame(egui, events, &mut add);
        }
    }

    #[test]
    fn the_buttons_and_bars_work_the_player() {
        let egui = egui::Context::default();
        ui::install_fonts(&egui);
        egui_extras::install_image_loaders(&egui);
        let mut p = Player::default();
        p.show(7, vec![crate::music::Track { name: "Overture".into(), seconds: 200.0, ..Default::default() }, Default::default()], 0, 50.0);
        let center = pos2(300.0, 100.0);
        // The places of the five: 38 and 57 wide, 10 apart.
        for (x, press) in [(-105.9, "shuffle"), (105.9, "repeat"), (0.0, "pause")] {
            click(&egui, center + vec2(x, 0.0), |ui| assert!(!buttons(ui, &mut p, center, true), "{press}"));
        }
        assert_eq!((p.shuffle, p.repeat, p.playing), (true, Repeat::All, false));
        click(&egui, center + vec2(105.9, 0.0), |ui| _ = buttons(ui, &mut p, center, true));
        assert_eq!(p.repeat, Repeat::One);
        // Another album: only the button in the middle, which begins it.
        let mut begun = false;
        click(&egui, center, |ui| begun |= buttons(ui, &mut p, center, false));
        click(&egui, center + vec2(105.9, 0.0), |ui| _ = buttons(ui, &mut p, center, false));
        assert_eq!((begun, p.repeat, p.playing), (true, Repeat::One, false));

        let row = Rect::from_min_size(pos2(100.0, 200.0), vec2(234.0, 24.0));
        click(&egui, pos2(100.0 + 34.0 + 100.0, 212.0), |ui| volume(ui, &mut p, row));
        assert_eq!(p.settings.volume, 50);
        click(&egui, pos2(114.0, 212.0), |ui| volume(ui, &mut p, row));
        assert_eq!((p.volume(), p.settings.volume), (0, 50));
        let texts = frame(&egui, vec![], |ui| position(ui, &mut p, row));
        assert_eq!(texts, ["0:50"]);
    }
}
