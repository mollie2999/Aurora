//! Store: search-as-you-type game suggestions for the Store search box,
//! adapted from upstream work by `madonchik123` (PR #116 `918e2b2`).

use super::{Load, Shared, Store, View, query_card};
use egui::{CornerRadius, Margin, Rect, Sense, Stroke, Ui, pos2, vec2};
use extensions::Ctx;
use i18n::t;
use store::Item;
use store::query::{Filters, Sort};
use ui::{Theme, icons, widgets as w};

/// How long typing has to pause before asking Steam.
const PAUSE: f64 = 0.3;
/// How many games to show while typing.
const SHOWN: usize = 8;
/// Maximum number of recent searches remembered locally.
pub(super) const MAX_RECENT_SEARCHES: usize = 5;
/// Maximum length (in Unicode scalar values) of each remembered recent search.
pub(super) const MAX_RECENT_SEARCH_CHARS: usize = 128;
/// How many popular/discounted games to show on empty focus.
const EMPTY_ITEMS_SHOWN: usize = 4;
/// How long to wait before retrying a failed empty-focus suggestion fetch.
const EMPTY_RETRY_COOLDOWN: std::time::Duration = std::time::Duration::from_secs(30);
/// Minimum wait before retrying a failed empty-focus suggestion fetch on reopen.
const EMPTY_MIN_RETRY_COOLDOWN: std::time::Duration = std::time::Duration::from_secs(5);

enum EmptyPick {
    Recent(String),
    App(model::AppId),
}

#[derive(Default)]
pub(crate) struct Suggest {
    /// The text and when it last changed.
    typed: String,
    since: f64,
    /// The text asked about, and Steam's answer.
    asked: Option<(String, Shared<Vec<Item>>)>,
    /// The last answer that arrived (shown while a newer one loads).
    last: Option<(String, Vec<Item>)>,
    /// Last queries submitted from the Store search bar (most recent first).
    pub recent_searches: Vec<String>,
    /// Cached empty-focus suggestions from `StoreClient::query`.
    popular: Option<Shared<Vec<Item>>>,
    popular_failed_at: Option<std::time::Instant>,
    discounted: Option<Shared<Vec<Item>>>,
    discounted_failed_at: Option<std::time::Instant>,
    /// Retry failed empty-focus suggestions when the dropdown transitions open.
    retry_empty_on_open: bool,
    /// The store's own search box: the dropdown is open, this row is picked.
    pub open: bool,
    pub sel: Option<usize>,
    /// Number of rows rendered in the dropdown on the previous frame (for arrow keys).
    last_rows: usize,
}

impl Suggest {
    pub(super) fn remember_search(&mut self, query: &str) {
        let q = query.trim();
        if q.is_empty() {
            return;
        }
        let bounded: String = q.chars().take(MAX_RECENT_SEARCH_CHARS).collect();
        let bounded = bounded.trim_end();
        if bounded.is_empty() {
            return;
        }
        self.recent_searches.retain(|existing| model::cmp_ignore_case(existing, bounded) != std::cmp::Ordering::Equal);
        self.recent_searches.insert(0, bounded.to_string());
        self.recent_searches.truncate(MAX_RECENT_SEARCHES);
    }

    pub(super) fn set_recent_searches(&mut self, saved: Vec<String>) {
        self.recent_searches.clear();
        for q in saved.into_iter().rev() {
            self.remember_search(&q);
        }
    }

    pub(super) fn set_open(&mut self, open: bool) {
        if open && !self.open {
            self.retry_empty_on_open = true;
        }
        self.open = open;
        if !open {
            self.last_rows = 0;
        }
    }

    pub(super) fn clear_cache(&mut self) {
        self.asked = None;
        self.last = None;
        self.popular = None;
        self.popular_failed_at = None;
        self.discounted = None;
        self.discounted_failed_at = None;
        self.retry_empty_on_open = false;
    }
}

fn should_fetch_slot(
    slot: &Option<Shared<Vec<Item>>>,
    failed_at: &mut Option<std::time::Instant>,
    now: std::time::Instant,
    cooldown: std::time::Duration,
    min_cooldown: std::time::Duration,
    force_retry: bool,
) -> bool {
    let Some(slot) = slot else {
        *failed_at = None;
        return true;
    };
    let Ok(guard) = slot.lock() else {
        *failed_at = None;
        return true;
    };
    match &*guard {
        Load::Ready(_) | Load::Loading => {
            *failed_at = None;
            false
        }
        Load::Failed(_) => {
            let effective = if force_retry { min_cooldown } else { cooldown };
            match *failed_at {
                None => {
                    *failed_at = Some(now);
                    false
                }
                Some(t) if now.saturating_duration_since(t) >= effective => {
                    *failed_at = None;
                    true
                }
                Some(_) => false,
            }
        }
    }
}

fn slot_state(slot: &Option<Shared<Vec<Item>>>) -> (Vec<Item>, bool) {
    let Some(slot) = slot else { return (Vec::new(), false) };
    let Ok(guard) = slot.lock() else {
        return (Vec::new(), false);
    };
    match &*guard {
        Load::Ready(v) => (v.clone(), false),
        Load::Loading => (Vec::new(), true),
        Load::Failed(_) => (Vec::new(), false),
    }
}

impl Store {
    /// Games matching `query` (what's ready so far: `None` before the
    /// first answer). Asks Steam once typing has paused; content the user
    /// chose to hide is left out.
    pub(crate) fn suggestions_for(&mut self, ctx: &Ctx, query: &str, now: f64) -> Option<Vec<Item>> {
        let q = query.trim();
        if q.chars().count() < 2 || !self.sync_locale(ctx) {
            return None;
        }
        if self.suggest.typed != q {
            self.suggest.typed = q.to_string();
            self.suggest.since = now;
        }
        if now - self.suggest.since >= PAUSE && self.suggest.asked.as_ref().is_none_or(|(a, _)| a != q) {
            let (api, qq) = (self.api.clone(), q.to_string());
            let slot = self.fetch(async move { api.search(&qq).await });
            self.suggest.asked = Some((q.to_string(), slot));
        } else if now - self.suggest.since < PAUSE {
            self.egui.request_repaint_after(std::time::Duration::from_secs_f64(PAUSE - (now - self.suggest.since) + 0.02));
        }
        if let Some((a, slot)) = &self.suggest.asked {
            if let Load::Ready(v) = &*slot.lock().unwrap() {
                self.suggest.last = Some((a.clone(), v.clone()));
            }
        }
        let (_, items) = self.suggest.last.clone()?;
        let shown: Vec<Item> = items.into_iter().filter(|i| self.safe(i.app_id) != Some(false)).take(SHOWN).collect();
        self.flush_ratings();
        Some(shown)
    }

    /// Cached empty-focus suggestions: recent local queries plus popular and
    /// discounted games fetched once per locale via `StoreClient::query`.
    fn empty_suggestions(&mut self, ctx: &Ctx) -> (Vec<String>, Vec<Item>, Vec<Item>, bool) {
        let recent = self.suggest.recent_searches.clone();
        if !self.sync_locale(ctx) {
            return (recent, Vec::new(), Vec::new(), false);
        }
        let now_inst = std::time::Instant::now();
        let force_retry = std::mem::take(&mut self.suggest.retry_empty_on_open);
        if should_fetch_slot(&self.suggest.popular, &mut self.suggest.popular_failed_at, now_inst, EMPTY_RETRY_COOLDOWN, EMPTY_MIN_RETRY_COOLDOWN, force_retry) {
            let api = self.api.clone();
            let f = Filters { sort: Sort::TopSellers, ..Default::default() };
            self.suggest.popular = Some(self.fetch(async move {
                api.query(&f, 0, EMPTY_ITEMS_SHOWN as u32 + 2)
                    .await
                    .map(|(items, _)| items.into_iter().map(query_card).collect())
            }));
        }
        if should_fetch_slot(&self.suggest.discounted, &mut self.suggest.discounted_failed_at, now_inst, EMPTY_RETRY_COOLDOWN, EMPTY_MIN_RETRY_COOLDOWN, force_retry) {
            let api = self.api.clone();
            let f = Filters { sort: Sort::TopSellers, only_discounted: true, ..Default::default() };
            self.suggest.discounted = Some(self.fetch(async move {
                api.query(&f, 0, EMPTY_ITEMS_SHOWN as u32 * 2)
                    .await
                    .map(|(items, _)| items.into_iter().map(query_card).collect())
            }));
        }
        if let Some(wait) = [self.suggest.popular_failed_at, self.suggest.discounted_failed_at]
            .into_iter()
            .flatten()
            .map(|t| EMPTY_RETRY_COOLDOWN.saturating_sub(now_inst.saturating_duration_since(t)))
            .min()
            && !wait.is_zero()
        {
            self.egui.request_repaint_after(wait);
        }
        let (pop_raw, pop_loading) = slot_state(&self.suggest.popular);
        let (disc_raw, disc_loading) = slot_state(&self.suggest.discounted);
        let popular: Vec<Item> = pop_raw
            .into_iter()
            .filter(|i| self.safe(i.app_id) != Some(false))
            .take(EMPTY_ITEMS_SHOWN)
            .collect();
        let discounted: Vec<Item> = disc_raw
            .into_iter()
            .filter(|i| !popular.iter().any(|p| p.app_id == i.app_id))
            .filter(|i| self.safe(i.app_id) != Some(false))
            .take(EMPTY_ITEMS_SHOWN)
            .collect();
        self.flush_ratings();
        (recent, popular, discounted, pop_loading || disc_loading)
    }

    /// Still waiting for Steam about `query`.
    pub(crate) fn suggestions_loading(&self, query: &str) -> bool {
        let q = query.trim();
        self.suggest.last.as_ref().is_none_or(|(a, _)| a != q) && q.chars().count() >= 2
    }

    /// The store's search box in the subnav bar, with its suggestion dropdown.
    pub(super) fn search_box(&mut self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx, width: f32) {
        let now = ui.input(|i| i.time);
        let prev_q = self.bar_query.trim();
        let prev_show_query = self.suggest.open && prev_q.chars().count() >= 2;
        let prev_show_empty = self.suggest.open && prev_q.is_empty();
        // Up and down move through the rows while the field has focus
        // (consumed before TextEdit handles the arrow keys).
        let (down, up) = if prev_show_query || (prev_show_empty && self.suggest.last_rows > 0) {
            ui.input_mut(|i| (i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown), i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp)))
        } else {
            (false, false)
        };
        let before = self.bar_query.clone();
        let r = w::search(ui, t, &mut self.bar_query, t!("Search the store"), width);
        let changed = self.bar_query != before;
        if changed {
            self.suggest.sel = None;
            self.suggest.set_open(true);
        }
        if r.gained_focus() || r.clicked() {
            self.suggest.set_open(true);
        }
        let q = self.bar_query.trim().to_string();
        let show_empty = self.suggest.open && q.is_empty();
        let show_query = self.suggest.open && q.chars().count() >= 2;
        let items = if show_query { self.suggestions_for(ctx, &q, now).unwrap_or_default() } else { Vec::new() };
        let (recent, popular, discounted, empty_loading) = if show_empty {
            self.empty_suggestions(ctx)
        } else {
            (Vec::new(), Vec::new(), Vec::new(), false)
        };
        let empty_rows = recent.len() + popular.len() + discounted.len();
        // For typed queries: the games, then "See all results".
        let rows = if show_empty {
            empty_rows
        } else if show_query {
            items.len() + 1
        } else {
            0
        };
        self.suggest.last_rows = rows;
        if !changed && rows > 0 {
            if down {
                self.suggest.sel = Some(next_row(self.suggest.sel, rows));
            }
            if up {
                self.suggest.sel = prev_row(self.suggest.sel);
            }
        }
        let mut pick: Option<usize> = None;
        if r.lost_focus() {
            if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                pick = if q.is_empty() {
                    self.suggest.sel.filter(|&i| i < empty_rows)
                } else if rows > 0 {
                    Some(self.suggest.sel.filter(|&i| i < rows).unwrap_or(rows - 1))
                } else {
                    Some(0)
                };
            } else if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                self.suggest.set_open(false);
                self.suggest.sel = None;
            }
        }
        if show_empty {
            let (clicked, clear_recent, outside) = empty_suggestion_popup(
                ui.ctx(),
                t,
                r.rect,
                &recent,
                &popular,
                &discounted,
                empty_loading,
                &mut self.suggest.sel,
            );
            if clear_recent {
                self.suggest.recent_searches.clear();
                self.suggest.sel = None;
            } else if clicked.is_some() {
                pick = clicked;
            } else if outside && !r.has_focus() {
                self.suggest.set_open(false);
                self.suggest.sel = None;
            }
        } else if show_query {
            let loading = self.suggestions_loading(&q);
            let (clicked, outside) = suggestion_popup(ui.ctx(), t, r.rect, &q, &items, loading, &mut self.suggest.sel);
            if clicked.is_some() {
                pick = clicked;
            } else if outside && !r.has_focus() {
                self.suggest.set_open(false);
                self.suggest.sel = None;
            }
        }
        if let Some(i) = pick {
            self.suggest.set_open(false);
            self.suggest.sel = None;
            if q.is_empty() {
                let mut empty_picks = Vec::with_capacity(empty_rows);
                empty_picks.extend(recent.into_iter().map(EmptyPick::Recent));
                empty_picks.extend(popular.into_iter().map(|it| EmptyPick::App(it.app_id)));
                empty_picks.extend(discounted.into_iter().map(|it| EmptyPick::App(it.app_id)));
                if let Some(choice) = empty_picks.into_iter().nth(i) {
                    match choice {
                        EmptyPick::Recent(term) => {
                            self.bar_query = term.clone();
                            self.start_search(term);
                        }
                        EmptyPick::App(id) => {
                            self.bar_query.clear();
                            self.open(View::App(id));
                        }
                    }
                }
            } else {
                match items.get(i) {
                    Some(item) => {
                        self.bar_query.clear();
                        self.open(View::App(item.app_id));
                    }
                    None => self.start_search(q),
                }
            }
        }
    }
}

pub(crate) fn next_row(sel: Option<usize>, rows: usize) -> usize {
    sel.map_or(0, |i| (i + 1).min(rows.saturating_sub(1)))
}

pub(crate) fn prev_row(sel: Option<usize>) -> Option<usize> {
    sel.and_then(|i| i.checked_sub(1))
}

fn empty_section_header(ui: &mut Ui, t: &Theme, title: &str, action: Option<&str>) -> bool {
    let mut clicked = false;
    ui.horizontal(|ui| {
        ui.add_space(10.0);
        ui.label(w::text_semibold(title, 11.5, t.text_faint));
        if let Some(label) = action {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_space(8.0);
                if ui.add(egui::Label::new(w::text(label, 11.5, t.text_faint)).sense(Sense::click())).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    clicked = true;
                }
            });
        }
    });
    clicked
}

/// The dropdown shown when the Store search box is focused and empty:
/// recent local searches, plus cached popular and discounted games.
#[allow(clippy::too_many_arguments)]
fn empty_suggestion_popup(
    ctx: &egui::Context,
    t: &Theme,
    anchor: Rect,
    recent: &[String],
    popular: &[Item],
    discounted: &[Item],
    loading: bool,
    sel: &mut Option<usize>,
) -> (Option<usize>, bool, bool) {
    let screen = ctx.content_rect();
    let width = anchor.width().max(380.0).min((screen.width() - 16.0).max(200.0));
    let x = anchor.left().min(screen.right() - width - 8.0).max(screen.left() + 8.0);
    let mut clicked = None;
    let mut clear_recent = false;
    let area = egui::Area::new(egui::Id::unique("store-suggestions"))
        .order(egui::Order::Foreground)
        .fixed_pos(pos2(x, anchor.bottom() + 6.0))
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(t.surface)
                .stroke(Stroke::new(1.0, t.border))
                .corner_radius(t.corner())
                .inner_margin(Margin::same(6))
                .shadow(egui::Shadow { offset: [0, 6], blur: 16, spread: 0, color: egui::Color32::from_black_alpha(90) })
                .show(ui, |ui| {
                    ui.set_width(width);
                    w::menu_spacing(ui);
                    let mut row_idx = 0usize;
                    if !recent.is_empty() {
                        ui.add_space(2.0);
                        if empty_section_header(ui, t, t!("Recent searches"), Some(t!("Clear"))) {
                            clear_recent = true;
                        }
                        for q in recent {
                            let r = w::menu_row(ui, t, icons::CLOCK, q, *sel == Some(row_idx));
                            if r.hovered() && ui.input(|inp| inp.pointer.delta() != egui::Vec2::ZERO) {
                                *sel = Some(row_idx);
                            }
                            if r.clicked() {
                                clicked = Some(row_idx);
                            }
                            row_idx += 1;
                        }
                    }
                    if !popular.is_empty() {
                        if row_idx > 0 {
                            ui.add_space(4.0);
                        }
                        empty_section_header(ui, t, t!("Top sellers"), None);
                        for item in popular {
                            let r = suggestion_row(ui, t, item, *sel == Some(row_idx));
                            if r.hovered() && ui.input(|inp| inp.pointer.delta() != egui::Vec2::ZERO) {
                                *sel = Some(row_idx);
                            }
                            if r.clicked() {
                                clicked = Some(row_idx);
                            }
                            row_idx += 1;
                        }
                    }
                    if !discounted.is_empty() {
                        if row_idx > 0 {
                            ui.add_space(4.0);
                        }
                        empty_section_header(ui, t, t!("On sale"), None);
                        for item in discounted {
                            let r = suggestion_row(ui, t, item, *sel == Some(row_idx));
                            if r.hovered() && ui.input(|inp| inp.pointer.delta() != egui::Vec2::ZERO) {
                                *sel = Some(row_idx);
                            }
                            if r.clicked() {
                                clicked = Some(row_idx);
                            }
                            row_idx += 1;
                        }
                    }
                    if row_idx == 0 {
                        let text = if loading { t!("Loading suggestions…") } else { t!("Search for a game…") };
                        ui.horizontal(|ui| {
                            ui.add_space(12.0);
                            ui.label(w::text(text, 12.5, t.text_faint));
                        });
                        ui.add_space(4.0);
                    }
                });
        });
    let outside = ctx.input(|i| i.pointer.any_click()) && !area.response.hovered() && !ctx.pointer_hover_pos().is_some_and(|p| anchor.contains(p));
    (clicked, clear_recent, outside)
}

/// The dropdown under the Store search box (`anchor`): one row per game, then
/// "See all results for …". Kept inside the window. Returns a clicked row and
/// whether the pointer clicked outside the dropdown and search box.
pub(crate) fn suggestion_popup(ctx: &egui::Context, t: &Theme, anchor: Rect, query: &str, items: &[Item], loading: bool, sel: &mut Option<usize>) -> (Option<usize>, bool) {
    let screen = ctx.content_rect();
    let width = anchor.width().max(380.0).min((screen.width() - 16.0).max(200.0));
    let x = anchor.left().min(screen.right() - width - 8.0).max(screen.left() + 8.0);
    let mut clicked = None;
    let area = egui::Area::new(egui::Id::new("store-suggestions"))
        .order(egui::Order::Foreground)
        .fixed_pos(pos2(x, anchor.bottom() + 6.0))
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(t.surface)
                .stroke(Stroke::new(1.0, t.border))
                .corner_radius(t.corner())
                .inner_margin(Margin::same(6))
                .shadow(egui::Shadow { offset: [0, 6], blur: 16, spread: 0, color: egui::Color32::from_black_alpha(90) })
                .show(ui, |ui| {
                    ui.set_width(width);
                    w::menu_spacing(ui);
                    if items.is_empty() {
                        let text = if loading { t!("Searching…") } else { t!("No games match.") };
                        ui.horizontal(|ui| {
                            ui.add_space(12.0);
                            ui.label(w::text(text, 12.5, t.text_faint));
                        });
                        ui.add_space(4.0);
                    }
                    for (i, item) in items.iter().enumerate() {
                        let r = suggestion_row(ui, t, item, *sel == Some(i));
                        if r.hovered() && ui.input(|inp| inp.pointer.delta() != egui::Vec2::ZERO) {
                            *sel = Some(i);
                        }
                        if r.clicked() {
                            clicked = Some(i);
                        }
                    }
                    let all = items.len();
                    let r = w::menu_row(ui, t, icons::SEARCH, &t!("See all results for “{q}”", q = query), *sel == Some(all));
                    if r.hovered() && ui.input(|inp| inp.pointer.delta() != egui::Vec2::ZERO) {
                        *sel = Some(all);
                    }
                    if r.clicked() {
                        clicked = Some(all);
                    }
                });
        });
    let outside = ctx.input(|i| i.pointer.any_click()) && !area.response.hovered() && !ctx.pointer_hover_pos().is_some_and(|p| anchor.contains(p));
    (clicked, outside)
}

/// One suggested game: small header capsule, truncated title, and price on the right.
pub(crate) fn suggestion_row(ui: &mut Ui, t: &Theme, item: &Item, selected: bool) -> egui::Response {
    let h = 48.0;
    let width = if ui.is_sizing_pass() { 340.0 } else { ui.available_width().max(160.0) };
    let (rect, resp) = ui.allocate_exact_size(vec2(width, h), Sense::click());
    if ui.is_rect_visible(rect) {
        let hover = ui.ctx().animate_bool_with_time(resp.id, resp.hovered() || selected, 0.08);
        if hover > 0.0 {
            let fill = if selected { w::active_fill(t) } else { t.surface_hover };
            ui.painter().rect_filled(rect, CornerRadius::same(t.radius.saturating_sub(2).max(4)), fill.gamma_multiply(hover));
        }
        let pic_h = h - 12.0;
        let pic = Rect::from_min_size(pos2(rect.left() + 8.0, rect.center().y - pic_h / 2.0), vec2((pic_h * 460.0 / 215.0).round(), pic_h));
        w::image_or_skeleton(ui, t, pic, &item.header, t.corner_small());
        let text_c = if selected { t.text } else { w::mix(t.text_dim, t.text, 0.65 + 0.35 * hover) };
        let mut right = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(Rect::from_min_max(pos2((rect.right() - 150.0).max(pic.right() + 24.0), rect.top()), pos2(rect.right() - 10.0, rect.bottom())))
                .layout(egui::Layout::right_to_left(egui::Align::Center)),
        );
        let price_left = if item.price.final_ == Some(0) {
            right.label(w::text_medium(t!("Free"), 13.0, text_c)).rect.left()
        } else if item.price.final_.is_some() {
            w::price_tag(&mut right, t, &item.price.label(), item.price.original_label().as_deref(), item.price.discount);
            right.min_rect().left()
        } else {
            rect.right() - 10.0
        };
        let x = pic.right() + 10.0;
        let max_w = (price_left - 10.0 - x).max(16.0);
        let mut job = egui::text::LayoutJob::single_section(item.name.clone(), egui::TextFormat::simple(w::font_medium(13.5), text_c));
        job.wrap = egui::text::TextWrapping { max_width: max_w, max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
        let g = ui.painter().layout_job(job);
        ui.painter().galley(pos2(x, rect.center().y - g.size().y / 2.0), g, text_c);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

#[cfg(test)]
mod tests {
    use super::{Load, MAX_RECENT_SEARCH_CHARS, Suggest, next_row, prev_row, should_fetch_slot};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    #[test]
    fn keyboard_selection_moves_safely_within_bounds() {
        assert_eq!(next_row(None, 4), 0);
        assert_eq!(next_row(Some(0), 4), 1);
        assert_eq!(next_row(Some(3), 4), 3);
        assert_eq!(prev_row(None), None);
        assert_eq!(prev_row(Some(0)), None);
        assert_eq!(prev_row(Some(2)), Some(1));
    }

    #[test]
    fn recent_searches_deduplicate_and_cap_at_five() {
        let mut s = Suggest::default();
        s.remember_search("   ");
        for term in ["Hades", "Portal", "Celeste", "Hollow Knight", "Balatro", "portal", "Elden Ring"] {
            s.remember_search(term);
        }
        assert_eq!(s.recent_searches, vec!["Elden Ring", "portal", "Balatro", "Hollow Knight", "Celeste"]);
    }

    #[test]
    fn recent_searches_truncate_long_queries_on_char_boundaries() {
        let mut s = Suggest::default();
        let long_ascii = "a".repeat(MAX_RECENT_SEARCH_CHARS + 50);
        s.remember_search(&long_ascii);
        assert_eq!(s.recent_searches[0].chars().count(), MAX_RECENT_SEARCH_CHARS);

        let long_unicode = "é".repeat(MAX_RECENT_SEARCH_CHARS + 20);
        s.remember_search(&long_unicode);
        assert_eq!(s.recent_searches[0].chars().count(), MAX_RECENT_SEARCH_CHARS);
        assert!(s.recent_searches[0].chars().all(|c| c == 'é'));

        let with_space_at_cap = format!("{} rest", "b".repeat(MAX_RECENT_SEARCH_CHARS - 1));
        s.remember_search(&with_space_at_cap);
        assert_eq!(s.recent_searches[0], "b".repeat(MAX_RECENT_SEARCH_CHARS - 1));
    }

    #[test]
    fn failed_empty_suggestion_retries_after_cooldown_or_reopen() {
        let cooldown = Duration::from_secs(30);
        let min_cooldown = Duration::from_secs(5);
        let t0 = Instant::now();
        let mut failed_at = None;

        // Unfetched slot fetches immediately.
        assert!(should_fetch_slot(&None, &mut failed_at, t0, cooldown, min_cooldown, false));

        // Loading / Ready slots do not refetch and clear any prior failure timestamp.
        let loading = Some(Arc::new(Mutex::new(Load::Loading)));
        failed_at = Some(t0);
        assert!(!should_fetch_slot(&loading, &mut failed_at, t0, cooldown, min_cooldown, false));
        assert_eq!(failed_at, None);

        let ready = Some(Arc::new(Mutex::new(Load::Ready(Vec::new()))));
        assert!(!should_fetch_slot(&ready, &mut failed_at, t0, cooldown, min_cooldown, false));

        // Failed slot records failure timestamp first, waits during cooldown, then retries.
        let failed = Some(Arc::new(Mutex::new(Load::Failed("network down".into()))));
        assert!(!should_fetch_slot(&failed, &mut failed_at, t0, cooldown, min_cooldown, false));
        assert_eq!(failed_at, Some(t0));
        assert!(!should_fetch_slot(&failed, &mut failed_at, t0 + Duration::from_secs(29), cooldown, min_cooldown, false));
        assert!(should_fetch_slot(&failed, &mut failed_at, t0 + cooldown, cooldown, min_cooldown, false));
        assert_eq!(failed_at, None);

        // Reopening (force_retry = true) respects the floor cooldown to avoid bursts.
        assert!(!should_fetch_slot(&failed, &mut failed_at, t0, cooldown, min_cooldown, false));
        assert!(!should_fetch_slot(&failed, &mut failed_at, t0 + Duration::from_secs(4), cooldown, min_cooldown, true));
        assert_eq!(failed_at, Some(t0));
        assert!(should_fetch_slot(&failed, &mut failed_at, t0 + min_cooldown, cooldown, min_cooldown, true));
        assert_eq!(failed_at, None);
    }

    #[test]
    fn set_open_requests_empty_retry_only_when_reopening() {
        let mut s = Suggest::default();
        assert!(!s.retry_empty_on_open);
        s.set_open(true);
        assert!(s.retry_empty_on_open);
        s.retry_empty_on_open = false;
        s.set_open(true);
        assert!(!s.retry_empty_on_open);
        s.set_open(false);
        assert!(!s.retry_empty_on_open);
        s.set_open(true);
        assert!(s.retry_empty_on_open);
    }
}
