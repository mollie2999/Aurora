//! The room effects of a chat: their icons, the box in the history that tells
//! who used one, and what flies through the chat for some seconds. The drawings
//! are Aurora's own. The names, texts and times are those of Steam's client.

use egui::epaint::{EllipseShape, PathShape};
use egui::{Color32, Context, Id, Painter, Pos2, Rect, Shape, Stroke, Ui, Vec2, pos2, vec2};
use i18n::t;
use model::chat::{Part, rich};
use std::f32::consts::TAU;
use ui::steam_style::hex;
use ui::widgets as w;

/// What an effect is made of.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Snow,
    Confetti(&'static [u32]),
    Snowball,
    Firework(&'static [u32]),
    Balloons,
    Lanterns,
}

const PAPER: &[u32] = &[0xf94144, 0xf8961e, 0xf9c74f, 0x90be6d, 0x43aa8b, 0x577590, 0xc77dff];
const GOLD: &[u32] = &[0xffd700, 0xe6b800, 0xffec8b, 0xc99700];
const LUNAR: &[u32] = &[0xd62828, 0xf77f00, 0xfcbf49, 0xffe8a3];

fn kind(name: &str) -> Option<Kind> {
    Some(match name {
        "snow" => Kind::Snow,
        "confetti" => Kind::Confetti(PAPER),
        "goldfetti" => Kind::Confetti(GOLD),
        "lny2020_confetti" => Kind::Confetti(LUNAR),
        "snowball" => Kind::Snowball,
        "firework" => Kind::Firework(PAPER),
        "lny2020_firework" => Kind::Firework(LUNAR),
        "balloons" => Kind::Balloons,
        "lny2020_lanterns" => Kind::Lanterns,
        _ => return None,
    })
}

/// What the history says about an effect that `who` used. `None` for one that
/// this version does not know.
pub fn told(name: &str, who: &str) -> Option<String> {
    Some(match name {
        "snow" => t!("{name} made it snow!", name = who),
        "confetti" => t!("{name} used confetti!", name = who),
        "goldfetti" => t!("{name} used gold confetti!", name = who),
        "snowball" => t!("{name} threw a snowball!", name = who),
        "firework" => t!("{name} launched fireworks!", name = who),
        "balloons" => t!("{name} launched balloons!", name = who),
        "lny2020_lanterns" => t!("{name} released lanterns!", name = who),
        "lny2020_confetti" => t!("{name} celebrates Lunar New Year with confetti!", name = who),
        "lny2020_firework" => t!("{name} celebrates Lunar New Year with fireworks!", name = who),
        _ => return None,
    })
}

/// How long an effect takes, in seconds.
fn lasts(kind: Kind) -> f64 {
    match kind {
        Kind::Snow => 10.0,
        Kind::Snowball => 3.0,
        _ => 7.0,
    }
}

/// A number from 0 to 1 that is the same for the same two numbers.
fn chance(seed: u64, n: u64) -> f32 {
    let mut x = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ n.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 30)).wrapping_mul(0x94d0_49bb_1331_11eb);
    ((x ^ (x >> 31)) >> 40) as f32 / (1u64 << 24) as f32
}

fn turned(v: Vec2, angle: f32) -> Vec2 {
    let (sin, cos) = angle.sin_cos();
    vec2(v.x * cos - v.y * sin, v.x * sin + v.y * cos)
}

// ---------- what flies ----------

fn paper(p: &Painter, at: Pos2, size: f32, angle: f32, color: Color32) {
    // It turns around itself too, so it looks thinner at times.
    let half = vec2(size, size * (0.25 + 0.4 * (angle * 1.7).cos().abs()));
    let corners = [vec2(-1.0, -1.0), vec2(1.0, -1.0), vec2(1.0, 1.0), vec2(-1.0, 1.0)].map(|c| at + turned(c * half, angle));
    p.add(PathShape::convex_polygon(corners.to_vec(), color, Stroke::NONE));
}

fn flake(p: &Painter, at: Pos2, size: f32, angle: f32, color: Color32) {
    let stroke = Stroke::new((size * 0.12).max(0.8), color);
    for arm in 0..6 {
        let along = turned(vec2(0.0, -size), angle + arm as f32 * TAU / 6.0);
        p.line_segment([at, at + along], stroke);
        for side in [-1.0, 1.0] {
            p.line_segment([at + along * 0.6, at + along * 0.6 + turned(along * 0.32, side * 0.9)], stroke);
        }
    }
}

fn snowball(p: &Painter, at: Pos2, size: f32, faint: f32) {
    p.circle_filled(at, size, hex(0xb9cfe4).gamma_multiply(faint));
    p.circle_filled(at - vec2(size, size) * 0.12, size * 0.84, hex(0xe6f0fa).gamma_multiply(faint));
    p.circle_filled(at - vec2(size, size) * 0.3, size * 0.45, Color32::WHITE.gamma_multiply(faint));
}

fn balloon(p: &Painter, at: Pos2, size: f32, sway: f32, color: Color32) {
    let knot = at + vec2(0.0, size * 1.25);
    let string = [knot, knot + vec2(sway * size * 0.5, size * 0.8), knot + vec2(-sway * size * 0.3, size * 1.7)];
    p.add(Shape::line(string.to_vec(), Stroke::new((size * 0.05).max(0.8), hex(0xd0d4da).gamma_multiply(0.7))));
    p.add(PathShape::convex_polygon(vec![knot - vec2(0.0, size * 0.12), knot + vec2(size * 0.14, size * 0.1), knot + vec2(-size * 0.14, size * 0.1)], color, Stroke::NONE));
    p.add(EllipseShape::filled(at, vec2(size, size * 1.2), color));
    p.add(EllipseShape::filled(at - vec2(size * 0.35, size * 0.5), vec2(size * 0.18, size * 0.3), Color32::from_white_alpha(110)));
}

fn lantern(p: &Painter, at: Pos2, size: f32, glow: f32) {
    for (reach, alpha) in [(1.9, 0.08), (1.5, 0.12)] {
        p.circle_filled(at, size * reach, hex(0xffa62b).gamma_multiply(alpha * glow));
    }
    let body = Rect::from_center_size(at, vec2(size * 1.5, size * 1.8));
    p.rect_filled(body, size * 0.5, w::mix(hex(0xd9480f), hex(0xff922b), glow));
    p.rect_filled(body.shrink2(vec2(size * 0.45, size * 0.12)), size * 0.3, hex(0xffd43b).gamma_multiply(0.35 + 0.4 * glow));
    for y in [body.top(), body.bottom()] {
        p.rect_filled(Rect::from_center_size(pos2(at.x, y), vec2(size * 0.9, size * 0.2)), size * 0.06, hex(0x8a5a00));
    }
}

/// A rocket that has burst: `k` from 0 to 1 is how far it is.
fn burst(p: &Painter, at: Pos2, size: f32, k: f32, seed: u64, color: Color32) {
    let reach = size * (1.0 - (1.0 - k).powi(3));
    let color = color.gamma_multiply(1.0 - k * k);
    for ray in 0..22 {
        let ring = if ray % 2 == 0 { 1.0 } else { 0.62 };
        let along = turned(vec2(reach * ring, 0.0), ray as f32 * TAU / 22.0 + chance(seed, ray) * 0.2);
        // What is left of it falls.
        let end = at + along + vec2(0.0, size * 0.25 * k * k);
        p.line_segment([at + along * (0.55 + 0.4 * k), end], Stroke::new((size * 0.025).max(1.0), color));
        p.circle_filled(end, (size * 0.03).max(1.0), w::mix(color, Color32::WHITE.gamma_multiply(1.0 - k), 0.5));
    }
}

/// The icon of an effect, in the picker and in the history.
pub fn icon(ui: &Ui, rect: Rect, name: &str) {
    let p = &ui.painter().with_clip_rect(rect.expand(1.0).intersect(ui.clip_rect()));
    let (c, r) = (rect.center(), rect.width() / 2.0);
    match kind(name) {
        Some(Kind::Snow) => {
            flake(p, c + vec2(-r * 0.2, r * 0.1), r * 0.62, 0.2, hex(0xe6f0fa));
            flake(p, c + vec2(r * 0.6, -r * 0.55), r * 0.32, 0.0, hex(0xb9cfe4));
        }
        Some(Kind::Confetti(colors)) => {
            for n in 0..14u64 {
                let at = rect.min + rect.size() * vec2(0.08 + 0.84 * chance(3, n), 0.08 + 0.84 * chance(5, n));
                paper(p, at, r * 0.13, chance(7, n) * TAU, hex(colors[n as usize % colors.len()]));
            }
        }
        Some(Kind::Snowball) => snowball(p, c, r * 0.7, 1.0),
        Some(Kind::Firework(colors)) => {
            burst(p, c + vec2(-r * 0.15, -r * 0.1), r * 0.75, 0.55, 1, hex(colors[0]));
            burst(p, c + vec2(r * 0.55, r * 0.5), r * 0.4, 0.5, 2, hex(colors[2]));
        }
        Some(Kind::Balloons) => {
            for (x, y, color) in [(-0.45, -0.25, PAPER[0]), (0.45, -0.3, PAPER[4]), (0.0, -0.5, PAPER[2])] {
                balloon(p, c + vec2(x, y) * r, r * 0.34, 0.3, hex(color));
            }
        }
        Some(Kind::Lanterns) => {
            lantern(p, c + vec2(-r * 0.3, r * 0.1), r * 0.42, 1.0);
            lantern(p, c + vec2(r * 0.5, -r * 0.4), r * 0.26, 0.7);
        }
        None => super::glyphs::paint(ui, rect.shrink(rect.width() * 0.2), super::glyphs::SPARKLES, hex(0x8b929a)),
    }
}

// ---------- in a chat ----------

/// The effects of one chat that run or wait, with the time of their beginning.
#[derive(Clone, Default)]
struct Running(Vec<(String, f64)>);

fn key(chat: Id) -> Id {
    chat.with("room-effects")
}

/// Lets the effects of a chat fly over its messages, which are in `rect`: the
/// ones that have just come, and the one of [`again`]. `messages`: the time, the
/// ordinal and the markup of each. `loaded`: Steam has told what was said before.
pub fn follow<'a>(ui: &Ui, chat: Id, rect: Rect, loaded: bool, messages: impl DoubleEndedIterator<Item = ((u64, u32), &'a str)>) {
    let seen = chat.with("newest");
    let mut messages = messages.rev().peekable();
    let newest = messages.peek().map(|m| m.0);
    if let Some(before) = ui.data(|d| d.get_temp::<(u64, u32)>(seen)) {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        // What came while the chat was not on screen is told, but does not fly.
        for (_, raw) in messages.take_while(|(at, _)| *at > before && now.abs_diff(at.0) < 15) {
            if let [Part::Effect(name)] = &rich(raw)[..] {
                start(ui.ctx(), chat, name);
            }
        }
    }
    // In a chat where nobody has said anything, the first message is new.
    if let Some(newest) = newest.or(loaded.then_some((0, 0))) {
        ui.data_mut(|d| d.insert_temp(seen, newest));
    }
    if let Some(name) = ui.data_mut(|d| d.remove_temp::<String>(wanted())) {
        start(ui.ctx(), chat, &name);
    }
    show(ui, chat, rect);
}

fn held() -> Id {
    Id::unique("steam-chat-effects-held")
}

/// The setting "Disable animated room effects".
pub fn hold(ctx: &Context, on: bool) {
    ctx.data_mut(|d| d.insert_temp(held(), on));
}

fn wanted() -> Id {
    Id::unique("steam-chat-effect-again")
}

/// The button of an effect was pressed: the chat that is being drawn shows it again.
pub fn again(ui: &Ui, name: &str) {
    ui.data_mut(|d| d.insert_temp(wanted(), name.to_owned()));
}

/// Which effects wait for each other in Steam, and how many of them run at the
/// same time.
fn queue(kind: Kind) -> (u8, usize) {
    match kind {
        Kind::Snow | Kind::Confetti(_) => (0, 3),
        Kind::Snowball => (1, 10),
        _ => (2, 10),
    }
}

/// Lets an effect fly through a chat, or wait until another one is over.
fn start(ctx: &Context, chat: Id, name: &str) {
    let Some(kind) = kind(name).filter(|_| !ctx.data(|d| d.get_temp::<bool>(held())).unwrap_or_default()) else { return };
    let now = ctx.input(|i| i.time);
    let mut running = ctx.data(|d| d.get_temp::<Running>(key(chat))).unwrap_or_default();
    let (own, most) = queue(kind);
    let mut ends: Vec<f64> = running.0.iter().filter_map(|(n, since)| self::kind(n).filter(|k| queue(*k).0 == own).map(|k| since + lasts(k))).collect();
    ends.sort_by(f64::total_cmp);
    let begins = ends.len().checked_sub(most).map_or(now, |n| ends[n]);
    running.0.push((name.to_owned(), begins));
    ctx.data_mut(|d| d.insert_temp(key(chat), running));
    ctx.request_repaint();
}

/// Paints what runs in a chat over its messages.
fn show(ui: &Ui, chat: Id, rect: Rect) {
    let Some(mut running) = ui.data(|d| d.get_temp::<Running>(key(chat))) else { return };
    let now = ui.input(|i| i.time);
    running.0.retain(|(name, since)| kind(name).is_some_and(|k| now - since < lasts(k)));
    if running.0.is_empty() {
        ui.data_mut(|d| d.remove::<Running>(key(chat)));
        return;
    }
    let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    for (name, since) in running.0.iter().filter(|(_, since)| *since <= now) {
        if let Some(kind) = kind(name) {
            fly(&p, rect, kind, (now - since) as f32, since.to_bits());
        }
    }
    ui.data_mut(|d| d.insert_temp(key(chat), running));
    ui.ctx().request_repaint();
}

/// One effect after `age` seconds.
fn fly(p: &Painter, rect: Rect, kind: Kind, age: f32, seed: u64) {
    let place = |x: f32, y: f32| rect.min + rect.size() * vec2(x, y);
    let r = |n: u64| chance(seed, n);
    // Everything is gone at the end.
    let fades = ((lasts(kind) as f32 - age) / 0.8).clamp(0.0, 1.0);
    match kind {
        Kind::Snow => {
            for n in 0..110u64 {
                let (begins, takes) = (r(n) * 5.0, 4.0 + 3.0 * r(n + 200));
                let k = (age - begins) / takes;
                if (0.0..1.0).contains(&k) {
                    let sways = (age * (0.6 + r(n + 400)) + n as f32).sin() * 0.02;
                    flake(p, place(r(n + 600) + sways, k * 1.1 - 0.05), 4.0 + 7.0 * r(n + 800), age * (r(n + 1000) - 0.5), hex(0xe6f0fa).gamma_multiply((0.4 + 0.6 * r(n + 1200)) * fades));
                }
            }
        }
        Kind::Confetti(colors) => {
            for n in 0..150u64 {
                let k = (age - r(n) * 2.5) / (2.5 + 2.0 * r(n + 200));
                if (0.0..1.0).contains(&k) {
                    let sways = (age * 2.0 + n as f32).sin() * 0.015;
                    paper(p, place(r(n + 400) + sways, k * 1.1 - 0.05), 3.0 + 3.0 * r(n + 600), age * (2.0 + 4.0 * r(n + 800)) + n as f32, hex(colors[n as usize % colors.len()]).gamma_multiply(fades));
                }
            }
        }
        Kind::Snowball => {
            let (from, to) = (place(if r(1) < 0.5 { -0.05 } else { 1.05 }, 0.8), place(0.15 + 0.7 * r(2), 0.15 + 0.6 * r(3)));
            if age < 0.6 {
                let k = age / 0.6;
                let at = from.lerp(to, k) - vec2(0.0, (k * std::f32::consts::PI).sin() * rect.height() * 0.2);
                snowball(p, at, 14.0 + 22.0 * k, 1.0);
            } else {
                let after = age - 0.6;
                for n in 0..9u64 {
                    let far = turned(vec2(20.0 + 40.0 * r(n + 10), 0.0), r(n + 20) * TAU) * (after * 5.0).min(1.0);
                    // The lumps slide down.
                    snowball(p, to + far + vec2(0.0, after * after * 18.0 * r(n + 30)), 6.0 + 16.0 * r(n + 40), 0.9 * fades);
                }
            }
        }
        Kind::Firework(colors) => {
            for n in 0..14u64 {
                let k = (age - n as f32 * 0.4) / 1.3;
                if (0.0..1.0).contains(&k) {
                    burst(p, place(0.1 + 0.8 * r(n), 0.1 + 0.5 * r(n + 20)), 50.0 + 60.0 * r(n + 40), k, seed ^ n, hex(colors[(r(n + 60) * colors.len() as f32) as usize % colors.len()]));
                }
            }
        }
        Kind::Balloons | Kind::Lanterns => {
            for n in 0..7u64 {
                let k = (age - r(n) * 1.5) / (4.0 + 1.5 * r(n + 20));
                if (0.0..1.0).contains(&k) {
                    let x = (n as f32 + 0.5) / 7.0 + (r(n + 40) - 0.5) * 0.1 + (age * 1.2 + n as f32).sin() * 0.02;
                    let (at, size) = (place(x, 1.15 - 1.5 * k), 18.0 + 16.0 * r(n + 60));
                    if kind == Kind::Balloons {
                        balloon(p, at, size, (age * 2.0 + n as f32).sin(), hex(PAPER[n as usize % PAPER.len()]));
                    } else {
                        lantern(p, at, size, 0.7 + 0.3 * (age * 3.0 + n as f32).sin());
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effects_fly_and_end() {
        let ctx = Context::default();
        egui_extras::install_image_loaders(&ctx);
        let chat = Id::unique("chat");
        let rect = Rect::from_min_size(pos2(0.0, 45.0), vec2(740.0, 500.0));
        let frame = |time: f64, begins: &[&str]| {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(740.0, 650.0))), time: Some(time), ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| {
                begins.iter().for_each(|name| start(ui.ctx(), chat, name));
                show(ui, chat, rect);
                // Another chat has none of it.
                show(ui, Id::unique("other"), rect);
            });
            out.textures_delta.clear();
            (out.shapes.iter().filter(|s| !matches!(s.shape, Shape::Noop)).count(), out.shapes.iter().all(|s| rect.contains_rect(s.clip_rect)))
        };
        let mut time = 1.0;
        for name in ["snow", "confetti", "goldfetti", "lny2020_confetti", "snowball", "firework", "lny2020_firework", "balloons", "lny2020_lanterns"] {
            assert!(told(name, "Wren").unwrap().contains("Wren"));
            frame(time, &[name]);
            let (shapes, inside) = frame(time + 2.0, &[]);
            assert!(shapes > 5 && inside, "{name}: {shapes}");
            assert_eq!(frame(time + 11.0, &[]).0, 0, "{name} is over");
            time += 20.0;
        }
        // One that is not known does nothing, and says so.
        assert_eq!((frame(time, &["later"]).0, told("later", "Wren")), (0, None));
        // The fourth snow waits until the first is over; a snowball does not.
        frame(time, &["snow"; 4]);
        frame(time + 1.0, &["snowball"]);
        let begins = |time: f64| (frame(time, &[]), ctx.data(|d| d.get_temp::<Running>(key(chat))).unwrap().0.into_iter().map(|(_, since)| since).collect::<Vec<_>>()).1;
        assert_eq!(begins(time + 1.5), [time, time, time, time + 10.0, time + 1.0]);
        assert_eq!(begins(time + 10.5), [time + 10.0]);
        assert_eq!(frame(time + 20.5, &[]).0, 0);
        hold(&ctx, true);
        assert_eq!(frame(time + 21.0, &["snow"]).0, 0);
    }
}
