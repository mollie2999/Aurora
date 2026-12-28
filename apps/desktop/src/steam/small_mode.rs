//! The window of Small Mode: the menus over the list of the library, without
//! tabs, pages and bottom bar. `library_small_mode.rs` draws the list.

use super::shell;
use crate::app::SteamApp;
use crate::builtin::library::Library;
use egui::{Color32, Rect, Ui, UiBuilder, vec2};
use extensions::{Action, Env};

/// The window at first, and the smallest one.
pub const FIRST_SIZE: [f32; 2] = [400.0, 800.0];
pub const LEAST_SIZE: [f32; 2] = [230.0, 100.0];
/// The height of the bar with the menus.
const HEAD: f32 = 32.0;

/// What this view remembers between frames.
#[derive(Default)]
pub struct State {}

/// The bar with the menus, the list, and the notice of an update under it.
fn places(window: Rect, edge: f32, banner: f32) -> [Rect; 3] {
    let inside = Rect::from_min_max(window.min + vec2(edge, 0.0), window.max - vec2(edge, edge));
    let (head, rest) = inside.split_top_bottom_at_y(inside.top() + HEAD);
    let (list, foot) = rest.split_top_bottom_at_y((rest.bottom() - banner).max(rest.top()));
    [head, list, foot]
}

/// The whole window, in place of `shell::show_small_mode`.
pub fn show(app: &mut SteamApp, ui: &mut Ui, actions: &mut Vec<Action>) -> bool {
    let t = app.prefs.theme.clone();
    let window = ui.max_rect();
    let maximized = crate::chrome::fills_screen(ui.ctx());
    let edge = if maximized || crate::chrome::system_frame(ui.ctx()) { 0.0 } else { 1.0 };
    let update = crate::updater::steam_banner(ui, window.width() - 2.0 * edge, true);
    let [head, list, foot] = places(window, edge, update.as_ref().map_or(0.0, |u| u.shown));
    ui.painter().rect_filled(window, 0, Color32::BLACK);
    shell::header(ui.painter(), head, t.chrome, maximized, ui.input(|i| i.viewport().focused != Some(false)));

    crate::chrome::drag_area(ui, head, true);
    shell::titles(app, ui, head, actions);
    if !crate::chrome::system_frame(ui.ctx()) {
        shell::window_buttons(ui, head.right_top());
    }

    let mut inner = ui.new_child(UiBuilder::new().id_salt("steam-small").max_rect(list));
    inner.set_clip_rect(list.intersect(ui.clip_rect()));
    let env = Env { state: &app.state, local: &app.local, theme: &app.prefs.theme, zoom: app.prefs.zoom, client: &app.client, actions };
    app.registry.with_ext::<Library, _>("library", env, |lib, mut cx| lib.show_small_mode(&mut inner, &t, &mut cx));
    if let Some(update) = &update {
        crate::updater::show_steam_banner(app, ui, foot, update);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Pos2, pos2};

    #[test]
    fn the_list_fills_the_window_under_the_menus() {
        let window = Rect::from_min_size(Pos2::ZERO, FIRST_SIZE.into());
        let [head, list, foot] = places(window, 1.0, 0.0);
        assert_eq!(head, Rect::from_min_max(pos2(1.0, 0.0), pos2(399.0, 32.0)));
        assert_eq!(list, Rect::from_min_max(pos2(1.0, 32.0), pos2(399.0, 799.0)));
        assert_eq!(foot.height(), 0.0);
        let [_, list, foot] = places(window, 1.0, 120.0);
        assert_eq!((list.bottom(), foot.top(), foot.bottom()), (679.0, 679.0, 799.0));
        // The smallest window with a notice that is higher than the room.
        let [_, list, _] = places(Rect::from_min_size(Pos2::ZERO, LEAST_SIZE.into()), 1.0, 120.0);
        assert_eq!(list.height(), 0.0);
    }
}
