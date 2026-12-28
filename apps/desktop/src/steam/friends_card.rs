//! The card of a friend that comes up while the pointer rests on their picture.

use super::friends::{Cx, away, game_name, main_name, nickname, state_line, state_word, tone};
use crate::builtin::profile::backdrop;
use client::Command;
use egui::{Align, Color32, CornerRadius, Id, Order, Pos2, Rect, Shape, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};
use i18n::t;
use model::{Persona, PersonaState, SteamId, art};
use std::collections::HashSet;
use ui::steam_style::{self as s, hex};
use ui::widgets as w;

const WIDE: f32 = 328.0;
/// How long the pointer rests before the card comes up. Steam's file does not
/// tell; this is what its other hints take.
const REST: f64 = 0.4;

/// What the card remembers between frames.
#[derive(Default)]
pub struct State {
    /// The friend under the pointer, where the picture is, and since when.
    over: Option<(SteamId, Rect, f64)>,
    /// The card stands under that place and not beside it.
    below: bool,
    /// Seen in this frame.
    still: bool,
    /// Whose profile the client was asked for.
    asked: HashSet<SteamId>,
}

impl State {
    /// Says whether the pointer is on the row of `id`. The card comes up beside
    /// `face`, or under it.
    pub fn hover(&mut self, ui: &Ui, id: SteamId, face: Rect, hovered: bool, below: bool) {
        if !hovered || !ui.rect_contains_pointer(face) {
            return;
        }
        let now = ui.input(|i| i.time);
        match &mut self.over {
            Some((who, at, _)) if *who == id => *at = face,
            other => *other = Some((id, face, now)),
        }
        self.still = true;
        self.below = below;
    }

    pub fn close(&mut self) {
        self.over = None;
    }
}

/// Shows the card of the friend whose picture the pointer rests on.
pub(super) fn show(ui: &Ui, state: &mut State, cx: &mut Cx) {
    if !std::mem::take(&mut state.still) || egui::Popup::is_any_open(ui.ctx()) {
        state.over = None;
        return;
    }
    let Some((id, face, since)) = state.over else { return };
    let rested = ui.input(|i| i.time) - since;
    if rested < REST {
        ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(REST - rested));
        return;
    }
    if cx.state.online() && state.asked.insert(id) {
        if !cx.state.profiles.contains_key(&id) {
            cx.client.send(Command::LoadProfile { steam_id: id });
        }
        if !cx.state.profile_pages.contains_key(&id) {
            cx.client.send(Command::LoadProfilePage { steam_id: id, language: i18n::language().steam_name().into() });
        }
    }
    let p = cx.state.persona(id);
    // Steam's card is a window of its own at the right of the picture. Here it
    // stays inside: beside the picture if there is room, else over or under it.
    let screen = ui.ctx().content_rect();
    let wide = WIDE.min(screen.width() - 4.0);
    let high = height(ui, cx, &p, wide);
    let at = if !state.below && face.right() + 10.0 + wide <= screen.right() {
        pos2(face.right() + 10.0, (face.top() - 27.0).clamp(screen.top(), (screen.bottom() - high).max(screen.top())))
    } else {
        let below = face.bottom() + 4.0;
        let y = if below + high <= screen.bottom() { below } else { (face.top() - 4.0 - high).max(screen.top()) };
        pos2((face.left() + if state.below { 0.0 } else { 28.0 }).min(screen.right() - wide - 2.0), y)
    };
    egui::Area::new(Id::unique("steam-friend-card")).order(Order::Tooltip).interactable(false).fixed_pos(at).show(ui.ctx(), |ui| {
        let rect = Rect::from_min_size(at, vec2(wide, high));
        ui.set_opacity(((rested - REST) / 0.15).clamp(0.0, 1.0) as f32);
        paint(ui, cx, &p, rect);
        ui.allocate_rect(rect, egui::Sense::hover());
    });
    if rested < REST + 0.2 {
        ui.ctx().request_repaint();
    }
}

/// Words of a card that wrap at `width`.
fn words(ui: &Ui, text: &str, size: f32, high: f32, width: f32, rows: usize) -> std::sync::Arc<egui::Galley> {
    let format = egui::TextFormat { line_height: Some(high), ..egui::TextFormat::simple(w::font(size), Color32::PLACEHOLDER) };
    let mut job = egui::text::LayoutJob::single_section(text.to_owned(), format);
    job.wrap = egui::text::TextWrapping { max_width: width, max_rows: rows, ..Default::default() };
    ui.painter().layout_job(job)
}

/// What the part about the game says, laid out: the game and its own line.
fn game(ui: &Ui, cx: &Cx, p: &Persona, wide: f32) -> Option<(std::sync::Arc<egui::Galley>, Option<std::sync::Arc<egui::Galley>>)> {
    let width = wide - 130.0;
    let rich = p.rich_status.as_deref().filter(|r| !r.is_empty());
    p.in_game().then(|| (words(ui, &game_name(cx.state, p), 14.0, 19.0, width, 2), rich.map(|r| words(ui, r, 12.0, 17.0, width, 4))))
}

fn game_high(game: &(std::sync::Arc<egui::Galley>, Option<std::sync::Arc<egui::Galley>>)) -> f32 {
    (17.0 + game.0.size().y + game.1.as_ref().map_or(0.0, |r| r.size().y) + 17.0).max(64.0)
}

/// The rows at the foot: the badge and the level, as far as they are known.
fn facts(cx: &Cx, id: SteamId) -> (Option<model::PageBadge>, Option<u32>) {
    match cx.state.profile_pages.get(&id) {
        Some(Ok(page)) => (page.featured_badge.clone(), page.level),
        _ => (None, None),
    }
}

fn height(ui: &Ui, cx: &Cx, p: &Persona, wide: f32) -> f32 {
    let (badge, level) = facts(cx, p.steam_id);
    let game = game(ui, cx, p, wide).as_ref().map(game_high);
    let rows = f32::from(u8::from(badge.is_some())) * 42.0 + f32::from(u8::from(level.is_some())) * 42.0;
    94.0 + game.unwrap_or(0.0) + if game.is_some() { 16.0 } else { 26.0 } + rows + 8.0
}

fn paint(ui: &Ui, cx: &Cx, p: &Persona, rect: Rect) {
    let clip = ui.painter().with_clip_rect(rect);
    let profile = cx.state.profiles.get(&p.steam_id);
    let c = tone(p);
    ui.painter().add(egui::Shadow { offset: [0, 10], blur: 32, spread: 0, color: Color32::from_black_alpha(0xab) }.as_shape(rect, 0));
    let still = profile.and_then(|i| i.mini_background.as_deref()).and_then(|url| w::cover_texture(ui, &[url], rect.size())).map(|t| (t.id, t.size));
    let film = profile.and_then(|i| i.mini_background_video.as_deref()).and_then(|url| backdrop::picture(ui, url));
    if let Some((texture, size)) = film.or(still) {
        // What does not fit is cut at the left and at the foot.
        let uv = w::cover_uv(size, rect.size());
        clip.image(texture, rect, uv.translate(vec2(1.0 - uv.right(), -uv.top())), Color32::WHITE);
    } else {
        let light = rect.lerp_inside(vec2(0.2, 0.3));
        let reach = vec2(rect.width() * 0.8, rect.height() * 0.7) * std::f32::consts::SQRT_2;
        clip.add(s::shaded(rect, 16, 12, 0.0, |at| {
            let d = ((at - light) / reach).length();
            if d < 0.5 { w::mix(hex(0x4c505b), hex(0x34373f), d * 2.0) } else { w::mix(hex(0x34373f), hex(0x282c32), d * 2.0 - 1.0) }
        }));
    }

    let mut y = rect.top() + 94.0;
    let left = rect.left() + 122.0;
    let dark = |p: &egui::Painter, rect: Rect| {
        let ground = |a: u8| Color32::from_rgba_unmultiplied(0x18, 0x1a, 0x1e, a);
        w::gradient(p, rect, ground(0xd9), ground(0xa6), false);
    };
    let soft = hex(0x62813b);
    match game(ui, cx, p, rect.width()) {
        Some(lines) => {
            let part = Rect::from_min_size(pos2(rect.left(), y), vec2(rect.width(), game_high(&lines)));
            dark(&clip, part);
            s::line(&clip, pos2(left, y + 17.0), Align::Min, t!("In-Game"), w::font(12.0), soft);
            let mut at = y + 25.0;
            let high = lines.0.size().y;
            clip.galley(pos2(left, at), lines.0, hex(0x90ba3c));
            at += high + 1.0;
            if let Some(rich) = lines.1 {
                clip.galley(pos2(left, at), rich, soft);
            }
            y = part.bottom() + 16.0;
        }
        None => {
            dark(&clip, rect.with_min_y(y));
            y += 26.0;
        }
    }

    // The picture stands over both parts.
    let face = Rect::from_min_size(rect.min + vec2(16.0, 16.0), Vec2::splat(90.0));
    clip.add(egui::Shadow { offset: [1, 3], blur: 14, spread: 0, color: Color32::from_black_alpha(0xa6) }.as_shape(face, 0));
    let still = art::avatar_full(p.avatar_hash.as_deref());
    let moving = profile.and_then(|i| i.animated_avatar.as_deref());
    if !moving.is_some_and(|url| w::paint_contain_animated(ui, face, url, egui::Align2::CENTER_CENTER, 24.0)) && !w::paint_cover(ui, face, &still, CornerRadius::ZERO) {
        clip.rect_filled(face, 0, s::MENU);
    }
    if let Some(color) = c.bar {
        state_line(&clip, Rect::from_min_size(face.left_bottom(), vec2(90.0, 2.0)), color, false);
    }
    if let Some(url) = profile.and_then(|i| i.avatar_frame.as_deref()) {
        w::paint_contain(ui, face.expand(9.0), url, egui::Align2::CENTER_CENTER);
    }

    // The name ends 30 points over the foot of the header, the state is under it.
    let shadowed = |at: Pos2, text: &str, size: f32, color: Color32, light: bool| {
        let format = egui::TextFormat { extra_letter_spacing: 1.0, ..egui::TextFormat::simple(if light { s::font_light(size) } else { w::font(size) }, Color32::PLACEHOLDER) };
        let mut job = egui::text::LayoutJob::single_section(text.to_owned(), format);
        job.wrap = egui::text::TextWrapping::truncate_at_width((rect.right() - at.x - 8.0).max(20.0));
        let line = clip.layout_job(job);
        s::galley(&clip, at + vec2(1.0, 1.0), Align::Min, line.clone(), Color32::from_black_alpha(160));
        s::galley(&clip, at, Align::Min, line, color);
    };
    let state = if p.in_game() { away(p).then(|| t!("Away|steam").to_owned()) } else { Some(state_word(cx.state, p)) };
    let mut lines = vec![(main_name(p).to_owned(), 20.0, if p.state == PersonaState::Offline && !p.in_game() { hex(0xbbbbbb) } else { c.name })];
    if let Some(nick) = nickname(p) {
        // One's own name for them comes first, the other in brackets under it.
        lines = vec![(nick.to_owned(), 20.0, lines[0].2), (format!("( {} )", main_name(p)), 14.0, hex(0xbbbbbb))];
    }
    if let Some(state) = state {
        let off = p.state == PersonaState::Offline && !p.in_game();
        lines.push((state, if off { 10.0 } else { 14.0 }, if off { hex(0x999999) } else { c.line }));
    }
    let high = |size: f32| (size * 1.2_f32).round();
    let mut at = rect.top() + 76.0 - lines.iter().map(|l| high(l.1)).sum::<f32>();
    for (text, size, color) in lines {
        shadowed(pos2(left, at + high(size) / 2.0), &text, size, color, size > 11.0);
        at += high(size);
    }

    let (badge, level) = facts(cx, p.steam_id);
    let words = rect.left() + 78.0;
    if let Some(badge) = badge {
        let icon = Rect::from_min_size(pos2(rect.left() + 32.0, y), Vec2::splat(34.0));
        w::paint_contain(ui, icon, &badge.icon, egui::Align2::CENTER_CENTER);
        s::line(&clip, pos2(words, y + 10.0), Align::Min, &badge.name, w::font(14.0), hex(0xb1b1b1));
        s::line(&clip, pos2(words, y + 27.0), Align::Min, &badge.detail, w::font(12.0), hex(0x6b6a6a));
        y += 42.0;
    }
    if let Some(level) = level {
        let center = pos2(rect.left() + 48.0, y + 18.0);
        clip.circle_stroke(center, 15.0, Stroke::new(2.0, level_color(level)));
        s::line(&clip, center, Align::Center, &level.to_string(), w::font(14.0), hex(0xe5e5e5));
        s::line(&clip, pos2(rect.left() + 76.0, y + 17.0), Align::Min, t!("Steam Level"), w::font(14.0), hex(0xb1b1b1));
    }
    clip.add(Shape::rect_stroke(rect, 0, Stroke::new(1.0, Color32::from_black_alpha(60)), StrokeKind::Inside));
}

/// The ring of a level. From 100 on Steam has pictures; their numbers begin
/// again with the first color.
fn level_color(level: u32) -> Color32 {
    let colors = [0x9b9b9b, 0xc02942, 0xd95b43, 0xfecc23, 0x467a3c, 0x4e8ddb, 0x7652c9, 0xc252c9, 0x542437, 0x997c52];
    hex(colors[(level as usize / 10) % colors.len()])
}

#[cfg(test)]
mod tests {
    use super::super::friends::bench::{Bench, friend, place};
    use super::*;
    use egui::Event;

    #[test]
    fn the_card_comes_up_when_the_pointer_rests_on_a_picture() {
        let mut nova = friend(2, "Nova", PersonaState::Online, Some(570));
        nova.rich_status = Some("Ranked".into());
        let mut b = Bench::new(&[nova]);
        b.size = vec2(720.0, 900.0);
        b.frame(vec![]);
        let row = place(&b.frame(vec![]).0, "Nova");
        let face = pos2(row.left() - 25.0, row.bottom());
        let names = |texts: &[(String, Rect)]| texts.iter().filter(|t| t.0 == "Nova").count();
        assert_eq!(names(&b.frame(vec![Event::PointerMoved(face)]).0), 1, "not at once");
        for _ in 0..10 {
            b.frame(vec![]);
        }
        let (texts, _) = b.frame(vec![]);
        // Its shadow is a text too.
        assert_eq!(names(&texts), 3);
        assert_eq!(texts.iter().filter(|t| t.0 == "In-Game").count(), 1);
        let asked = b.sent();
        assert!(asked[0].starts_with("LoadProfile {") && asked[1].starts_with("LoadProfilePage"), "{asked:?}");
        b.state.profile_pages.insert(2, Ok(model::ProfilePage { level: Some(25), ..Default::default() }));
        assert!(b.frame(vec![]).0.iter().any(|t| t.0 == "25"));
        assert!(b.sent().is_empty(), "the profile is asked for once");
        // In a narrow window it stays inside.
        b.size = vec2(300.0, 650.0);
        b.frame(vec![]);
        let (texts, _) = b.frame(vec![]);
        assert!(texts.iter().all(|t| t.1.left() >= 0.0 && t.1.top() >= 0.0), "{texts:?}");
        assert_eq!(names(&b.frame(vec![Event::PointerMoved(pos2(150.0, 400.0))]).0), 1);
    }

    #[test]
    fn the_film_of_a_card_takes_the_place_of_its_colors() {
        let mut b = Bench::new(&[friend(2, "Nova", PersonaState::Online, None)]);
        b.size = vec2(720.0, 900.0);
        b.state.profiles.insert(2, model::ProfileInfo { steam_id: 2, mini_background_video: Some("https://example.com/card.mp4".into()), ..Default::default() });
        b.frame(vec![]);
        let row = place(&b.frame(vec![]).0, "Nova");
        b.frame(vec![Event::PointerMoved(pos2(row.left() - 25.0, row.bottom()))]);
        for _ in 0..12 {
            b.frame(vec![]);
        }
        let film = b.egui.load_texture("film", egui::ColorImage::filled([64, 57], Color32::RED), Default::default());
        let drawn = |b: &mut Bench| -> Vec<(Rect, Vec<Pos2>)> {
            b.frame(vec![]);
            b.shapes.iter().filter_map(|s| if let Shape::Mesh(m) = &s.shape { (m.texture_id == film.id()).then(|| (m.calc_bounds(), m.vertices.iter().map(|v| v.uv).collect())) } else { None }).collect()
        };
        assert!(drawn(&mut b).is_empty(), "without a picture yet");
        backdrop::tests::SHOWN.with_borrow_mut(|s| s.insert("https://example.com/card.mp4".into(), (film.id(), vec2(640.0, 570.0))));
        let shown = drawn(&mut b);
        // It fills the card, which is wide and low here: its foot is cut off.
        let [(rect, uv)] = &shown[..] else { panic!("{shown:?}") };
        assert_eq!(Some(*rect), b.egui.memory(|m| m.area_rect(Id::unique("steam-friend-card"))));
        let uv = Rect::from_points(uv);
        assert!(uv.min == Pos2::ZERO && (uv.right() - 1.0).abs() < 1e-5 && (0.3..0.6).contains(&uv.bottom()), "{uv:?}");
    }

    #[test]
    fn a_level_has_the_color_of_its_ten() {
        assert_eq!([level_color(3), level_color(25), level_color(99)], [hex(0x9b9b9b), hex(0xd95b43), hex(0x997c52)]);
    }
}
