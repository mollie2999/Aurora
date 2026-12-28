//! The radial and touch menus of a controller layout, over the game.
//!
//! shortcut: they show where Aurora draws inside the game. The window that
//! stands in for that elsewhere would take the keyboard from the game each
//! time a finger touches the pad.

use crate::app::SteamApp;
use client::controller::engine::menu_rows;
use client::ingame::wire::Menu;
use egui::{Align2, Color32, Painter, Pos2, Rect, Shape, Stroke, Vec2, vec2};
use ui::steam_style::{BLUE, hex};
use ui::widgets as w;

/// Half the size of a menu at 100 %, as a part of the height of the screen. Aurora's own.
const HALF: f32 = 0.16;

/// The menus that are open: those of the layout in the game, or those of the
/// layout that Aurora runs beside it.
pub fn open(app: &SteamApp, game: Option<&crate::ingame::Session>) -> Vec<Menu> {
    let inside = game.into_iter().chain(&app.overlay.standby).find(|s| !s.menus.is_empty());
    inside.map(|s| s.menus.clone()).unwrap_or_else(|| {
        let beside = client::controller_menus().into_iter().map(|m| Menu {
            radial: m.radial,
            labels: m.labels,
            selected: m.selected.map(|n| n as u32),
            at: m.at,
            place: m.place,
            scale: m.scale,
            opacity: m.opacity,
            items: m.items,
        });
        beside.collect()
    })
}

pub fn show(ctx: &egui::Context, menus: &[Menu]) {
    let screen = ctx.content_rect();
    let layer = egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("ov-controller-menus"));
    let mut p = ctx.layer_painter(layer);
    for menu in menus {
        p.set_opacity(menu.opacity.clamp(0.1, 1.0));
        let half = screen.height() * HALF * menu.scale.clamp(0.25, 4.0);
        // The whole menu stays on the screen.
        let room = screen.shrink(half.min(screen.size().min_elem() / 2.0));
        let middle = room.clamp(screen.min + screen.size() * vec2(menu.place[0], menu.place[1]) / 100.0);
        if menu.radial { radial(&p, menu, middle, half) } else { touch(&p, menu, middle, half) }
        let finger = middle + vec2(menu.at[0], -menu.at[1]) * half;
        p.circle(finger, half * 0.05, Color32::from_white_alpha(0x60), Stroke::new(1.0, Color32::WHITE));
    }
}

fn label(p: &Painter, menu: &Menu, n: usize, at: Pos2, width: f32) {
    let on = menu.selected == Some(n as u32);
    let Some(text) = menu.items.get(n).filter(|text| !text.is_empty() && (on || menu.labels)) else { return };
    let color = if on { Color32::WHITE } else { hex(0xb8bcbf) };
    let text = p.layout(text.clone(), w::font_medium(14.0), color, width.max(24.0));
    p.galley(Align2::CENTER_CENTER.anchor_size(at, text.size()).min, text, color);
}

fn fill(menu: &Menu, n: usize) -> Color32 {
    if menu.selected == Some(n as u32) { BLUE } else { hex(0x23262e) }
}

fn radial(p: &Painter, menu: &Menu, middle: Pos2, half: f32) {
    let around = menu.items.len().saturating_sub(1);
    // The middle ends where the engine takes the finger for one of the others.
    let inner = half * 0.3;
    let step = std::f32::consts::TAU / around.max(1) as f32;
    let way = |turn: f32| Vec2::angled(turn - std::f32::consts::FRAC_PI_2);
    for n in 1..=around {
        let from = (n as f32 - 1.5) * step;
        let parts = (step / 0.1).ceil().max(1.0) as usize;
        // One piece for each small angle: a whole sector is not convex.
        for part in 0..parts {
            let [a, b] = [part, part + 1].map(|at| way(from + step * at as f32 / parts as f32));
            p.add(Shape::convex_polygon(vec![middle + a * inner, middle + a * half, middle + b * half, middle + b * inner], fill(menu, n), Stroke::NONE));
        }
        p.line_segment([middle + way(from) * inner, middle + way(from) * half], Stroke::new(2.0, Color32::BLACK));
    }
    p.circle(middle, inner, fill(menu, 0), Stroke::new(2.0, Color32::BLACK));
    p.circle_stroke(middle, half, Stroke::new(2.0, Color32::BLACK));
    label(p, menu, 0, middle, inner * 1.8);
    for n in 1..=around {
        label(p, menu, n, middle + way((n as f32 - 1.0) * step) * (half + inner) / 2.0, half * 0.6);
    }
}

fn touch(p: &Painter, menu: &Menu, middle: Pos2, half: f32) {
    let rows = menu_rows(menu.items.len());
    let all = Rect::from_center_size(middle, Vec2::splat(2.0 * half));
    let high = all.height() / rows.len().max(1) as f32;
    let mut n = 0;
    for (y, &count) in rows.iter().enumerate() {
        let wide = all.width() / count as f32;
        for x in 0..count {
            let cell = Rect::from_min_size(all.min + vec2(wide * x as f32, high * y as f32), vec2(wide, high)).shrink(2.0);
            p.rect_filled(cell, 3.0, fill(menu, n));
            label(p, menu, n, cell.center(), wide - 12.0);
            n += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::pos2;

    fn paint(menu: Menu) -> Vec<egui::epaint::ClippedShape> {
        let ctx = egui::Context::default();
        ui::install_fonts(&ctx);
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1920.0, 1080.0))), ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| show(ui.ctx(), std::slice::from_ref(&menu)));
        out.textures_delta.clear();
        out.shapes
    }

    fn places(shapes: &[egui::epaint::ClippedShape]) -> Vec<(String, Pos2)> {
        shapes.iter().filter_map(|s| if let Shape::Text(t) = &s.shape { Some((t.galley.text().to_owned(), t.visual_bounding_rect().center())) } else { None }).collect()
    }

    fn menu(radial: bool, items: &[&str], selected: u32) -> Menu {
        Menu { radial, labels: true, selected: Some(selected), at: [0.0; 2], place: [50.0, 50.0], scale: 1.0, opacity: 0.9, items: items.iter().map(|i| i.to_string()).collect() }
    }

    /// The entries stand where the engine looks for them: 0 in the middle, the others from the top to the right.
    #[test]
    fn the_entries_of_a_radial_menu_go_round_from_the_top() {
        let at = places(&paint(menu(true, &["Middle", "Top", "Right", "Bottom", "Left"], 2)));
        let of = |name: &str| at.iter().find(|a| a.0 == name).unwrap().1 - pos2(960.0, 540.0);
        assert!(of("Middle").length() < 3.0, "{:?}", of("Middle"));
        assert!(of("Top").y < -80.0 && of("Bottom").y > 80.0 && of("Right").x > 80.0 && of("Left").x < -80.0, "{at:?}");
    }

    #[test]
    fn a_touch_menu_fills_its_rows_from_the_top_left() {
        let mut touch = menu(false, &["1", "2", "3", "4", "5"], 0);
        let at = places(&paint(touch.clone()));
        let of = |name: &str| at.iter().find(|a| a.0 == name).unwrap().1;
        assert!(of("1").y == of("2").y && of("3").y > of("2").y && of("5").x > of("4").x, "two over three: {at:?}");
        touch.labels = false;
        assert_eq!(places(&paint(touch)).into_iter().map(|a| a.0).collect::<Vec<_>>(), ["1"], "only the one that is chosen");
    }
}
