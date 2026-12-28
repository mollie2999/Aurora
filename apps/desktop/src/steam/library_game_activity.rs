//! What friends did in the game: the entries between the posts of its developers.

use super::side::{offline, tints};
use super::*;
use client::game_page::{Activity, ActivityEntry};
use client::hub::FileEntry;

/// The room for likes and comments under an entry, which Aurora does not load.
const FOOT: f32 = 33.0;
/// Pictures are at most this wide.
const SHOT: f32 = 545.0;
/// Achievements of one entry; the last line says how many more there are.
const MOST: usize = 7;
const GREY: Color32 = hex(0x8a8a8a);
const STATUS: Color32 = hex(0xb1b0b0);

/// The picture shown of an entry with several, by the number of its first one.
pub(super) type Picked = HashMap<u64, usize>;

/// What happened, after the person's name. "\0" stands for the game.
fn sentence(what: &Activity) -> String {
    let game = "\0";
    match what {
        Activity::FirstPlayed => t!("had a first go at {game}", game = game),
        Activity::AddedToLibrary => t!("added {game} to their library", game = game),
        Activity::AddedToWishlist => t!("added {game} to their {list}.", game = game, list = t!("wishlist|steam")),
        Activity::Achievements(_) => t!("achieved").into(),
        Activity::Screenshots(list) if list.len() == 1 => t!("shared a screenshot").into(),
        Activity::Screenshots(list) => t!("shared {n} screenshots", n = list.len()),
        Activity::Videos(list) if list.len() == 1 => t!("shared a video").into(),
        Activity::Videos(list) => t!("shared {n} videos", n = list.len()),
        Activity::Status(_) => t!("posted a status update").into(),
        Activity::Reviewed(_) => t!("reviewed this game").into(),
    }
}

/// An entry of the feed, with the room under it. A click on something in it opens that page.
pub(super) fn entry(ui: &mut Ui, game: &Shown, e: &ActivityEntry, t: &Theme, picked: &mut Picked, ctx: &mut Ctx) {
    let p = ctx.state.persona(e.person);
    let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::hover());
    let face = Rect::from_min_size(head.min + vec2(4.0, 6.0), Vec2::splat(31.0));
    s::avatar_in(ui, face, &art::avatar(p.avatar_hash.as_deref()), (!offline(&p)).then(|| crate::shell::status_color(t, &p)));
    let name = p.display_name();
    let plain = |color| egui::TextFormat::simple(w::font(14.0), color);
    let mut job = egui::text::LayoutJob::single_section(name.clone(), plain(tints(&p).0));
    let text = sentence(&e.what);
    let (before, after) = text.split_once('\0').unwrap_or((&text, ""));
    job.append(&format!(" {before}"), 0.0, plain(GREY));
    if text.contains('\0') {
        job.append(&game.name, 0.0, plain(hex(0xa0a0a0)));
        job.append(after, 0.0, plain(GREY));
    }
    job.wrap = egui::text::TextWrapping::truncate_at_width((head.right() - face.right() - 10.0).max(0.0));
    let text = s::galley(ui.painter(), pos2(face.right() + 10.0, head.top() + 22.0), Align::Min, ui.painter().layout_job(job), GREY);
    let wide = ui.painter().layout_no_wrap(name.clone(), w::font(14.0), GREY).size().x;
    let who = face.union(text.with_max_x((text.left() + wide).min(text.right())));
    let resp = spot(ui, "who", who, &name);
    s::focus(ui, &resp, who, 0);
    if resp.clicked() {
        ctx.navigate("profile", Some(e.person.to_string()));
    }

    let ground = ui.painter().add(egui::Shape::Noop);
    let top = ui.cursor().top();
    let left = head.left() + 13.0;
    let room = Rect::from_min_max(pos2(left, top), pos2(head.right(), f32::INFINITY));
    let mut body = ui.new_child(UiBuilder::new().id_salt("body").max_rect(room));
    body.set_width(room.width());
    let mut from = 0x2e323a;
    match &e.what {
        Activity::FirstPlayed | Activity::AddedToLibrary | Activity::AddedToWishlist => {
            ui.add_space(FOOT);
            return;
        }
        Activity::Achievements(list) => {
            let mine = match ctx.state.achievement_list.get(&game.id) {
                Some(Ok(mine)) => mine.as_slice(),
                _ => &[],
            };
            if achievements(&mut body, list, mine, e.person == ctx.state.steam_id) {
                ctx.navigate("achievements", Some(game.id.to_string()));
            }
        }
        Activity::Screenshots(list) | Activity::Videos(list) => {
            if let Some(id) = pictures(&mut body, list, picked) {
                ctx.navigate("workshop_item", Some(id.to_string()));
            }
        }
        Activity::Status(text) => {
            from = 0x6b737f;
            words(&mut body, 18.0, text, 15.0);
        }
        Activity::Reviewed(review) => {
            body.add_space(12.0);
            let (row, _) = body.allocate_exact_size(vec2(room.width(), 44.0), Sense::hover());
            let hand = Rect::from_min_size(row.min + vec2(12.0, 0.0), Vec2::splat(44.0));
            let (icon, color, label) = if review.recommended {
                (icons::THUMBS_UP, hex(0x254c6f), t!("Recommended|steam"))
            } else {
                (icons::THUMBS_DOWN, hex(0x683439), t!("Not Recommended|steam"))
            };
            let p = body.painter();
            p.rect_filled(hand, 2, color);
            p.text(hand.center(), Align2::CENTER_CENTER, icon, w::font(24.0), Color32::WHITE);
            s::line(p, pos2(hand.right() + 10.0, row.top() + 13.0), Align::Min, label, w::font(16.0), hex(0xdcdedf));
            if review.minutes_at_review > 0 {
                let time = t!("{time} played at review time", time = played(review.minutes_at_review));
                s::line(p, pos2(hand.right() + 10.0, row.top() + 33.0), Align::Min, &time, w::font(12.0), hex(0x8c8d8d));
            }
            words(&mut body, 12.0, &review.text, 13.0);
        }
    }
    let rect = room.with_max_y(body.min_rect().bottom());
    let fill = |rgb: u32, alpha: f32| hex(rgb).gamma_multiply(alpha);
    let shade = egui::Shadow { offset: [0, 0], blur: 12, spread: 0, color: Color32::from_black_alpha(0x26) };
    let light = s::shaded(rect, 8, 1, 0.0, |at| {
        let k = ((at.x - rect.left()) / (0.95 * rect.width())).min(1.0);
        w::mix(fill(from, if from == 0x2e323a { 0.8 } else { 0.3 }), fill(0x24282f, 0.8), k)
    });
    ui.painter().set(ground, egui::Shape::Vec(vec![shade.as_shape(rect, SQUARE).into(), light.into()]));
    ui.allocate_space(vec2(head.width(), rect.height() + FOOT));
}

/// Text in a block, `pad` from its edges.
fn words(ui: &mut Ui, pad: f32, text: &str, size: f32) {
    ui.add_space(pad);
    let at = ui.cursor().min + vec2(pad, 0.0);
    let end = paragraph(ui.painter(), at, ui.available_width() - 2.0 * pad, text.trim(), w::font(size), size + 5.0, STATUS, 10);
    ui.allocate_space(vec2(ui.available_width(), end - at.y + pad));
}

/// The achievements somebody unlocked that day, in columns as wide as Steam's.
/// `mine`: yours. Hidden ones you don't have are not told. True after a click.
fn achievements(ui: &mut Ui, list: &[model::Achievement], mine: &[model::Achievement], own: bool) -> bool {
    let inner = ui.available_width() - 24.0;
    let columns = match list.len() {
        ..=2 => 1,
        3 => 3,
        _ => ((inner + 16.0) / 276.0) as usize,
    };
    let columns = columns.clamp(1, ((inner + 16.0) / 196.0).max(1.0) as usize);
    // Two in one column are as wide as if they stood side by side.
    let wide = if columns == 1 { (0.49 * inner).max(260.0).min(inner) } else { (inner - 16.0 * (columns - 1) as f32) / columns as f32 };
    ui.add_space(12.0);
    let mut open = false;
    let count = list.len().min(MOST + 1);
    for row in (0..count).collect::<Vec<_>>().chunks(columns) {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 48.0), Sense::hover());
        for (i, &n) in row.iter().enumerate() {
            let cell = Rect::from_min_size(rect.min + vec2(12.0 + i as f32 * (wide + 16.0), 0.0), vec2(wide, 48.0));
            let a = &list[n];
            let secret = a.hidden && !own && !mine.iter().any(|m| m.unlocked && m.name == a.name);
            let (name, about) = if n == MOST {
                (t!("…and {n} more achievements", n = list.len() - MOST), String::new())
            } else if secret {
                (t!("Hidden achievement").into(), t!("Hidden until you unlock it").into())
            } else {
                (a.name.clone(), a.description.clone())
            };
            let icon = Rect::from_min_size(cell.min, Vec2::splat(48.0));
            if n == MOST {
                ui.painter().rect(icon, SQUARE, Color32::from_black_alpha(60), Stroke::new(1.0, white(0x30)), egui::StrokeKind::Inside);
                s::line(ui.painter(), icon.center(), Align::Center, &format!("+{}", list.len() - MOST), w::font_bold(14.0), Color32::WHITE);
            } else {
                side::picture_of(ui, icon, a, secret);
            }
            // Two or three lines of 16 points, in the middle of the picture.
            let p = ui.painter();
            let width = cell.right() - icon.right() - 9.0;
            let format = egui::TextFormat { line_height: Some(16.0), ..egui::TextFormat::simple(s::font_light(13.0), white(0x80)) };
            let mut job = egui::text::LayoutJob::single_section(about, format);
            job.wrap = egui::text::TextWrapping { max_width: width, max_rows: 2, ..Default::default() };
            let about = p.layout_job(job);
            let high = 16.0 + if about.is_empty() { 0.0 } else { about.size().y };
            let at = pos2(icon.right() + 9.0, icon.center().y - (high / 2.0).round() - 1.0);
            s::galley(p, at + vec2(0.0, 8.0), Align::Min, cut(p, &name, s::font_light(14.0), 0.0, width), white(0xe0));
            p.galley(at + vec2(0.0, 16.0), about, white(0x80));
            if n == MOST {
                let resp = spot(ui, "more achievements", cell, &name);
                s::focus(ui, &resp, cell, 0);
                open = resp.clicked();
            }
        }
        ui.add_space(8.0);
    }
    ui.add_space(4.0);
    open
}

/// The picture that is shown, and the others in a column beside it. The one
/// that was opened.
fn pictures(ui: &mut Ui, list: &[FileEntry], picked: &mut Picked) -> Option<u64> {
    let first = list.first()?.id;
    let shown = picked.get(&first).copied().unwrap_or(0).min(list.len() - 1);
    let several = list.len() > 1;
    let width = (ui.available_width() - 16.0 - if several { 108.0 } else { 0.0 }).clamp(60.0, SHOT);
    let place = Rect::from_min_size(ui.cursor().min + Vec2::splat(8.0), vec2(width, (width * 9.0 / 16.0).round()));
    let e = &list[shown];
    let resp = spot(ui, ("shot", e.id), place, &e.title);
    picture(ui, place, e);
    if !e.title.trim().is_empty() && !e.spoiler {
        let text = cut(ui.painter(), &format!("“{}”", e.title.trim()), w::font_bold(13.0), 0.0, width - 30.0);
        let chip = Rect::from_min_max(pos2(place.left(), place.bottom() - 34.0), pos2(place.left() + text.size().x + 24.0, place.bottom()));
        ui.painter().rect_filled(chip, CornerRadius { ne: 6, ..CornerRadius::ZERO }, Color32::from_rgba_unmultiplied(0x2a, 0x2d, 0x33, 0xf0));
        s::galley(ui.painter(), chip.left_center() + vec2(12.0, 0.0), Align::Min, text, hex(0x2db9ff));
    }
    s::focus(ui, &resp, place, 0);
    if several {
        let small = vec2(100.0, 56.0);
        let fit = (((place.height() + 5.0) / (small.y + 5.0)) as usize).max(1);
        // The one that is shown stays among them.
        let start = shown.saturating_sub(fit / 2).min(list.len().saturating_sub(fit));
        for (i, e) in list.iter().enumerate().skip(start).take(fit) {
            let rect = Rect::from_min_size(place.right_top() + vec2(8.0, (i - start) as f32 * (small.y + 5.0)), small);
            let resp = spot(ui, ("small", e.id), rect, &e.title);
            picture(ui, rect, e);
            if i == shown {
                ui.painter().rect_stroke(rect, SQUARE, Stroke::new(1.0, hex(0x2db9ff)), egui::StrokeKind::Inside);
            } else {
                ui.painter().rect_filled(rect, SQUARE, hex(0x24282f).gamma_multiply(if resp.hovered() { 0.3 } else { 0.6 }));
            }
            s::focus(ui, &resp, rect, 0);
            if resp.clicked() {
                picked.insert(first, i);
            }
        }
    }
    ui.allocate_space(vec2(ui.available_width(), place.height() + 16.0));
    resp.clicked().then_some(e.id)
}

/// A shared picture or the picture of a video; its uploader may have marked it as a spoiler.
fn picture(ui: &Ui, rect: Rect, e: &FileEntry) {
    ui.painter().rect_filled(rect, SQUARE, Color32::BLACK);
    if e.spoiler {
        s::line(ui.painter(), rect.center(), Align::Center, t!("Spoiler"), w::font(13.0), LINK);
        return;
    }
    let url = if rect.width() > 200.0 { e.image.as_deref().or(e.preview.as_deref()) } else { e.preview.as_deref().or(e.image.as_deref()) };
    if let Some(url) = url.filter(|u| crate::links::validate_http_url(u).is_some()) {
        w::paint_cover(ui, rect, url, SQUARE);
    }
    if e.youtube.is_some() {
        let mark = Rect::from_center_size(rect.center(), vec2(75.0, 50.0) * (rect.width() / SHOT).max(0.4));
        ui.painter().rect_filled(mark, 6, Color32::from_black_alpha(0xb0));
        s::play_glyph(ui.painter(), Rect::from_center_size(mark.center(), Vec2::splat(mark.height() * 0.45)), Color32::WHITE);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::builtin::library::steam::game::tests::{Bench, texts};
    use client::game_page::{GameActivity, Part};

    #[test]
    fn friends_stand_between_the_posts_and_secrets_are_kept() {
        let mut bench = Bench::new(true);
        let a = |name: &str, hidden| model::Achievement { name: name.into(), description: format!("About {name}"), hidden, unlocked: true, ..Default::default() };
        let time = now();
        let entry = |ago, what| ActivityEntry { person: 100, time: time - ago, what };
        let list = vec![a("Open", false), a("Secret", true)];
        let entries = vec![entry(0, Activity::Achievements(list)), entry(86_400 * 3, Activity::FirstPlayed), entry(86_400 * 5, Activity::Status("Hello there".into()))];
        bench.apply(client::Event::Personas(vec![model::Persona { steam_id: 100, name: "Ferris".into(), ..Default::default() }]));
        bench.apply(client::Event::GamePage { steam_id: 20, app_id: 620, part: Part::Activity(GameActivity { entries, older: Some(7) }) });
        bench.library.events.insert(620, Arc::new(Mutex::new(Some(Arc::new(Vec::new())))));
        bench.frame(vec![]);
        let words = texts(&bench.frame(vec![]).1);
        let at = |text: &str| words.iter().find(|w| w.0 == text).unwrap_or_else(|| panic!("no {text:?} in {words:?}")).1;
        // The entry is 172 high: 44 for the person, 12, two pictures of 48 with 8 between them, 12.
        assert_eq!((at("Hidden achievement").y - at("Open").y).round(), 56.0);
        assert!(!words.iter().any(|w| w.0.contains("Secret")), "{words:?}");
        assert!(at("Ferris achieved").y < at("Open").y && at("Hidden achievement").y < at("Ferris had a first go at Portal 2").y);
        assert_eq!(at("Hello there").x, 51.0, "18 points into a block that starts 33 from the edge of the page");
        // Older entries are a click away, once.
        at("Load More Activity");
        bench.apply(client::Event::GamePage { steam_id: 20, app_id: 620, part: Part::More(client::game_page::More::Loading) });
        assert!(!texts(&bench.frame(vec![]).1).iter().any(|w| w.0 == "Load More Activity"));
        // Your own secrets are no secret to you.
        bench.apply(client::Event::Achievements { steam_id: 20, app_id: 620, result: Ok(vec![a("Secret", true)]) });
        assert!(texts(&bench.frame(vec![]).1).iter().any(|w| w.0 == "Secret"));
    }

    #[test]
    fn several_pictures_are_chosen_in_the_column_beside_them() {
        use crate::builtin::library::steam::game::tests::painted;
        let file = |id| FileEntry { id, title: format!("Shot {id}"), ..Default::default() };
        let list: Vec<FileEntry> = (1..=9).map(file).collect();
        for (picked, title) in [(0, "“Shot 1”"), (8, "“Shot 9”")] {
            let mut chosen = Picked::from([(1, picked)]);
            let mut high = 0.0;
            let shapes = painted(|ui| {
                ui.set_max_width(598.0);
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                let top = ui.cursor().top();
                assert_eq!(pictures(ui, &list, &mut chosen), None);
                high = ui.cursor().top() - top;
            });
            assert_eq!(high, (474.0_f32 * 9.0 / 16.0).round() + 16.0);
            assert!(texts(&shapes).iter().any(|t| t.0 == title), "{:?}", texts(&shapes));
        }
    }
}
