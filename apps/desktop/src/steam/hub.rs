//! A game's community pages in the Steam interface: a child module of
//! `builtin::hub`, which loads the data and keeps the state. The head with the
//! tabs is here, what stands under it in the files beside this one.

use super::*;
use crate::steam::web_parts as parts;
use crate::steam::web_style::{self as web, Look};
use client::feed::Section;
use ui::steam_style::{self as s, hex};

#[path = "hub_forum.rs"]
pub mod forum;
#[path = "hub_group.rs"]
mod group_page;
#[path = "hub_guides.rs"]
pub(super) mod guides;
#[path = "hub_item.rs"]
pub(super) mod item;
#[path = "hub_rows.rs"]
mod rows;
#[path = "hub_wall.rs"]
pub(super) mod wall;
#[path = "hub_write.rs"]
mod write;

/// The width of Steam's community pages.
pub(super) const WIDE: f32 = 948.0;

/// The games whose hub was on screen in this session, the last one first.
static SEEN: Mutex<Vec<AppId>> = Mutex::new(Vec::new());

pub fn seen() -> Vec<AppId> {
    SEEN.lock().unwrap().clone()
}

fn note(list: &mut Vec<AppId>, app: AppId) {
    if list.first() != Some(&app) {
        list.retain(|a| *a != app);
        list.insert(0, app);
        list.truncate(8);
    }
}

/// Names of games that are not in the library, as their pages have them.
static NAMES: Mutex<Vec<(AppId, String)>> = Mutex::new(Vec::new());

pub fn learn(app: AppId, name: &str) {
    let mut names = NAMES.lock().unwrap();
    if app != 0 && !name.is_empty() && names.iter().all(|n| n.0 != app) {
        names.push((app, name.to_owned()));
    }
}

fn learned(app: AppId) -> Option<String> {
    NAMES.lock().unwrap().iter().find(|n| n.0 == app).map(|n| n.1.clone())
}

/// The tabs in Steam's order, with its words.
pub fn tabs() -> [(HubTab, &'static str); 10] {
    [
        (HubTab::All, t!("All")),
        (HubTab::Discussions, t!("Discussions")),
        (HubTab::Screenshots, t!("Screenshots")),
        (HubTab::Artwork, t!("Artwork|steam")),
        (HubTab::Broadcasts, t!("Broadcasts")),
        (HubTab::Videos, t!("Videos")),
        (HubTab::Workshop, t!("Workshop|steam")),
        (HubTab::News, t!("News")),
        (HubTab::Guides, t!("Guides")),
        (HubTab::Reviews, t!("Reviews")),
    ]
}

/// The page that a tab leads to.
pub fn target(app: AppId, tab: HubTab) -> View {
    match tab {
        HubTab::Discussions => View::Forum { app, forum: String::new() },
        HubTab::Guides => View::Guides(app),
        HubTab::Workshop => View::Page("workshop".into(), Some(app.to_string())),
        tab => View::Hub { app, tab },
    }
}

/// Draw a view in Steam's form. `false`: Steam has no such page, and Aurora's
/// own is drawn.
pub(super) fn show(hv: &mut HubView, ui: &mut Ui, t: &Theme, io: &mut Io, view: &View) -> bool {
    ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
    let page = |ui: &mut Ui, add: &mut dyn FnMut(&mut Ui)| {
        w::centered(ui, WIDE, 20.0, |ui| {
            ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
            add(ui);
        })
    };
    match view {
        View::Hub { app, tab } => {
            header(ui, io, *app, *tab);
            page(ui, &mut |ui| wall::show(hv, ui, t, io, *app, *tab));
        }
        View::Guides(app) => {
            header(ui, io, *app, HubTab::Guides);
            page(ui, &mut |ui| guides::list(hv, ui, t, io, *app));
        }
        View::Item(id) => {
            let Some((app, tab)) = item::belongs(io.state, *id) else {
                page(ui, &mut |ui| item::show(hv, ui, t, io, *id));
                return true;
            };
            header(ui, io, app, tab);
            page(ui, &mut |ui| item::show(hv, ui, t, io, *id));
        }
        View::Group { key, tab: GroupTab::Announcements } => group_page::announcements(hv, ui, t, io, key),
        View::Group { key, tab } => {
            group_page::header(hv, ui, t, io, key, Some(*tab));
            page(ui, &mut |ui| group_page::show(hv, ui, t, io, key, *tab));
        }
        View::Forum { app, forum } => {
            if *app != 0 {
                header(ui, io, *app, HubTab::Discussions);
            } else if let Some(key) = view.group() {
                group_page::header(hv, ui, t, io, &key, None);
            }
            page(ui, &mut |ui| forum::list(hv, ui, t, io, *app, forum));
        }
        View::Thread(url) => {
            if let Some(app) = view.app() {
                header(ui, io, app, HubTab::Discussions);
            } else if let Some(key) = view.group() {
                group_page::header(hv, ui, t, io, &key, None);
            }
            page(ui, &mut |ui| forum::thread(hv, ui, t, io, url));
        }
        View::Achievements { .. } | View::UserFiles { .. } | View::Page(..) => return false,
    }
    true
}

/// The name of the game, the way to the store and the tabs, 109 high. The
/// light that starts under them reaches into the page.
pub(super) fn header(ui: &mut Ui, io: &mut Io, app: AppId, active: HubTab) {
    note(&mut SEEN.lock().unwrap(), app);
    let name = io.state.app_name(app).map(String::from).or_else(|| learned(app)).unwrap_or_default();
    if name.is_empty() {
        // The front of the hub has it.
        let request = client::web_pages::Request::HubHead { app_id: app, language: io.lang() };
        let state = io.state;
        match state.web_pages.get(&request) {
            Some(Ok(client::web_pages::Page::HubHead(head))) => learn(app, &head.name),
            _ => io.ask_page(request),
        }
    }
    w::centered(ui, WIDE, 20.0, |ui| {
        ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
        let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 73.0), Sense::hover());
        let label = t!("Store Page|store");
        let wide = web::button_width(ui, label, Look::Tint);
        let button = Rect::from_min_size(egui::pos2(head.right() - wide, head.top() + 22.0), vec2(wide, 32.0));
        if web::button_at(ui, "store", button, label, Look::Tint).clicked() {
            io.go(View::Page("store".into(), Some(format!("app:{app}"))));
        }
        let title = web::cut(ui.painter(), &name, w::font(26.0), Color32::WHITE, button.left() - head.left() - 20.0);
        s::galley(ui.painter(), head.min + vec2(0.0, 38.0), Align::Min, title, Color32::WHITE);
        let tabs = tabs().map(|(tab, label)| (tab, label.to_owned()));
        if let Some(tab) = web::word_tabs(ui, active, &tabs) {
            io.go(target(app, tab));
        }
        ui.add_space(12.0);
        parts::page_light(ui);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_hub_seen_comes_first_and_only_once() {
        let mut list = Vec::new();
        for app in [620, 570, 620, 620, 730] {
            note(&mut list, app);
        }
        assert_eq!(list, [730, 620, 570]);
        (1..20).for_each(|app| note(&mut list, app));
        assert_eq!(list.len(), 8);
    }
}
