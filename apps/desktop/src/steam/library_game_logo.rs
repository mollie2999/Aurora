//! "Adjust Logo Position" on the page of a game: the marks that pin the logo to
//! a place of the picture, the box around it that gives it its size, and the
//! button that ends it.

use super::*;
use model::LogoPlace;

/// The marks of the places.
const PIN: Color32 = hex(0x49ee51);
/// The lines and the light of the box.
const LINE: Color32 = hex(0x008ada);
/// Width of the handles around the logo.
const HANDLE: f32 = 16.0;

/// The logo that is being placed.
pub(super) struct Edit {
    game: AppId,
    now: LogoPlace,
    /// Something was changed: only then the place is kept.
    changed: bool,
    /// Where the pointer took hold, and the place at that moment.
    held: Option<(Pos2, LogoPlace)>,
}

/// Steam's usual place.
fn usual() -> LogoPlace {
    LogoPlace { pin: "BottomLeft".into(), width: 50.0, height: 50.0 }
}

/// `from` after one of its edges was pulled by `by`, in percent of the room.
/// `edge` is -1 for the left or upper edge, 1 for the other one and 0 for what
/// lies between. The pinned side stays; a logo pinned to the middle grows on
/// both sides. Pulled at its middle, a logo goes to the pointer by growing.
fn pulled(from: &LogoPlace, edge: [i8; 2], by: Vec2) -> LogoPlace {
    let middle = edge == [0, 0];
    let size = |now: f32, by: f32, edge: i8, pinned: i8, least: f32| match pinned {
        _ if edge == 0 && !middle => now,
        0 => (now + 2.0 * by * if edge < 0 { -1.0 } else { 1.0 }).clamp(10.0, 100.0),
        pinned if pinned == edge => now,
        pinned => (now - by * f32::from(pinned)).clamp(least, 100.0),
    };
    let across = if from.pin.ends_with("Left") { -1 } else { 0 };
    let down = match from.pin.as_str() {
        pin if pin.starts_with("Upper") => -1,
        "CenterCenter" => 0,
        _ => 1,
    };
    LogoPlace { pin: from.pin.clone(), width: size(from.width, by.x, edge[0], across, 1.0), height: size(from.height, by.y, edge[1], down, 2.0) }
}

impl Library {
    /// The place of the logo that the player has chosen, or that is being chosen.
    pub(super) fn steam_logo_place(&self, id: AppId) -> Option<LogoPlace> {
        let edit = self.steam.game.logo.as_ref().filter(|e| e.game == id).map(|e| &e.now);
        edit.or_else(|| self.games.get(&id)?.logo.as_ref()).cloned()
    }

    pub(super) fn steam_logo_edited(&self, id: AppId) -> bool {
        self.steam.game.logo.as_ref().is_some_and(|e| e.game == id)
    }

    /// The entries about it in the menu of the picture.
    pub(super) fn steam_logo_menu(&mut self, ui: &mut Ui, game: &Shown) {
        if !self.steam_logo_edited(game.id) && s::menu_item(ui, t!("Adjust Logo Position")).clicked() {
            let now = self.steam_logo_place(game.id).or_else(|| game.owned.as_ref()?.logo.clone()).unwrap_or_else(usual);
            self.steam.game.logo = Some(Edit { game: game.id, now, changed: false, held: None });
            ui.close();
        }
        if self.games.get(&game.id).is_some_and(|s| s.logo.is_some()) && s::menu_item(ui, t!("Reset Logo Position")).clicked() {
            self.settings_of(game.id).logo = None;
            self.steam.game.logo = None;
            ui.close();
        }
    }

    fn settings_of(&mut self, id: AppId) -> &mut GameSettings {
        self.games.entry(id).or_default()
    }

    /// The marks, the box around `logo`, which stands in `room`, and the button.
    pub(super) fn steam_logo_tools(&mut self, ui: &mut Ui, id: AppId, hero: Rect, room: Rect, logo: Rect) {
        let Some(edit) = self.steam.game.logo.as_mut().filter(|e| e.game == id) else { return };
        let ui = &mut ui.new_child(UiBuilder::new().id_salt("logo").max_rect(hero));
        let near = ui.rect_contains_pointer(hero) || edit.held.is_some();
        let size = room.size();

        // The box: four corners, four edges and the middle.
        let xs = [logo.left() - HANDLE, logo.left(), logo.right(), logo.right() + HANDLE];
        let ys = [logo.top() - HANDLE, logo.top(), logo.bottom(), logo.bottom() + HANDLE];
        let light = Color32::from_rgba_unmultiplied(0x01, 0x99, 0xff, 0x55);
        for (i, j) in (0..9).map(|n| (n % 3, n / 3)) {
            let edge = [i as i8 - 1, j as i8 - 1];
            let part = Rect::from_min_max(pos2(xs[i], ys[j]), pos2(xs[i + 1], ys[j + 1]));
            let resp = ui.interact(part, ui.scope_id().with(("handle", i, j)), Sense::drag());
            let resp = resp.on_hover_and_drag_cursor(match edge {
                [0, 0] => egui::CursorIcon::Move,
                [0, _] => egui::CursorIcon::ResizeVertical,
                [_, 0] => egui::CursorIcon::ResizeHorizontal,
                [x, y] if x == y => egui::CursorIcon::ResizeNwSe,
                _ => egui::CursorIcon::ResizeNeSw,
            });
            let at = ui.input(|i| i.pointer.interact_pos());
            if resp.drag_started() {
                edit.held = ui.input(|i| i.pointer.press_origin()).map(|p| (p, edit.now.clone()));
            }
            if resp.dragged() && let (Some((from, place)), Some(at)) = (&edit.held, at) {
                edit.now = pulled(place, edge, 100.0 * (at - *from) / size);
                edit.changed = true;
            }
            if resp.drag_stopped() {
                edit.held = None;
            }
            let p = ui.painter();
            let lit = resp.hovered() || resp.dragged();
            if edge == [0, 0] {
                if lit {
                    p.rect_filled(part, SQUARE, Color32::from_rgba_unmultiplied(0x85, 0x9c, 0xff, 0x2c));
                }
                continue;
            }
            if !near {
                continue;
            }
            // Light that comes from the logo, and a dotted line along it.
            match edge {
                [0, y] => w::gradient(p, part, if y > 0 { light } else { Color32::TRANSPARENT }, if y > 0 { Color32::TRANSPARENT } else { light }, false),
                [x, 0] => w::gradient(p, part, if x > 0 { light } else { Color32::TRANSPARENT }, if x > 0 { Color32::TRANSPARENT } else { light }, true),
                _ => _ = p.rect_filled(part, SQUARE, Color32::from_rgba_unmultiplied(0x5c, 0xbf, 0xe6, 0x31)),
            }
            let color = if lit { hex(0x7eadf8) } else { LINE };
            let line = |a: Pos2, b: Pos2| p.extend(egui::Shape::dotted_line(&[a, b], color, 4.0, 1.0));
            if edge[1] != 0 {
                let y = if edge[1] < 0 { part.bottom() - 1.0 } else { part.top() + 1.0 };
                line(pos2(part.left() + 1.0, y), pos2(part.right(), y));
            }
            if edge[0] != 0 {
                let x = if edge[0] < 0 { part.right() - 1.0 } else { part.left() + 1.0 };
                line(pos2(x, part.top() + 1.0), pos2(x, part.bottom()));
            }
        }

        // The places it can be pinned to. After the box, which may lie over them.
        let mark = |x: f32, y: f32, wide: f32| Rect::from_min_size(pos2(x, y), vec2(wide, 22.0));
        let low = hero.bottom() - 26.0;
        for (pin, name, spot) in [
            ("BottomLeft", t!("Pin to Bottom Left"), mark(hero.left() + 4.0, low, 22.0)),
            ("UpperCenter", t!("Pin to Top Center"), mark(hero.center().x - 12.0, hero.top() + 4.0, 24.0)),
            ("CenterCenter", t!("Pin to Center"), mark(hero.center().x - 13.0, hero.center().y - 13.0, 26.0).with_max_y(hero.center().y + 13.0)),
            ("BottomCenter", t!("Pin to Bottom Center"), mark(hero.center().x - 12.0, low, 24.0)),
        ] {
            let resp = spot_for(ui, pin, spot, name, edit.now.pin == pin);
            let color = match pin {
                _ if resp.hovered() => Color32::WHITE,
                "CenterCenter" => Color32::from_rgba_unmultiplied(0x22, 0xf0, 0x1b, 0x60),
                _ => PIN,
            };
            let p = ui.painter();
            let (across, down) = (vec2(spot.width(), 4.0), vec2(4.0, spot.height()));
            match pin {
                "CenterCenter" => _ = p.rect_stroke(spot, CornerRadius::same(4), Stroke::new(4.0, color), egui::StrokeKind::Inside),
                "UpperCenter" => _ = p.rect_filled(Rect::from_min_size(spot.min, across), CornerRadius::same(2), color),
                _ => _ = p.rect_filled(Rect::from_min_size(spot.left_bottom() - vec2(0.0, 4.0), across), CornerRadius::same(2), color),
            }
            if pin == "BottomLeft" {
                p.rect_filled(Rect::from_min_size(spot.min, down), CornerRadius::same(2), color);
            }
            if resp.on_hover_text(name).clicked() {
                (edit.now.pin, edit.changed) = (pin.into(), true);
            }
        }

        let label = t!("Done");
        let wide = ui.painter().layout_no_wrap(label.to_owned(), w::font(14.0), Color32::WHITE).size().x.ceil() + 24.0;
        let button = Rect::from_min_size(hero.right_bottom() - vec2(20.0 + wide, 52.0), vec2(wide, 32.0));
        if ui.put(button, |ui: &mut Ui| s::button(ui, label, s::Look::Grey)).clicked()
            && let Some(done) = self.steam.game.logo.take().filter(|e| e.changed)
        {
            self.settings_of(id).logo = Some(done.now);
        }
    }
}

/// A mark that can be clicked. `on`: the logo is pinned there.
fn spot_for(ui: &Ui, id: &str, rect: Rect, name: &str, on: bool) -> Response {
    let resp = ui.interact(rect, ui.scope_id().with(id), Sense::click());
    resp.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, on, name));
    s::focus(ui, &resp, rect.expand(2.0), 2);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

#[cfg(test)]
mod tests {
    use super::super::super::bench::{Bench, press};
    use super::*;
    use egui::{Event, PointerButton};

    fn place(pin: &str, width: f32, height: f32) -> LogoPlace {
        LogoPlace { pin: pin.into(), width, height }
    }

    #[test]
    fn a_logo_grows_away_from_the_side_it_is_pinned_to() {
        let by = vec2(10.0, -5.0);
        let after = |pin: &str, edge| {
            let p = pulled(&place(pin, 50.0, 50.0), edge, by);
            (p.width, p.height)
        };
        // Its lower left corner stays: only the other edges move.
        assert_eq!(after("BottomLeft", [1, -1]), (60.0, 55.0));
        assert_eq!(after("BottomLeft", [0, 0]), (60.0, 55.0));
        assert_eq!(after("BottomLeft", [-1, 1]), (50.0, 50.0));
        assert_eq!(after("BottomLeft", [1, 0]), (60.0, 50.0));
        assert_eq!(after("UpperLeft", [1, 1]), (60.0, 45.0));
        // In the middle both sides move.
        assert_eq!(after("UpperCenter", [-1, 1]), (30.0, 45.0));
        assert_eq!(after("CenterCenter", [1, -1]), (70.0, 60.0));
        assert_eq!(after("CenterCenter", [0, 0]), (70.0, 40.0));
        let far = pulled(&place("BottomLeft", 50.0, 50.0), [1, -1], vec2(-90.0, 90.0));
        assert_eq!((far.width, far.height), (1.0, 2.0), "something of it is left");
        assert_eq!(pulled(&place("BottomLeft", 50.0, 50.0), [1, -1], vec2(90.0, -90.0)), place("BottomLeft", 100.0, 100.0));
    }

    #[test]
    fn the_place_is_kept_with_the_button_only() {
        let mut bench = Bench::new(&[(1, 0, 0)], 1);
        let (hero, room) = (Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 320.0)), Rect::from_min_size(pos2(26.0, 16.0), vec2(948.0, 200.0)));
        bench.library.steam.game.logo = Some(Edit { game: 1, now: usual(), changed: false, held: None });
        let mut time = 0.0;
        let mut frame = |library: &mut Library, events: Vec<Event>| {
            time += 0.1;
            let input = egui::RawInput { screen_rect: Some(hero), time: Some(time), events, ..Default::default() };
            let place = library.steam_logo_place(1);
            let (logo, _) = logo_place(room, place.as_ref());
            bench.egui.run_ui(input, |ui| library.steam_logo_tools(ui, 1, hero, room, logo)).textures_delta.clear();
        };
        let library = &mut bench.library;
        // The upper right corner of the logo, a tenth of the room to the right and up.
        let from = pos2(26.0 + 474.0 + 8.0, 116.0 - 8.0);
        let to = from + vec2(94.8, -20.0);
        let button = PointerButton::Primary;
        for events in [vec![Event::PointerMoved(from)], vec![press(button, from, true)], vec![Event::PointerMoved(to)], vec![press(button, to, false)], vec![]] {
            frame(library, events);
        }
        let now = library.steam_logo_place(1).unwrap();
        assert_eq!((now.pin.as_str(), now.width.round(), now.height.round()), ("BottomLeft", 60.0, 60.0));
        assert!(library.games.is_empty(), "not kept yet");
        for (at, pin) in [(pos2(500.0, 15.0), "UpperCenter"), (hero.right_bottom() - vec2(40.0, 36.0), "UpperCenter")] {
            for events in [vec![Event::PointerMoved(at)], vec![press(button, at, true)], vec![press(button, at, false)], vec![]] {
                frame(library, events);
            }
            assert_eq!(library.steam_logo_place(1).unwrap().pin, pin);
        }
        assert!(!library.steam_logo_edited(1));
        assert_eq!(library.games[&1].logo.as_ref().map(|p| p.width.round()), Some(60.0));
    }
}
