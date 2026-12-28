//! The time line under a recording: where its times lie on the screen, and
//! how it is drawn. Sizes and steps are those of the files of Steam's client.

use super::*;
use local::recordings::{Event, Kind, Mode, Recording};

/// Points between two sessions, and before the first and after the last one.
const GAP: f32 = 10.0;
pub const MARGIN: f32 = 12.0;
pub const HEIGHT: f32 = 68.0;
/// The bar with what was recorded, from the top of the line.
const BAR: std::ops::Range<f32> = 39.0..51.0;
/// The least that a closer look shows, and the most that a point stands for at first.
const CLOSER: f64 = 300_000.0;
const POINT: f64 = 1000.0;
const GOLD: Color32 = hex(0xffd55f);
const GREY: Color32 = hex(0x67707b);
/// The distances of the long marks. The one that comes nearest to 300 points is taken.
const STEPS: [f64; 8] = [1e3, 5e3, 30e3, 60e3, 150e3, 300e3, 900e3, 1800e3];

/// The part of the time line that is in sight.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Line {
    pub width: f32,
    /// How far it is scrolled.
    pub left: f32,
    /// Milliseconds over the whole width.
    visible: f64,
    /// Where it was before the closer look at a cut.
    before: Option<(f32, f64)>,
    /// The player changed the scale.
    own: bool,
}

impl Line {
    fn margins(r: &Recording) -> f32 {
        2.0 * MARGIN + GAP * r.sessions.len().saturating_sub(1) as f32
    }

    /// All of it, unless a point would stand for more than a second.
    fn usual(r: &Recording, width: f32) -> f64 {
        let empty = f64::from(Self::margins(r));
        let room = (f64::from(width) - empty).max(1.0);
        let whole = r.length() as f64;
        (whole + (empty * whole / room).ceil()).min(POINT * room).max(1.0)
    }

    /// Goes by the width of the window.
    pub fn fit(&mut self, r: &Recording, width: f32) {
        if self.width != width || self.visible == 0.0 {
            // The scale stays when the window grows, as in Steam only at first and unless somebody chose one.
            if !self.own && self.before.is_none() {
                self.visible = Self::usual(r, width);
            }
            self.width = width;
        }
        self.scroll_to(r, self.left);
    }

    /// Milliseconds that a point stands for.
    fn scale(&self) -> f64 {
        self.visible / f64::from(self.width.max(1.0))
    }

    /// Where a time is, counted from the beginning of the line.
    pub fn place(&self, r: &Recording, at: u64) -> f32 {
        let gaps = r.session_at(at).map_or(0, |s| s.0);
        (at as f64 / self.scale()) as f32 + GAP * gaps as f32
    }

    /// The time at a place of the line. Between two sessions it is the end of the first one.
    pub fn time(&self, r: &Recording, place: f32) -> u64 {
        let mut begin = 0;
        for (n, s) in r.sessions.iter().enumerate() {
            let from = (begin as f64 / self.scale()) as f32 + GAP * n as f32;
            let inside = f64::from((place - from).max(0.0)) * self.scale();
            if inside < s.length as f64 + f64::from(GAP) * self.scale() || n + 1 == r.sessions.len() {
                return begin + (inside as u64).min(s.length);
            }
            begin += s.length;
        }
        0
    }

    /// The length of the line in points, with its margins.
    pub fn whole(&self, r: &Recording) -> f32 {
        (r.length() as f64 / self.scale()) as f32 + Self::margins(r)
    }

    pub fn scroll_to(&mut self, r: &Recording, left: f32) {
        self.left = left.clamp(0.0, (self.whole(r) - self.width).max(0.0));
    }

    /// Brings a time to the middle.
    pub fn center(&mut self, r: &Recording, at: u64) {
        self.scroll_to(r, self.place(r, at) - self.width / 2.0);
    }

    /// Makes what is at `x` larger or smaller, counted from the left of the window.
    pub fn zoom(&mut self, r: &Recording, by: f32, x: f32) {
        let at = self.time(r, self.left + x - MARGIN);
        let most = Self::usual(r, self.width).max((r.length() as f64 * f64::from(self.width)) / f64::from((self.width - Self::margins(r)).max(1.0)));
        self.visible = (self.visible / f64::from(by)).clamp(1000.0, most);
        self.own = true;
        self.scroll_to(r, self.place(r, at) - x + MARGIN);
    }

    /// A closer look at a cut.
    pub fn look_at(&mut self, r: &Recording, from: u64, to: u64) {
        self.before.get_or_insert((self.left, self.visible));
        let long = (to - from) as f64;
        let around = if long < CLOSER * 0.9 { (CLOSER - long) / 2.0 } else { long * 0.1 };
        let (a, b) = ((from as f64 - around).max(0.0), (to as f64 + around).min(r.length() as f64));
        self.visible = b - a + f64::from(Self::margins(r)) * (b - a) / f64::from(self.width.max(100.0));
        self.scroll_to(r, self.place(r, a as u64));
    }

    pub fn is_close(&self) -> bool {
        self.before.is_some()
    }

    pub fn look_back(&mut self, r: &Recording) {
        if let Some((left, visible)) = self.before.take() {
            self.visible = visible;
            self.scroll_to(r, left);
        }
    }
}

/// The distance of the long marks and of the short ones between them, in milliseconds.
fn steps(scale: f64) -> (f64, f64) {
    let far = |step: f64| (300.0 - step / scale).abs();
    let long = STEPS.into_iter().reduce(|a, b| if far(a) < far(b) { a } else { b }).unwrap_or(STEPS[0]);
    (long, long / 20.0)
}

/// An event on the whole time line: its time there, where it stands in its session's list, and whether
/// it stands behind another one.
pub struct Mark<'a> {
    pub at: u64,
    pub event: &'a Event,
    pub faded: bool,
}

/// Which of two marks at the same place is in front: the player's own, then achievements.
fn rank(e: &Event) -> (u8, i64) {
    match e.kind {
        Kind::Marker => (2, e.priority),
        Kind::Achievement(_) => (1, 9000),
        _ => (0, e.priority),
    }
}

/// The events that are shown as marks: all but those that last.
pub fn marks<'a>(r: &'a Recording, line: &Line) -> Vec<Mark<'a>> {
    let mut out = Vec::new();
    for (n, s) in r.sessions.iter().enumerate() {
        let begin = r.begin(n);
        let mut all: Vec<&Event> = s.timeline.events.iter().filter(|e| e.length == 0 && (s.skip..s.skip + s.length).contains(&e.at)).collect();
        all.sort_by_key(|e| (std::cmp::Reverse(rank(e)), e.at));
        let mut taken: Vec<f32> = Vec::new();
        for event in all {
            let at = begin + event.at - s.skip;
            let x = line.place(r, at);
            let faded = taken.iter().any(|t| (t - x).abs() < 16.0);
            if !faded {
                taken.push(x);
            }
            out.push(Mark { at, event, faded });
        }
    }
    // Those behind are drawn first.
    out.sort_by_key(|m| !m.faded);
    out
}

/// The next event before or after a time, over all sessions.
pub fn neighbor(r: &Recording, at: u64, later: bool) -> Option<(u64, &Event)> {
    let all = r.sessions.iter().enumerate().flat_map(|(n, s)| {
        let begin = r.begin(n);
        s.timeline.events.iter().filter(move |e| (s.skip..s.skip + s.length).contains(&e.at)).map(move |e| (begin + e.at - s.skip, e))
    });
    // A second on this side counts as here.
    if later { all.filter(|e| e.0 > at + 50).min_by_key(|e| e.0) } else { all.filter(|e| e.0 + 1000 < at).max_by_key(|e| e.0) }
}

/// The glyph and the color of an event.
pub fn sign(e: &Event) -> (Glyph, Color32) {
    match e.kind {
        Kind::Marker => return (glyphs::MARK, s::BLUE),
        Kind::Achievement(_) => return (glyphs::TROPHY, s::TEXT),
        Kind::Error => return (glyphs::ALERT, SOFT),
        _ => {}
    }
    let (glyph, color) = named(&e.icon);
    (glyph.unwrap_or(if matches!(e.kind, Kind::Screenshot(_)) { glyphs::PICTURE } else { glyphs::MARK }), color)
}

/// What stands for the name of a picture that a game gives.
pub fn named(icon: &str) -> (Option<Glyph>, Color32) {
    let name = icon.strip_prefix("steam_").unwrap_or_default().to_lowercase();
    // The name of a color can follow: "steam_flag_red".
    let (name, color) = match name.rsplit_once('_') {
        Some((name, color)) => {
            let color = match color {
                "white" => 0xdcdedf,
                "red" => 0xfb7c7c,
                "orange" => 0xfbb17c,
                "yellow" => 0xfbdf7c,
                "green" => 0x9dfb7c,
                "blue" => 0x7cd5fb,
                "purple" => 0xa57cfb,
                "brown" => 0xc18c5b,
                _ => 0xb8bcbf,
            };
            (name.to_owned(), hex(color))
        }
        None => (name, SOFT),
    };
    // shortcut: the most common of Steam's names. What a game draws itself isn't in the files, and gets the plain pin as the rest does.
    let glyph = match name.as_str() {
        "achievement" | "trophy" => glyphs::TROPHY,
        "screenshot" => glyphs::PICTURE,
        "flag" => glyphs::FLAG,
        "star" => glyphs::STAR,
        "starburst" | "explosion" => glyphs::BURST,
        "heart" => glyphs::HEART,
        "crown" => glyphs::CROWN,
        "ribbon" => glyphs::RIBBON,
        "info" => glyphs::INFO,
        "caution" => glyphs::ALERT,
        "view" => glyphs::EYE,
        "x" | "death" => glyphs::CLOSE,
        "checkmark" | "completed" => glyphs::DONE,
        "cart" | "purchase" => glyphs::CART,
        "chat" => glyphs::BUBBLE,
        "timer" => glyphs::CLOCK,
        "defend" => glyphs::SHIELD,
        "person" | "single" => glyphs::PERSON,
        "group" | "pair" => glyphs::PEOPLE,
        "wrench" | "fix" => glyphs::WRENCH,
        "edit" => glyphs::PENCIL,
        "scroll" => glyphs::PAPER,
        "bolt" | "effect" => glyphs::DYNAMIC,
        "transfer" => glyphs::SWAP,
        _ => return (None, color),
    };
    (Some(glyph), color)
}

/// Paints the sign of an event. An achievement has its own picture once it is known.
pub fn paint_sign(ui: &Ui, rect: Rect, e: &Event, k: f32) {
    if matches!(e.kind, Kind::Achievement(_)) && e.icon.starts_with("https://") && w::paint_cover(ui, rect, &e.icon, SQUARE) {
        return;
    }
    let (glyph, color) = sign(e);
    glyphs::paint(ui, rect, glyph, color.gamma_multiply(k));
}

/// What an event is called and what stands under that.
pub fn words(e: &Event) -> (String, String) {
    let title = match &e.kind {
        // Its name in the program of the game says little to a player.
        Kind::Achievement(_) if e.title.is_empty() => t!("Achievement").to_owned(),
        Kind::Marker if e.title.is_empty() => t!("User Marker").to_owned(),
        Kind::Screenshot(_) if e.title.is_empty() => t!("Screenshot|media").to_owned(),
        Kind::Error => t!("Recording Failed").to_owned(),
        _ => e.title.clone(),
    };
    (title, e.text.clone())
}

fn dashes(p: &egui::Painter, from: Pos2, to: Pos2, color: Color32) {
    p.extend(egui::Shape::dashed_line(&[from, to], Stroke::new(1.0, color), 4.0, 3.0));
}

/// Draws everything that doesn't move with the pointer. `rect` is the window on the line.
pub fn draw(ui: &Ui, rect: Rect, r: &Recording, line: &Line, clips: &[(u64, u64)], cut: Option<(u64, u64)>) {
    let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    let x = |at: u64| rect.left() + MARGIN + line.place(r, at) - line.left;
    let y = |from: f32| rect.top() + from;
    let bar = |a: f32, b: f32| Rect::from_min_max(pos2(a, y(BAR.start)), pos2(b, y(BAR.end)));
    let seen = |a: f32, b: f32| b >= rect.left() && a <= rect.right();
    let clip = r.clip.is_some();
    // Steam's gradients reach their second color after four fifths.
    let (dark, bright) = if clip { (hex(0x8e7120), hex(0xc6a750)) } else { (hex(0x144b75), hex(0x0172ac)) };
    let mut label = (String::new(), f32::NEG_INFINITY);
    for (n, s) in r.sessions.iter().enumerate() {
        let begin = r.begin(n);
        let at = |time: u64| x(begin) + x_of(line, time.clamp(s.skip, s.skip + s.length) - s.skip);
        let (a, b) = (x(begin), x(begin) + x_of(line, s.length));
        if !seen(a, b) {
            continue;
        }
        p.rect_filled(bar(a, b), SQUARE, Color32::from_white_alpha(0x33));
        for v in &s.videos {
            let there = bar(at(v.from), at(v.to));
            w::gradient(&p, there.with_max_y(y(BAR.start) + 9.6), dark, bright, false);
            p.rect_filled(there.with_min_y(y(BAR.start) + 9.6), SQUARE, bright);
        }
        // What the game was doing. It is another shade over the bar.
        let modes = &s.timeline.modes;
        for (n, (from, mode)) in modes.iter().enumerate() {
            let to = modes.get(n + 1).map_or(s.skip + s.length, |m| m.0);
            let part = bar(at(*from), at(to));
            match mode {
                Mode::Playing | Mode::Unknown => _ = p.rect_filled(part, SQUARE, Color32::from_white_alpha(0x1f)),
                Mode::Staging => stripes(&p, part, Color32::from_black_alpha(0x28), Color32::from_white_alpha(0x28)),
                Mode::Menus => stripes(&p, part, Color32::from_black_alpha(0x47), Color32::from_black_alpha(0x18)),
            }
        }
        if modes.is_empty() {
            p.rect_filled(bar(a, b), SQUARE, Color32::from_white_alpha(0x1f));
        }
        // Which day it was, unless the one before says the same or is too near.
        let since = match day(now()).checked_sub(day(s.started)) {
            Some(0) => t!("Today|steam").to_owned(),
            Some(1) => t!("Yesterday|steam").to_owned(),
            _ => short_date(s.started).unwrap_or_default(),
        };
        let from = a.max(rect.left() + MARGIN);
        if since != label.0 && from - label.1 >= 100.0 {
            s::line(&p, pos2(from, y(24.6)), Align::Min, &since, w::font_bold(16.0), Color32::from_white_alpha(0x26));
            label = (since, from);
        }
        // The marks of the time.
        let (long, short) = steps(line.scale());
        let first = (f64::from(rect.left() - a).max(0.0) * line.scale() / short).floor() as u64;
        for i in first.. {
            let time = i as f64 * short;
            let at = a + (time / line.scale()) as f32;
            if time > s.length as f64 || at > rect.right() {
                break;
            }
            let (size, alpha) = if i as f64 % (long / short) == 0.0 { (vec2(2.0, 6.0), 0x4d) } else { (vec2(1.0, 2.0), 0x33) };
            p.rect_filled(Rect::from_min_size(pos2(at, y(53.0)), size), SQUARE, Color32::from_white_alpha(alpha));
        }
        for e in s.timeline.events.iter().filter(|e| e.length > 0) {
            let (from, to) = (at(e.at), at(e.at + e.length));
            if to > from {
                p.extend(egui::Shape::dashed_line(&[pos2(from, y(59.5)), pos2(to, y(59.5))], Stroke::new(3.0, hex(0xffc82c).gamma_multiply(0.7)), 6.0, 3.0));
            }
        }
    }
    for (from, to) in clips {
        p.rect_filled(Rect::from_min_max(pos2(x(*from), y(51.0)), pos2(x(*to), y(55.0))), SQUARE, GOLD.gamma_multiply(0.667));
    }
    if let Some((from, to)) = cut {
        p.rect_filled(Rect::from_min_max(pos2(x(from), y(35.7)), pos2(x(to), y(53.7))), SQUARE, GOLD.gamma_multiply(0.4));
    }
}

fn x_of(line: &Line, long: u64) -> f32 {
    (long as f64 / line.scale()) as f32
}

/// Slanted stripes of two colors, each 2 wide.
fn stripes(p: &egui::Painter, rect: Rect, a: Color32, b: Color32) {
    let seen = rect.intersect(p.clip_rect());
    if !seen.is_positive() {
        return;
    }
    p.rect_filled(rect, SQUARE, b);
    let p = p.with_clip_rect(seen);
    let slope = rect.height() * 0.577;
    let mut x = rect.left() + ((seen.left() - rect.left()) / 4.6).floor() * 4.6;
    while x < seen.right() + slope {
        p.line_segment([pos2(x, rect.top()), pos2(x - slope, rect.bottom())], Stroke::new(2.0, a));
        x += 4.6;
    }
}

/// How high the bracket of a round is.
pub const BRACKET: f32 = 12.0;

/// The dashed bracket under a round or a match.
pub fn phase(ui: &Ui, rect: Rect, from: f32, to: f32, gold: bool) {
    let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    let color = if gold { hex(0xffc82c) } else { GREY }.gamma_multiply(0.8);
    let (top, low) = (rect.bottom() - BRACKET, rect.bottom() - 0.5);
    dashes(&p, pos2(from, top), pos2(from, low), color);
    dashes(&p, pos2(to, top), pos2(to, low), color);
    dashes(&p, pos2(from, low), pos2(to, low), color);
}

/// The sign of an event with its foot in the bar. Returns the place of the sign.
pub fn mark(ui: &mut Ui, rect: Rect, x: f32, event: &Event, faded: bool, chosen: bool, k: f32) -> Rect {
    let place = Rect::from_center_size(pos2(x, rect.top() + 16.0), egui::Vec2::splat(22.0));
    ui.scope(|ui| {
        ui.set_clip_rect(rect.expand2(vec2(0.0, 4.0)).intersect(ui.clip_rect()));
        ui.set_opacity(if faded { 0.25 } else { 1.0 });
        let p = ui.painter();
        w::gradient(p, Rect::from_center_size(pos2(x, rect.top() + (BAR.start + BAR.end) / 2.0), vec2(2.0, 12.0)), hex(0x85ccff).gamma_multiply(0.4), hex(0x85ccff).gamma_multiply(0.27), false);
        let big = place.shrink(1.0).scale_from_center(1.0 + 0.2 * k.max(f32::from(chosen)));
        glyphs::paint(ui, big.translate(vec2(0.0, 1.0)), sign(event).0, Color32::from_black_alpha(0x60));
        paint_sign(ui, big, event, 1.0);
    });
    place
}

/// The hand of the player, or its shadow under the pointer.
pub fn hand(p: &egui::Painter, rect: Rect, x: f32, color: Color32) {
    let top = rect.top() + 38.6;
    p.rect_filled(Rect::from_min_max(pos2(x - 1.0, top + 4.0), pos2(x + 1.0, rect.top() + 66.6)), SQUARE, color);
    p.add(egui::Shape::convex_polygon(vec![pos2(x - 5.2, top), pos2(x + 5.2, top), pos2(x, top + 6.0)], color, Stroke::NONE));
}

/// An end of the cut: four dashes.
pub fn handle(p: &egui::Painter, rect: Rect, x: f32) -> Rect {
    for n in 0..4 {
        p.rect_filled(Rect::from_min_size(pos2(x - 1.0, rect.top() + 32.7 + n as f32 * 6.67), vec2(2.0, 4.0)), SQUARE, GOLD);
    }
    Rect::from_center_size(pos2(x, rect.top() + 44.7), vec2(16.0, 24.0))
}

/// "1:05", from an hour on "1:01:05".
pub fn time(ms: u64) -> String {
    let s = ms / 1000;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use local::recordings::{Session, Timeline, Video};

    pub fn two() -> Recording {
        let video = |from, to| Video { from, to, codec: "avc1.640032".into(), size: (1280, 720), ..Default::default() };
        let event = |at, length, kind| Event { at, length, kind, icon: "steam_flag_red".into(), title: "Flag".into(), text: String::new(), priority: 5 };
        let line = Timeline { events: vec![event(10_000, 0, Kind::Event), event(10_500, 0, Kind::Marker), event(30_000, 5000, Kind::Event), event(90_000, 0, Kind::Error)], ..Default::default() };
        let first = Session { length: 60_000, videos: vec![video(0, 20_000), video(30_000, 60_000)], timeline: line, ..Default::default() };
        let second = Session { skip: 5000, length: 40_000, videos: vec![video(0, 50_000)], timeline: Timeline { events: vec![event(6000, 0, Kind::Achievement("A".into()))], ..Default::default() }, ..Default::default() };
        Recording { game: 620, sessions: vec![first, second], ..Default::default() }
    }

    #[test]
    fn times_and_places_belong_together() {
        let r = two();
        let mut line = Line::default();
        line.fit(&r, 1034.0);
        // 100 s over 1000 points, with 24 at the ends and 10 between the two.
        assert!((line.scale() - 100.0).abs() < 0.2, "{}", line.scale());
        assert!((line.whole(&r) - 1034.0).abs() < 1.0);
        for at in [0, 12_345, 59_000, 60_000, 61_000, 99_900] {
            assert!(line.time(&r, line.place(&r, at)).abs_diff(at) <= 1, "{at}");
        }
        assert!((line.place(&r, 60_000) - 610.0).abs() < 1.0, "after the gap");
        assert_eq!(line.time(&r, 604.0), 60_000, "in the gap");
        assert_eq!((line.time(&r, -20.0), line.time(&r, 5000.0)), (0, 100_000));

        // The time under the pointer stays there.
        let before = line.time(&r, 300.0 - MARGIN);
        line.zoom(&r, 2.0, 300.0);
        assert!(line.time(&r, line.left + 300.0 - MARGIN).abs_diff(before) < 200 && line.left > 100.0);
        line.zoom(&r, 0.001, 300.0);
        assert_eq!(line.left, 0.0);
        assert!((line.whole(&r) - 1034.0).abs() < 1.5, "never smaller than the window");

        // Hours: a point is a second at most, and the end can be reached.
        let long = Recording { sessions: vec![Session { length: 7_200_000, ..Default::default() }], ..Default::default() };
        let mut line = Line::default();
        line.fit(&long, 1000.0);
        line.scroll_to(&long, 1e9);
        assert!((line.whole(&long) - line.left - 1000.0).abs() < 0.5 && line.left > 6000.0);
        line.center(&long, 3_600_000);
        assert!((line.place(&long, 3_600_000) - line.left - 500.0).abs() < 1.0);
        line.look_at(&long, 3_600_000, 3_612_000);
        assert!(line.is_close() && (line.place(&long, 3_612_000) - line.place(&long, 3_600_000) - 39.0).abs() < 2.0, "five minutes are in sight");
        let before = line.left;
        line.look_back(&long);
        assert!(!line.is_close() && line.left != before);
    }

    #[test]
    fn events_are_found_and_stand_beside_each_other() {
        let r = two();
        let mut line = Line::default();
        line.fit(&r, 1034.0);
        let all: Vec<_> = marks(&r, &line).iter().map(|m| (m.at, m.faded)).collect();
        // The player's own mark is in front of the flag half a second before it. What lasts, and what lies after the end, has none.
        assert_eq!(all, [(10_000, true), (10_500, false), (61_000, false)]);
        let next = |at, later| neighbor(&r, at, later).map(|n| n.0);
        assert_eq!((next(0, true), next(10_500, true), next(30_000, true), next(61_000, true)), (Some(10_000), Some(30_000), Some(61_000), None));
        assert_eq!((next(100_000, false), next(61_500, false), next(10_200, false)), (Some(61_000), Some(30_000), None));
        assert_eq!(sign(&r.sessions[0].timeline.events[0]), (glyphs::FLAG, hex(0xfb7c7c)));
        assert_eq!(sign(&r.sessions[1].timeline.events[0]).0, glyphs::TROPHY);
        assert_eq!((steps(100.0), steps(1000.0), steps(10.0)), ((30e3, 1500.0), (300e3, 15e3), (5e3, 250.0)));
        assert_eq!((time(65_900), time(3_665_000), time(0)), ("1:05".into(), "1:01:05".into(), "0:00".into()));
    }
}
