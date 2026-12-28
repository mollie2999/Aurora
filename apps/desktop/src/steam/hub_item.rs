//! The page of a shared file in the Steam interface: a Workshop item, a
//! collection, a guide, or a picture or video that somebody shared.

use super::*;
use crate::builtin::hub::{HubView, Io, View, error, files, rich, subscribed, want_marks};
use crate::steam::glyphs;
use client::hub::{COLLECTION, FileEntry, FileKind, Item};
use client::workshop::Change;
use egui::{Id, Margin, Stroke, pos2};
use parts::{HEAD, STARS};

/// Text of a description.
const BODY: Color32 = hex(0xacb2b8);
/// The blue of the boxes in a panel.
const BOX: Color32 = hex(0x20303f);

#[derive(Clone, Copy, PartialEq, Debug)]
enum Part {
    Description,
    Comments,
    Changes,
}

/// The game and the tab that a file belongs to, once it is loaded.
pub(super) fn belongs(state: &State, id: u64) -> Option<(AppId, HubTab)> {
    let item = state.hub.items.get(&id)?.as_ref().ok()?;
    super::learn(item.entry.app_id, &item.app_name);
    Some((item.entry.app_id, tab_of(item.file_type)))
}

/// Steam's EWorkshopFileType: 3 artwork, 4 video, 5 screenshot, 9 and 10 guides.
fn tab_of(file_type: u32) -> HubTab {
    match file_type {
        3 => HubTab::Artwork,
        4 => HubTab::Videos,
        5 => HubTab::Screenshots,
        9 | 10 => HubTab::Guides,
        _ => HubTab::Workshop,
    }
}

pub(super) fn show(hv: &mut HubView, ui: &mut Ui, t: &Theme, io: &mut Io, id: u64) {
    let have = io.state.hub.items.contains_key(&id);
    let lang = io.lang();
    hv.ask(io, format!("item{id}"), have, || Request::Item { file_id: id, language: lang.clone() });
    let state = io.state;
    let it = match state.hub.items.get(&id) {
        None => return w::loading(ui, t, t!("Loading…")),
        Some(Err(e)) => {
            if error(ui, t, e) {
                hv.retry(io, Request::Item { file_id: id, language: lang });
            }
            return;
        }
        Some(Ok(it)) => it,
    };
    // What may show nudity stays hidden until it is asked for.
    if it.entry.mature && !hv.mature_ok.contains(&id) {
        return veil(hv, ui, id);
    }
    ui.add_space(21.0);
    way(ui, io, it);
    match it.file_type {
        3..=5 => picture_page(hv, ui, t, io, it),
        9 | 10 => guide_page(hv, ui, t, io, it),
        COLLECTION => collection_page(hv, ui, t, io, it),
        _ => item_page(hv, ui, t, io, it),
    }
}

/// The question before something that Steam has marked as sexual.
fn veil(hv: &mut HubView, ui: &mut Ui, id: u64) {
    ui.add_space(60.0);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 190.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::ZERO, Color32::from_black_alpha(102));
    s::line(p, rect.center_top() + vec2(0.0, 48.0), Align::Center, t!("This item may contain mature content"), w::font(22.0), Color32::WHITE);
    s::line(p, rect.center_top() + vec2(0.0, 84.0), Align::Center, t!("Steam flagged it as possibly showing nudity or sexual content."), w::font(14.0), web::GREY);
    let label = t!("Show it anyway");
    let button = Rect::from_center_size(rect.center_top() + vec2(0.0, 136.0), vec2(web::button_width(ui, label, Look::Tint), 32.0));
    if web::button_at(ui, "mature", button, label, Look::Tint).clicked() {
        hv.mature_ok.insert(id);
    }
}

/// What the name of somebody is, as far as it is known.
fn person(io: &Io, id: SteamId) -> String {
    io.state.personas.get(&id).map(|p| p.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| "…".into())
}

/// Game > section > files of the author.
fn way(ui: &mut Ui, io: &mut Io, it: &Item) {
    let e = &it.entry;
    let tab = tab_of(it.file_type);
    let game = if it.app_name.is_empty() { io.state.app_name(e.app_id).unwrap_or_default().to_owned() } else { it.app_name.clone() };
    let section = tabs().iter().find(|x| x.0 == tab).map_or("", |x| x.1);
    let (kind, whose) = match tab {
        HubTab::Artwork => (FileKind::Art, t!("{name}'s artwork", name = person(io, e.creator))),
        HubTab::Videos => (FileKind::Videos, t!("{name}'s videos", name = person(io, e.creator))),
        HubTab::Screenshots => (FileKind::Screenshots, t!("{name}'s screenshots", name = person(io, e.creator))),
        HubTab::Guides => (FileKind::Guides, t!("{name}'s guides", name = person(io, e.creator))),
        _ => (FileKind::Items, t!("{name}'s Workshop", name = person(io, e.creator))),
    };
    let mut entries = vec![(game.as_str(), false), (section, false)];
    if it.file_type == COLLECTION {
        entries.push((t!("Collections"), false));
    }
    entries.push((&whose, false));
    let last = entries.len() - 1;
    match parts::crumbs(ui, &entries, web::GREY) {
        Some(0) => io.go(View::Hub { app: e.app_id, tab: HubTab::All }),
        Some(i) if i == last => io.go(View::UserFiles { user: e.creator, kind, app: 0 }),
        Some(1) => io.go(target(e.app_id, tab)),
        Some(_) => io.go(View::Page("workshop".into(), Some(format!("{}/collections", e.app_id)))),
        None => {}
    }
}

/// Five large stars and the number of votes under them, their right edge at `at`.
fn rating(ui: &Ui, at: egui::Pos2, it: &Item) {
    let e = &it.entry;
    let stars = hub::stars(e.votes_up, e.votes_down);
    parts::stars(ui, at - vec2(136.0, 0.0), stars, 23.0, 28.0, STARS);
    let votes = e.votes_up + e.votes_down;
    let text = if stars.is_some() { t!("{n} ratings", n = parts::count(votes.into())) } else { t!("Not enough ratings").to_owned() };
    s::line(ui.painter(), at + vec2(0.0, 35.0), Align::Max, &text, w::font(11.0), hex(0x919191));
}

/// The awards from this number on can still be bought. Steam shows those one by
/// one, and only the sum of the older ones until it is clicked.
const FOR_SALE: u32 = 24;

/// What a row of awards takes over the buttons, with the room under it.
fn awards_height(e: &FileEntry) -> f32 {
    if e.awards.is_empty() { 0.0 } else { 35.0 }
}

/// The awards of a file in boxes 30 high from `at` on, as far as they fit over `wide`.
fn awards(ui: &Ui, at: egui::Pos2, wide: f32, e: &FileEntry) {
    let id = Id::unique(("steam-awards", e.id));
    let all = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
    let p = ui.painter();
    let mut x = at.x;
    let mut frame = |id: u32, count: u32, hint: &str| {
        let text = (count > 1 || id == 0).then(|| p.layout_no_wrap(count.to_string(), w::font_bold(12.0), HEAD));
        let rect = Rect::from_min_size(pos2(x + 2.0, at.y), vec2(26.0 + text.as_ref().map_or(0.0, |t| t.size().x + 3.0), 30.0));
        if rect.right() > at.x + wide {
            return None;
        }
        x = rect.right() + 2.0;
        let resp = web::spot(ui, ("award-of", id), rect, hint);
        p.rect_filled(rect, CornerRadius::same(5), w::mix(Color32::from_black_alpha(51), Color32::from_white_alpha(51), web::over(ui, &resp)));
        if let Some(text) = text {
            s::galley(p, rect.left_center() + vec2(25.0, 0.0), Align::Min, text, HEAD);
        }
        Some((resp, Rect::from_center_size(rect.left_center() + vec2(12.0, 0.0), egui::Vec2::splat(20.0))))
    };
    let mut shown: Vec<(u32, u32)> = e.awards.iter().copied().filter(|a| all || a.0 >= FOR_SALE).collect();
    shown.sort_by_key(|a| std::cmp::Reverse(a.1));
    for (id, count) in shown {
        let Some((resp, picture)) = frame(id, count, t!("Award")) else { return };
        // Steam's own picture, from where its pages have it.
        w::paint_contain(ui, picture, &format!("https://store.akamai.steamstatic.com/public/images/loyalty/reactions/still/{id}.png"), Align2::CENTER_CENTER);
        if resp.on_hover_text(crate::links::where_it_opens()).clicked() {
            crate::links::open_http(&format!("https://steamcommunity.com/sharedfiles/filedetails/?id={}", e.id));
        }
    }
    let older: u32 = e.awards.iter().filter(|a| a.0 < FOR_SALE).map(|a| a.1).sum();
    if !all && older > 0 {
        let Some((resp, picture)) = frame(0, older, t!("Show all awards")) else { return };
        glyphs::paint(ui, picture.shrink(2.0), glyphs::RIBBON, hex(0x7cc5fb));
        if resp.on_hover_text(t!("Show all awards")).clicked() {
            ui.data_mut(|d| d.insert_temp(id, true));
        }
    }
}

/// The buttons under a file: rate, favorite, share, collection, report.
fn actions(ui: &mut Ui, io: &mut Io, it: &Item) {
    let e = &it.entry;
    let url = format!("https://steamcommunity.com/sharedfiles/filedetails/?id={}", e.id);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        let vote = |ui: &mut Ui, up: bool| {
            let (glyph, label) = if up { (glyphs::THUMB, t!("Rate up")) } else { (glyphs::THUMB_DOWN, t!("Rate down")) };
            parts::act(ui, Some(glyph), label, false, it.my_vote == Some(up)).clicked() && it.my_vote != Some(up)
        };
        for up in [true, false] {
            if vote(ui, up) {
                io.send(Command::Hub(Request::Vote { file_id: e.id, up }));
            }
        }
        if parts::act(ui, Some(glyphs::RIBBON), t!("Award"), true, false).on_hover_text(crate::links::where_it_opens()).clicked() {
            crate::links::open_http(&url);
        }
        let on = io.state.hub.favorites.get(&e.id).copied().unwrap_or(false);
        if parts::act(ui, Some(glyphs::STAR), if on { t!("Unfavorite") } else { t!("Favorite|file") }, true, on).clicked() {
            io.send(Command::Hub(Request::Favorite { app_id: e.app_id, file_id: e.id, add: !on }));
        }
        // Steam's own list of friends to send it to needs its page: the address is copied.
        let id = ui.scope_id().with("shared");
        let copied = ui.data(|d| d.get_temp::<f64>(id)).is_some_and(|at| ui.input(|i| i.time) - at < 1.5);
        if parts::act(ui, None, if copied { t!("Copied!") } else { t!("Share") }, true, copied).clicked() {
            ui.ctx().copy_text(url.clone());
            let now = ui.input(|i| i.time);
            ui.data_mut(|d| d.insert_temp(id, now));
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(1600));
        }
        if matches!(it.file_type, 0 | COLLECTION) && parts::act(ui, None, t!("Add to Collection|file"), true, false).on_hover_text(crate::links::where_it_opens()).clicked() {
            crate::links::open_http(&url);
        }
        let (line, _) = ui.allocate_exact_size(vec2(1.0, 30.0), Sense::hover());
        ui.painter().rect_filled(line, CornerRadius::ZERO, hex(0x252d37));
        if parts::act(ui, Some(glyphs::FLAG), t!("Report"), false, false).clicked() {
            crate::links::open_http(&url);
        }
    });
}

/// The tabs of an item: words with a grey number behind some.
fn part_tabs(ui: &mut Ui, current: Part, entries: &[(Part, &str, Option<u32>)]) -> Option<Part> {
    let mut picked = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 18.0;
        for (part, label, count) in entries {
            let on = *part == current;
            let text = ui.painter().layout_no_wrap((*label).to_owned(), w::font_medium(14.0), Color32::PLACEHOLDER);
            let badge = count.map(|n| ui.painter().layout_no_wrap(parts::count(n.into()), w::font_bold(14.0), hex(0x383838)));
            let wide = text.size().x + badge.as_ref().map_or(0.0, |b| b.size().x + 16.0);
            let (rect, resp) = ui.allocate_exact_size(vec2(wide, 23.0), Sense::click());
            resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, on, *label));
            let color = if on { Color32::WHITE } else { w::mix(hex(0xbfcbd6), Color32::WHITE, web::over(ui, &resp)) };
            let end = s::galley(ui.painter(), rect.min + vec2(0.0, 9.5), Align::Min, text, color).right();
            if let Some(badge) = badge {
                let back = Rect::from_min_size(pos2(end + 6.0, rect.top()), vec2(badge.size().x + 10.0, 19.0));
                ui.painter().rect_filled(back, CornerRadius::same(3), hex(0x888888));
                s::galley(ui.painter(), back.center(), Align::Center, badge, hex(0x383838));
            }
            if on {
                ui.painter().rect_filled(rect.with_min_y(rect.bottom() - 3.0), CornerRadius::ZERO, s::BLUE);
            }
            s::focus(ui, &resp, rect, CornerRadius::same(2));
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() && !on {
                picked = Some(*part);
            }
        }
    });
    picked
}

fn part_of(ui: &Ui, id: u64) -> Part {
    ui.data(|d| d.get_temp(Id::unique(("steam-item-part", id)))).unwrap_or(Part::Description)
}

fn set_part(ui: &Ui, id: u64, part: Part) {
    ui.data_mut(|d| d.insert_temp(Id::unique(("steam-item-part", id)), part));
}

// ---------- a Workshop item ----------

fn item_page(hv: &mut HubView, ui: &mut Ui, t: &Theme, io: &mut Io, it: &Item) {
    let e = &it.entry;
    ui.add_space(3.0);
    let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 69.0), Sense::hover());
    rating(ui, pos2(head.right() - 19.0, head.top()), it);
    s::galley(ui.painter(), head.min + vec2(0.0, 17.0), Align::Min, web::cut(ui.painter(), &e.title, w::font(30.0), Color32::WHITE, head.width() - 180.0), Color32::WHITE);
    let part = part_of(ui, e.id);
    let mut entries = vec![(Part::Description, t!("Description"), None), (Part::Comments, t!("Comments"), Some(e.comments))];
    if it.change_total > 0 {
        entries.push((Part::Changes, t!("Change Notes"), None));
    }
    if let Some(part) = part_tabs(ui, part, &entries) {
        set_part(ui, e.id, part);
    }
    ui.add_space(7.0);
    match part {
        Part::Description => {
            showcase(hv, ui, t, io, it);
            ui.add_space(30.0);
            parts::columns(
                ui,
                &mut (&mut *hv, &mut *io),
                |ui, (hv, io)| {
                    subscribe_box(ui, io, it);
                    ui.add_space(28.0);
                    description(hv, ui, t, io, t!("Description"), &it.description);
                },
                |ui, (_, io)| {
                    required(ui, io, it);
                    maker(ui, io, it);
                    numbers(ui, it);
                },
            );
            ui.add_space(20.0);
            comments(hv, ui, t, io, e);
        }
        Part::Comments => comments(hv, ui, t, io, e),
        Part::Changes => changes(ui, t, it),
    }
}

/// The large picture with the strip under it, and what the item is at the right.
fn showcase(hv: &mut HubView, ui: &mut Ui, t: &Theme, io: &mut Io, it: &Item) {
    let e = &it.entry;
    let strip = it.previews.len() > 2;
    // Five small pictures fit; more of them have a bar to slide them.
    let under = match it.previews.len() {
        ..=2 => 8.0,
        3..=6 => 81.0,
        _ => 100.0,
    };
    let (all, _) = ui.allocate_exact_size(vec2(ui.available_width(), 373.0 + under + 46.0 + awards_height(e)), Sense::hover());
    let blue = hex(0x4080b7);
    w::gradient_rounded(ui.painter(), all, blue.gamma_multiply(0.4), blue.gamma_multiply(0.2), false, CornerRadius { nw: 0, ne: 0, sw: 3, se: 3 });
    let big = Rect::from_min_size(all.min + vec2(15.0, 15.0), vec2(636.0, 358.0));
    // The first preview is the small picture at the right, unless it is the only one.
    let pictures = if it.previews.len() > 1 { &it.previews[1..] } else { &it.previews[..] };
    let at = hv.media.get(&e.id).copied().unwrap_or(0).min(pictures.len().saturating_sub(1));
    preview(hv, ui, t, big, pictures.get(at));
    if strip {
        let line = Rect::from_min_size(pos2(big.left(), big.bottom() + 8.0), vec2(big.width(), 78.0));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(line));
        s::library_scroll_bar(&mut child);
        egui::ScrollArea::horizontal().id_salt(("steam-item-strip", e.id)).show(&mut child, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 3.0;
                for (i, picture) in pictures.iter().enumerate() {
                    let (rect, resp) = ui.allocate_exact_size(vec2(116.0, 65.0), Sense::click());
                    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, i == at, t!("Picture {n}", n = i + 1)));
                    ui.painter().rect_filled(rect, CornerRadius::ZERO, Color32::BLACK);
                    let small = picture.youtube.as_deref().and_then(crate::links::valid_youtube_id).map(|y| format!("https://img.youtube.com/vi/{y}/default.jpg")).or_else(|| picture.url.clone());
                    if let Some(url) = small {
                        w::paint_cover(ui, rect, &url, CornerRadius::ZERO);
                    }
                    if picture.youtube.is_some() {
                        s::play_glyph(ui.painter(), Rect::from_center_size(rect.center(), egui::Vec2::splat(20.0)), Color32::WHITE);
                    }
                    if i == at {
                        parts::frame(ui.painter(), rect, HEAD, 0);
                        parts::frame(ui.painter(), rect.shrink(1.0), HEAD, 0);
                    } else if resp.hovered() {
                        parts::frame(ui.painter(), rect, web::GREY, 0);
                    }
                    if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        hv.media.insert(e.id, i);
                    }
                }
            });
        });
    }
    let row = Rect::from_min_size(pos2(big.left(), all.bottom() - 46.0), vec2(big.width(), 30.0));
    awards(ui, row.min - vec2(0.0, 35.0), row.width(), e);
    actions(&mut ui.new_child(egui::UiBuilder::new().max_rect(row)), io, it);

    // At the right.
    let x = big.right() + 16.0;
    let mut side = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_max(pos2(x, big.top()), pos2(all.right() - 15.0, all.bottom()))));
    side.spacing_mut().item_spacing = egui::Vec2::ZERO;
    // As high as the picture is, once it is there.
    let wide = side.available_width();
    let ratio = e.preview.as_ref().and_then(|u| w::first_texture(&side, &[u], egui::Vec2::splat(wide)).1).map_or(1.0, |tex| (tex.size.y / tex.size.x).clamp(0.3, 1.1));
    let (small, _) = side.allocate_exact_size(vec2(wide, (wide * ratio).round()), Sense::hover());
    if let Some(url) = &e.preview {
        w::paint_cover(&side, small, url, CornerRadius::ZERO);
    }
    side.add_space(12.0);
    if !e.tags.is_empty() {
        labelled(&mut side, &format!("{} ", t!("Tags:")), &e.tags.join(", "));
        side.add_space(8.0);
    }
    let (rule, _) = side.allocate_exact_size(vec2(side.available_width(), 6.0), Sense::hover());
    parts::dotted(side.painter(), rule.x_range().into(), rule.top() + 0.5, hex(0x56707f));
    facts(&mut side, it, 92.0);
    if it.change_total > 0 {
        let (line, _) = side.allocate_exact_size(vec2(side.available_width(), 24.0), Sense::hover());
        let end = s::line(side.painter(), line.left_center(), Align::Min, &t!("{n} Change Notes", n = it.change_total), w::font(13.0), hex(0x2f89bc)).right();
        if web::link_at(&side, "see-changes", pos2(end + 4.0, line.center().y), &format!("( {} )", t!("view|changes")), w::font(13.0), Color32::WHITE).clicked() {
            set_part(&side, e.id, Part::Changes);
        }
    }
}

/// A picture or a video in black, with a click that enlarges or plays it.
fn preview(hv: &mut HubView, ui: &mut Ui, t: &Theme, rect: Rect, picture: Option<&hub::Preview>) {
    ui.painter().rect_filled(rect, CornerRadius::ZERO, Color32::BLACK);
    let Some(picture) = picture else { return };
    let resp = web::spot(ui, "enlarge", rect, t!("Enlarge"));
    if let Some(video) = picture.youtube.as_deref().and_then(crate::links::valid_youtube_id) {
        w::paint_contain(ui, rect, &format!("https://img.youtube.com/vi/{video}/hqdefault.jpg"), Align2::CENTER_CENTER);
        let button = Rect::from_center_size(rect.center(), vec2(76.0, 52.0));
        ui.painter().rect_filled(button, CornerRadius::same(12), w::mix(hex(0x171a21), hex(0xc4302b), web::over(ui, &resp)));
        s::play_glyph(ui.painter(), Rect::from_center_size(button.center(), egui::Vec2::splat(24.0)), Color32::WHITE);
        if resp.on_hover_text(t!("Watch on YouTube")).clicked() {
            crate::links::open_youtube(video);
        }
    } else if let Some(url) = &picture.url {
        if !w::paint_contain(ui, rect, url, Align2::CENTER_CENTER) {
            w::skeleton(ui, t, rect, CornerRadius::ZERO);
        }
        if resp.clicked() && crate::links::validate_http_url(url).is_some() {
            hv.lightbox = Some(url.clone());
        }
    }
}

/// A grey-blue label with its words, which wrap.
fn labelled(ui: &mut Ui, label: &str, words: &str) {
    let format = |color| egui::TextFormat { line_height: Some(18.0), ..egui::TextFormat::simple(w::font(13.0), color) };
    let mut job = egui::text::LayoutJob::single_section(label.to_owned(), format(hex(0x5c8699)));
    job.append(words, 0.0, format(hex(0xebebeb)));
    job.wrap.max_width = ui.available_width();
    let galley = ui.painter().layout_job(job);
    let (rect, _) = ui.allocate_exact_size(galley.size(), Sense::hover());
    ui.painter().galley(rect.min, galley, Color32::WHITE);
}

/// Size and days, as label and value, 23 apart.
fn facts(ui: &mut Ui, it: &Item, wide: f32) {
    let e = &it.entry;
    let mut rows = Vec::new();
    if e.size > 0 {
        rows.push((t!("File Size"), parts::megabytes(e.size)));
    }
    rows.push((t!("Posted|file"), parts::exact(e.created)));
    if e.updated > e.created + 60 {
        rows.push((t!("Updated|file"), parts::exact(e.updated)));
    }
    for (label, value) in rows {
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 23.0), Sense::hover());
        let end = s::line(ui.painter(), pos2(row.left(), row.top() + 13.0), Align::Min, label, w::font(13.0), web::GREY).right();
        s::line(ui.painter(), pos2((row.left() + wide + 13.0).max(end + 10.0), row.top() + 13.0), Align::Min, &value, w::font(13.0), web::GREY);
    }
}

/// The items of a game's Workshop on this computer, with their size. Read once
/// for a page: a game can have thousands.
fn installed(io: &Io, app: AppId) -> HashMap<u64, u64> {
    io.local.games.iter().find(|g| g.app_id == app).map(|g| local::manage::workshop_items(g).into_iter().map(|i| (i.id, i.size)).collect()).unwrap_or_default()
}

/// Whether the account subscribes to an item. Until Steam has said so, what is
/// on this computer (`here`) counts.
fn is_subscribed(io: &Io, here: &HashMap<u64, u64>, id: u64, listed: bool) -> bool {
    subscribed(io.state, id).unwrap_or(listed || here.contains_key(&id))
}

fn toggle_subscription(io: &mut Io, e: &FileEntry, on: bool) {
    if !on {
        return io.send(Command::WorkshopSubscribe { app_id: e.app_id, file_id: e.id });
    }
    // Deletes its files too.
    io.send(Command::WorkshopChange { app_id: e.app_id, change: Change::Leave(vec![e.id]) });
}

/// The box with the green button, 92 high.
fn subscribe_box(ui: &mut Ui, io: &mut Io, it: &Item) {
    let e = &it.entry;
    if let Some(ask) = want_marks(io.state, e.app_id, std::iter::once(e.id).chain(it.required.iter().map(|i| i.id))) {
        io.send(ask);
    }
    let on = is_subscribed(io, &installed(io, e.app_id), e.id, it.subscribed);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 92.0), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::ZERO, hex(0x151515).gamma_multiply(0.36));
    parts::frame(ui.painter(), rect, hex(0x35465e), 0);
    let words = if on { t!("Subscribed") } else { t!("Subscribe to download") };
    s::line(ui.painter(), rect.min + vec2(17.0, 34.0), Align::Min, words, w::font(13.0), hex(0x5c8699));
    let button = Rect::from_min_size(pos2(rect.right() - 28.0 - 160.0, rect.top() + 17.0), vec2(160.0, 36.0));
    s::galley(ui.painter(), rect.min + vec2(17.0, 61.0), Align::Min, web::cut(ui.painter(), &e.title, w::font_bold(20.0), Color32::WHITE, button.left() - rect.left() - 34.0), Color32::WHITE);
    let resp = web::spot(ui, "subscribe", button, if on { t!("Unsubscribe") } else { t!("Subscribe") });
    let k = web::over(ui, &resp);
    let label = match (on, resp.hovered()) {
        (false, _) => t!("Subscribe"),
        (true, true) => t!("Unsubscribe"),
        (true, false) => t!("Subscribed"),
    };
    ui.painter().rect_filled(button, CornerRadius::same(4), hex(0x172030));
    let (top, end, ink) = if on { (hex(0x3b4b1a), hex(0x2a3812), hex(0xa4c25a)) } else { (hex(0x799905), hex(0x536904), hex(0xd2e885)) };
    let lit = hex(0xb6d908);
    w::gradient_rounded(ui.painter(), button.shrink(2.0), w::mix(top, lit, k), w::mix(end, hex(0x80a006), k), false, CornerRadius::same(3));
    let sign = Rect::from_center_size(button.left_center() + vec2(19.0, 0.0), egui::Vec2::splat(14.0));
    if on {
        web::tick(ui.painter(), sign.shrink(1.0), 2.5, ink);
    } else {
        plus(ui.painter(), sign, w::mix(Color32::WHITE, Color32::WHITE, k));
    }
    let ink = w::mix(ink, Color32::WHITE, k);
    s::galley(ui.painter(), button.left_center() + vec2(38.0, 0.0), Align::Min, web::cut(ui.painter(), label, w::font(15.0), ink, 118.0), ink);
    if resp.on_hover_text(if on { t!("Remove it from this game and delete its files") } else { t!("Steam downloads it with the game") }).clicked() {
        toggle_subscription(io, e, on);
    }
}

fn plus(p: &egui::Painter, rect: Rect, color: Color32) {
    let line = Stroke::new(3.0, color);
    p.hline(rect.x_range().shrink(1.0), rect.center().y, line);
    p.vline(rect.center().x, rect.y_range().shrink(1.0), line);
}

/// A part of the page with its small title under a rule.
fn part_title(ui: &mut Ui, title: &str, count: Option<usize>) {
    let top = ui.cursor().top() + 7.0;
    parts::part_light(ui, top);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 45.0), Sense::hover());
    let end = s::line(ui.painter(), rect.min + vec2(0.0, 21.0), Align::Min, &title.to_uppercase(), w::font(11.0), hex(0x61696d)).right();
    if let Some(n) = count {
        s::line(ui.painter(), pos2(end + 5.0, rect.top() + 21.0), Align::Min, &format!("({n})"), w::font(11.0), hex(0x939393));
    }
}

fn description(hv: &mut HubView, ui: &mut Ui, t: &Theme, io: &mut Io, title: &str, text: &str) {
    if text.trim().is_empty() {
        return;
    }
    part_title(ui, title, None);
    rich_text(hv, ui, t, io, text, BODY, 14.0);
    ui.add_space(24.0);
}

fn rich_text(hv: &mut HubView, ui: &mut Ui, t: &Theme, io: &mut Io, text: &str, color: Color32, size: f32) {
    let rest = Theme { text: color, accent: hex(0xebebeb), ..t.clone() };
    if let Some(click) = rich::show(ui, &rest, &rich::parse(&tidy(text)), size) {
        hv.follow(io, click);
    }
}

/// Without the line breaks that Steam leaves out: after a title, and at the
/// ends of a list.
fn tidy(text: &str) -> String {
    let text = text.replace("\r\n", "\n");
    let mut out = String::with_capacity(text.len());
    for piece in text.split_inclusive(']') {
        // The breaks that followed the tag before stand at the start of this piece.
        let kept = match &out {
            o if ["[/h1]", "[/h2]", "[/h3]", "[list]", "[olist]"].iter().any(|tag| o.ends_with(tag)) => piece.trim_start_matches('\n'),
            o if ["[/list]", "[/olist]"].iter().any(|tag| o.ends_with(tag)) && piece.starts_with('\n') => &piece[piece.len() - piece.trim_start_matches('\n').len() - 1..],
            _ => piece,
        };
        out.push_str(kept);
    }
    out
}

/// The title of a panel here, a little lower than in the lists.
fn heading(ui: &mut Ui, title: &str) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 21.0), Sense::hover());
    let text = web::cut(ui.painter(), &title.to_uppercase(), w::font(11.0), web::GREY, rect.width());
    s::galley(ui.painter(), rect.min + vec2(0.0, 13.0), Align::Min, text, web::GREY);
}

/// The items that this one needs.
fn required(ui: &mut Ui, io: &mut Io, it: &Item) {
    if it.required.is_empty() {
        return;
    }
    parts::panel(ui, Margin { left: 11, right: 10, top: 10, bottom: 10 }, |ui| {
        heading(ui, t!("Required items"));
        ui.add_space(2.0);
        web::paragraph(ui, t!("This item requires all of the following other items"), w::font(12.0), 17.0, parts::FAINT, 0);
        ui.add_space(6.0);
        let here = installed(io, it.entry.app_id);
        for (i, need) in it.required.iter().enumerate() {
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
            let resp = web::spot(ui, ("needs", i), rect, &need.title);
            let k = web::over(ui, &resp);
            ui.painter().rect_filled(rect, CornerRadius::ZERO, w::mix(BOX, hex(0x35526b), k));
            let on = is_subscribed(io, &here, need.id, false);
            let color = w::mix(hex(0xebebeb), web::LINK, k);
            s::galley(ui.painter(), rect.left_center() + vec2(7.0, 0.0), Align::Min, web::cut(ui.painter(), &need.title, w::font(14.0), color, rect.width() - if on { 34.0 } else { 14.0 }), color);
            if on {
                web::tick(ui.painter(), Rect::from_center_size(rect.right_center() - vec2(14.0, 0.0), egui::Vec2::splat(9.0)), 2.0, STARS);
            }
            if resp.clicked() {
                io.go(View::Item(need.id));
            }
            ui.add_space(1.0);
        }
    });
}

/// Somebody in a blue box: picture, name, what they do. 44 high.
fn person_box(ui: &mut Ui, io: &mut Io, id: SteamId) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::hover());
    let resp = web::spot(ui, ("person", id), rect, &person(io, id));
    ui.painter().rect_filled(rect, CornerRadius::ZERO, w::mix(BOX, hex(0x35526b), web::over(ui, &resp)));
    let p = io.state.persona(id);
    let online = !matches!(p.state, model::PersonaState::Offline | model::PersonaState::Invisible);
    parts::portrait(ui, rect.min + vec2(4.0, 4.0), &art::avatar(p.avatar_hash.as_deref()), online, p.in_game());
    let color = if p.in_game() { hex(0x90ba3c) } else if online { hex(0x57cbde) } else { hex(0x898989) };
    let state = if p.in_game() { t!("In-Game") } else if online { t!("Online") } else { t!("Offline") };
    s::galley(ui.painter(), rect.min + vec2(47.0, 10.5), Align::Min, web::cut(ui.painter(), &person(io, id), w::font(11.0), color, rect.width() - 54.0), color);
    s::line(ui.painter(), rect.min + vec2(47.0, 23.0), Align::Min, state, w::font(11.0), color);
    if resp.clicked() && id != 0 {
        io.go(View::Page("profile".into(), Some(id.to_string())));
    }
}

fn maker(ui: &mut Ui, io: &mut Io, it: &Item) {
    parts::panel(ui, Margin { left: 11, right: 10, top: 10, bottom: 22 }, |ui| {
        heading(ui, t!("Created by"));
        ui.add_space(2.0);
        person_box(ui, io, it.entry.creator);
    });
}

/// How many have seen, subscribed to and marked it: numbers in blue.
fn numbers(ui: &mut Ui, it: &Item) {
    let e = &it.entry;
    let mut rows = vec![(e.views, t!("Unique Visitors")), (e.favorited, t!("Current Favorites"))];
    if it.file_type == 0 {
        rows.insert(1, (e.subscriptions, t!("Current Subscribers")));
    }
    parts::panel(ui, Margin { left: 13, right: 10, top: 12, bottom: 12 }, |ui| {
        let wide = rows.iter().map(|r| ui.painter().layout_no_wrap(parts::count(r.0), w::font(14.0), HEAD).size().x).fold(60.0, f32::max);
        for (n, label) in &rows {
            let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
            s::line(ui.painter(), pos2(row.left() + wide, row.center().y), Align::Max, &parts::count(*n), w::font(14.0), hex(0x6088bb));
            s::line(ui.painter(), pos2(row.left() + wide + 13.0, row.center().y), Align::Min, label, w::font(14.0), hex(0x939393));
        }
    });
}

fn changes(ui: &mut Ui, t: &Theme, it: &Item) {
    let rest = Theme { text: BODY, ..t.clone() };
    for note in &it.change_notes {
        part_title(ui, &t!("Update: {date}", date = parts::exact(note.time)), None);
        if note.text.trim().is_empty() {
            web::paragraph(ui, t!("The author did not say what has changed."), w::font(14.0), 20.0, web::GREY, 0);
        } else {
            rich::show(ui, &rest, &rich::parse(&note.text), 14.0);
        }
        ui.add_space(20.0);
    }
    if it.change_total as usize > it.change_notes.len() && web::button(ui, t!("View all change notes"), Look::Tint).on_hover_text(crate::links::where_it_opens()).clicked() {
        crate::links::open_http(&format!("https://steamcommunity.com/sharedfiles/filedetails/changelog/{}", it.entry.id));
    }
}

// ---------- a collection ----------

fn collection_page(hv: &mut HubView, ui: &mut Ui, t: &Theme, io: &mut Io, it: &Item) {
    let e = &it.entry;
    ui.add_space(27.0);
    let part = part_of(ui, e.id);
    if let Some(part) = part_tabs(ui, part, &[(Part::Description, t!("Description"), None), (Part::Comments, t!("Comments"), Some(e.comments))]) {
        set_part(ui, e.id, part);
    }
    ui.add_space(7.0);
    if part != Part::Description {
        return comments(hv, ui, t, io, e);
    }
    let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 75.0), Sense::hover());
    ui.painter().rect_filled(head, CornerRadius::ZERO, hex(0x1b1b1b).gamma_multiply(0.8));
    s::galley(ui.painter(), head.min + vec2(16.0, 35.0), Align::Min, web::cut(ui.painter(), &e.title, w::font(30.0), Color32::WHITE, head.width() - 190.0), Color32::WHITE);
    rating(ui, pos2(head.right() - 20.0, head.top() + 18.0), it);
    let high = if e.awards.is_empty() { 46.0 } else { 78.0 };
    let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), high), Sense::hover());
    ui.painter().rect_filled(bar, CornerRadius::ZERO, hex(0x2a3c53).gamma_multiply(0.8));
    awards(ui, bar.min + vec2(6.0, 7.0), bar.width() - 12.0, e);
    let row = if e.awards.is_empty() { bar.shrink2(vec2(8.0, 8.0)) } else { bar.shrink2(vec2(8.0, 0.0)).with_min_y(bar.bottom() - 36.0) };
    actions(&mut ui.new_child(egui::UiBuilder::new().max_rect(row)), io, it);
    ui.add_space(41.0);
    let here = installed(io, e.app_id);
    if let Some(ask) = want_marks(io.state, e.app_id, it.required.iter().map(|i| i.id)) {
        io.send(ask);
    }
    parts::columns(
        ui,
        &mut (&mut *hv, &mut *io),
        |ui, (hv, io)| {
            description(hv, ui, t, io, t!("Description"), &it.description);
            part_title(ui, t!("Items|collection"), Some(it.required.len()));
            ui.add_space(5.0);
            subscribe_all(ui, io, &here, it);
            for (i, item) in it.required.iter().enumerate() {
                ui.add_space(2.0);
                collected(ui, io, &here, i, item);
            }
        },
        |ui, (_, io)| {
            parts::panel(ui, Margin { left: 11, right: 10, top: 10, bottom: 14 }, |ui| {
                heading(ui, &t!("A collection of {n} items created by", n = it.required.len()));
                ui.add_space(8.0);
                person_box(ui, io, e.creator);
            });
            parts::panel(ui, Margin { left: 11, right: 10, top: 10, bottom: 10 }, |ui| {
                for (n, label) in [(e.views, t!("Unique Visitors")), (e.favorited, t!("Current Favorites"))] {
                    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 23.0), Sense::hover());
                    s::line(ui.painter(), pos2(row.left(), row.top() + 13.0), Align::Min, &parts::count(n), w::font(13.0), web::GREY);
                    s::line(ui.painter(), pos2(row.left() + 48.0, row.top() + 13.0), Align::Min, label, w::font(13.0), web::GREY);
                }
                if !e.tags.is_empty() {
                    ui.add_space(14.0);
                    labelled(ui, &format!("{} ", t!("Tags:")), &e.tags.join(", "));
                }
                ui.add_space(12.0);
                parts::panel_line(ui, 10.0);
                ui.add_space(8.0);
                facts(ui, &Item { entry: FileEntry { size: 0, ..e.clone() }, ..Default::default() }, 74.0);
            });
        },
    );
    ui.add_space(20.0);
}

/// The box with the two buttons for all items of a collection, 50 high.
fn subscribe_all(ui: &mut Ui, io: &mut Io, here: &HashMap<u64, u64>, it: &Item) {
    if it.required.is_empty() {
        return;
    }
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 50.0), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::ZERO, Color32::from_black_alpha(51));
    let mut x = rect.left() + 10.0;
    let mut button = |label: &str, add: bool| {
        let text = ui.painter().layout_no_wrap(label.to_owned(), w::font(14.0), Color32::PLACEHOLDER);
        let rect = Rect::from_min_size(pos2(x, rect.top() + 10.0), vec2(text.size().x + 40.0, 30.0));
        x = rect.right() + 5.0;
        let resp = web::spot(ui, ("all-items", add), rect, label);
        let k = web::over(ui, &resp);
        ui.painter().rect_filled(rect, CornerRadius::same(3), w::mix(Color32::from_black_alpha(102), hex(0x97c0e3), k));
        let ink = w::mix(hex(0x939393), hex(0x3c3d3e), k);
        let sign = Rect::from_center_size(rect.left_center() + vec2(16.0, 0.0), egui::Vec2::splat(12.0));
        if add {
            plus(ui.painter(), sign, w::mix(hex(0x8bb92b), ink, k));
        } else {
            let (c, line) = (sign.center(), Stroke::new(2.0, ink));
            ui.painter().line_segment([c - vec2(4.5, 4.5), c + vec2(4.5, 4.5)], line);
            ui.painter().line_segment([c + vec2(-4.5, 4.5), c + vec2(4.5, -4.5)], line);
        }
        s::galley(ui.painter(), rect.left_center() + vec2(28.0, 0.0), Align::Min, text, ink);
        resp.clicked()
    };
    // Steam asks whether to add to the subscriptions or to put these in their place.
    let id = Id::unique(("steam-subscribe-all", it.entry.id));
    if button(t!("Subscribe to all"), true) {
        ui.data_mut(|d| d.insert_temp(id, Question::How));
    }
    let app_id = it.entry.app_id;
    let of = |io: &Io, on: bool| -> Vec<u64> { it.required.iter().filter(|i| is_subscribed(io, here, i.id, false) == on).map(|i| i.id).collect() };
    if button(t!("Unsubscribe from all"), false) && !of(io, true).is_empty() {
        ui.data_mut(|d| d.insert_temp(id, Question::Leave));
    }
    let Some(question) = ui.data(|d| d.get_temp::<Question>(id)) else { return };
    // How many items it is about, and how large they are.
    let sizes: Vec<u64> = match question {
        Question::How => it.required.iter().filter(|i| !is_subscribed(io, here, i.id, false)).map(|i| i.size).collect(),
        Question::Sure => here.iter().filter(|h| !it.required.iter().any(|i| i.id == *h.0)).map(|h| *h.1).collect(),
        Question::Leave => it.required.iter().filter(|i| is_subscribed(io, here, i.id, false)).map(|i| here.get(&i.id).copied().unwrap_or(i.size)).collect(),
    };
    let next = question.ask(ui, id, sizes.len(), sizes.iter().sum());
    if let Some(next) = next {
        ui.data_mut(|d| match next {
            Next::Ask(question) => drop(d.insert_temp(id, question)),
            Next::Close | Next::Add | Next::Replace | Next::Leave => drop(d.remove::<Question>(id)),
        });
        let whole = |only| Change::Collection { id: it.entry.id, count: it.required.len(), only };
        let change = match next {
            Next::Add if !of(io, false).is_empty() => whole(false),
            Next::Replace => whole(true),
            Next::Leave => Change::Leave(of(io, true)),
            _ => return,
        };
        io.send(Command::WorkshopChange { app_id, change });
    }
}

/// The question before a whole collection is subscribed to, the second one
/// before it takes the place of every other subscription, and the one before
/// the account leaves all of its items.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Question {
    How,
    Sure,
    Leave,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Next {
    Ask(Question),
    Close,
    Add,
    Replace,
    Leave,
}

impl Question {
    /// `n` items with `bytes` in all.
    fn ask(self, ui: &Ui, id: Id, n: usize, bytes: u64) -> Option<Next> {
        let size = ui::bytes_short(bytes, 2);
        let (title, amount, text, buttons, answers): (_, _, _, &[_], [Next; 2]) = match self {
            Question::How => (
                t!("Subscribe to all"),
                t!("Items to add: {n}. Size: {size}.", n = n, size = size),
                t!("Do you want to add the items of this collection to your subscriptions, or should your subscriptions contain only the items of this collection?"),
                &[(t!("Add Only"), s::Look::Blue, true), (t!("Overwrite My Subscriptions"), s::Look::Grey, true), (t!("Cancel"), s::Look::Grey, true)],
                [Next::Add, Next::Ask(Question::Sure)],
            ),
            Question::Sure => (
                t!("Overwrite My Subscriptions"),
                t!("Items on this computer that go: {n}. Size: {size}.", n = n, size = size),
                t!("Are you sure that you want to overwrite your subscriptions? All your subscriptions of this game are removed, with their files on this computer, and the items of this collection take their place."),
                &[(t!("Yes, Overwrite My Subscriptions"), s::Look::Red, true), (t!("Cancel"), s::Look::Grey, true)],
                [Next::Replace, Next::Close],
            ),
            Question::Leave => {
                let modal = w::modal(ui.ctx(), id.with("question")).show(ui.ctx(), |ui| parts::leave_question(ui, n, bytes));
                return match modal.inner {
                    Some(0) => Some(Next::Leave),
                    None if !modal.should_close() => None,
                    _ => Some(Next::Close),
                };
            }
        };
        let modal = w::modal(ui.ctx(), id.with("question")).show(ui.ctx(), |ui| {
            ui.set_width(s::dialog_width(ui.ctx(), 560.0));
            s::dialog_title(ui, title, self == Question::Sure);
            s::dialog_text(ui, &amount);
            s::dialog_text(ui, text);
            s::dialog_buttons(ui, buttons)
        });
        match modal.inner {
            Some(i) => Some(answers.get(i).copied().unwrap_or(Next::Close)),
            None => modal.should_close().then_some(Next::Close),
        }
    }
}

/// An item of a collection, 105 high, with its own button.
fn collected(ui: &mut Ui, io: &mut Io, here: &HashMap<u64, u64>, i: usize, e: &FileEntry) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 105.0), Sense::hover());
    let resp = web::spot(ui, ("collected", i), rect.with_max_x(rect.right() - 60.0), &e.title);
    if !ui.is_rect_visible(rect) {
        return;
    }
    let k = web::over(ui, &resp);
    ui.painter().rect_filled(rect, CornerRadius::ZERO, w::mix(hex(0x263a50), hex(0x35526b), k));
    let picture = Rect::from_min_size(rect.min, egui::Vec2::splat(100.0));
    ui.painter().rect_filled(picture, CornerRadius::ZERO, Color32::BLACK);
    if let Some(url) = &e.preview {
        w::paint_contain(ui, picture, url, Align2::CENTER_CENTER);
    }
    let p = ui.painter().clone();
    let (x, room) = (rect.left() + 110.0, rect.width() - 110.0 - 62.0);
    let grey = hex(0x969696);
    s::galley(&p, pos2(x, rect.top() + 23.0), Align::Min, web::cut(&p, &e.title, w::font(16.0), Color32::WHITE, room), Color32::WHITE);
    let by = t!("Created by {name}", name = person(io, e.creator));
    s::galley(&p, pos2(x, rect.top() + 41.5), Align::Min, web::cut(&p, &by, w::font(12.0), grey, room), grey);
    parts::stars(ui, pos2(x, rect.top() + 53.0), e.stars(), 13.0, 16.5, STARS);
    s::galley(&p, pos2(x, rect.top() + 88.0), Align::Min, web::cut(&p, &e.description.replace('\n', " "), w::font(14.0), grey, room), grey);
    if resp.clicked() {
        io.go(View::Item(e.id));
    }
    let on = is_subscribed(io, here, e.id, false);
    let button = Rect::from_min_size(pos2(rect.right() - 47.0, rect.top() + 37.5), vec2(32.0, 30.0));
    let resp = web::spot(ui, ("take", i), button, if on { t!("Unsubscribe") } else { t!("Subscribe") });
    let k = web::over(ui, &resp);
    let (top, end) = if on { (hex(0x3b4b1a), hex(0x2a3812)) } else { (hex(0x7fae33), hex(0x588a1b)) };
    w::gradient_rounded(&p, button, w::mix(top, hex(0xb6d908), 0.5 * k), w::mix(end, hex(0x80a006), 0.5 * k), false, CornerRadius::same(3));
    let sign = Rect::from_center_size(button.center(), egui::Vec2::splat(14.0));
    if on { web::tick(&p, sign.shrink(1.0), 2.5, hex(0xa4c25a)) } else { plus(&p, sign, Color32::WHITE) }
    if resp.on_hover_text(if on { t!("Unsubscribe") } else { t!("Subscribe") }).clicked() {
        toggle_subscription(io, e, on);
    }
}

// ---------- a screenshot, artwork or video ----------

fn picture_page(hv: &mut HubView, ui: &mut Ui, t: &Theme, io: &mut Io, it: &Item) {
    let e = &it.entry;
    ui.add_space(13.0);
    let picture = hub::Preview { url: e.image.clone().or_else(|| e.preview.clone()), youtube: e.youtube.clone() };
    let wide = ui.available_width();
    // As high as the picture is, once it is there.
    let ratio = picture.url.as_ref().filter(|_| picture.youtube.is_none()).and_then(|u| w::first_texture(ui, &[u], vec2(wide, wide * 0.5625)).1).map_or(0.5625, |tex| (tex.size.y / tex.size.x).clamp(0.2, 1.4));
    let (all, _) = ui.allocate_exact_size(vec2(wide, (wide * ratio).round() + 77.0), Sense::hover());
    ui.painter().rect_filled(all, CornerRadius::ZERO, Color32::from_black_alpha(77));
    preview(hv, ui, t, all.with_max_y(all.bottom() - 77.0).shrink2(vec2(1.0, 0.0)), Some(&picture));
    let y = all.bottom() - 62.5;
    glyphs::paint(ui, Rect::from_center_size(pos2(all.left() + 16.0, y), egui::Vec2::splat(15.0)), glyphs::THUMB, hex(0x7cc5fb));
    let end = s::line(ui.painter(), pos2(all.left() + 30.0, y), Align::Min, &parts::count(e.votes_up.into()), w::font(14.0), hex(0x7cc5fb)).right();
    awards(ui, pos2(end + 10.0, y - 15.0), 590.0 - (end - all.left()), e);
    let row = Rect::from_min_size(pos2(all.left() + 7.0, all.bottom() - 36.0), vec2(620.0, 30.0));
    actions(&mut ui.new_child(egui::UiBuilder::new().max_rect(row)), io, it);
    let logo = Rect::from_min_size(pos2(all.right() - 301.0, all.bottom() - 71.0), vec2(107.0, 40.0));
    let game = web::spot(ui, "of-game", Rect::from_min_max(logo.min, pos2(all.right() - 8.0, logo.bottom())), &it.app_name);
    w::paint_cover(ui, logo, &art::header(e.app_id), CornerRadius::ZERO);
    let k = web::over(ui, &game);
    s::galley(ui.painter(), logo.right_top() + vec2(10.0, 15.0), Align::Min, web::cut(ui.painter(), &it.app_name, w::font(13.0), Color32::WHITE, 180.0), Color32::WHITE);
    let more = match tab_of(it.file_type) {
        HubTab::Artwork => t!("View all artwork"),
        HubTab::Videos => t!("View all videos"),
        _ => t!("View all screenshots"),
    };
    let color = w::mix(web::GREY, Color32::WHITE, k);
    s::galley(ui.painter(), logo.right_top() + vec2(10.0, 32.0), Align::Min, web::cut(ui.painter(), more, w::font(10.5), color, 184.0), color);
    if game.clicked() {
        io.go(View::Hub { app: e.app_id, tab: tab_of(it.file_type) });
    }
    ui.add_space(21.0);
    parts::columns(
        ui,
        &mut (&mut *hv, &mut *io),
        |ui, (hv, io)| {
            let words = if e.title.trim().is_empty() { it.description.trim() } else { e.title.trim() };
            if !words.is_empty() {
                web::paragraph(ui, t!("Caption"), w::font(14.0), 20.0, hex(0x969696), 1);
                ui.add_space(3.0);
                let color = hex(0x7cc5fb);
                let format = egui::TextFormat { italics: true, line_height: Some(23.0), ..egui::TextFormat::simple(s::font_light(18.0), color) };
                let mut job = egui::text::LayoutJob::single_section(format!("\"{words}\""), format);
                job.wrap.max_width = ui.available_width();
                let galley = ui.painter().layout_job(job);
                let (rect, _) = ui.allocate_exact_size(galley.size(), Sense::hover());
                ui.painter().galley(rect.min, galley, color);
                ui.add_space(20.0);
            }
            comments(hv, ui, t, io, e);
        },
        |ui, (_, io)| {
            parts::panel(ui, Margin { left: 11, right: 10, top: 10, bottom: 20 }, |ui| {
                heading(ui, t!("Created by"));
                ui.add_space(2.0);
                person_box(ui, io, e.creator);
                ui.add_space(14.0);
                facts(ui, it, 92.0);
            });
            numbers(ui, it);
        },
    );
}

// ---------- a guide ----------

fn guide_page(hv: &mut HubView, ui: &mut Ui, t: &Theme, io: &mut Io, it: &Item) {
    let e = &it.entry;
    let id = e.id;
    let lang = io.lang();
    let have = io.state.hub.guides.contains_key(&id);
    hv.ask(io, format!("guide{id}"), have, || Request::Guide { file_id: id, language: lang.clone() });
    let state = io.state;
    let guide = state.hub.guides.get(&id);
    ui.add_space(11.0);
    // The head: picture, title, author, stars and what it is about.
    let under = ui.painter().add(egui::Shape::Noop);
    let from = ui.cursor().min;
    let wide = ui.available_width();
    rating(ui, from + vec2(wide - 16.0, 24.0), it);
    let picture = Rect::from_min_size(from + vec2(16.0, 18.0), egui::Vec2::splat(76.0));
    ui.painter().rect_filled(picture, CornerRadius::ZERO, hex(0x1a1a1a));
    if let Some(url) = &e.preview {
        w::paint_contain(ui, picture.shrink(1.0), url, Align2::CENTER_CENTER);
    }
    let x = picture.right() + 9.0;
    s::galley(ui.painter(), pos2(x, from.y + 35.0), Align::Min, web::cut(ui.painter(), &e.title, w::font(30.0), Color32::WHITE, wide - 290.0), Color32::WHITE);
    let authors = guide.and_then(|g| g.as_ref().ok()).map(|g| g.authors.clone()).filter(|a| !a.is_empty()).unwrap_or_else(|| person(io, e.creator));
    s::line(ui.painter(), pos2(x, from.y + 62.0), Align::Min, &t!("By {name}|web", name = authors), w::font(14.0), hex(0x61696d));
    parts::dotted(ui.painter(), x..=from.x + wide - 16.0, from.y + 83.5, hex(0x61696d));
    ui.add_space(105.0);
    let overview = guide.and_then(|g| g.as_ref().ok()).map(|g| g.overview.as_str()).filter(|o| !o.is_empty()).unwrap_or(&it.description);
    let place = ui.available_rect_before_wrap();
    let mut text = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_max(place.min + vec2(16.0, 0.0), pos2(place.right() - 16.0, f32::INFINITY))));
    rich_text(hv, &mut text, t, io, overview, web::TEXT, 17.0);
    ui.allocate_rect(Rect::from_min_max(place.min, pos2(place.right(), text.min_rect().bottom() + 16.0)), Sense::hover());
    let bottom = ui.cursor().top();
    ui.painter().set(under, s::shaded(Rect::from_min_max(from, pos2(from.x + wide, bottom)), 1, 1, 0.0, |_| hex(0x5485b7).gamma_multiply(0.2)));
    let over = awards_height(e);
    let (bar, _) = ui.allocate_exact_size(vec2(wide, 50.0 + over), Sense::hover());
    ui.painter().rect_filled(bar, CornerRadius::ZERO, hex(0x223349));
    awards(ui, bar.min + vec2(8.0, 10.0), wide - 16.0, e);
    actions(&mut ui.new_child(egui::UiBuilder::new().max_rect(bar.shrink2(vec2(10.0, 10.0)).with_min_y(bar.top() + 10.0 + over))), io, it);
    ui.add_space(25.0);

    let sections: &[hub::Section] = match guide {
        Some(Ok(g)) => &g.sections,
        _ => &[],
    };
    let mut jump = None;
    let current = ui.data(|d| d.get_temp::<usize>(Id::unique(("steam-guide-at", id)))).unwrap_or(0);
    let mut now = 0;
    let clip = ui.clip_rect();
    parts::columns(
        ui,
        &mut (&mut *hv, &mut *io),
        |ui, (hv, io)| {
            match guide {
                None => w::loading(ui, t, t!("Loading…")),
                Some(Err(e)) => {
                    if error(ui, t, e) {
                        hv.retry(io, Request::Guide { file_id: id, language: lang });
                    }
                }
                Some(Ok(_)) => {}
            }
            for (i, section) in sections.iter().enumerate() {
                let top = ui.cursor().top();
                if hv.scroll_to == Some(i + 1) {
                    ui.scroll_to_rect(Rect::from_min_size(pos2(ui.max_rect().left(), top), vec2(1.0, 1.0)), Some(Align::TOP));
                    hv.scroll_to = None;
                }
                if top < clip.top() + 120.0 {
                    now = i + 1;
                }
                parts::part_light(ui, top + 7.0);
                let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 55.0), Sense::hover());
                s::galley(ui.painter(), head.min + vec2(0.0, 33.0), Align::Min, web::cut(ui.painter(), &section.title, w::font(18.0), HEAD, head.width()), HEAD);
                rich_text(hv, ui, t, io, &section.html, hex(0x969696), 14.0);
                ui.add_space(17.0);
            }
            comments(hv, ui, t, io, e);
        },
        |ui, (_, io)| {
            parts::panel(ui, Margin { left: 11, right: 10, top: 10, bottom: 20 }, |ui| {
                heading(ui, t!("Created by"));
                ui.add_space(2.0);
                person_box(ui, io, e.creator);
                ui.add_space(22.0);
                parts::panel_line(ui, 10.0);
                ui.add_space(20.0);
                // The tags of a guide are its categories and its language.
                let (kinds, languages): (Vec<_>, Vec<_>) = e.tags.iter().partition(|tag| files::GUIDE_CATEGORIES.contains(&tag.as_str()));
                if !kinds.is_empty() {
                    labelled(ui, &format!("{} ", t!("Category:|guide")), &kinds.iter().map(|tag| files::category_label(tag)).collect::<Vec<_>>().join(", "));
                    ui.add_space(12.0);
                }
                if !languages.is_empty() {
                    labelled(ui, &format!("{} ", t!("Languages:|guide")), &languages.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", "));
                    ui.add_space(20.0);
                }
                parts::panel_line(ui, 10.0);
                ui.add_space(9.0);
                facts(ui, &Item { entry: FileEntry { size: 0, ..e.clone() }, ..Default::default() }, 51.0);
            });
            numbers(ui, it);
            if !sections.is_empty() {
                parts::panel(ui, Margin { left: 11, right: 10, top: 10, bottom: 10 }, |ui| {
                    heading(ui, t!("Guide index"));
                    ui.add_space(9.0);
                    parts::panel_line(ui, 10.0);
                    ui.add_space(3.0);
                    let titles = std::iter::once(t!("Overview")).chain(sections.iter().map(|s| s.title.as_str())).chain([t!("Comments")]);
                    let last = sections.len() + 1;
                    for (i, title) in titles.enumerate() {
                        if i == 1 || i == last {
                            ui.add_space(3.0);
                            parts::panel_line(ui, 10.0);
                            ui.add_space(3.0);
                        }
                        if parts::option(ui, title, None, i == current, 11.0).clicked() {
                            jump = Some(i);
                        }
                    }
                });
            }
        },
    );
    ui.data_mut(|d| d.insert_temp(Id::unique(("steam-guide-at", id)), now));
    match jump {
        Some(0) => ui.scroll_to_rect(Rect::from_min_size(from - vec2(0.0, 200.0), vec2(1.0, 1.0)), Some(Align::TOP)),
        Some(i) => hv.scroll_to = Some(i),
        None => {}
    }
}

// ---------- comments ----------

/// What people wrote about a file, ten at a time, under a band of 32.
fn comments(hv: &mut HubView, ui: &mut Ui, t: &Theme, io: &mut Io, e: &FileEntry) {
    let key = format!("comments{}", e.id);
    let start = hv.pages.get(&key).copied().unwrap_or(0);
    let have = io.state.hub.comments.contains_key(&e.id);
    let (id, creator) = (e.id, e.creator);
    hv.ask(io, format!("{key}@{start}"), have && start == 0, || Request::FileComments { file_id: id, creator, start });
    let state = io.state;
    let data = state.hub.comments.get(&e.id);
    let total = data.and_then(|d| d.as_ref().ok()).map_or(e.comments, |d| d.total);
    ui.add_space(10.0);
    let last = hv.scroll_to.is_some() && hv.scroll_to == state.hub.guides.get(&e.id).and_then(|g| g.as_ref().ok()).map(|g| g.sections.len() + 1);
    let (head, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::hover());
    if last {
        resp.scroll_to_me(Some(Align::TOP));
        hv.scroll_to = None;
    }
    ui.painter().rect_filled(head, CornerRadius::ZERO, hex(0x223349));
    glyphs::paint(ui, Rect::from_center_size(head.left_center() + vec2(12.0, 0.0), egui::Vec2::splat(15.0)), glyphs::BUBBLES, web::TEXT);
    let pages = total.div_ceil(10).max(1);
    if let Some(page) = parts::pages_at(ui, "comments", head.left() + 28.0..=head.right() - 6.0, head.center().y, (web::GREY, parts::QUIET.1), &t!("{n} comments", n = parts::count(total.into())), start / 10 + 1, pages) {
        let start = (page - 1) * 10;
        hv.pages.insert(key, start);
        io.send(Command::Hub(Request::FileComments { file_id: id, creator, start }));
    }
    ui.add_space(24.0);
    let list = match data {
        None if e.comments > 0 => return w::loading(ui, t, t!("Loading…")),
        Some(Err(e)) => {
            web::paragraph(ui, &i18n::tr_dyn(e), w::font(13.0), 19.0, web::GREY, 0);
            return;
        }
        None => &[],
        Some(Ok(d)) => &d.items[..],
    };
    for (i, c) in list.iter().enumerate() {
        ui.add_space(5.0);
        said(hv, ui, t, io, i, c, Color32::from_white_alpha(128), 12.0);
    }
    ui.add_space(12.0);
    if web::button(ui, t!("Write a comment"), Look::Tint).on_hover_text(crate::links::where_it_opens()).clicked() {
        crate::links::open_http(&format!("https://steamcommunity.com/sharedfiles/filedetails/comments/{}", e.id));
    }
}

/// A comment with its author, and `after` points of room under it. `faint` is
/// the color of its time.
#[allow(clippy::too_many_arguments)]
pub(super) fn said(hv: &mut HubView, ui: &mut Ui, t: &Theme, io: &mut Io, i: usize, c: &model::Comment, faint: Color32, after: f32) {
    let rest = Theme { text: hex(0xacb2b8), accent: hex(0xebebeb), ..t.clone() };
    let from = ui.cursor().min;
    let persona = io.state.personas.get(&c.author);
    let online = persona.is_some_and(|p| !matches!(p.state, model::PersonaState::Offline | model::PersonaState::Invisible));
    parts::portrait(ui, from + vec2(11.0, 8.0), &c.avatar.clone().unwrap_or_else(|| art::avatar(None)), online, persona.is_some_and(|p| p.in_game()));
    if web::link_at(ui, ("commenter", i), from + vec2(63.0, 15.5), &c.name, w::font(14.0), hex(0xebebeb)).clicked() && c.author != 0 {
        io.go(View::Page("profile".into(), Some(c.author.to_string())));
    }
    s::line(ui.painter(), from + vec2(63.0, 33.5), Align::Min, &parts::stamp(c.time), w::font(13.0), faint);
    let place = Rect::from_min_max(from + vec2(63.0, 43.0), pos2(ui.max_rect().right() - 12.0, f32::INFINITY));
    let mut text = ui.new_child(egui::UiBuilder::new().max_rect(place));
    if let Some(click) = rich::show(&mut text, &rest, &rich::parse(&c.html), 13.0) {
        hv.follow(io, click);
    }
    let end = text.min_rect().bottom().max(from.y + 53.0) + after;
    ui.allocate_rect(Rect::from_min_max(from, pos2(ui.max_rect().right(), end)), Sense::hover());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_belongs_to_the_tab_of_its_kind() {
        assert_eq!([0, 2, 3, 4, 5, 9, 10].map(tab_of), [HubTab::Workshop, HubTab::Workshop, HubTab::Artwork, HubTab::Videos, HubTab::Screenshots, HubTab::Guides, HubTab::Guides]);
        let mut state = State::default();
        assert_eq!(belongs(&state, 7), None);
        state.hub.items.insert(7, Ok(Item { entry: FileEntry { app_id: 620, ..Default::default() }, file_type: 5, ..Default::default() }));
        assert_eq!(belongs(&state, 7), Some((620, HubTab::Screenshots)));
    }

    #[test]
    fn titles_and_lists_leave_no_empty_lines() {
        let long = format!("[h1]x[/h1]{}y[/list]{0}z", "\n".repeat(200_000));
        assert_eq!(tidy(&long), "[h1]x[/h1]y[/list]\nz");
        assert_eq!(tidy("[h2]Install[/h2]\n\n[list]\n[*]One\n[/list]\n\nText\n\nMore"), "[h2]Install[/h2][list][*]One\n[/list]\nText\n\nMore");
    }

    #[test]
    fn the_buttons_under_a_file_are_30_high() {
        let (state, local) = (State::default(), local::LocalState::default());
        let it = Item::default();
        let found = web::painted(|ui| actions(ui, &mut Io::new(&state, &local, false), &it));
        let buttons: Vec<_> = found.iter().filter(|f| f.1 == Color32::from_black_alpha(102)).collect();
        assert_eq!(buttons.len(), 7);
        assert!(buttons.iter().all(|b| b.0.height() == 30.0));
    }
}
