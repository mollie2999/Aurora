//! The guides of a game in the Steam interface: categories, a list and the
//! panel to browse them by.

use super::*;
use crate::builtin::hub::files::{GUIDE_CATEGORIES, category_label};
use crate::steam::glyphs;
use crate::builtin::hub::{HubView, Io, View, error};
use client::web_pages::{self, Guides, Shared};
use egui::{Id, Margin, Response, pos2};
use parts::{HEAD, STARS};

/// Quiet and lit blue of the lines under a title.
const QUIET: Color32 = hex(0x518aad);
const NAME: Color32 = hex(0x70beed);

#[derive(Clone)]
struct Choice {
    sort: &'static str,
    tags: BTreeSet<String>,
    typed: String,
    search: String,
    page: u32,
    /// All categories are on the front, and the panel with them is open.
    all: bool,
    open: bool,
}

/// The ways to browse, with Steam's names for them.
fn sorts() -> [(&'static str, &'static str); 4] {
    [("home", t!("Home|guides")), ("trend", t!("Most popular|guides")), ("toprated", t!("Top rated all time|guides")), ("mostrecent", t!("Most recent"))]
}

pub(super) fn list(hv: &mut HubView, ui: &mut Ui, t: &Theme, io: &mut Io, app: AppId) {
    let id = Id::unique(("steam-hub-guides", app));
    let mut choice = ui.data(|d| d.get_temp::<Choice>(id)).unwrap_or(Choice { sort: "home", tags: BTreeSet::new(), typed: String::new(), search: String::new(), page: 1, all: false, open: false });
    let before = (choice.sort, choice.tags.clone(), choice.search.clone());
    let req = web_pages::Request::Guides { app_id: app, sort: choice.sort.into(), tags: choice.tags.iter().cloned().collect(), search: choice.search.clone(), page: choice.page, language: io.lang() };
    let state = io.state;
    let data = match state.web_pages.get(&req) {
        None => {
            io.ask_page(req.clone());
            None
        }
        Some(Ok(web_pages::Page::Guides(g))) => Some(Ok(g)),
        Some(Ok(_)) => None,
        Some(Err(e)) => Some(Err(e)),
    };
    if let Some(Ok(guides)) = data {
        super::learn(app, &guides.game);
    }
    ui.add_space(8.0);
    invitation(ui, app);
    ui.add_space(8.0);
    parts::columns(
        ui,
        &mut (&mut choice, &mut *hv, &mut *io),
        |ui, (choice, _, io)| match data {
            None => w::loading(ui, t, t!("Loading…")),
            Some(Err(e)) => {
                if error(ui, t, e) {
                    io.send(Command::WebPage(req.clone()));
                }
            }
            Some(Ok(guides)) => {
                if choice.sort == "home" && choice.tags.is_empty() && choice.search.is_empty() {
                    categories(ui, choice, guides);
                }
                rows(ui, io, choice, guides);
            }
        },
        |ui, (choice, _, io)| {
            let game = io.state.app_name(app).map(str::to_owned).or_else(|| super::learned(app)).unwrap_or_default();
            side(ui, choice, &game);
        },
    );
    if (choice.sort, &choice.tags, &choice.search) != (before.0, &before.1, &before.2) {
        choice.page = 1;
    }
    ui.data_mut(|d| d.insert_temp(id, choice));
}

/// The black band that invites to write a guide, 72 high.
fn invitation(ui: &mut Ui, app: AppId) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 72.0), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::ZERO, Color32::from_black_alpha(102));
    let label = t!("Create your guide");
    let wide = web::button_width(ui, label, Look::Tint);
    let button = Rect::from_min_size(pos2(rect.right() - 16.0 - wide, rect.top() + 16.0), vec2(wide, 32.0));
    let mut text = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_max(rect.min + vec2(16.0, 16.0), pos2(button.left() - 40.0, rect.bottom()))));
    web::paragraph(&mut text, t!("Browse and rate community-created guides for this game, or create your own to share your tips."), w::font(14.0), 20.0, web::TEXT, 2);
    if web::button_at(ui, "create", button, label, Look::Tint).on_hover_text(crate::links::where_it_opens()).clicked() {
        crate::links::open_http(&format!("https://steamcommunity.com/sharedfiles/editguide/?appid={app}"));
    }
}

/// A title of a part, 45 high with the rule over it, and the way to all of it.
/// The list of guides has a sheet of paper before its title.
fn title(ui: &mut Ui, text: &str, under: &str, action: &str) -> bool {
    let top = ui.cursor().top();
    parts::part_light(ui, top + 7.0);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 45.0), Sense::hover());
    let y = rect.top() + 26.0;
    let mut left = rect.left();
    if !under.is_empty() {
        glyphs::paint(ui, Rect::from_center_size(pos2(left + 9.0, y - 3.0), egui::Vec2::splat(17.0)), glyphs::PAPER, hex(0xacb2b8));
        left += 23.0;
    }
    let end = s::line(ui.painter(), pos2(left, y), Align::Min, text, w::font(17.0), HEAD).right();
    let room = rect.right() - end - 100.0;
    s::galley(ui.painter(), pos2(end + 6.0, y + 1.5), Align::Min, web::cut(ui.painter(), under, w::font(12.0), hex(0xb2b2b2), room), hex(0xb2b2b2));
    if action.is_empty() {
        return false;
    }
    let action = action.to_uppercase();
    let wide = ui.painter().layout_no_wrap(action.clone(), w::font(11.0), HEAD).size().x;
    web::link_at(ui, ("all", text), pos2(rect.right() - wide, rect.top() + 22.0), &action, w::font(11.0), Color32::WHITE).clicked()
}

/// The name of a category, with Steam's word for the Workshop.
fn label_of(tag: &str) -> String {
    if tag == "Workshop" { t!("Workshop|steam").to_owned() } else { category_label(tag) }
}

/// A glyph for a category.
fn sign(tag: &str) -> &'static str {
    match tag {
        "Achievements" => icons::TROPHY,
        "Characters" => icons::USER,
        "Classes" => icons::SHIELD,
        "Co-op" => icons::USERS,
        "Crafting" => icons::PUZZLE,
        "Game Modes" => icons::DICE,
        "Gameplay Basics" => icons::CONTROLLER,
        "Loot" => icons::COINS,
        "Maps or Levels" => icons::GLOBE,
        "Modding or Configuration" => icons::GEAR,
        "Multiplayer" => icons::USERS_THREE,
        "Secrets" => icons::KEY,
        "Story or Lore" => icons::SCROLL,
        "Trading" => icons::SWAP,
        "Walkthroughs" => icons::BOOKS,
        "Weapons" => icons::LIGHTNING,
        "Workshop" => icons::CUBE,
        _ => icons::NOTE,
    }
}

/// Six categories, or all of them, three to a row.
fn categories(ui: &mut Ui, choice: &mut Choice, guides: &Guides) {
    if guides.categories.is_empty() {
        return;
    }
    let n = guides.categories.len();
    let more = if n > 6 && !choice.all { t!("View all ({n})", n = n) } else { String::new() };
    choice.all |= title(ui, &t!("Popular categories ({n})", n = n), "", &more);
    let shown = if choice.all { n } else { n.min(6) };
    let step = ((ui.available_width() - 2.0 * 8.0) / 3.0).min(204.0) + 8.0;
    for (r, row) in guides.categories[..shown].chunks(3).enumerate() {
        let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 66.0), Sense::hover());
        for (i, (tag, _, count)) in row.iter().enumerate() {
            let rect = Rect::from_min_size(line.min + vec2(step * i as f32, 0.0), vec2(step - 8.0, 58.0));
            let name = label_of(tag);
            let resp = web::spot(ui, ("category", r, i), rect, &name);
            let k = web::over(ui, &resp);
            let p = ui.painter();
            w::gradient(p, rect.shrink(1.0), w::mix(hex(0x17435c), web::LINK, 0.3 * k), w::mix(hex(0x21658a), web::LINK, 0.3 * k), false);
            parts::frame(p, rect, hex(0x1c1d1d), 0);
            // Steam has drawings of its own here.
            let mark = Rect::from_min_size(rect.min + vec2(1.0, 1.0), egui::Vec2::splat(56.0));
            p.text(mark.center(), Align2::CENTER_CENTER, sign(tag), w::font(40.0), w::mix(hex(0x0f3246), hex(0x1c4a66), k));
            let mut text = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_max(rect.min + vec2(60.0, 8.0), rect.max - vec2(4.0, 0.0))));
            text.spacing_mut().item_spacing = egui::Vec2::ZERO;
            web::paragraph(&mut text, &name, w::font(14.0), 18.0, w::mix(Color32::WHITE, web::LINK, k), 2);
            let two = text.min_rect().height() > 20.0;
            if !two {
                text.add_space(4.0);
            }
            web::paragraph(&mut text, &t!("{n} guides", n = parts::count(*count)), w::font(if two { 12.0 } else { 14.0 }), if two { 14.0 } else { 18.0 }, web::TITLE, 1);
            if resp.clicked() {
                choice.tags = [tag.clone()].into();
                choice.sort = "trend";
            }
        }
    }
    ui.add_space(9.0);
}

fn rows(ui: &mut Ui, io: &mut Io, choice: &mut Choice, guides: &Guides) {
    let front = choice.sort == "home";
    let what = sorts().iter().find(|s| s.0 == choice.sort).map_or("", |s| s.1);
    if front {
        let more = if guides.total > guides.guides.len() as u64 { t!("View all ({n})", n = parts::count(guides.total)) } else { String::new() };
        if title(ui, t!("Popular Steam Guides"), t!("Written guides, references and walkthroughs"), &more) {
            choice.sort = "trend";
        }
    } else {
        title(ui, what, &choice.tags.iter().map(|t| label_of(t)).collect::<Vec<_>>().join(", "), "");
    }
    if guides.guides.is_empty() {
        let (none, _) = ui.allocate_exact_size(vec2(ui.available_width(), 80.0), Sense::hover());
        s::line(ui.painter(), none.min + vec2(0.0, 24.0), Align::Min, t!("No guides found"), w::font(16.0), web::GREY);
        return;
    }
    for guide in &guides.guides {
        if row(ui, guide).clicked() {
            io.go(View::Item(guide.entry.id));
        }
        ui.add_space(4.0);
    }
    if !front {
        let pages = guides.total.div_ceil(web_pages::GUIDES as u64).max(1) as u32;
        let from = (choice.page as u64 - 1) * web_pages::GUIDES as u64 + 1;
        let text = t!("Showing {from}-{to} of {total} entries", from = from, to = from + guides.guides.len() as u64 - 1, total = parts::count(guides.total));
        ui.add_space(6.0);
        if let Some(page) = parts::pages(ui, "guides", &text, choice.page, pages) {
            choice.page = page;
            ui.scroll_to_rect(Rect::from_min_size(ui.max_rect().min - vec2(0.0, 200.0), vec2(1.0, 1.0)), Some(Align::TOP));
        }
    }
}

/// A guide: picture, stars, title, author and what it is about.
fn row(ui: &mut Ui, guide: &Shared) -> Response {
    let e = &guide.entry;
    let wide = ui.available_width();
    let text = |ui: &Ui, text: &str, size: f32, height: f32, color, width: f32, rows: usize| {
        let mut job = egui::text::LayoutJob::single_section(text.to_owned(), egui::TextFormat { line_height: Some(height), ..egui::TextFormat::simple(w::font(size), color) });
        job.wrap = egui::text::TextWrapping { max_width: width, max_rows: rows, overflow_character: Some('…'), ..Default::default() };
        ui.painter().layout_job(job)
    };
    let name = text(ui, &e.title, 17.0, 18.0, Color32::WHITE, wide - 94.0 - 95.0, 2);
    let about = text(ui, &e.description, 14.0, 20.0, QUIET, wide - 94.0, 4);
    let title_high = name.size().y + 6.0;
    let height = (7.0 + title_high + 28.0 + about.size().y + 11.0).max(84.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(wide, height), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Link, true, &e.title));
    if ui.is_rect_visible(rect) {
        let k = web::over(ui, &resp);
        let p = ui.painter();
        p.rect_filled(rect, CornerRadius::ZERO, w::mix(hex(0x2d455f), hex(0x3d5f82), k));
        let picture = Rect::from_min_size(rect.min + vec2(5.0, 5.0), egui::Vec2::splat(74.0));
        p.rect_filled(picture, CornerRadius::ZERO, Color32::BLACK);
        if let Some(url) = &e.preview {
            w::paint_contain(ui, picture, url, Align2::CENTER_CENTER);
        }
        let x = rect.left() + 89.0;
        parts::stars(ui, pos2(rect.right() - 89.0, rect.top() + 8.0), guide.stars, 13.0, 16.5, STARS);
        p.galley(pos2(x, rect.top() + 5.0), name, Color32::WHITE);
        parts::dotted(p, x..=rect.right() - 5.0, rect.top() + 7.0 + title_high, web::GREY);
        let y = rect.top() + 7.0 + title_high + 12.0;
        let end = s::line(p, pos2(x, y), Align::Min, t!("by|guide"), w::font(14.0), QUIET).right();
        s::line(p, pos2(end + 4.0, y), Align::Min, &guide.author, w::font(14.0), NAME);
        p.galley(pos2(x, rect.top() + 7.0 + title_high + 28.0), about, QUIET);
        s::focus(ui, &resp, rect, CornerRadius::ZERO);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// The search, the categories to tick, and the ways to browse.
fn side(ui: &mut Ui, choice: &mut Choice, game: &str) {
    ui.add_space(5.0);
    if parts::search_box(ui, "guides", &mut choice.typed, &t!("Search {game} guides", game = game)) {
        choice.search = choice.typed.trim().to_owned();
        if choice.sort == "home" && !choice.search.is_empty() {
            choice.sort = "trend";
        }
    }
    ui.add_space(-4.0);
    parts::panel(ui, Margin { left: 11, right: 10, top: 9, bottom: 9 }, |ui| {
        let (head, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 17.0), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, choice.open, t!("Filter by category")));
        let color = w::mix(hex(0xbebebe), Color32::WHITE, web::over(ui, &resp));
        s::line(ui.painter(), head.left_center(), Align::Min, &t!("Filter by category").to_uppercase(), w::font(12.0), color);
        s::arrow_down(ui.painter(), head.right_center() - vec2(9.0, 0.0), Color32::WHITE);
        s::focus(ui, &resp, head, CornerRadius::ZERO);
        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            choice.open = !choice.open;
        }
        if !choice.open {
            return;
        }
        ui.add_space(8.0);
        parts::panel_line(ui, 10.0);
        ui.add_space(14.0);
        web::paragraph(ui, t!("Show guides that match these terms:"), w::font(13.0), 19.0, web::GREY, 0);
        ui.add_space(10.0);
        parts::panel_title(ui, t!("Category|guides"));
        for tag in GUIDE_CATEGORIES {
            let on = choice.tags.contains(tag);
            if parts::tick_row(ui, &label_of(tag), on) {
                if !on {
                    choice.tags.insert(tag.to_owned());
                    if choice.sort == "home" {
                        choice.sort = "trend";
                    }
                } else {
                    choice.tags.remove(tag);
                }
            }
        }
    });
    ui.add_space(14.0);
    parts::panel(ui, Margin { left: 11, right: 0, top: 14, bottom: 23 }, |ui| {
        parts::panel_title(ui, t!("Browse by:"));
        ui.add_space(6.0);
        for (i, (sort, label)) in sorts().into_iter().enumerate() {
            if i > 0 {
                ui.add_space(3.0);
            }
            if parts::option(ui, label, None, choice.sort == sort, 11.0).clicked() {
                choice.sort = sort;
                if sort == "home" {
                    (choice.tags, choice.search, choice.typed) = Default::default();
                }
            }
        }
    });
    parts::panel(ui, Margin { left: 11, right: 11, top: 14, bottom: 20 }, |ui| {
        parts::panel_title(ui, t!("More about guides"));
        ui.add_space(6.0);
        parts::panel_line(ui, 10.0);
        ui.add_space(18.0);
        let words = t!("Click here to learn more about Steam Guides");
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 107.0), Sense::hover());
        let rect = Rect::from_min_max(rect.min + vec2(5.0, 0.0), rect.max - vec2(7.0, 5.0));
        let resp = web::spot(ui, "about-guides", rect, words);
        let k = 0.3 * web::over(ui, &resp);
        w::gradient(ui.painter(), rect, w::mix(hex(0x4a90c8), web::LINK, k), w::mix(hex(0x5f9fd2), web::LINK, k), false);
        ui.painter().text(rect.right_center() - vec2(44.0, 14.0), Align2::CENTER_CENTER, icons::BOOKS, w::font(64.0), hex(0x3f82b8));
        let mut text = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_max(rect.min + vec2(5.0, 22.0), rect.max)));
        web::paragraph(&mut text, words, w::font(17.0), 25.0, Color32::WHITE, 3);
        if resp.on_hover_text(crate::links::where_it_opens()).clicked() {
            crate::links::open_http("https://steamcommunity.com/guides");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_guide_is_a_blue_row_with_its_text_beside_the_picture() {
        let guide = Shared { author: "vsvg".into(), stars: Some(4), entry: client::hub::FileEntry { title: "Roads".into(), description: "All about them. ".repeat(40), ..Default::default() }, votes: 0 };
        let found = web::painted(|ui| {
            ui.set_max_width(640.0);
            row(ui, &guide);
        });
        let fill = found.iter().find(|f| f.1 == hex(0x2d455f)).expect("the row").0;
        // Four lines of text and no more.
        assert_eq!(fill.height(), 150.0);
        assert!(found.iter().any(|f| f.0 == Rect::from_min_size(fill.min + vec2(5.0, 5.0), egui::Vec2::splat(74.0))));
    }
}
