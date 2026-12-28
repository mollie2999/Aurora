//! The Workshop page in the properties of a game: the items that the account
//! subscribes to, on or off and in the order the game loads them. A child
//! module of `properties.rs`.
//!
//! The order and the switches are in Steam's own file, see
//! `local::subscriptions`. While Steam or its engine runs it would write over
//! them, so they can only be looked at then.

use super::*;
use crate::steam::web_parts;
use client::workshop::{Change, Subscribed};
use egui::{Key, PointerButton};
use local::subscriptions::{self, Subscription};
use std::borrow::Cow;
use std::collections::BTreeSet;

/// A row, and from one row to the next.
const ROW: f32 = 80.0;
const PITCH: f32 = 82.0;
const GREY: Color32 = hex(0x969696);

#[derive(Default)]
pub(super) struct State {
    sort: Sort,
    advanced: bool,
    /// How many changes there had been when Steam was asked for the list.
    asked: Option<u32>,
    /// The item that the pointer carries, and how far under the top of its row it was taken.
    held: Option<(u64, f32)>,
    /// Where the keyboard is: the item, which of its [`parts`], and its line in the list.
    focus: Option<(u64, usize, usize)>,
    /// The question whether the account leaves these items is open.
    leaving: Option<BTreeSet<u64>>,
}

impl State {
    /// Escape is for the list or its question, and not for the window.
    pub(super) fn busy(&self) -> bool {
        self.held.is_some() || self.leaving.is_some()
    }
}

/// Steam's list, which sorts and filters.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
enum Sort {
    #[default]
    LoadOrder,
    Name,
    Subscribed,
    Updated,
    Size,
    Enabled,
    Disabled,
    Missing,
}

/// A line of the list. `place`: where it is in the load order.
struct Item<'a> {
    sub: Subscription,
    place: usize,
    about: Option<&'a Subscribed>,
    here: Option<&'a WorkshopItem>,
}

impl<'a> Item<'a> {
    fn id(&self) -> u64 {
        self.sub.id
    }

    fn title(&self) -> Cow<'a, str> {
        self.about.map(|a| a.entry.title.as_str()).filter(|t| !t.is_empty()).map_or_else(|| format!("#{}", self.id()).into(), Cow::from)
    }

    fn needs(&self) -> &[u64] {
        self.about.map(|a| &a.needs[..]).unwrap_or_default()
    }

    fn tags(&self) -> &[String] {
        self.about.map(|a| &a.entry.tags[..]).unwrap_or_default()
    }

    fn size(&self) -> u64 {
        self.here.map(|h| h.size).filter(|n| *n > 0).or(self.about.map(|a| a.entry.size)).unwrap_or(0)
    }

    fn updated(&self) -> u64 {
        self.about.map(|a| a.entry.updated).filter(|t| *t > 0).or(self.here.map(|h| h.updated)).unwrap_or(0)
    }

    fn fits(&self, q: &str) -> bool {
        model::contains_ignore_case(&self.title(), q) || self.tags().iter().any(|t| model::contains_ignore_case(t, q)) || self.id().to_string().contains(q)
    }
}

/// The list as the game loads it: what Steam says the account has, as it was
/// ordered and turned off here. Without an answer of Steam it is what this
/// computer knew last, and what is installed.
fn merged(list: Vec<Subscription>, known: Option<&[Subscribed]>, here: &[WorkshopItem]) -> Vec<Subscription> {
    match known {
        Some(known) => subscriptions::follow(list, &known.iter().map(|s| (s.entry.id, s.since)).collect::<Vec<_>>()),
        None => subscriptions::with_installed(list, here.iter().map(|i| i.id)),
    }
}

/// Takes `id` to the place of `other`: before it on the way up, after it on the way down.
fn move_to(list: &mut Vec<Subscription>, id: u64, other: u64) {
    let place = |id| list.iter().position(|s| s.id == id);
    if let (Some(from), Some(to)) = (place(id), place(other)) {
        let item = list.remove(from);
        list.insert(to, item);
    }
}

fn arrange(items: &mut Vec<Item>, sort: Sort) {
    match sort {
        Sort::Enabled | Sort::Disabled => items.retain(|i| i.sub.disabled == (sort == Sort::Disabled)),
        _ => {}
    }
    // As in Steam, the newest and the largest are at the top.
    match sort {
        Sort::Name => items.sort_by(|a, b| model::cmp_ignore_case(&a.title(), &b.title())),
        Sort::Subscribed => items.sort_by_key(|i| std::cmp::Reverse(i.sub.since)),
        Sort::Updated => items.sort_by_key(|i| std::cmp::Reverse(i.updated())),
        Sort::Size => items.sort_by_key(|i| std::cmp::Reverse(i.size())),
        Sort::LoadOrder | Sort::Enabled | Sort::Disabled | Sort::Missing => {}
    }
}

/// Why the list can't be changed now.
fn locked() -> Option<&'static str> {
    #[cfg(test)]
    if tests::LOCKED.get() {
        return Some("Close the official Steam client to change these.");
    }
    client::steam_settings_locked()
}

/// [`locked`], and also a Steam that only the names of its processes show. To
/// look for those takes too long for every frame.
fn steam_runs() -> bool {
    #[cfg(test)]
    return tests::LOCKED.get();
    #[cfg(not(test))]
    client::steam_or_host_running()
}

/// What was asked for on the page.
enum Act {
    Open(u64),
    Pick(u64),
    Leave(u64),
    /// On or off.
    Turn(Vec<u64>, bool),
    /// An item to the place of another one.
    Move(u64, u64),
    /// An item to the top (0) or to the bottom of the whole list.
    End(u64, usize),
    BestOrder,
}

/// What can be done with the rows.
#[derive(Clone, Copy)]
struct Can {
    change: bool,
    /// The whole list is there in its order, so that a row can be moved.
    drag: bool,
}

/// A button that unfolds a part of the page.
fn unfolds(ui: &mut Ui, label: &str, open: bool) -> bool {
    let wide = ui.painter().layout_no_wrap(label.to_owned(), w::font(13.0), LABEL).size().x;
    let (rect, resp) = ui.allocate_exact_size(vec2((wide + 44.0).ceil(), 34.0), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, label));
    let k = ui.ctx().animate_bool_with_time(resp.id.with("over"), resp.hovered(), 0.2);
    let color = w::mix(LABEL, Color32::WHITE, k);
    ui.painter().rect_filled(rect, 2.0, w::mix(sunken(), hex(0x464d58), k));
    let end = s::line(ui.painter(), pos2(rect.left() + 14.0, rect.center().y), Align::Min, label, w::font(13.0), color).right();
    let (c, down) = (pos2(end + 12.0, rect.center().y), if open { -2.0 } else { 2.0 });
    ui.painter().line(vec![c - vec2(4.0, down), c + vec2(0.0, down), c + vec2(4.0, -down)], Stroke::new(1.6, color));
    s::focus(ui, &resp, rect, 2.0);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// The buttons of a setting side by side, as in Steam. Where they don't fit into
/// the half of the card that is theirs, they stand one under the other. Returns
/// the one that was clicked.
fn several(ui: &mut Ui, buttons: &[(&str, bool)]) -> Option<usize> {
    const GAP: f32 = 4.0;
    let wide = |label: &str| (ui.painter().layout_no_wrap(label.to_owned(), w::font(13.0), LABEL).size().x + 28.0).ceil();
    let row = buttons.iter().map(|b| wide(b.0) + GAP).sum::<f32>() - GAP;
    let (width, layout) = if row <= ui.available_width() { (row, Layout::left_to_right(Align::Min)) } else { (ui.available_width(), Layout::top_down(Align::Max)) };
    let mut clicked = None;
    ui.allocate_ui_with_layout(vec2(width, 0.0), layout, |ui| {
        ui.spacing_mut().item_spacing = Vec2::splat(GAP);
        for (i, (label, enabled)) in buttons.iter().enumerate() {
            if ui.add_enabled_ui(*enabled, |ui| s::card_button(ui, label)).inner.clicked() {
                clicked = Some(i);
            }
        }
    });
    clicked
}

impl Library {
    pub(super) fn steam_subscriptions(&mut self, ui: &mut Ui, ctx: &mut Ctx, game: &Game) {
        let (app, state) = (game.id, ctx.state);
        let Some(props) = &mut self.props else { return };
        if state.online() && props.steam.workshop.asked != Some(state.subscription_changes) {
            props.steam.workshop.asked = Some(state.subscription_changes);
            ctx.send(Command::LoadSubscriptions { app_id: app, language: i18n::language().steam_name().into() });
        }
        let (root, account) = (&ctx.local.steam_root, model::account_id(state.steam_id));
        let here = game.installed.as_ref().map(local::manage::workshop_items).unwrap_or_default();
        let (known, error) = (state.subscriptions.get(&app).map(Vec::as_slice), state.subscription_errors.get(&app));
        // Steam's answer has the order and the names. While it is on its way
        // there is nothing to show, and nothing that could be changed.
        let waiting = known.is_none() && error.is_none() && state.online();
        let list = if waiting { Vec::new() } else { merged(subscriptions::load(root, account, app), known, &here) };
        let abouts: HashMap<u64, &Subscribed> = known.unwrap_or_default().iter().map(|s| (s.entry.id, s)).collect();
        let files: HashMap<u64, &WorkshopItem> = here.iter().map(|i| (i.id, i)).collect();
        let all: Vec<Item> = list.iter().enumerate().map(|(place, sub)| Item { sub: *sub, place, about: abouts.get(&sub.id).copied(), here: files.get(&sub.id).copied() }).filter(|i| !i.about.is_some_and(|a| a.by_game)).collect();
        let names: HashMap<u64, Cow<str>> = all.iter().map(|i| (i.id(), i.title())).collect();
        let sizes: HashMap<u64, u64> = all.iter().map(|i| (i.id(), i.size())).collect();
        let why = locked();
        let mut acts = Vec::new();
        let mut go = None;

        let q = props.ws_search.trim().to_lowercase();
        let mut shown: Vec<Item> = all.into_iter().filter(|i| i.fits(&q)).collect();
        if props.steam.workshop.sort == Sort::Missing {
            shown.retain(|i| i.needs().iter().any(|n| !names.contains_key(n)));
        }
        arrange(&mut shown, props.steam.workshop.sort);
        let change = why.is_none() && account != 0;
        let can = Can { change, drag: change && q.is_empty() && props.steam.workshop.sort == Sort::LoadOrder && !props.ws_selecting };

        ui.add_space(2.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            // A `card_button` has a frame, which does not go to the next line.
            let button = |ui: &mut Ui, label: &str| s::button_sized(ui, label, Look::Card, 34.0, 13.0, 0.0);
            let room = ui.available_width() - 28.0;
            let (mut name, mut label) = (game.name.clone(), t!("Visit the {game} Workshop", game = game.name));
            while ui.painter().layout_no_wrap(label.clone(), w::font(13.0), LABEL).size().x > room && name.pop().is_some() {
                label = t!("Visit the {game} Workshop", game = format!("{}…", name.trim_end()));
            }
            if button(ui, &label).clicked() {
                go = Some(("workshop", app.to_string()));
            }
            let open = &mut props.steam.workshop.advanced;
            if unfolds(ui, if *open { t!("Hide Advanced Options") } else { t!("Show Advanced Options") }, *open) {
                *open = !*open;
            }
        });

        // Which list this is, where that is not plain.
        let mode = || match cfg!(test) {
            // It is looked up beside the page, and the tests of other pages change it: the line would come and go.
            true => None,
            false => client::launch_mode_peek(game.owned.as_ref()?, &game.installed.as_ref()?.install_dir),
        };
        let by_steam = matches!(mode(), Some(client::LaunchMode::OfficialSteam { .. }));
        let mut notes = Vec::new();
        if by_steam {
            notes.push(t!("This game starts through the official Steam client, which keeps its list in the same file. Change it here while Steam is closed, or in Steam itself.").to_owned());
        }
        if let Some(why) = why {
            notes.push(i18n::tr_dyn(why));
        }
        match error {
            Some(e) => notes.push(t!("Steam did not send your subscriptions: {error}. This is the list as this computer last had it.", error = e)),
            None if known.is_none() && !waiting => notes.push(t!("You are offline. This is the list as this computer last had it.").to_owned()),
            _ => {}
        }
        if !notes.is_empty() {
            ui.add_space(8.0);
            s::text(ui, &notes.join(" "), 13.0, 18.0, s::TEXT_DIM);
        }

        if props.steam.workshop.advanced {
            ui.add_space(8.0);
            // Two rows of the list stay in sight.
            let room = (ui.available_height() - 2.0 * PITCH - 90.0).max(120.0);
            egui::ScrollArea::vertical().id_salt("advanced").max_height(room).auto_shrink([false, true]).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let help = t!("You can drag the items into another order. \"Find Best Load Order\" puts each item after those that it depends on. The others go in the order in which you subscribed to them.");
                // Only Steam knows what an item depends on.
                let some = can.change && known.is_some() && list.len() > 1;
                if s::setting(ui, t!("Load Order"), help, |ui| ui.add_enabled_ui(some, |ui| s::card_button(ui, t!("Find Best Load Order"))).inner.clicked()) {
                    acts.push(Act::BestOrder);
                }
                let help = t!("Your game only loads items that are enabled. The two buttons enable or disable the items of the list below, as it is filtered now.");
                let some = can.change && !shown.is_empty();
                if let Some(i) = s::setting(ui, t!("Locally Enabled Items"), help, |ui| several(ui, &[(t!("Enable Filtered"), some), (t!("Disable Filtered"), some)])) {
                    acts.push(Act::Turn(shown.iter().map(|i| i.id()).collect(), i == 0));
                }
                let help = t!("With collections you can change quickly between sets of items. A new collection is made on Steam's page.");
                match s::setting(ui, t!("Collections|workshop"), help, |ui| several(ui, &[(t!("View Collections"), state.steam_id != 0), (t!("New Collection|workshop"), true)])) {
                    Some(0) => go = Some(("user_files", format!("{}/collections/{app}", state.steam_id))),
                    Some(_) => _ = crate::links::open_http(&format!("https://steamcommunity.com/workshop/editcollection/?appid={app}")),
                    None => {}
                }
                let help = t!("Downloads every item you subscribe to that's missing or out of date. This also happens before the game starts.|steam");
                let buttons = [(t!("Download subscribed items|steam"), game.installed.is_some()), (t!("Select"), !shown.is_empty()), (t!("Unsubscribe from all"), !shown.is_empty())];
                match s::setting(ui, t!("My subscriptions|workshop"), help, |ui| several(ui, &buttons)) {
                    Some(0) => ctx.send(Command::SyncWorkshop { app_id: app }),
                    Some(1) => (props.ws_selecting, props.ws_selected) = (true, Default::default()),
                    Some(_) => props.steam.workshop.leaving = Some(shown.iter().map(|i| i.id()).collect()),
                    None => {}
                }
            });
        }
        ui.add_space(10.0);
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::hover());
        let p = ui.painter().clone();
        let label = |x: f32, text: &str| s::line(&p, pos2(x, row.center().y), Align::Min, text, w::font(14.0), s::TEXT_DIM).right() + 12.0;
        let left = label(row.left(), t!("Filter:"));
        let field = Rect::from_min_size(pos2(left, row.top()), vec2((row.center().x - 8.0 - left).min(296.0), 36.0));
        at(ui, "search", field, |ui| s::search(ui, &mut props.ws_search, t!("All|workshop"), field.width(), 36.0));
        let left = label(row.center().x, t!("Sort By:"));
        let mut side = ui.new_child(UiBuilder::new().id_salt("order").max_rect(row.with_min_x(left).translate(vec2(0.0, 1.0))));
        let sorts = [
            (Sort::LoadOrder, t!("Load Order")),
            (Sort::Name, t!("Name")),
            (Sort::Subscribed, t!("Date Subscribed")),
            (Sort::Updated, t!("Last Updated|workshop")),
            (Sort::Size, t!("Size")),
            (Sort::Enabled, t!("Enabled Locally")),
            (Sort::Disabled, t!("Disabled Locally")),
            (Sort::Missing, t!("Missing Dependencies")),
        ];
        s::choose(&mut side, &mut props.steam.workshop.sort, &sorts);

        if props.ws_selecting {
            ui.add_space(8.0);
            ui.allocate_ui_with_layout(vec2(ui.available_width(), 38.0), Layout::left_to_right(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                let mut every = !shown.is_empty() && shown.iter().all(|i| props.ws_selected.contains(&i.id()));
                if s::check(ui, &mut every, t!("Select all")).changed() {
                    props.ws_selected = if every { shown.iter().map(|i| i.id()).collect() } else { Default::default() };
                }
                let n = props.ws_selected.len();
                if ui.add_enabled_ui(n > 0, |ui| s::card_button(ui, &t!("Unsubscribe selected ({n})", n = n))).inner.clicked() {
                    props.steam.workshop.leaving = Some(props.ws_selected.clone());
                }
                if s::card_button(ui, t!("Done")).clicked() {
                    (props.ws_selecting, props.ws_selected) = (false, Default::default());
                }
            });
        }
        ui.add_space(20.0);

        if waiting {
            w::loading(ui, ctx.theme, t!("Loading…"));
        } else if shown.is_empty() {
            let text = if names.is_empty() { t!("You're not subscribed to any Workshop items for this game.") } else { t!("No items match your search.") };
            s::text(ui, text, 13.0, 18.0, s::TEXT_DIM);
        } else {
            let page = ui.available_rect_before_wrap();
            let table = page.with_max_y((page.bottom() - 24.0).min(page.top() + PITCH * shown.len() as f32));
            let mut inner = ui.new_child(UiBuilder::new().id_salt("items").max_rect(table.shrink(1.0)));
            let picked = props.ws_selecting.then_some(&props.ws_selected);
            rows(&mut inner, &shown, &names, &mut props.steam.workshop, can, picked, &mut acts);
            p.rect_stroke(table, SQUARE, Stroke::new(1.0, EDGE), egui::StrokeKind::Inside);
        }

        let mut leave = Vec::new();
        if let Some(ids) = props.steam.workshop.leaving.take() {
            let size = ids.iter().filter_map(|id| sizes.get(id)).sum();
            let modal = w::modal(ui.ctx(), Id::unique("steam-unsubscribe")).show(ui.ctx(), |ui| web_parts::leave_question(ui, ids.len(), size));
            if modal.inner == Some(0) {
                leave.extend(ids);
                (props.ws_selecting, props.ws_selected) = (false, Default::default());
            } else if modal.inner.is_none() && !modal.should_close() {
                props.steam.workshop.leaving = Some(ids);
            }
        }
        let change = |ctx: &mut Ctx, edit: &dyn Fn(&mut Vec<Subscription>)| {
            if steam_runs() {
                return ctx.toast(t!("Close the official Steam client to change these."));
            }
            let kept = subscriptions::change(root, account, app, |list| {
                *list = merged(std::mem::take(list), known, &here);
                edit(list);
            });
            match kept {
                Ok(()) => ctx.send(Command::SubscriptionsSaved { app_id: app }),
                Err(e) => ctx.toast(t!("The list could not be saved: {error}", error = e)),
            }
            ui.ctx().request_repaint();
        };
        let order = |ctx: &mut Ctx, edit: &dyn Fn(&mut Vec<Subscription>)| {
            change(ctx, &|list| {
                edit(list);
                subscriptions::placed(list);
            });
        };
        for act in acts {
            match act {
                Act::Open(id) => go = Some(("workshop_item", id.to_string())),
                Act::Pick(id) => {
                    if !props.ws_selected.remove(&id) {
                        props.ws_selected.insert(id);
                    }
                }
                Act::Leave(id) => leave.push(id),
                Act::Turn(ids, on) => {
                    let ids: HashSet<u64> = ids.into_iter().collect();
                    change(ctx, &|list| list.iter_mut().filter(|s| ids.contains(&s.id)).for_each(|s| s.disabled = !on));
                }
                Act::Move(id, to) => order(ctx, &|list| move_to(list, id, to)),
                Act::End(id, end) => order(ctx, &|list| {
                    if let Some(at) = list.iter().position(|s| s.id == id) {
                        let item = list.remove(at);
                        list.insert(end.min(list.len()), item);
                    }
                }),
                Act::BestOrder => order(ctx, &|list| subscriptions::put_in_best_order(list, |id| abouts.get(&id).map(|a| &a.needs[..]).unwrap_or_default())),
            }
        }
        if !leave.is_empty() {
            // Its files go with it, once Steam has agreed.
            ctx.send(Command::WorkshopChange { app_id: app, change: Change::Leave(leave) });
        }
        if let Some((page, arg)) = go {
            self.steam_go(ctx, page, arg);
        }
    }
}

/// The parts of a row that the keyboard reaches: the row itself, its tick, its cross and its grip.
fn parts(ui: &Ui, item: u64) -> [Id; 4] {
    let (page, row) = (ui.scope_id(), ui.scope_id().with(("item", item)));
    [row, page.with(("tick", item)), row.with("off"), page.with(("grip", item))]
}

/// The list. Only the rows in sight are drawn, and the one that has the
/// keyboard, or it would lose it.
fn rows(ui: &mut Ui, items: &[Item], names: &HashMap<u64, Cow<str>>, st: &mut State, can: Can, picked: Option<&BTreeSet<u64>>, acts: &mut Vec<Act>) {
    if !can.drag {
        st.held = None;
    }
    egui::ScrollArea::vertical().auto_shrink(false).show_viewport(ui, |ui, view| {
        let origin = ui.max_rect().min;
        let width = ui.available_width();
        ui.allocate_space(vec2(width, PITCH * items.len() as f32 - 2.0));
        let place = |slot: f32| Rect::from_min_size(origin + vec2(0.0, PITCH * slot), vec2(width, ROW));
        let last = items.len() - 1;
        let index = |id: u64| items.iter().position(|i| i.id() == id);

        // The row that is carried, and the place where it would go.
        let pointer = ui.input(|i| i.pointer.latest_pos().filter(|_| i.pointer.any_down() || i.pointer.any_released()));
        let held = st.held.and_then(|(id, y)| Some((index(id)?, y))).zip(pointer).map(|((from, y), at)| {
            let slot = ((at.y - y - origin.y) / PITCH).clamp(0.0, last as f32);
            // As in Steam, a row that is let go beside the list goes back.
            (from, slot, if ui.clip_rect().x_range().contains(at.x) { slot.round() as usize } else { from })
        });
        if held.is_none() || ui.input(|i| i.key_pressed(Key::Escape)) {
            st.held = None;
        }

        // A row that had the keyboard has left the list: it goes to the row in its place.
        let focused = ui.memory(|m| m.focused());
        if let Some((id, part, at)) = st.focus.filter(|f| index(f.0).is_none() && focused.is_none_or(|id| id == parts(ui, f.0)[f.1])) {
            st.focus = Some((id, part, at.min(last)));
            ui.memory_mut(|m| m.request_focus(parts(ui, items[at.min(last)].id())[part]));
        }

        let first = (view.top() / PITCH - 1.0).max(0.0) as usize;
        let end = ((view.bottom() / PITCH).ceil() as usize + 1).min(items.len());
        let mut drawn: Vec<usize> = (first..end).collect();
        if let Some(i) = st.focus.and_then(|f| index(f.0)).filter(|i| !drawn.contains(i)) {
            drawn.insert(if i < first { 0 } else { drawn.len() }, i);
        }
        for &i in &drawn {
            let slot = match held {
                Some((from, ..)) if from == i => continue,
                Some((from, _, to)) if (from..=to).contains(&i) => i - 1,
                Some((from, _, to)) if (to..from).contains(&i) => i + 1,
                _ => i,
            };
            let slot = ui.ctx().animate_value_with_time(ui.scope_id().with(("slot", items[i].id())), slot as f32, if held.is_some() { 0.15 } else { 0.0 });
            row(ui, place(slot), items, i, names, st, can, picked.map(|p| p.contains(&items[i].id())), false, acts);
        }
        // Where the keyboard goes, the list follows.
        let focused = ui.memory(|m| m.focused());
        let focus = focused.and_then(|f| drawn.iter().find_map(|&i| Some((items[i].id(), parts(ui, items[i].id()).iter().position(|p| *p == f)?, i))));
        if let Some((.., i)) = focus.filter(|_| focus != st.focus) {
            ui.scroll_to_rect_animation(place(i as f32), None, egui::style::ScrollAnimation::none());
        }
        st.focus = focus;
        let Some((from, slot, to)) = held.filter(|_| st.held.is_some()) else { return };
        row(ui, place(slot), items, from, names, st, can, None, true, acts);
        if ui.input(|i| i.pointer.any_released()) {
            st.held = None;
            if to != from {
                acts.push(Act::Move(items[from].id(), items[to].id()));
            }
            return;
        }
        // Near an end of what is in sight the list goes on.
        let (seen, y) = (ui.clip_rect(), pointer.map_or(0.0, |p| p.y));
        let way = if y < seen.top() + 40.0 { 1.0 } else if y > seen.bottom() - 40.0 { -1.0 } else { 0.0 };
        if way != 0.0 {
            ui.scroll_with_delta_animation(vec2(0.0, way * 600.0 * ui.input(|i| i.stable_dt).min(0.05)), egui::style::ScrollAnimation::none());
        }
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        ui.ctx().request_repaint();
    });
}

/// One item. `lifted`: the pointer carries it.
#[allow(clippy::too_many_arguments)]
fn row(ui: &mut Ui, rect: Rect, items: &[Item], index: usize, names: &HashMap<u64, Cow<str>>, st: &mut State, can: Can, picked: Option<bool>, lifted: bool, acts: &mut Vec<Act>) {
    let item = &items[index];
    let (id, title, on) = (item.id(), &names[&item.id()], !item.sub.disabled);
    let resp = ui.interact(rect, ui.scope_id().with(("item", id)), if can.drag { Sense::click_and_drag() } else { Sense::click() });
    match picked {
        Some(on) => resp.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, on, title)),
        None => resp.widget_info(|| WidgetInfo::labeled(Role::Link, true, title)),
    }
    if resp.clicked() {
        acts.push(if picked.is_some() { Act::Pick(id) } else { Act::Open(id) });
    }
    if resp.drag_started_by(PointerButton::Primary)
        && let Some(from) = ui.input(|i| i.pointer.press_origin())
    {
        st.held = Some((id, from.y - rect.top()));
    }
    let p = ui.painter().clone();
    let hover = lifted || st.held.is_none() && ui.rect_contains_pointer(rect);
    if lifted {
        p.add(egui::Shadow { offset: [2, 2], blur: 12, spread: 0, color: Color32::BLACK }.as_shape(rect, 0));
    }
    // Steam's row is a fifth brighter in the hand.
    p.rect_filled(rect, SQUARE, if lifted { hex(0x2a2d35) } else { s::CARD });

    let y = rect.center().y;
    let spot = pos2(rect.left() + 19.0, y);
    if let Some(on) = picked {
        s::check_mark(&p, Rect::from_center_size(spot, Vec2::splat(22.0)), if on { 1.0 } else { 0.0 }, resp.hovered(), true);
    } else {
        let tip = if on { t!("Disable Locally") } else { t!("Enable Locally") };
        if tick(ui, id, spot, on, title, can.change).on_hover_text(tip).clicked() {
            acts.push(Act::Turn(vec![id], !on));
        }
    }
    let mut left = rect.left() + 42.0;
    if can.drag {
        left = s::line(&p, pos2(left, y), Align::Min, &format!("{}.", item.place + 1), w::font(16.0), s::TEXT_DIM).right().max(left + 16.0) + 8.0;
    }

    // As wide as the picture is at 48 points of height, between 48 and 84.
    let preview = item.about.and_then(|a| a.entry.preview.as_deref());
    let wide = preview.and_then(|url| w::first_texture(ui, &[url], vec2(84.0, 48.0)).1).map_or(48.0, |t| (48.0 * t.size.x / t.size.y.max(1.0)).clamp(48.0, 84.0));
    let place = Rect::from_min_size(pos2(left, y - 24.0), vec2(wide, 48.0));
    p.rect_filled(place, SQUARE, Color32::BLACK);
    if let Some(url) = preview {
        w::paint_cover(ui, place, url, SQUARE);
    }
    let left = place.right() + 7.0;

    // The cross at the right, and beside it what the list is sorted by.
    let mut right = rect.right() - 12.0;
    if picked.is_none() {
        let spot = Rect::from_center_size(pos2(right - 18.0, y), Vec2::splat(36.0));
        let off = ui.interact(spot, resp.id.with("off"), Sense::click());
        off.widget_info(|| WidgetInfo::labeled(Role::Button, true, t!("Unsubscribe")));
        p.rect_filled(spot, 2.0, if off.hovered() { hex(0x464d58) } else { sunken() });
        glyphs::paint(ui, spot.shrink(11.0), glyphs::CLOSE, LABEL);
        s::focus(ui, &off, spot, 2.0);
        if off.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(t!("Unsubscribe")).clicked() {
            acts.push(Act::Leave(id));
        }
        right = spot.left() - 28.0;
    }
    let time = |t: u64| if t > subscriptions::PLACED.into() { web_parts::exact(t) } else { String::new() };
    let value = match st.sort {
        Sort::Subscribed => time(item.sub.since.into()),
        Sort::Updated => time(item.updated()),
        _ if item.size() > 0 => ui::bytes_short(item.size(), 2),
        _ => String::new(),
    };
    let end = s::line(&p, pos2(right, y), Align::Max, &value, w::font(12.0), s::TEXT_DIM).left() - 12.0;
    let grip = Rect::from_center_size(pos2(rect.left() + 0.6 * rect.width() + 12.0, y), Vec2::splat(24.0));
    let end = if can.drag { end.min(grip.left() - 8.0) } else { end };

    // The name, the items that it needs, and its tags.
    let needs = || item.needs().iter().map(|n| names.get(n).map_or_else(|| t!("[Not Subscribed: {id}]", id = n), |t| t!("\"{name}\"|needed item", name = t))).collect::<Vec<_>>().join(", ");
    let mut lines = Vec::new();
    if !item.needs().is_empty() {
        lines.push(t!("Depends on: {list}", list = needs()));
    }
    if !item.tags().is_empty() {
        let mut tags = item.tags().to_vec();
        tags.sort();
        lines.push(t!("Tags: {list}", list = tags.join(", ")));
    }
    let mut line_y = y - 10.0 * lines.len() as f32;
    let name = s::cut(&p, title, w::font_medium(13.0), LABEL, end - left);
    let name = s::galley(&p, pos2(left, line_y), Align::Min, name, if resp.hovered() { Color32::WHITE } else { LABEL });
    let about = item.about.map(|a| a.entry.description.trim()).unwrap_or_default();
    let more = ui.interact(name.union(place), resp.id.with("about"), Sense::hover());
    if !about.is_empty() {
        more.on_hover_text(format!("{title}\n{about}…"));
    }
    line_y += 20.0;
    for (i, text) in lines.iter().enumerate() {
        let cut = s::cut(&p, text, w::font(12.0), GREY, (end - left).min(280.0));
        let at = s::galley(&p, pos2(left, line_y), Align::Min, cut, GREY);
        ui.interact(at, resp.id.with(("line", i)), Sense::hover()).on_hover_text(text);
        line_y += 20.0;
    }

    if can.drag {
        let faint = if lifted { 1.0 } else if hover { 0.5 } else { 0.1 };
        if let Some(to) = carry(ui, grip, id, index, items.len(), faint) {
            acts.push(Act::Move(id, items[to].id()));
        }
    }
    s::focus(ui, &resp, rect.shrink(2.0), 2.0);
    let resp = resp.on_hover_cursor(if can.drag { egui::CursorIcon::Grab } else { egui::CursorIcon::PointingHand });
    let moves = can.change && picked.is_none() && items.len() > 1;
    if !moves && item.here.is_none() {
        return;
    }
    resp.context_menu(|ui| {
        if moves {
            // Of the whole list, which a filter may not show.
            for (label, end) in [(t!("Move to Top of Load Order"), 0), (t!("Move to Bottom of Load Order"), usize::MAX)] {
                if s::menu_item(ui, label).clicked() {
                    acts.push(Act::End(id, end));
                    ui.close();
                }
            }
        }
        if let Some(here) = item.here
            && s::menu_item(ui, t!("Open folder")).clicked()
        {
            local::open_folder(&here.folder);
            ui.close();
        }
    });
}

/// The three lines that say that a row can be moved. With the keyboard on them
/// the arrow keys move it, Home and End take it to the ends: the new place.
fn carry(ui: &Ui, grip: Rect, item: u64, index: usize, count: usize, faint: f32) -> Option<usize> {
    let id = ui.scope_id().with(("grip", item));
    // The pointer drags the row itself.
    let resp = ui.interact(grip, id, Sense::focusable_noninteractive());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, t!("Drag to change the order")));
    glyphs::paint(ui, grip.shrink(4.0), glyphs::GRIP, LABEL.gamma_multiply(if resp.has_focus() { 1.0 } else { faint }));
    s::focus(ui, &resp, grip, 2.0);
    if !resp.has_focus() {
        return None;
    }
    ui.memory_mut(|m| m.set_focus_lock_filter(id, egui::EventFilter { vertical_arrows: true, ..Default::default() }));
    let to = ui.input(|i| match () {
        _ if i.key_pressed(Key::ArrowUp) => index.checked_sub(1),
        _ if i.key_pressed(Key::ArrowDown) => Some(index + 1),
        _ if i.key_pressed(Key::Home) => Some(0),
        _ if i.key_pressed(Key::End) => Some(count - 1),
        _ => None,
    });
    to.filter(|to| *to != index && *to < count)
}

#[cfg(test)]
mod tests {
    use super::super::tests::{APP, Bench};
    use super::*;
    use client::hub::FileEntry;
    use egui::Event;
    use std::cell::Cell;

    thread_local! {
        /// Steam runs, for the tests of this thread.
        pub(super) static LOCKED: Cell<bool> = const { Cell::new(false) };
    }

    const ME: u32 = 5;

    /// An item from Steam: 1 is the oldest subscription.
    fn item(id: u64, title: &str, needs: &[u64]) -> Subscribed {
        let entry = FileEntry { id, title: title.into(), size: (10 - id % 10) << 20, updated: 86_400 * (id % 10 + 3), tags: vec![format!("Kind {}", id % 2)], ..Default::default() };
        Subscribed { entry, since: 1_000 + id as u32, needs: needs.to_vec(), by_game: false }
    }

    fn five() -> Vec<Subscribed> {
        vec![item(5, "Echo", &[]), item(4, "delta", &[9]), item(3, "Charlie", &[]), item(2, "Bravo", &[4]), item(1, "Alpha", &[])]
    }

    /// The page of a game with these subscriptions. The first two are installed.
    fn page(items: Vec<Subscribed>) -> Bench {
        LOCKED.set(false);
        let mut bench = Bench::new(PropTab::Workshop);
        bench.game().categories = vec![30];
        bench.state.steam_id = 76_561_197_960_265_728 + u64::from(ME);
        bench.state.subscriptions.insert(APP, items);
        let record = r#""AppWorkshop" { "WorkshopItemsInstalled" { "1" { "size" "3145728" "timeupdated" "99" } "2" { "size" "1048576" "timeupdated" "98" } } }"#;
        let mut bench = bench.with_file("subscriptions", "workshop/appworkshop_7.acf", record);
        bench.local.steam_root = bench.local.games[0].library.clone();
        bench.settle();
        bench.sent.clear();
        bench
    }

    impl Bench {
        /// The list as it is kept: the items, a minus before those that are off.
        fn kept(&self) -> Vec<i64> {
            subscriptions::load(&self.local.steam_root, ME, APP).iter().map(|s| if s.disabled { -(s.id as i64) } else { s.id as i64 }).collect()
        }

        /// The names in the list from top to bottom.
        fn names(&self) -> Vec<String> {
            let known = &self.state.subscriptions[&APP];
            let mut names: Vec<(f32, String)> = window::texts(&self.shapes).into_iter().filter(|t| known.iter().any(|k| k.entry.title == t.0)).map(|t| (t.1.top(), t.0)).collect();
            names.sort_by(|a, b| a.0.total_cmp(&b.0));
            names.into_iter().map(|n| n.1).collect()
        }

        /// Whether the page has these words, in a longer text too.
        fn says(&self, text: &str) -> bool {
            window::texts(&self.shapes).iter().any(|t| t.0.contains(text))
        }

        fn state(&mut self) -> &mut State {
            &mut self.library.props.as_mut().unwrap().steam.workshop
        }

        /// The middle of the check box of a row.
        fn tick_of(&self, name: &str) -> Pos2 {
            pos2(221.0 + 19.0, self.row_of(name))
        }

        fn row_of(&self, name: &str) -> f32 {
            // One line under the name, or two.
            let known = self.state.subscriptions[&APP].iter().find(|k| k.entry.title == name).unwrap();
            self.text(name).center().y + if known.needs.is_empty() { 10.0 } else { 20.0 }
        }

        fn focus(&self) -> Option<Rect> {
            let id = self.egui.memory(|m| m.focused())?;
            self.egui.read_response(id).map(|r| r.rect)
        }

        fn button(&mut self, at: Pos2, pressed: bool) {
            self.frame(vec![Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Default::default() }]);
        }

        /// Takes a row at its picture and lets it go over there.
        fn pull(&mut self, name: &str, to: f32) {
            let from = pos2(self.text(name).left() - 30.0, self.row_of(name));
            self.drag(from, pos2(from.x, to));
        }

        fn drag(&mut self, from: Pos2, to: Pos2) {
            self.frame(vec![Event::PointerMoved(from)]);
            self.button(from, true);
            for k in 1..=5 {
                self.frame(vec![Event::PointerMoved(from + (to - from) * k as f32 / 5.0)]);
            }
            self.button(to, false);
            self.settle();
        }

        /// Steam's answer is not there yet, and what the page knew is gone.
        fn without_answer(&mut self) {
            self.state.subscriptions.clear();
            self.settle();
            self.sent.clear();
        }

        /// The items that stand there by their number, because their name isn't known.
        fn numbers(&self) -> Vec<String> {
            window::texts(&self.shapes).into_iter().map(|t| t.0).filter(|t| t.starts_with('#')).collect()
        }

        /// Tab until something of this size has the keyboard.
        fn tab_to(&mut self, size: f32) -> Rect {
            for _ in 0..60 {
                self.key(Key::Tab, Default::default());
                if let Some(rect) = self.focus().filter(|r| r.size() == Vec2::splat(size)) {
                    return rect;
                }
            }
            panic!("nothing of {size} gets the keyboard");
        }
    }

    #[test]
    fn the_list_is_asked_for_once_and_again_after_a_change() {
        let mut bench = page(five());
        let asked = |bench: &mut Bench| std::mem::take(&mut bench.sent).iter().filter(|c| matches!(c, Command::LoadSubscriptions { app_id: APP, .. })).count();
        assert_eq!(asked(&mut bench), 0, "it was asked for when the page opened");
        bench.state.apply(&client::Event::WorkshopChanged { on: vec![], off: vec![5] });
        bench.state.apply(&client::Event::WorkshopChangeDone { on: 0, off: 1, failed: 0, why: String::new() });
        bench.settle();
        assert_eq!(asked(&mut bench), 1);
        assert_eq!(bench.names(), ["delta", "Charlie", "Bravo", "Alpha"], "what was left is gone at once");
    }

    #[test]
    fn a_tick_turns_one_item_off_and_on_and_reaches_the_game() {
        let mut bench = page(five());
        assert_eq!(bench.names(), ["Echo", "delta", "Charlie", "Bravo", "Alpha"], "the newest first, as Steam has it");
        assert!(bench.kept().is_empty(), "nothing is written before there is a choice");
        let at = bench.tick_of("Charlie");
        bench.click(at);
        assert_eq!(bench.kept(), [5, 4, -3, 2, 1]);
        assert!(matches!(&bench.sent[..], [Command::SubscriptionsSaved { app_id: APP }]), "{:?}", bench.sent);
        assert!(bench.went.is_empty(), "the row itself stays closed");
        // A window that opens later, or another start of Aurora, reads the
        // same, and so does the game after a move to another library.
        bench.library.props = Some(Props { app: APP, tab: PropTab::Workshop, ..Default::default() });
        bench.local.games[0].library = bench.local.games[0].library.join("another");
        bench.settle();
        bench.click(at);
        assert_eq!(bench.kept(), [5, 4, 3, 2, 1]);
    }

    #[test]
    fn a_row_is_dragged_to_its_place() {
        let mut bench = page(five());
        let (top, third) = (bench.row_of("Echo"), bench.row_of("Charlie"));
        bench.pull("Echo", third);
        assert_eq!(bench.kept(), [4, 3, 5, 2, 1]);
        assert_eq!(bench.names(), ["delta", "Charlie", "Echo", "Bravo", "Alpha"]);
        bench.pull("Bravo", top - 200.0);
        assert_eq!(bench.kept(), [2, 4, 3, 5, 1], "over the edge is the end of the list");
        // Beside the list it goes back, as in Steam.
        bench.drag(pos2(bench.text("Bravo").left() - 30.0, bench.row_of("Bravo")), pos2(60.0, third));
        assert_eq!(bench.kept(), [2, 4, 3, 5, 1]);
        bench.pull("Bravo", top + 15.0);
        assert_eq!((bench.kept(), bench.went.len()), (vec![2, 4, 3, 5, 1], 0), "back in its place nothing happens");
        // Escape puts it back, and the window stays.
        let at = pos2(bench.text("Echo").left() - 30.0, bench.row_of("Echo"));
        bench.frame(vec![Event::PointerMoved(at)]);
        bench.button(at, true);
        bench.frame(vec![Event::PointerMoved(at - vec2(0.0, 160.0))]);
        bench.frame(vec![]);
        assert!(bench.state().held.is_some());
        bench.escape();
        assert!(bench.state().held.is_none());
        bench.button(at, false);
        assert_eq!(bench.kept(), [2, 4, 3, 5, 1]);
        assert!(!bench.left);
        // Nothing can be moved in another order, or in a part of the list.
        bench.state().sort = Sort::Name;
        bench.settle();
        bench.pull("Alpha", third);
        assert_eq!(bench.kept(), [2, 4, 3, 5, 1]);
    }

    #[test]
    fn the_keyboard_moves_a_row_and_stays_on_it() {
        let mut bench = page((1..=60).rev().map(|id| item(id, &format!("Item {id}"), &[])).collect());
        let first = bench.tab_to(24.0);
        for _ in 0..30 {
            bench.key(Key::ArrowDown, Default::default());
        }
        let place = |bench: &Bench| bench.kept().iter().position(|id| *id == 60);
        assert_eq!(place(&bench), Some(30));
        bench.settle();
        let now = bench.focus().expect("the grip keeps the keyboard");
        assert!(now.size() == first.size() && (first.top()..bench.size.y).contains(&now.top()), "in sight: {now:?}");
        bench.key(Key::End, Default::default());
        assert_eq!(place(&bench), Some(59));
        bench.key(Key::ArrowDown, Default::default());
        assert_eq!(place(&bench), Some(59));
        bench.settle();
        bench.key(Key::Home, Default::default());
        assert_eq!(place(&bench), Some(0));
        bench.key(Key::ArrowUp, Default::default());
        assert_eq!((place(&bench), bench.focus().is_some()), (Some(0), true));
    }

    #[test]
    fn steams_list_sorts_and_filters() {
        let mut bench = page(five());
        bench.click(bench.tick_of("Bravo"));
        for (sort, names) in [
            (Sort::Name, &["Alpha", "Bravo", "Charlie", "delta", "Echo"][..]),
            (Sort::Subscribed, &["Echo", "delta", "Charlie", "Bravo", "Alpha"]),
            (Sort::Updated, &["Echo", "delta", "Charlie", "Bravo", "Alpha"]),
            // What is installed has the size it takes: 3 MB for Alpha, 1 for Bravo.
            (Sort::Size, &["Charlie", "delta", "Echo", "Alpha", "Bravo"]),
            (Sort::Enabled, &["Echo", "delta", "Charlie", "Alpha"]),
            (Sort::Disabled, &["Bravo"]),
            // Bravo needs delta, which is there. Nobody has item 9.
            (Sort::Missing, &["delta"]),
            (Sort::LoadOrder, &["Echo", "delta", "Charlie", "Bravo", "Alpha"]),
        ] {
            bench.state().sort = sort;
            bench.settle();
            assert_eq!(bench.names(), names, "{sort:?}");
        }
        assert!(bench.has("Depends on: [Not Subscribed: 9]") && bench.has("Depends on: \"delta\""));
        // By name, by tag, and by number.
        for (q, names) in [("CHAR", &["Charlie"][..]), ("kind 0", &["delta", "Bravo"]), ("5", &["Echo"]), ("nothing", &[])] {
            bench.library.props.as_mut().unwrap().ws_search = q.into();
            bench.settle();
            assert_eq!(bench.names(), names, "{q}");
        }
        assert!(bench.has("No items match your search."));
    }

    #[test]
    fn the_advanced_options_change_what_the_list_shows() {
        let mut bench = page(five());
        bench.size = vec2(842.0, 1200.0);
        bench.settle();
        assert!(!bench.has("Find Best Load Order"));
        bench.click(bench.text("Show Advanced Options").center());
        bench.library.props.as_mut().unwrap().ws_search = "kind 0".into();
        bench.settle();
        bench.click(bench.text("Disable Filtered").center());
        assert_eq!(bench.kept(), [5, -4, 3, -2, 1], "only those that are shown");
        bench.library.props.as_mut().unwrap().ws_search.clear();
        bench.settle();
        bench.click(bench.text("Find Best Load Order").center());
        assert_eq!(bench.kept(), [1, -4, -2, 3, 5], "the oldest first, and Bravo after delta");
        bench.click(bench.text("Enable Filtered").center());
        assert_eq!(bench.kept(), [1, 4, 2, 3, 5]);

        // The question names the number and the size: 3 and 1 MB are here, Steam says 7, 6 and 5 for the others.
        bench.sent.clear();
        bench.click(bench.text("Unsubscribe from all").center());
        assert!(bench.has("Unsubscribe from 5 items?") && bench.has("Items: 5. Size: 22 MB."), "{:?}", window::texts(&bench.shapes));
        assert!(bench.sent.is_empty());
        bench.click(bench.text("Cancel").center());
        assert!(bench.sent.is_empty() && !bench.has("Unsubscribe from 5 items?"));
        // Buttons of a setting are side by side, or one over the other where there is no room.
        let places = |bench: &Bench| ["Enable Filtered", "Disable Filtered", "Download subscribed items", "Unsubscribe from all"].map(|b| bench.text(b));
        let [on, off, first, last] = places(&bench);
        assert!(on.right() + 30.0 < off.left() && on.center().y == off.center().y, "{on:?} {off:?}");
        assert!(first.bottom() < last.top(), "{first:?} {last:?}");
        bench.size.x = 1268.0;
        bench.settle();
        let [.., first, last] = places(&bench);
        assert!(first.right() + 30.0 < last.left() && first.center().y == last.center().y, "{first:?} {last:?}");
        bench.click(bench.text("View Collections").center());
        assert_eq!(bench.went, [format!("user_files {}/collections/{APP}", bench.state.steam_id)]);
        bench.click(bench.text("Unsubscribe from all").center());
        bench.click(bench.text("Unsubscribe").center());
        let [Command::WorkshopChange { change, .. }] = &bench.sent[..] else { panic!("{:?}", bench.sent) };
        assert_eq!(*change, Change::Leave(vec![1, 2, 3, 4, 5]));
    }

    #[test]
    fn several_items_are_picked_by_hand() {
        let mut bench = page(five());
        bench.size = vec2(842.0, 1200.0);
        bench.settle();
        bench.click(bench.text("Show Advanced Options").center());
        bench.click(bench.text("Select").center());
        assert!(bench.has("Select all") && bench.has("Unsubscribe selected (0)"));
        for name in ["Echo", "Alpha"] {
            bench.click(bench.text(name).center());
        }
        // A question about all of them that is answered with no changes nothing.
        bench.click(bench.text("Unsubscribe from all").center());
        assert!(bench.has("Unsubscribe from 5 items?"));
        bench.click(bench.text("Cancel").center());
        bench.click(bench.text("Unsubscribe selected (2)").center());
        bench.click(bench.text("Unsubscribe").center());
        let [Command::WorkshopChange { change, .. }] = &bench.sent[..] else { panic!("{:?}", bench.sent) };
        assert_eq!(*change, Change::Leave(vec![1, 5]));
        assert!(!bench.has("Select all"));
    }

    #[test]
    fn while_steam_runs_the_list_is_only_shown() {
        let mut bench = page(five());
        LOCKED.set(true);
        bench.settle();
        assert!(bench.says("Close the official Steam client to change these."));
        bench.click(bench.tick_of("Charlie"));
        bench.pull("Echo", bench.row_of("Bravo"));
        assert!(bench.kept().is_empty() && !bench.sent.iter().any(|c| matches!(c, Command::SubscriptionsSaved { .. })));
        LOCKED.set(false);
    }

    #[test]
    fn a_right_click_opens_a_menu_only_where_it_has_an_entry() {
        let mut bench = page(five());
        bench.size.y = 1200.0;
        bench.settle();
        let open = |bench: &mut Bench, name: &str| {
            let at = pos2(bench.text(name).left() + 5.0, bench.row_of(name) + 25.0);
            bench.frame(vec![Event::PointerMoved(at)]);
            for pressed in [true, false] {
                bench.frame(vec![Event::PointerButton { pos: at, button: PointerButton::Secondary, pressed, modifiers: Default::default() }]);
            }
            bench.settle();
            let open = egui::Popup::is_any_open(&bench.egui);
            bench.escape();
            open
        };
        assert!(open(&mut bench, "Echo"));
        // Then only the folder is left, and only Alpha and Bravo have one.
        LOCKED.set(true);
        bench.settle();
        assert_eq!((open(&mut bench, "Echo"), open(&mut bench, "Alpha")), (false, true));
        LOCKED.set(false);
    }

    #[test]
    fn the_keyboard_reaches_every_row_and_the_list_follows() {
        let mut bench = page((1..=30).rev().map(|id| item(id, &format!("Item {id}"), &[])).collect());
        bench.tab_to(22.0);
        // From the tick of the first row to that of the last one, and back.
        for (way, off) in [(egui::Modifiers::NONE, vec![-1]), (egui::Modifiers::SHIFT, vec![-30, -1])] {
            for _ in 0..4 * 29 {
                bench.key(Key::Tab, way);
                // The list moves some frames later, and `focus` lags behind by one.
                bench.settle();
                let at = bench.focus().expect("something has the keyboard");
                let list = bench.text("Filter:").center().y + 38.0..=bench.size.y - 24.0;
                assert!(list.contains(&at.top()) && list.contains(&at.bottom()), "{at:?} is in sight: {list:?}");
            }
            assert_eq!(bench.focus().map(|r| r.size()), Some(Vec2::splat(22.0)));
            bench.key(Key::Space, Default::default());
            assert_eq!(bench.kept().into_iter().filter(|id| *id < 0).collect::<Vec<_>>(), off);
        }
    }

    #[test]
    fn the_keyboard_goes_to_the_row_that_takes_the_place() {
        let mut bench = page(five());
        bench.state().sort = Sort::Enabled;
        bench.settle();
        let at = bench.tab_to(22.0);
        for (left, names) in [(vec![-5], &["delta", "Charlie", "Bravo", "Alpha"][..]), (vec![-5, -4], &["Charlie", "Bravo", "Alpha"])] {
            bench.key(Key::Space, Default::default());
            bench.settle();
            assert_eq!(bench.kept().into_iter().filter(|id| *id < 0).collect::<Vec<_>>(), left);
            assert_eq!((bench.names(), bench.focus()), (names.iter().map(|n| n.to_string()).collect(), Some(at)));
        }
    }

    #[test]
    fn nothing_is_said_and_nothing_can_be_changed_before_steam_answers() {
        let mut bench = page(five());
        bench.size = vec2(842.0, 1200.0);
        bench.without_answer();
        bench.click(bench.text("Show Advanced Options").center());
        let none = "You're not subscribed to any Workshop items for this game.";
        assert!(bench.has("Loading…") && bench.numbers().is_empty() && !bench.has(none));
        for button in ["Find Best Load Order", "Disable Filtered", "Unsubscribe from all"] {
            bench.click(bench.text(button).center());
        }
        assert!(bench.sent.is_empty() && bench.kept().is_empty());
        bench.state.subscriptions.insert(APP, vec![]);
        bench.settle();
        assert!(bench.has(none) && !bench.has("Loading…"));
    }

    #[test]
    fn a_tick_without_an_answer_leaves_the_order_to_steam() {
        let mut bench = page(five());
        bench.state.subscription_errors.insert(APP, "busy".into());
        bench.without_answer();
        assert_eq!(bench.numbers(), ["#1", "#2"]);
        bench.click(pos2(240.0, bench.text("#1").center().y));
        assert_eq!(bench.kept(), [-1, 2]);
        // What an item depends on is not known either, so nothing is put in order for it.
        bench.size = vec2(842.0, 1200.0);
        bench.settle();
        bench.click(bench.text("Show Advanced Options").center());
        bench.click(bench.text("Find Best Load Order").center());
        assert_eq!(bench.kept(), [-1, 2]);
        bench.state.apply(&client::Event::Subscriptions { app_id: APP, result: Ok(five()) });
        bench.settle();
        assert_eq!(bench.names(), ["Echo", "delta", "Charlie", "Bravo", "Alpha"]);
        bench.click(bench.tick_of("Echo"));
        assert_eq!(bench.kept(), [-5, 4, 3, 2, -1]);
        // An order that was made by hand without an answer stays, for an item
        // too that only the folder has.
        std::fs::remove_dir_all(bench.local.steam_root.join("userdata")).unwrap();
        bench.state.subscription_errors.insert(APP, "busy".into());
        bench.without_answer();
        let from = bench.text("#2").left_center() - vec2(30.0, 0.0);
        bench.drag(from, pos2(from.x, bench.text("#1").center().y));
        assert_eq!(bench.kept(), [2, 1]);
        bench.drag(from, pos2(from.x, bench.text("#2").center().y));
        assert_eq!(bench.kept(), [1, 2]);
        bench.state.apply(&client::Event::Subscriptions { app_id: APP, result: Ok(five()) });
        bench.settle();
        assert_eq!(bench.names(), ["Alpha", "Bravo", "Charlie", "delta", "Echo"]);
    }

    #[test]
    fn without_an_answer_the_last_list_and_the_installed_items_are_there() {
        let mut bench = page(five());
        bench.click(bench.tick_of("Echo"));
        bench.state.apply(&client::Event::Subscriptions { app_id: APP, result: Err("busy".into()) });
        bench.settle();
        assert!(bench.says("Steam did not send your subscriptions: busy. This is the list as this computer last had it."));
        assert_eq!(bench.names(), ["Echo", "delta", "Charlie", "Bravo", "Alpha"], "a failure takes nothing away");
        // No names now, but the order and what is off.
        bench.without_answer();
        assert_eq!(bench.numbers(), ["#5", "#4", "#3", "#2", "#1"]);
        assert_eq!(bench.kept(), [-5, 4, 3, 2, 1]);
        // Another account has made no choice here: what is installed stands there.
        bench.state.steam_id += 1;
        bench.state.subscription_errors.clear();
        bench.state.link = client::Link::Offline;
        bench.settle();
        assert!(bench.says("You are offline. This is the list as this computer last had it."));
        assert!(bench.has("#1") && bench.has("#2") && !bench.has("#5"));
    }

    #[test]
    fn a_list_that_cannot_be_saved_stays_as_it_is() {
        let mut bench = page(five());
        let file = bench.local.steam_root.join(format!("userdata/{ME}/ugc/{APP}_subscriptions.vdf"));
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "\"subscribedfiles\" {").unwrap();
        bench.settle();
        bench.click(bench.tick_of("Charlie"));
        assert!(bench.sent.is_empty(), "the game is not told of what did not happen");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "\"subscribedfiles\" {");
    }

    #[test]
    fn items_that_the_game_looks_after_are_not_shown_and_not_lost() {
        let mut items = five();
        items[1].by_game = true;
        let mut bench = page(items);
        assert_eq!(bench.names(), ["Echo", "Charlie", "Bravo", "Alpha"]);
        bench.pull("Echo", bench.row_of("Charlie"));
        assert_eq!(bench.kept(), [4, 3, 5, 2, 1]);
    }
}
