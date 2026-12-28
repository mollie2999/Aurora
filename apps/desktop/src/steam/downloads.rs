//! The downloads page. A child module of `builtin::downloads`. Sizes and colors
//! are those of the Steam client; the block of a running download was read in
//! its files, the rest also on pictures.

use super::*;
use crate::bigpicture::system::local_time as local;
use crate::builtin::library::{Library, WaitingUpdate};
use crate::steam::{chat, clock, cover, glyphs as g};
use client::Command;
use egui::text::LayoutJob;
use egui::{Color32, CornerRadius, FontId, Galley, Key, LayerId, Order, Painter, Pos2, RectAlign, Response, Role, Shape, Stroke, UiBuilder, Vec2, WidgetInfo, pos2};
use model::{AppId, DownloadPhase, DownloadStatus};
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Instant;
use ui::steam_style::{self as s, hex};

#[path = "downloads_remote.rs"]
mod remote;

/// The block at the top.
const HEAD: f32 = 200.0;
/// The picture and the graph take this part of its width.
const LEFT: f32 = 0.64;
/// A row, with the picture of 75 points in it.
const ROW: f32 = 91.0;
/// The ground of the block at the top.
const DARK: Color32 = hex(0x0e141b);
const SOFT: Color32 = hex(0xb8bcbf);
/// The button of a row under the pointer.
const LIT: Color32 = hex(0x8b929a);
const GREEN: Color32 = hex(0x59bf40);
const SQUARE: CornerRadius = CornerRadius::ZERO;
/// Seconds that the graph shows.
const SPAN: u64 = 120;
/// Steam's bars that lead to a section below the page begin when less than
/// this much of it is in sight.
const JUMP: f32 = 36.0;

/// What this view remembers between frames.
#[derive(Default)]
pub(super) struct State {
    /// The last two minutes in which something was downloaded.
    trace: VecDeque<Sample>,
    /// The highest speed of the download that runs, or ran last.
    peak: u64,
    /// The limit of the speed doesn't count until the downloads are done.
    limit_off: bool,
    /// The game to start when its download is done, and whether it is.
    start: Option<(AppId, bool)>,
    held: Option<Held>,
    /// Where the lists were in the last picture, the block at the top first.
    places: [Option<Rect>; 5],
    /// The section to bring into sight.
    jump: Option<usize>,
    /// Whether updates were allowed at this hour, and when that was looked at.
    hours: Option<(Instant, bool)>,
    /// When the next update begins by itself, in seconds since 1970.
    wake: Option<u64>,
    /// The other computer whose downloads the page shows.
    far: Option<u64>,
}

struct Sample {
    time: u64,
    app: AppId,
    net: u64,
    disk: u64,
}

/// A row that goes with the pointer.
#[derive(Clone, Copy)]
struct Held {
    app: AppId,
    from: usize,
    /// From the top left corner of the row to the pointer.
    at: Vec2,
}

/// The sections, by their place on the page. 0 is the block at the top.
const NEXT: usize = 1;
const SCHEDULED: usize = 2;
const WAITING: usize = 3;
const DONE: usize = 4;

/// A game on the page.
#[derive(Clone, Default)]
struct Item {
    id: AppId,
    name: String,
    /// It is an update.
    installed: bool,
    /// What was fetched, and what is fetched in all.
    size: Option<(u64, u64)>,
    status: Option<DownloadStatus>,
    /// See [`WaitingUpdate::rule`].
    rule: u8,
    /// The post about the update, by its place among the posts of the game.
    notes: Option<usize>,
    /// When it begins by itself, on the local clock.
    at: u64,
    /// See [`WaitingUpdate::private`].
    private: bool,
}

impl Item {
    fn failed(&self) -> Option<&str> {
        self.status.as_ref().filter(|d| d.phase == DownloadPhase::Failed).map(|d| d.error.as_deref().unwrap_or("Failed"))
    }

    /// How far it is, 0 to 1, once something has arrived.
    fn begun(&self) -> Option<f32> {
        self.size.filter(|s| s.0 > 0 && s.0 < s.1).map(|s| s.0 as f32 / s.1 as f32)
    }
}

/// Everything on the page.
#[derive(Default)]
struct Shown {
    /// The download in the block at the top. All of them may be paused.
    top: Option<Item>,
    paused: bool,
    lists: [Vec<Item>; 5],
    /// They are those of another computer.
    far: Option<remote::Far>,
}

/// What was asked for in this frame.
enum Act {
    /// Pause everything, or go on.
    Hold(bool),
    /// Start a game of the queue at once.
    Start(AppId),
    /// Put an update into the queue at this place, or try a download again.
    Fetch(AppId, usize),
    /// Put these updates into the queue.
    FetchAll(Vec<AppId>),
    /// Take a game out of the downloads. The one in the block at the top was
    /// paused, and as in Steam the pause ends with it.
    Remove { id: AppId, top: bool },
    CancelCheck(AppId),
    /// Don't update it by itself.
    LeaveOut(AppId),
    /// The new order of the queue, and the game that was moved.
    Order(Vec<AppId>, AppId),
    Clear(Vec<AppId>),
    Notes(AppId, usize),
    StartAfter(AppId),
    LimitOff,
    Open(&'static str, Option<String>),
    /// Ask the computer whose page this is for something. A question names the game.
    Far(client::client_comm::Ask, AppId),
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// The next time after `now` at which `hour` begins, both on the local clock.
fn next(now: u64, hour: u8) -> u64 {
    let today = now / 86_400 * 86_400 + hour as u64 * 3600;
    if today > now { today } else { today + 86_400 }
}

/// The day and the time of the day, both times on the local clock.
fn when(time: u64, now: u64) -> String {
    let day = match time / 86_400 {
        d if d == now / 86_400 => t!("Today|steam").to_owned(),
        d if d == now / 86_400 + 1 => t!("Tomorrow").to_owned(),
        d if d + 1 == now / 86_400 => t!("Yesterday|steam").to_owned(),
        d if d < now / 86_400 => ui::date(time),
        // As in Steam a day of the next week has its name only.
        d if d < now / 86_400 + 7 => chat::weekday(time as i64).to_owned(),
        _ => far_day(time),
    };
    format!("{day} {}", clock(time))
}

/// A day that is more than a week away: "Wed, February 24".
pub(crate) fn far_day(time: u64) -> String {
    let names = [t!("Thu"), t!("Fri"), t!("Sat"), t!("Sun"), t!("Mon"), t!("Tue"), t!("Wed")];
    let (_, month, day) = ui::calendar_date(time);
    let (name, month) = (names[(time / 86_400 % 7) as usize], chat::month_name(month));
    match i18n::language() {
        i18n::Lang::English => format!("{name}, {month} {day}"),
        i18n::Lang::Spanish => format!("{name}, {day} de {month}"),
        i18n::Lang::Russian => format!("{name}, {day} {month}"),
        i18n::Lang::Chinese => format!("{month}{day}日{name}"),
        _ => format!("{name} {day} {month}"),
    }
}

/// The time that is left, as Steam writes it.
fn remaining(seconds: u64) -> String {
    let (d, h, m, s) = (seconds / 86_400, seconds / 3600 % 24, seconds / 60 % 60, seconds % 60);
    let two = |n: u64| format!("{n:02}");
    if d > 0 {
        t!("{days}d {hours}:{minutes}", days = d, hours = two(h), minutes = two(m))
    } else if h > 0 {
        t!("{hours}:{minutes}:{seconds}", hours = two(h), minutes = two(m), seconds = two(s))
    } else {
        t!("{minutes}:{seconds}", minutes = two(m), seconds = two(s))
    }
}

fn bold(size: f32, color: Color32) -> egui::TextFormat {
    egui::TextFormat { extra_letter_spacing: 0.5, ..egui::TextFormat::simple(w::font_bold(size), color) }
}

/// Bold capitals in at most `width` points.
fn caps(p: &Painter, text: &str, size: f32, color: Color32, width: f32) -> Arc<Galley> {
    s::cut_job(p, LayoutJob::single_section(text.to_uppercase(), bold(size, color)), width)
}

/// Marks in a translated text that stand for a value with a look of its own.
const MARKS: [&str; 2] = ["\u{1}", "\u{2}"];

/// A line in which the [`MARKS`] of `text` are the `values`.
fn line(text: &str, rest: egui::TextFormat, values: &[(String, egui::TextFormat)]) -> LayoutJob {
    let mut job = LayoutJob::default();
    let mut from = 0;
    for (at, c) in text.char_indices().filter(|(_, c)| matches!(c, '\u{1}' | '\u{2}')) {
        job.append(&text[from..at], 0.0, rest.clone());
        if let Some((value, format)) = values.get(c as usize - 1) {
            job.append(value, 0.0, format.clone());
        }
        from = at + 1;
    }
    job.append(&text[from..], 0.0, rest);
    job
}

/// "12.3 MB / 40 MB downloaded", or only what it is in all while nothing is here.
fn sizes(size: (u64, u64), font: f32) -> LayoutJob {
    let (done, all) = (ui::bytes(size.0).to_uppercase(), ui::bytes(size.1).to_uppercase());
    if size.0 == 0 {
        return LayoutJob::single_section(all, bold(font, s::TEXT_DIM));
    }
    let text = t!("{done} / {total} downloaded", done = MARKS[0], total = MARKS[1]).to_uppercase();
    line(&text, bold(font, s::TEXT_DIM), &[(done, bold(font, s::TEXT)), (all, bold(font, s::TEXT_DIM))])
}

/// The bar of a download, 4 points high.
fn bar(p: &Painter, rect: Rect, part: f32, fill: Color32, track: Color32) {
    p.rect_filled(rect, 2.0, track);
    let done = rect.with_max_x(rect.left() + rect.width() * part.clamp(0.0, 1.0));
    if done.width() >= 1.0 {
        p.rect_filled(done, 2.0, fill);
    }
}

fn hand(resp: Response) -> Response {
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Something to click on, with its name for screen readers.
fn spot(ui: &Ui, id: impl egui::AsIdSalt, rect: Rect, name: &str) -> Response {
    let resp = ui.interact(rect, ui.scope_id().with(id), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
    hand(resp)
}

/// A button with a glyph on one color, 36 or 28 points wide.
fn button(ui: &Ui, id: impl egui::AsIdSalt, rect: Rect, glyph: g::Glyph, tip: &str, rest: Color32, over: Color32) -> bool {
    let resp = spot(ui, id, rect, tip);
    ui.painter().rect_filled(rect, 2.0, if resp.hovered() { over } else { rest });
    if glyph == g::CLOSE {
        for d in [vec2(4.5, 4.5), vec2(4.5, -4.5)] {
            ui.painter().line_segment([rect.center() - d, rect.center() + d], Stroke::new(2.0, Color32::WHITE));
        }
    } else {
        g::paint(ui, rect.shrink(8.0), glyph, Color32::WHITE);
    }
    s::focus(ui, &resp, rect, 2.0);
    s::tip_at(resp, tip, RectAlign::TOP).clicked()
}

impl State {
    /// One second of downloading.
    pub(super) fn sample(&mut self, app: AppId, net: u64, disk: u64) {
        self.sample_at(now(), app, net, disk);
    }

    fn sample_at(&mut self, time: u64, app: AppId, net: u64, disk: u64) {
        if self.trace.back().is_none_or(|s| s.app != app) {
            self.peak = 0;
        }
        self.peak = self.peak.max(net);
        // A sample comes a moment more than a second after the last one, so now
        // and then no sample falls into a second.
        if self.trace.back().is_some_and(|s| s.time + 2 == time) {
            self.trace.push_back(Sample { time: time - 1, app, net, disk });
        }
        self.trace.push_back(Sample { time, app, net, disk });
        while self.trace.front().is_some_and(|s| s.time + SPAN < time) {
            self.trace.pop_front();
        }
    }

    pub(super) fn limit_off(&self) -> bool {
        self.limit_off
    }

    /// What the end of a download means for the game that starts after it.
    pub(super) fn ended(&mut self, id: AppId, done: bool) {
        if let Some((app, ready)) = &mut self.start
            && *app == id
        {
            *ready = done;
            if !done {
                self.start = None;
            }
        }
    }

    /// The place in the queue over which the held row is, or another list that takes it.
    fn target(&self, pointer: Pos2, shown: &Shown) -> Option<(usize, usize)> {
        let held = self.held?;
        let at = (0..5).find(|&i| self.places[i].is_some_and(|r| r.contains(pointer)))?;
        let installed = shown.lists[held.from].iter().any(|i| i.id == held.app && i.installed);
        let takes = match at {
            0 | NEXT => true,
            // Only an update can wait: a new game would be gone.
            WAITING => held.from != WAITING && installed,
            _ => false,
        };
        let rows = shown.lists[at].iter().filter(|i| i.id != held.app).count();
        let row = ((pointer.y - self.places[at]?.top() - 7.0) / ROW).max(0.0) as usize;
        takes.then_some((at, row.min(rows)))
    }
}

impl Downloads {
    /// Whether updates may start by themselves at this hour.
    pub(crate) fn hours_allow(&self) -> bool {
        client::download::in_hours(self.update_hours(), (local(now()) / 3600 % 24) as u8)
    }

    /// Called on every frame, whatever page is open.
    pub(super) fn steam_tick(&mut self, ctx: &mut Ctx) {
        if let Some((id, true)) = self.steam.start
            && ctx.with_ext("library", |lib: &mut Library, cx| lib.steam_start(cx, id)) != Some(false)
        {
            self.steam.start = None;
        }
        if self.steam.limit_off && running(ctx.state).next().is_none() && ctx.state.download_queue.is_empty() {
            self.steam.limit_off = false;
        }
        // The hours for updates have begun, or the time that Steam has planned for one.
        if self.steam.wake.is_some_and(|at| at <= now()) || self.steam.hours.is_none_or(|(at, _)| at.elapsed().as_secs() >= 30) {
            let allowed = self.hours_allow();
            let begun = self.steam.hours.replace((Instant::now(), allowed)).is_some_and(|(_, before)| !before);
            if allowed {
                ctx.with_ext("library", |lib: &mut Library, cx| if begun || lib.steam_planned_due() { lib.auto_update(cx) });
            }
            let (seconds, clock) = (now(), local(now()));
            let updates = ctx.with_ext("library", |lib: &mut Library, cx| lib.steam_updates(cx)).unwrap_or_default();
            let begins = updates.iter().filter(|u| u.by_itself).map(|u| self.begins(u.at.map(local), clock));
            self.steam.wake = begins.filter(|at| *at > clock).min().map(|at| seconds + at - clock);
        }
        // With Aurora idle or in the tray nothing else draws a frame then.
        if let Some(at) = self.steam.wake {
            let wait = std::time::Duration::from_secs(at.saturating_sub(now()));
            ctx.with_ext("library", |lib: &mut Library, _| lib.wake_after(wait));
        }
    }

    /// When an update begins by itself: at the time that Steam has planned, else
    /// now, but only in the hours for it. All on the local clock.
    fn begins(&self, planned: Option<u64>, now: u64) -> u64 {
        let at = planned.unwrap_or(now);
        let open = client::download::in_hours(self.update_hours(), (at / 3600 % 24) as u8);
        if open { at } else { next(at, self.settings.schedule_from) }
    }

    /// The page. Limits and speeds are already up to date.
    pub(crate) fn steam_page(&mut self, ui: &mut Ui, _t: &Theme, ctx: &mut Ctx) -> bool {
        let page = ui.max_rect();
        ctx.with_ext("library", |lib: &mut Library, cx| lib.steam_look_at_pcs(ui, cx));
        let shown = match self.far_pc(ctx.state) {
            Some(pc) => remote::shown(ctx.state, pc),
            None => self.shown(ctx),
        };
        ui.painter().add(s::shaded(page, 24, 24, 0.0, |at| {
            let d = ((at - page.min) / page.size()).length() / std::f32::consts::SQRT_2;
            w::mix(hex(0x3d4450), hex(0x23262e), (d / 0.9).min(1.0))
        }));
        let mut acts = Vec::new();
        let head = page.with_max_y((page.top() + HEAD).min(page.bottom()));
        self.head(ui, ctx, head, &shown, &mut acts);
        self.lists(ui, ctx, page.with_min_y(head.bottom()), &shown, &mut acts);
        self.held_row(ui, ctx, &shown, &mut acts);
        let top = shown.top.as_ref().map(|i| i.id);
        for act in acts {
            match &shown.far {
                Some(far) => self.act_far(ctx, far.id, act, top),
                None => self.act(ctx, act),
            }
        }
        true
    }

    /// The games of the page, by section.
    fn shown(&mut self, ctx: &mut Ctx) -> Shown {
        let state = ctx.state;
        let mut out = Shown { paused: state.downloads_held, ..Default::default() };
        let name = |id| state.app_name(id).map(String::from).or_else(|| ctx.local.installed(id).map(|g| g.name.clone())).unwrap_or_else(|| format!("App {id}"));
        let item = |id, status: Option<DownloadStatus>| Item {
            id,
            name: name(id),
            installed: ctx.local.installed(id).is_some(),
            size: status.as_ref().map(DownloadStatus::shown).filter(|s| s.1 > 0),
            status,
            ..Default::default()
        };
        let mut going: Vec<Item> = running(state).map(|d| item(d.app_id, Some(d.clone()))).collect();
        // A check of files can run beside the download.
        going.sort_by_key(|i| (i.status.as_ref().is_some_and(|d| d.verifying()), i.id));
        let is_going = |id| going.iter().any(|i| i.id == id);
        // Until the engine reports the order that was sent, this one shows.
        let mut queue: Vec<AppId> = state.download_queue.iter().copied().filter(|id| !is_going(*id)).collect();
        match &self.pending_order {
            Some(p) if *p != queue && p.len() == queue.len() && p.iter().all(|id| queue.contains(id)) => queue = p.clone(),
            _ => self.pending_order = None,
        }
        let sizes = self.queued_sizes(ctx, &queue);
        let queued = queue.into_iter().zip(sizes).map(|(id, size)| Item { size, ..item(id, None) });
        let mut next: Vec<Item> = going.into_iter().chain(queued).collect();
        // The game that waits for the end of the pause goes before a check of files.
        if out.paused
            && next.first().is_some_and(|i| i.status.as_ref().is_some_and(DownloadStatus::verifying))
            && let Some(first) = next.iter().position(|i| i.status.is_none())
        {
            next[..=first].rotate_right(1);
        }
        if next.first().is_some_and(|i| i.status.is_some() || out.paused) {
            out.top = Some(next.remove(0));
        }
        if let Some(d) = out.top.as_ref().and_then(|i| i.status.as_ref()) {
            out.paused = d.paused;
        }

        let mut waiting = ctx.with_ext("library", |lib: &mut Library, cx| lib.steam_updates(cx)).unwrap_or_default();
        let clock = local(now());
        // The order among those that wait.
        waiting.sort_by_key(|u| u.rule != 2);
        for WaitingUpdate { id, name, rule, size, by_itself, at, private } in waiting {
            let failed = state.downloads.get(&id).filter(|d| d.phase == DownloadPhase::Failed && !cancelled(d)).cloned();
            let at = self.begins(at.map(local), clock);
            let section = if by_itself && at > clock { SCHEDULED } else { WAITING };
            out.lists[section].push(Item { id, name, installed: true, size, rule, status: failed, notes: None, at, private });
        }
        out.lists[SCHEDULED].sort_by_key(|i| i.at);
        let mut ended: Vec<&DownloadStatus> = state.downloads.values().filter(|d| !next.iter().chain(&out.top).chain(&out.lists[WAITING]).chain(&out.lists[SCHEDULED]).any(|i| i.id == d.app_id)).collect();
        ended.sort_by_key(|d| (std::cmp::Reverse(d.ended), d.app_id));
        for d in ended {
            match d.phase {
                DownloadPhase::Failed if !cancelled(d) => out.lists[WAITING].push(item(d.app_id, Some(d.clone()))),
                DownloadPhase::Done => out.lists[DONE].push(item(d.app_id, Some(d.clone()))),
                _ => {}
            }
        }
        out.lists[NEXT] = next;

        // Posts are asked for the first rows only.
        let month = now().saturating_sub(30 * 86_400);
        let since = |i: &Item| ctx.local.installed(i.id).and_then(|g| g.last_updated).filter(|_| i.status.is_none()).unwrap_or(month);
        let checked = |i: &Item| i.status.as_ref().is_some_and(DownloadStatus::verifying);
        let updates = out.top.iter_mut().chain(out.lists.iter_mut().flatten()).filter(|i| i.installed && !checked(i)).take(10);
        let asked: Vec<(AppId, u64)> = updates.map(|i| (i.id, since(i))).collect();
        let notes: Vec<Option<usize>> = ctx.with_ext("library", |lib: &mut Library, _| asked.iter().map(|(id, since)| lib.steam_patch_notes(*id, *since)).collect()).unwrap_or_default();
        for ((id, _), notes) in asked.into_iter().zip(notes) {
            if let Some(i) = out.top.iter_mut().chain(out.lists.iter_mut().flatten()).find(|i| i.id == id) {
                i.notes = notes;
            }
        }
        out
    }

    /// What each game of the queue has fetched and what it fetches in all.
    fn queued_sizes(&self, ctx: &Ctx, queue: &[AppId]) -> Vec<Option<(u64, u64)>> {
        let mut owned = None;
        let mut size = |id: &AppId| {
            let req = ctx.state.download_requests.iter().find(|r| r.app_id == *id);
            if let Some(req) = req.filter(|r| r.fetched.1 > 0) {
                return Some(req.fetched);
            }
            if let Some(game) = ctx.local.installed(*id) {
                return local::manage::pending_update(game);
            }
            let apps = ctx.state.apps.as_ref()?;
            let owned = owned.get_or_insert_with(|| apps.keys().copied().collect());
            Some((0, client::download::install_size(apps.get(id)?, owned, req?))).filter(|s| s.1 > 0)
        };
        queue.iter().map(&mut size).collect()
    }

    fn act(&mut self, ctx: &mut Ctx, act: Act) {
        match act {
            Act::Hold(on) => ctx.send(Command::HoldDownloads(on)),
            Act::Start(app_id) => ctx.send(Command::StartDownload { app_id }),
            Act::Fetch(id, place) => {
                let mut order = ctx.state.download_queue.clone();
                order.retain(|o| *o != id && !ctx.state.downloads.get(o).is_some_and(|d| !matches!(d.phase, DownloadPhase::Done | DownloadPhase::Failed)));
                // One that isn't installed asks for its place first.
                let there = ctx.with_ext("library", |lib: &mut Library, cx| lib.steam_fetch(cx, id, place == 0)).unwrap_or(false);
                if there && place == 0 {
                    ctx.send(Command::StartDownload { app_id: id });
                } else if there {
                    order.insert((place - 1).min(order.len()), id);
                    ctx.send(Command::ReorderDownloads { order, moved: id });
                }
            }
            Act::FetchAll(ids) => _ = ctx.with_ext("library", |lib: &mut Library, cx| ids.iter().for_each(|id| _ = lib.steam_fetch(cx, *id, false))),
            Act::Remove { id, top } => {
                ctx.send(Command::CancelDownload { app_id: id });
                if top {
                    ctx.send(Command::HoldDownloads(false));
                }
                // An update waits for the player from now on.
                if ctx.local.installed(id).is_some() {
                    self.act(ctx, Act::LeaveOut(id));
                }
            }
            Act::CancelCheck(app_id) => ctx.send(Command::CancelVerify { app_id }),
            Act::LeaveOut(id) => {
                // One that had begun waits in the engine.
                if ctx.state.download_requests.iter().any(|r| r.app_id == id && r.waits) {
                    ctx.send(Command::CancelDownload { app_id: id });
                }
                ctx.with_ext("library", |lib: &mut Library, _| lib.steam_leave_out(id));
            }
            Act::Order(order, moved) => {
                ctx.send(Command::ReorderDownloads { order: order.clone(), moved });
                self.pending_order = Some(order);
            }
            Act::Clear(ids) => ctx.send(Command::ClearDownloads(ids)),
            Act::Notes(id, index) => _ = ctx.with_ext("library", |lib: &mut Library, _| lib.steam_read_notes(id, index)),
            Act::StartAfter(id) => self.steam.start = if self.steam.start.is_some_and(|s| s.0 == id) { None } else { Some((id, false)) },
            Act::LimitOff => {
                self.steam.limit_off = !self.steam.limit_off;
                self.sync_limits(ctx);
            }
            Act::Open(page, arg) => ctx.navigate(page, arg),
            Act::Far(..) => {}
        }
    }

    // ---------- the block at the top ----------

    fn head(&mut self, ui: &mut Ui, ctx: &mut Ctx, rect: Rect, shown: &Shown, acts: &mut Vec<Act>) {
        let p = ui.painter_at(rect);
        p.rect_filled(rect, SQUARE, DARK);
        let left = rect.with_max_x(rect.left() + (rect.width() * LEFT).round());
        match &shown.top {
            Some(item) => {
                let ground = ui.interact(rect, ui.scope_id().with("download-ground"), Sense::CLICK);
                self.menu(ctx, &ground, 0, item, acts);
                self.picture(ui, ctx, left, item, acts);
            }
            // A light from the left, half as wide.
            None => {
                let half = left.with_max_x(left.center().x);
                let reach = vec2(half.width(), half.height() / 2.0).length();
                p.add(s::shaded(half, 24, 8, 0.0, |at| {
                    let k = 1.0 - (at.distance(half.left_center()) / reach - 0.3) / 0.6;
                    w::mix(hex(0x0056d6), s::BLUE, (at.x - half.left()) / half.width()).gamma_multiply(0.3 * k.clamp(0.0, 1.0))
                }));
            }
        }
        let column = Rect::from_min_max(pos2(left.right() + 24.0, rect.top() + 20.0), rect.max - vec2(24.0, 14.0));
        if shown.far.is_some() {
            self.far_figure(ui, column, shown);
        } else {
            self.graph(ui, left);
            self.figures(ui, ctx, column);
        }
        if let Some(item) = &shown.top {
            self.details(ui, column.with_min_y(column.top() + 37.0), item, shown.paused, acts);
        }
        self.steam.places[0] = Some(rect);
        self.picker(ui, ctx, rect);
        // As in Steam the settings of this computer have no button beside the downloads of another one.
        if shown.far.is_some() {
            return;
        }
        // Over the graph, which has places to hover too.
        let cog = Rect::from_min_size(rect.right_top() + vec2(-52.0, 20.0), Vec2::splat(28.0));
        let tip = t!("Open Download Settings");
        let resp = spot(ui, "download-settings", cog, tip);
        ui.painter().rect_filled(cog, 2.0, if resp.hovered() { s::TEXT_DEAD } else { s::MENU });
        g::paint(ui, cog.shrink(5.5), g::COG, s::TEXT);
        s::focus(ui, &resp, cog, 2.0);
        if s::tip_at(resp, tip, RectAlign::LEFT).clicked() {
            acts.push(Act::Open("settings", Some("downloads".into())));
        }
    }

    /// The wide picture of the game with its logo, both fading into the ground.
    fn picture(&mut self, ui: &mut Ui, ctx: &mut Ctx, left: Rect, item: &Item, acts: &mut Vec<Act>) {
        let p = ui.painter_at(left);
        let (hero, logo, header) = (art::hero(item.id), art::logo(item.id), art::header(item.id));
        let missing = |url: &str| w::image_state(ui, url) == w::ImageState::Missing;
        let wide = !missing(&hero);
        // The list of the computers stands under the logo.
        let picker = !ctx.state.remote_pcs.is_empty();
        // Half of the window and drawn larger by half, or 330 points for the small picture.
        let width = if wide { (ui.ctx().content_rect().width() / 2.0).min(left.width()) } else { 330.0 };
        let place = Rect::from_min_size(left.min, vec2(width, HEAD));
        let full = if wide { place.size() } else { vec2(width, width * 215.0 / 460.0) } * 1.5;
        if let Some(texture) = w::cover_texture(ui, &[if wide { &hero } else { &header }], full) {
            let at = Rect::from_center_size(place.center(), full);
            let uv = w::cover_uv(texture.size, full);
            // Opaque up to here, then it fades out to the right end.
            let solid = if wide { 0.4 } else { 0.6 };
            let inside = p.with_clip_rect(place);
            inside.add(cover::bent(texture, uv, at, [48, 1], |q| q, |q| {
                let x = (q.x - place.left()) / place.width();
                let veil = w::mix(Color32::WHITE, hex(0x0056d6), ((x - 0.15) / 0.75).clamp(0.0, 1.0));
                veil.gamma_multiply(1.0 - ((x - solid) / (1.0 - solid)).clamp(0.0, 1.0))
            }));
        }
        let spot_ = place.intersect(left);
        let resp = spot(ui, "download-picture", spot_, &item.name);
        if wide && !missing(&logo) {
            let slot = Rect::from_min_size(place.min + vec2(20.0, 0.05 * HEAD), vec2((width / 2.0).min(530.0), if picker { 0.75 } else { 0.9 } * HEAD));
            if let Some(dark) = w::blurred_texture(ui, &logo, slot.size()) {
                let scale = (slot.width() / dark.size.x).min(slot.height() / dark.size.y);
                let at = Rect::from_center_size(slot.center() + vec2(0.0, 4.0), dark.size * scale);
                egui::Image::from_texture(dark).tint(Color32::from_black_alpha(191)).paint_at(ui, at);
            }
            w::paint_contain(ui, slot, &logo, egui::Align2::CENTER_CENTER);
        } else {
            let y = place.bottom() - if picker { 67.0 } else { 37.0 };
            let icon = Rect::from_center_size(pos2(place.left() + 30.0, y), Vec2::splat(20.0));
            let known = ctx.state.apps.as_ref().and_then(|a| a.get(&item.id)).and_then(|a| a.icon.as_deref()).map(|i| art::icon(item.id, i));
            let mut x = icon.left();
            if known.is_some_and(|url| w::paint_cover(ui, icon, &url, SQUARE)) {
                x = icon.right() + 10.0;
            }
            let text = s::cut(&p, &item.name, w::font(28.0), Color32::WHITE, left.right() - x - 20.0);
            s::galley(&p, pos2(x, y), Align::Min, text, Color32::WHITE);
        }
        s::focus(ui, &resp, spot_.shrink(2.0), SQUARE);
        if resp.clicked() {
            acts.push(Act::Open("library", Some(item.id.to_string())));
        }
        self.menu(ctx, &resp, 0, item, acts);
    }

    /// The speeds of the last two minutes: the network as bars, the disk as a line.
    fn graph(&self, ui: &Ui, left: Rect) {
        let place = Rect::from_min_max(pos2(left.left() + 200.0, left.bottom() - 0.6 * HEAD), left.max);
        let Some(last) = self.steam.trace.back().filter(|_| place.width() > 0.0) else { return };
        let begin = last.time.saturating_sub(SPAN);
        let step = place.width() / (SPAN as f32 + 0.5);
        let most = |of: fn(&Sample) -> u64| self.steam.trace.iter().map(of).max().unwrap_or(0).max(1) as f32;
        let (net, disk) = (most(|s| s.net), most(|s| s.disk));
        // The graph fades in from the left.
        let seen = |x: f32| ((x - left.left() - 280.0) / 65.0).clamp(0.0, 1.0);
        let p = ui.painter_at(left);
        let mut curve: Vec<(f32, Pos2)> = Vec::new();
        for sample in self.steam.trace.iter().filter(|s| s.time > begin) {
            let middle = place.left() + (sample.time - begin) as f32 * step;
            // 100 of the 120 points are for the curves.
            let high = |part: f32| place.bottom() - part * place.height() / 1.2;
            let column = Rect::from_x_y_ranges(middle - 0.25 * step..=middle + 0.25 * step, high(sample.net as f32 / net)..=place.bottom());
            let hit = Rect::from_center_size(pos2(middle, place.center().y), vec2(step, place.height()));
            let resp = ui.interact(hit, ui.scope_id().with(("speed", sample.time)), Sense::hover());
            if sample.net > 0 {
                let color = if resp.hovered() { Color32::from_white_alpha(0x80) } else { s::BLUE.gamma_multiply(0.5) };
                p.rect_filled(column, SQUARE, color.gamma_multiply(seen(middle)));
            }
            curve.push((seen(middle), pos2(middle, high(sample.disk as f32 / disk))));
            if resp.hovered() {
                let time = local(sample.time);
                resp.on_hover_ui(|ui| {
                    ui.label(format!("{}:{:02}:{:02}", time / 3600 % 24, time / 60 % 60, time % 60));
                    ui.label(t!("Network {rate}", rate = self.speed(sample.net)));
                    ui.label(t!("Disk Usage {rate}", rate = self.speed(sample.disk)));
                });
            }
        }
        for pair in curve.windows(2) {
            p.line_segment([pair[0].1, pair[1].1], Stroke::new(2.0, GREEN.gamma_multiply(pair[1].0)));
        }
    }

    /// A speed in the unit of the settings, without needless zeros.
    fn speed(&self, bytes: u64) -> String {
        if self.settings.show_bits { self.rate(bytes) } else { t!("{size}/s", size = ui::bytes_short(bytes, 1)) }
    }

    /// The three figures at the right end of the block.
    fn figures(&self, ui: &Ui, ctx: &Ctx, column: Rect) {
        let sum = |of: fn(&DownloadStatus) -> u64| running(ctx.state).filter(|d| !d.paused).map(of).sum();
        let figures = [
            (t!("Network|downloads"), sum(|d| d.speed), true),
            (t!("Peak"), self.steam.peak, true),
            (t!("Disk Usage"), sum(|d| d.disk_speed), false),
        ];
        // They end where the cog begins.
        let column = column.with_max_x(column.right() - 28.0);
        let p = ui.painter_at(column);
        let texts = figures.map(|(title, value, bars)| {
            let value = LayoutJob::single_section(self.speed(value), bold(12.0, Color32::WHITE));
            (caps(&p, title, 10.0, SOFT, f32::INFINITY), s::cut_job(&p, value, f32::INFINITY), bars)
        });
        let wide = [0, 1, 2].map(|i| texts[i].0.size().x.max(texts[i].1.size().x) + 20.0);
        for ((title, value, bars), x) in texts.into_iter().zip(figure_places(wide, column.width() - 8.0)) {
            figure(&p, pos2(column.left() + x, column.top()), title, value, bars);
        }
    }

    /// What the download does, the time it takes and its buttons.
    fn details(&mut self, ui: &mut Ui, rect: Rect, item: &Item, paused: bool, acts: &mut Vec<Act>) {
        let p = ui.painter_at(rect.expand(4.0));
        // The first line: the limit, when it is updated, the notes.
        let y = rect.top() + 11.0;
        let mut x = rect.left();
        // The limit of this computer says nothing about another one.
        let far = self.steam.far.is_some();
        if self.settings.limit_bandwidth && !far {
            let grey = if self.steam.limit_off { hex(0x808080) } else { s::TEXT_DIM };
            let text = format!("{} ", t!("Downloads limited to:")).to_uppercase();
            let mut value = self.speed(self.settings.limit_kbps as u64 * 1024);
            if self.steam.limit_off {
                value = format!("{value} ({})", t!("Suspended").to_uppercase());
            }
            let place = |color| line(&format!("{text}{}", MARKS[0]), bold(12.0, s::TEXT_DEAD), &[(value.clone(), bold(12.0, color))]);
            let room = rect.right() - x;
            let wide = s::cut_job(&p, place(grey), room).size().x;
            let resp = spot(ui, "limit", Rect::from_min_size(pos2(x, y - 11.0), vec2(wide, 22.0)), &text);
            let galley = s::cut_job(&p, place(if resp.hovered() && !self.steam.limit_off { s::BLUE } else { grey }), room);
            s::galley(&p, pos2(x, y), Align::Min, galley, grey);
            if resp.clicked() {
                acts.push(Act::Open("settings", Some("downloads".into())));
            }
            x += wide + 10.0;
        }
        if item.rule != 0 {
            x = self.rule(ui, pos2(x, y), rect.right() - x, item, acts) + 10.0;
        }
        notes_link(ui, pos2(x, y), rect.right() - x, item, acts);

        let foot = rect.with_min_y(rect.bottom() - 36.0);
        let middle = (y + 11.0 + 5.0 + foot.top() - 5.0) / 2.0;
        let status = item.status.as_ref();
        // Each line has a bar of 4 points under it.
        let row = |top: f32, title: &str, value: LayoutJob, part: f32, fill: Color32, bold_title: bool| {
            let value = s::cut_job(&p, value, rect.width());
            let room = rect.width() - value.size().x - 10.0;
            let title = if bold_title { caps(&p, title, 12.0, s::TEXT_DIM, room) } else { s::cut(&p, title, w::font(12.0), Color32::WHITE, room) };
            s::galley(&p, pos2(rect.left(), top + 11.0), Align::Min, title, Color32::WHITE);
            s::galley(&p, pos2(rect.right(), top + 11.0), Align::Max, value, Color32::WHITE);
            bar(&p, Rect::from_min_size(pos2(rect.left(), top + 22.0), vec2(rect.width(), 4.0)), part, fill, s::MENU);
        };
        let percent = |part: f32| LayoutJob::single_section(format!("{}%", (part * 100.0) as u32), bold(12.0, s::TEXT_DIM));
        // One that waits for the end of the pause may have begun before.
        let part = status.map_or(item.begun().unwrap_or(0.0), DownloadStatus::fraction);
        let blue = s::BLUE.gamma_multiply(0.5);
        match status {
            _ if paused => row(middle - 13.0, t!("Paused|downloads"), percent(part), part, s::TEXT_DEAD, true),
            Some(d) => {
                let on_disk = d.disk_done as f32 / d.disk_total.max(1) as f32;
                let mut rows = Vec::new();
                if matches!(d.phase, DownloadPhase::Downloading | DownloadPhase::Finishing) && d.download_total > 0 {
                    let text = if d.downloaded >= d.download_total {
                        t!("Downloading complete")
                    } else if d.from_cache {
                        // Steam uses such a server too, but doesn't say so.
                        t!("From a cache on your network")
                    } else {
                        t!("Downloading data")
                    };
                    rows.push((text, sizes_short(d.shown()), part, blue));
                }
                let step = match d.phase {
                    DownloadPhase::Verifying | DownloadPhase::Checking => Some(t!("Validating files")),
                    DownloadPhase::Downloading if item.installed => Some(t!("Patching files")),
                    DownloadPhase::Downloading => Some(t!("Installing files")),
                    _ => None,
                };
                if let Some(step) = step.filter(|_| d.disk_total > 0) {
                    rows.push((step, percent(on_disk), on_disk, GREEN));
                }
                let high = rows.len() as f32 * 36.0 - 10.0;
                for (i, (title, value, part, color)) in rows.iter().enumerate() {
                    row(middle - high / 2.0 + 36.0 * i as f32, title, value.clone(), *part, *color, false);
                }
                if rows.is_empty() {
                    let text = if d.phase == DownloadPhase::Finishing { t!("Finalizing") } else { t!("Starting Download") };
                    s::galley(&p, pos2(rect.left(), middle), Align::Min, caps(&p, text, 12.0, s::TEXT_DIM, rect.width()), s::TEXT_DIM);
                }
            }
            None => {}
        }

        // The foot: the time left and the buttons.
        if let Some(d) = status.filter(|d| !paused && d.speed > 0 && d.download_total > d.downloaded) {
            let time = remaining((d.download_total - d.downloaded) / d.speed).to_uppercase();
            let rest = egui::TextFormat::simple(s::font_light(12.0), SOFT);
            let text = line(&t!("Estimated {time} remaining", time = MARKS[0]), rest, &[(time, bold(12.0, Color32::WHITE))]);
            let text = s::cut_job(&p, text, rect.width() - 94.0);
            s::galley(&p, foot.left_center(), Align::Min, text, SOFT);
        }
        let checking = status.is_some_and(DownloadStatus::verifying);
        let mut right = foot.right();
        // No request takes a game out of the queue of another computer.
        if (paused || checking) && !far {
            let cross = Rect::from_min_size(pos2(right - 28.0, foot.top() + 4.0), Vec2::splat(28.0));
            if button(ui, "remove", cross, g::CLOSE, if checking { t!("Cancel") } else { t!("Remove from Queue") }, s::TEXT_DEAD, LIT) {
                acts.push(self.removes(0, item));
            }
            right = cross.left() - 12.0;
        }
        if !checking {
            let main = Rect::from_min_size(pos2(right - 36.0, foot.top()), Vec2::splat(36.0));
            let tip = if paused { t!("Resume download|steam") } else { t!("Pause download|steam") };
            let resp = spot(ui, "pause", main, tip);
            let k = ui.ctx().animate_bool_with_time(resp.id.with("over"), resp.hovered(), 0.2);
            let at = |x: f32| w::mix(hex(0x219eff), hex(0x0a62db), (x + 2.3 * 0.25 * (1.0 - k)) / 3.3);
            w::gradient_rounded(ui.painter(), main, at(0.0), at(1.0), true, CornerRadius::same(2));
            let glyph = main.shrink(8.0);
            if paused {
                s::play_glyph(ui.painter(), glyph.shrink(3.0), Color32::WHITE);
            } else {
                for x in [glyph.left() + 4.0, glyph.right() - 8.0] {
                    ui.painter().rect_filled(Rect::from_min_size(pos2(x, glyph.top() + 3.0), vec2(4.0, 14.0)), SQUARE, Color32::WHITE);
                }
            }
            s::focus(ui, &resp, main, 2.0);
            if s::tip_at(resp, tip, RectAlign::TOP).clicked() {
                // A game page pauses its own download only: this button ends that pause too.
                acts.push(Act::Hold(!paused));
                // It is asked for now, and doesn't wait for the hours of the updates.
                if paused && !far {
                    acts.push(Act::Start(item.id));
                }
            }
        }
    }

    /// When a game is updated, if not as usual. A click opens the choice.
    /// Returns the right end of the text.
    fn rule(&self, ui: &Ui, at: Pos2, room: f32, item: &Item, acts: &mut Vec<Act>) -> f32 {
        let text = if item.rule == 1 { t!("Update on Launch") } else { t!("High Priority") };
        let wide = caps(ui.painter(), text, 12.0, s::TEXT_DIM, room);
        let place = Rect::from_min_size(at - vec2(0.0, 11.0), vec2(wide.size().x, 22.0));
        let resp = spot(ui, ("rule", item.id), place, text);
        s::galley(ui.painter(), at, Align::Min, wide, if resp.hovered() { Color32::WHITE } else { s::TEXT_DIM });
        if resp.clicked() {
            acts.push(Act::Open("library", Some(format!("props:{}", item.id))));
        }
        place.right()
    }

    // ---------- the lists ----------

    fn lists(&mut self, ui: &mut Ui, ctx: &mut Ctx, view: Rect, shown: &Shown, acts: &mut Vec<Act>) {
        let pointer = ui.input(|i| i.pointer.latest_pos());
        let target = pointer.and_then(|p| self.steam.target(p, shown));
        if self.steam.held.is_some() && shown.top.is_none() {
            // The block at the top takes a row also while it is empty.
            self.steam.places[0] = Some(view.translate(vec2(0.0, -HEAD)).with_max_y(view.top()));
        }
        let mut sections = [None; 5];
        let mut inner = ui.new_child(UiBuilder::new().id_salt("downloads").max_rect(view));
        inner.set_clip_rect(view.intersect(ui.clip_rect()));
        let area = egui::ScrollArea::vertical().auto_shrink(false).scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible);
        w::page_scroll(&inner, area).show(&mut inner, |ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            if let Some(note) = shown.far.as_ref().and_then(|far| far.note.as_ref()) {
                let at = view.min + vec2(24.0, 34.0);
                s::galley(ui.painter(), at, Align::Min, s::cut(ui.painter(), note, w::font(16.0), SOFT, view.width() - 48.0), SOFT);
                return;
            }
            let done = done_title(shown);
            let mut first = true;
            for (section, title) in [
                (NEXT, t!("Up Next|downloads")),
                (SCHEDULED, t!("Scheduled")),
                (WAITING, t!("Unscheduled")),
                (DONE, done),
            ] {
                let items = &shown.lists[section];
                let over = target.filter(|t| t.0 == section).map(|t| t.1);
                let held = self.steam.held.filter(|_| section != DONE && section != SCHEDULED);
                if items.is_empty() && !first && over.is_none() {
                    self.steam.places[section] = None;
                    continue;
                }
                ui.add_space(if first { 12.0 } else { 24.0 });
                let top = ui.cursor().top();
                self.heading(ui, section, title, items, acts);
                let place = self.list(ui, ctx, section, items, over, held.is_some(), acts);
                self.steam.places[section] = Some(place);
                sections[section] = Some(place.with_min_y(top));
                if self.steam.jump == Some(section) {
                    self.steam.jump = None;
                    ui.scroll_to_rect(place.with_min_y(top - 12.0), Some(Align::Min));
                }
                ui.add_space(if first && items.is_empty() { 0.0 } else { 24.0 });
                first = false;
            }
        });
        self.jump_bar(ui, view, shown, sections);
        // A row that is held near an end of the list moves it.
        if let Some(pos) = pointer.filter(|p| self.steam.held.is_some() && view.contains(*p)) {
            let push = (view.top() + 40.0 - pos.y).max(0.0) - (pos.y - view.bottom() + 40.0).max(0.0);
            if push != 0.0 {
                inner.scroll_with_delta(vec2(0.0, push * 0.3));
                ui.ctx().request_repaint();
            }
        }
    }

    /// The title of a section, how many games it has, and what stands at its right end.
    fn heading(&self, ui: &mut Ui, section: usize, title: &str, items: &[Item], acts: &mut Vec<Act>) {
        let far = self.steam.far.is_some();
        let clear = section == DONE && !far;
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), if clear { 44.0 } else { 34.0 }), Sense::hover());
        let y = row.center().y;
        let p = ui.painter();
        let spaced = |text: String, font: FontId, color| p.layout_job(LayoutJob::single_section(text, egui::TextFormat { extra_letter_spacing: 1.0, ..egui::TextFormat::simple(font, color) }));
        let name = s::galley(p, pos2(row.left() + 24.0, y), Align::Min, spaced(title.into(), w::font(20.0), Color32::WHITE), Color32::WHITE);
        let count = spaced(format!("({})", items.len()), w::font_medium(16.0), s::TEXT_DIM);
        let count = s::galley(p, pos2(name.right() + 7.0, y + 1.0), Align::Min, count, s::TEXT_DIM);
        let mut end = row.right() - 50.0;
        // Those that Aurora can fetch without a question.
        let ready = |i: &&Item| i.installed && !i.private;
        if section == NEXT && !far {
            end = self.hours(ui, pos2(end, y), acts) - 10.0;
        } else if clear {
            let (left, clicked) = grey_button(ui, "clear", pos2(end, y), t!("Clear All"));
            if clicked {
                acts.push(Act::Clear(items.iter().map(|i| i.id).collect()));
            }
            end = left - 10.0;
        } else if section == WAITING && !far && items.iter().filter(ready).count() > 1 {
            // Steam has no such line: there each game is asked for by itself.
            let text = |hover| LayoutJob::single_section(t!("Download all").into(), egui::TextFormat::simple(w::font(12.0), if hover { s::BLUE } else { s::TEXT_DIM }));
            let (left, clicked) = end_line(ui, "download-all", pos2(end, y), t!("Download all"), text);
            if clicked {
                acts.push(Act::FetchAll(items.iter().filter(ready).map(|i| i.id).collect()));
            }
            end = left - 10.0;
        }
        let rule = Rect::from_min_max(pos2(count.right() + 10.0, y - 1.0), pos2(end, y + 1.0));
        if rule.is_positive() {
            ui.painter().rect_filled(rule, SQUARE, hex(0x67707b).gamma_multiply(0.302));
        }
    }

    /// When games are updated by themselves, right aligned at `at`. Returns its left end.
    fn hours(&self, ui: &Ui, at: Pos2, acts: &mut Vec<Act>) -> f32 {
        let set = &self.settings;
        let text = |hover: bool| {
            let rest = |color| egui::TextFormat::simple(w::font(12.0), color);
            let lit = if hover { s::BLUE } else { s::TEXT };
            if !self.flags.lock().unwrap().auto_updates {
                LayoutJob::single_section(t!("Only update at game launch").into(), rest(if hover { s::BLUE } else { s::TEXT_DIM }))
            } else if set.schedule {
                let hours = t!("{from} to {to}", from = clock(set.schedule_from as u64 * 3600), to = clock(set.schedule_to as u64 * 3600));
                line(&t!("Auto-updates scheduled from {hours}", hours = MARKS[0]), rest(s::TEXT_DIM), &[(hours, rest(lit))])
            } else {
                LayoutJob::single_section(t!("Auto-updates enabled").into(), rest(if hover { s::BLUE } else { s::TEXT_DIM }))
            }
        };
        let (left, clicked) = end_line(ui, "hours", at, t!("Open Download Settings"), text);
        if clicked {
            acts.push(Act::Open("settings", Some("downloads".into())));
        }
        left
    }

    /// The rows of a section. `over`: where the held row would land. Returns
    /// the place of the list.
    #[allow(clippy::too_many_arguments)]
    fn list(&mut self, ui: &mut Ui, ctx: &mut Ctx, section: usize, items: &[Item], over: Option<usize>, held: bool, acts: &mut Vec<Act>) -> Rect {
        let app = self.steam.held.map(|h| h.app);
        let mine = self.steam.held.is_some_and(|h| h.from == section);
        // The place that the held row leaves stays open until it is dropped.
        let rows = items.len() + usize::from(over.is_some() && !mine);
        let high = if rows == 0 { 85.0 } else { rows as f32 * ROW + 5.0 };
        let (place, _) = ui.allocate_exact_size(vec2(ui.available_width(), high + 4.0), Sense::hover());
        let place = place.with_min_x(place.left() + 12.0);
        if held && over.is_some() {
            ui.painter().add(taking(place));
        } else if held && (section == NEXT || self.steam.held.is_some_and(|h| h.from != WAITING) && items.iter().any(|i| i.installed)) {
            ui.painter().add(cover::drop_frame(place, false, 5.0));
        }
        if items.is_empty() && over.is_none() {
            let at = pos2(place.left() + 26.0, place.top() + 2.0 + 16.0);
            s::line(ui.painter(), at, Align::Min, t!("Nothing is waiting to download"), w::font(16.0), SOFT);
        }
        let mut slot = 0;
        for (index, item) in items.iter().enumerate() {
            if app == Some(item.id) {
                continue;
            }
            if over == Some(slot) {
                slot += 1;
            }
            let mut y = slot as f32;
            if app.is_some() {
                y = ui.ctx().animate_value_with_time(ui.scope_id().with(("slot", item.id)), y, 0.2);
            }
            let row = Rect::from_min_size(pos2(place.left() + 2.0, place.top() + 7.0 + y * ROW), vec2(place.width() - 4.0, ROW));
            if ui.is_rect_visible(row) || app == Some(item.id) {
                self.row(ui, ctx, row, section, index, item, items, acts);
            }
            slot += 1;
        }
        place
    }

    /// A game in a list.
    #[allow(clippy::too_many_arguments)]
    fn row(&mut self, ui: &mut Ui, ctx: &mut Ctx, rect: Rect, section: usize, index: usize, item: &Item, items: &[Item], acts: &mut Vec<Act>) {
        // For the menu and for dragging. The keyboard goes to the grip and the buttons.
        // No request changes the order of another computer.
        let far = self.steam.far;
        let sense = if section == DONE || far.is_some() { Sense::CLICK } else { Sense::CLICK | Sense::DRAG };
        let ground = ui.interact(rect, ui.scope_id().with(("row", item.id)), sense);
        let lifted = self.steam.held.is_some_and(|h| h.app == item.id);
        let hover = lifted || self.steam.held.is_none() && ui.rect_contains_pointer(rect);
        let k = ui.ctx().animate_bool_with_time(ground.id.with("over"), hover, 0.1);
        ui.painter().rect_filled(rect, 2.0, s::MENU.gamma_multiply(k));
        if ground.drag_started_by(egui::PointerButton::Primary)
            && let Some(pos) = ui.input(|i| i.pointer.press_origin())
        {
            self.steam.held = Some(Held { app: item.id, from: section, at: pos - rect.min });
        }
        self.menu(ctx, &ground, section, item, acts);

        let picture = Rect::from_min_size(rect.min + vec2(12.0, 8.0), vec2(161.0, 75.0));
        if let Some(resp) = ctx.with_ext("library", |lib: &mut Library, cx| lib.steam_download_picture(ui, cx, picture, item.id, &item.name)) {
            self.menu(ctx, &resp, section, item, acts);
        }
        let y = rect.center().y;
        // Under the pointer, and when the keyboard is there.
        let cross = Rect::from_min_size(pos2(rect.right() - 36.0, y - 14.0), Vec2::splat(28.0));
        let gone = item.failed().is_some() && !item.installed;
        if (section != WAITING || gone) && far.is_none() {
            let tip = if section == DONE || gone { t!("Remove from List") } else { t!("Remove from Queue") };
            let id = ui.scope_id().with(("remove", item.id));
            if hover || ui.memory(|m| m.has_focus(id)) {
                if button(ui, ("remove", item.id), cross, g::CLOSE, tip, s::TEXT_DEAD, LIT) {
                    acts.push(self.removes(section, item));
                }
            } else {
                spot(ui, ("remove", item.id), cross, tip);
            }
        }
        let mut end = cross.left() - 12.0;
        if let Some(pc) = far.filter(|_| section == DONE) {
            end = self.far_end(ui, ctx, pc, pos2(end, y), item, acts) - 24.0;
        } else if section == DONE {
            let play = Rect::from_min_max(pos2(end - 164.0, y - 20.0), pos2(end, y + 20.0));
            ctx.with_ext("library", |lib: &mut Library, cx| lib.steam_download_play(ui, cx, play, item.id));
            end = play.left() - 24.0;
        } else {
            let main = Rect::from_min_size(pos2(end - 36.0, y - 18.0), Vec2::splat(36.0));
            let checking = item.status.as_ref().is_some_and(DownloadStatus::verifying);
            let (glyph, tip) = if item.failed().is_some() { (g::RETRY, t!("Retry now")) } else { (g::INSTALL, t!("Download now")) };
            if !checking && button(ui, ("now", item.id), main, glyph, tip, if hover { s::TEXT_DEAD } else { s::MENU }, LIT) {
                acts.push(if section == NEXT { Act::Start(item.id) } else { Act::Fetch(item.id, 0) });
            }
            end = main.left() - 24.0;
        }

        // Name and size at the left, the state in a fifth of the width at the right.
        let left = picture.right() + 24.0;
        let state = ((end - left) * 0.2).max(90.0);
        let room = end - state - 24.0 - left;
        let p = ui.painter().clone();
        let name = s::cut(&p, &item.name, w::font(18.0), Color32::WHITE, room - 24.0);
        // Another computer may not say how large a game is: then nothing stands under the name.
        let up = if far.is_some() && item.size.is_none() { 0.0 } else { 11.5 };
        let name = s::galley(&p, pos2(left, y - up), Align::Min, name, Color32::WHITE);
        skipped(ui, pos2(name.right() + 14.0, y - up), item);
        let mut x = left;
        if let Some(size) = item.size {
            let text = s::cut_job(&p, sizes(size, 10.0), room);
            x = s::galley(&p, pos2(x, y + 11.5), Align::Min, text, s::TEXT_DIM).right() + 10.0;
        }
        let waits = section == WAITING && item.rule == 1 && item.failed().is_none();
        if item.rule != 0 && !waits {
            x = self.rule(ui, pos2(x, y + 11.5), left + room - x, item, acts) + 10.0;
        }
        notes_link(ui, pos2(x, y + 11.5), left + room - x, item, acts);

        // The state.
        let track = if hover { hex(0x67707b).gamma_multiply(0.5) } else { s::MENU };
        let percent = |part: f32, text: &str| {
            let at = Rect::from_min_size(pos2(end - state, y - 13.0), vec2(state, 26.0));
            s::galley(&p, at.min + vec2(0.0, 11.0), Align::Min, caps(&p, text, 12.0, s::TEXT_DIM, state - 40.0), s::TEXT_DIM);
            let number = caps(&p, &format!("{}%", (part * 100.0) as u32), 12.0, Color32::WHITE, 40.0);
            s::galley(&p, at.right_top() + vec2(0.0, 11.0), Align::Max, number, Color32::WHITE);
            bar(&p, at.with_min_y(at.bottom() - 4.0), part, if hover { LIT } else { s::TEXT_DEAD }, track);
        };
        let several = |text: &str, color: Color32| {
            let mut job = LayoutJob::single_section(text.to_uppercase(), egui::TextFormat { line_height: Some(22.0), ..bold(12.0, color) });
            job.wrap.max_width = state;
            job.wrap.max_rows = 3;
            job.halign = Align::Max;
            let galley = p.layout_job(job);
            let place = Rect::from_min_size(pos2(end - state, y - galley.size().y / 2.0), vec2(state, galley.size().y));
            p.galley(pos2(end, place.top()), galley, color);
            place
        };
        let clock = local(now());
        if let Some(why) = item.failed() {
            let place = several(&i18n::tr_dyn(why), hex(0xde3618));
            ui.interact(place, ground.id.with("why"), Sense::hover()).on_hover_text(i18n::tr_dyn(why));
        } else if let Some(d) = item.status.as_ref().filter(|d| d.verifying()) {
            percent(d.fraction(), t!("Validating files"));
        } else if section == DONE && far.is_some() {
            // Its state stands where the button is.
        } else if section == DONE {
            let at = item.status.as_ref().and_then(|d| d.ended).map(local).unwrap_or(clock);
            several(&t!("Completed: {when}", when = when(at, clock)), s::TEXT_DIM);
        } else if section == SCHEDULED {
            several(&when(item.at, clock), s::TEXT_DIM);
        } else if section == NEXT && items.iter().find(|i| i.status.is_none()).is_some_and(|i| i.id == item.id) {
            match item.begun() {
                Some(part) => percent(part, t!("Next|downloads")),
                None => _ = several(t!("Next|downloads"), s::TEXT_DIM),
            }
        } else if item.private {
            let place = several(t!("Private version"), s::TEXT_DIM);
            ui.interact(place, ground.id.with("private"), Sense::hover()).on_hover_text(crate::builtin::library::private::why());
        } else if waits {
            let resp = several(t!("Update on Launch"), s::TEXT_DIM);
            if spot(ui, ("rule", item.id), resp, t!("Update on Launch")).clicked() {
                acts.push(Act::Open("library", Some(format!("props:{}", item.id))));
            }
        } else if let Some(part) = item.begun() {
            percent(part, "");
        }
        if section != DONE && far.is_none() {
            self.grip(ui, rect, hover, section, index, item, items, acts);
        }
    }

    /// The three lines in the middle of a row that can be dragged. With the
    /// keyboard on them, the arrow keys move a row of the queue.
    #[allow(clippy::too_many_arguments)]
    fn grip(&self, ui: &Ui, rect: Rect, hover: bool, section: usize, index: usize, item: &Item, items: &[Item], acts: &mut Vec<Act>) {
        let spot = Rect::from_center_size(rect.center() + vec2(0.0, 1.0), Vec2::splat(24.0));
        let id = ui.scope_id().with(("grip", item.id));
        // The pointer drags the row itself.
        let queued = section == NEXT && item.status.is_none();
        let resp = ui.interact(spot, id, if queued { Sense::focusable_noninteractive() } else { Sense::hover() });
        resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, t!("Drag to change the order")));
        if hover || resp.has_focus() {
            g::paint(ui, spot, g::GRIP, s::TEXT_DEAD);
        }
        s::focus(ui, &resp, spot, 2.0);
        if !resp.has_focus() {
            return;
        }
        ui.memory_mut(|m| m.set_focus_lock_filter(id, egui::EventFilter { vertical_arrows: true, ..Default::default() }));
        let (up, down) = ui.input(|i| (i.key_pressed(Key::ArrowUp), i.key_pressed(Key::ArrowDown)));
        let ids: Vec<AppId> = items.iter().filter(|i| i.status.is_none()).map(|i| i.id).collect();
        let at = index - (items.len() - ids.len());
        let to = if up { at.checked_sub(1) } else if down { Some(at + 1).filter(|to| *to < ids.len()) } else { None };
        if let Some(to) = to {
            let (mut order, moved) = (ids.clone(), ids[at]);
            order.swap(at, to);
            acts.push(Act::Order(order, moved));
        }
    }

    /// What the cross of a row does.
    fn removes(&self, section: usize, item: &Item) -> Act {
        match section {
            DONE | WAITING => Act::Clear(vec![item.id]),
            SCHEDULED => Act::LeaveOut(item.id),
            _ if item.status.as_ref().is_some_and(DownloadStatus::verifying) => Act::CancelCheck(item.id),
            _ => Act::Remove { id: item.id, top: section == 0 },
        }
    }

    /// The row under the pointer, and what happens when it is let go.
    fn held_row(&mut self, ui: &mut Ui, ctx: &mut Ctx, shown: &Shown, acts: &mut Vec<Act>) {
        let Some(held) = self.steam.held else { return };
        let item = shown.lists[held.from].iter().find(|i| i.id == held.app).cloned();
        let pointer = ui.input(|i| i.pointer.latest_pos());
        let (Some(item), Some(pos), true) = (item, pointer, ui.input(|i| i.pointer.any_down() || i.pointer.any_released())) else {
            self.steam.held = None;
            return;
        };
        let target = self.steam.target(pos, shown);
        if target.is_some_and(|t| t.0 == 0)
            && let Some(head) = self.steam.places[0]
        {
            ui.painter().rect_stroke(head, SQUARE, Stroke::new(2.0, hex(0x1e90ff)), egui::StrokeKind::Inside);
        } else if let Some(head) = self.steam.places[0] {
            ui.painter().add(cover::drop_frame(head, false, 0.0));
        }
        if ui.input(|i| i.pointer.any_released()) {
            self.steam.held = None;
            if let Some((section, place)) = target {
                acts.extend(dropped(held, section, place, shown));
            }
            return;
        }
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        let wide = self.steam.places.iter().skip(1).flatten().next().map_or(600.0, |r| r.width() - 4.0);
        let rect = Rect::from_min_size(pos - held.at, vec2(wide, ROW));
        let layer = LayerId::new(Order::Foreground, ui.scope_id().with("held"));
        let mut over = ui.new_child(UiBuilder::new().layer_id(layer).max_rect(rect));
        over.set_clip_rect(ui.ctx().content_rect());
        self.row(&mut over, ctx, rect, held.from, usize::MAX, &item, &[], &mut Vec::new());
    }

    /// The menu of a game of this page: its own lines, then those of the library.
    fn menu(&mut self, ctx: &mut Ctx, resp: &Response, section: usize, item: &Item, acts: &mut Vec<Act>) {
        if let Some(pc) = self.steam.far {
            return self.far_menu(ctx, pc, resp, item, acts);
        }
        let running = section == 0 && !ctx.state.downloads_held && item.status.as_ref().is_some_and(|d| !d.paused);
        let checking = item.status.as_ref().is_some_and(DownloadStatus::verifying);
        let starts = self.steam.start.is_some_and(|s| s.0 == item.id);
        let limit = self.settings.limit_bandwidth.then_some(self.steam.limit_off);
        let remove = self.removes(section, item);
        let gone = section == WAITING && !(item.failed().is_some() && !item.installed);
        ctx.with_ext("library", |lib: &mut Library, cx| {
            lib.steam_download_menu(cx, resp, item.id, None, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let mut add = |ui: &mut Ui, resp: Response, act: Act| {
                    if resp.clicked() {
                        acts.push(act);
                        ui.close();
                    }
                };
                // A line has no room for its tick until it has one.
                let choice = |ui: &mut Ui, label, on| if on { s::menu_check(ui, label, true) } else { s::menu_item(ui, label) };
                if section == 0 && !checking {
                    let resp = choice(ui, t!("Launch when Complete"), starts);
                    add(ui, resp, Act::StartAfter(item.id));
                    if let Some(off) = limit {
                        let resp = choice(ui, t!("Suspend Download Limit"), off);
                        add(ui, resp, Act::LimitOff);
                    }
                }
                if !running && !gone {
                    let label = if matches!(section, DONE | WAITING) { t!("Remove from List") } else { t!("Remove from Queue") };
                    let resp = s::menu_item(ui, label);
                    add(ui, resp, remove);
                }
                if let Some(index) = item.notes {
                    let resp = s::menu_item(ui, t!("View Patch Notes"));
                    add(ui, resp, Act::Notes(item.id, index));
                }
                let resp = s::menu_item(ui, t!("View in Library"));
                add(ui, resp, Act::Open("library", Some(item.id.to_string())));
            });
        });
    }

    /// The bar at the bottom that names the first section below what is in
    /// sight. A click brings it up.
    fn jump_bar(&mut self, ui: &Ui, view: Rect, shown: &Shown, sections: [Option<Rect>; 5]) {
        let below = |s: usize| sections[s].is_some_and(|r| r.top() > view.bottom() - JUMP);
        let first = [SCHEDULED, WAITING, DONE].into_iter().find(|&s| below(s));
        for (section, title) in [(SCHEDULED, t!("Scheduled")), (WAITING, t!("Unscheduled")), (DONE, done_title(shown))] {
            let k = ui.ctx().animate_bool_with_time(ui.scope_id().with(("jump", section)), first == Some(section) && self.steam.held.is_none(), 0.25);
            if k == 0.0 {
                continue;
            }
            let rect = Rect::from_min_size(pos2(view.left(), view.bottom() - JUMP * k), vec2(view.width(), JUMP));
            let resp = spot(ui, ("jump-to", section), rect.intersect(view), title);
            let p = ui.painter_at(view);
            p.rect_filled(rect, SQUARE, hex(0x3c4858));
            let y = rect.center().y;
            let name = s::galley(&p, pos2(rect.left() + 20.0, y), Align::Min, caps(&p, title, 12.0, Color32::WHITE, rect.width()), Color32::WHITE);
            let count = format!("({})", shown.lists[section].len());
            s::galley(&p, pos2(name.right() + 6.0, y), Align::Min, caps(&p, &count, 12.0, Color32::WHITE, 90.0), Color32::WHITE);
            s::galley(&p, pos2(rect.right() - 20.0, y), Align::Max, caps(&p, t!("View|downloads"), 12.0, Color32::WHITE, 200.0), Color32::WHITE);
            s::focus(ui, &resp, rect.shrink(2.0), SQUARE);
            if resp.clicked() {
                self.steam.jump = Some(section);
            }
        }
    }
}

/// Where the three figures of these widths begin: every 110 points, closer
/// together when they need more than `room`.
fn figure_places(wide: [f32; 3], room: f32) -> [f32; 3] {
    let steps = [wide[0], wide[1]].map(|w| (w + 10.0).max(110.0));
    let spare = [steps[0] - wide[0] - 4.0, steps[1] - wide[1] - 4.0];
    let part = ((steps[0] + steps[1] + wide[2] - room) / (spare[0] + spare[1])).clamp(0.0, 1.0);
    let second = steps[0] - part * spare[0];
    [0.0, second, second + steps[1] - part * spare[1]]
}

/// The title of the last section. Steam does not tell what another computer
/// has finished, so there it is what is installed.
fn done_title(shown: &Shown) -> &'static str {
    if shown.far.is_some() { t!("Installed") } else { t!("Completed|downloads") }
}

/// A figure at the top right: its glyph, its title and the value under it.
fn figure(p: &Painter, at: Pos2, title: Arc<Galley>, value: Arc<Galley>, bars: bool) {
    let (x, y) = (at.x, at.y + 7.0);
    if bars {
        for (from, high) in [(2.0, 5.0), (6.0, 11.0), (10.0, 8.0)] {
            p.rect_filled(Rect::from_min_max(pos2(x + from, y + 6.0 - high), pos2(x + from + 2.0, y + 6.0)), SQUARE, s::BLUE.gamma_multiply(0.9));
        }
    } else {
        p.rect_filled(Rect::from_min_size(pos2(x, y - 1.0), vec2(14.0, 2.0)), SQUARE, GREEN);
    }
    s::galley(p, pos2(x + 20.0, y), Align::Min, title, SOFT);
    s::galley(p, pos2(x + 20.0, at.y + 23.0), Align::Min, value, Color32::WHITE);
}

/// The grey button of 40 points that ends at `at`. Returns its left end and
/// whether it was clicked.
fn grey_button(ui: &Ui, id: impl egui::AsIdSalt, at: Pos2, label: &str) -> (f32, bool) {
    let text = ui.painter().layout_no_wrap(label.into(), w::font(16.0), Color32::WHITE);
    let rect = Rect::from_min_max(pos2(at.x - (text.size().x + 48.0).ceil().max(166.0), at.y - 20.0), pos2(at.x, at.y + 20.0));
    let resp = spot(ui, id, rect, label);
    ui.painter().rect_filled(rect, 2.0, if resp.hovered() { s::TEXT_DEAD } else { s::MENU });
    s::galley(ui.painter(), rect.center(), Align::Center, text, Color32::WHITE);
    s::focus(ui, &resp, rect, 2.0);
    (rect.left(), resp.clicked())
}

/// A line that ends at `at` and can be clicked. `text` says how it looks, also
/// under the pointer. Returns its left end and whether it was clicked.
fn end_line(ui: &Ui, id: &str, at: Pos2, name: &str, text: impl Fn(bool) -> LayoutJob) -> (f32, bool) {
    let size = ui.painter().layout_job(text(false)).size();
    let rect = Rect::from_min_max(pos2(at.x - size.x, at.y - 8.0), pos2(at.x, at.y + 8.0));
    let resp = spot(ui, id, rect, name);
    s::galley(ui.painter(), at, Align::Max, ui.painter().layout_job(text(resp.hovered())), s::TEXT_DIM);
    s::focus(ui, &resp, rect, 2.0);
    (rect.left(), resp.clicked())
}

/// The player took it out of the queue: no failure.
fn cancelled(d: &DownloadStatus) -> bool {
    d.error.as_deref() == Some("cancelled")
}

/// [`sizes`] without words, over the bar of the running download.
fn sizes_short(size: (u64, u64)) -> LayoutJob {
    let part = |n: u64| ui::bytes(n).to_uppercase();
    line(&format!("{}/{}", MARKS[0], MARKS[1]), bold(12.0, s::TEXT_DIM), &[(part(size.0), bold(12.0, s::TEXT)), (part(size.1), bold(12.0, s::TEXT_DIM))])
}

/// The list that a held row would land in.
fn taking(rect: Rect) -> Shape {
    let light = rect.lerp_inside(vec2(0.33, 0.45));
    let ground = s::shaded(rect, 16, 8, 0.0, |at| w::mix(hex(0x115994), hex(0x08253d), ((at - light) / rect.size()).length()));
    Shape::Vec(vec![ground.into(), Shape::rect_stroke(rect, 5.0, Stroke::new(2.0, hex(0x1e90ff)), egui::StrokeKind::Inside)])
}

/// What a row does where it was let go.
fn dropped(held: Held, section: usize, place: usize, shown: &Shown) -> Vec<Act> {
    let id = held.app;
    let queue: Vec<AppId> = shown.lists[NEXT].iter().filter(|i| i.status.is_none()).map(|i| i.id).collect();
    // Rows of a running check stand before the queue.
    let place = if section == NEXT { place.saturating_sub(shown.lists[NEXT].len() - queue.len()) } else { place };
    match (held.from, section) {
        (NEXT, 0) => vec![Act::Start(id)],
        (_, 0) => vec![Act::Fetch(id, 0)],
        (NEXT, NEXT) => {
            let mut order: Vec<AppId> = queue.iter().copied().filter(|i| *i != id).collect();
            order.insert(place.min(order.len()), id);
            if order == queue { Vec::new() } else { vec![Act::Order(order, id)] }
        }
        (_, NEXT) => vec![Act::Fetch(id, place + 1)],
        (NEXT, WAITING) => vec![Act::Remove { id, top: false }],
        (SCHEDULED, WAITING) => vec![Act::LeaveOut(id)],
        _ => Vec::new(),
    }
}

/// "Patch notes", which opens the post about the update.
fn notes_link(ui: &Ui, at: Pos2, room: f32, item: &Item, acts: &mut Vec<Act>) {
    let Some(index) = item.notes.filter(|_| room > 60.0) else { return };
    let text = t!("Patch notes|downloads");
    let galley = caps(ui.painter(), text, 12.0, s::BLUE, room - 20.0);
    let place = Rect::from_min_size(at - vec2(0.0, 11.0), vec2(galley.size().x + 20.0, 22.0));
    let resp = spot(ui, ("notes", item.id), place, text);
    let color = if resp.hovered() { hex(0x99d4ff) } else { s::BLUE };
    g::paint(ui, Rect::from_center_size(at + vec2(8.0, 0.0), Vec2::splat(14.0)), g::PAPER, color);
    s::galley(ui.painter(), at + vec2(20.0, 0.0), Align::Min, caps(ui.painter(), text, 12.0, color, room - 20.0), color);
    s::focus(ui, &resp, place, 2.0);
    if resp.clicked() {
        acts.push(Act::Notes(item.id, index));
    }
}

/// The mark beside the name of a game of which parts were skipped, with a card
/// that says which. Steam has the same mark for updates with several contents.
fn skipped(ui: &Ui, at: Pos2, item: &Item) {
    let Some(d) = item.status.as_ref().filter(|d| !d.notes.is_empty()) else { return };
    let spot = Rect::from_center_size(at, Vec2::splat(12.0));
    g::paint(ui, spot, g::INFO, s::TEXT_DEAD);
    ui.interact(spot.expand(3.0), ui.scope_id().with(("content", item.id)), Sense::hover()).on_hover_ui(|ui| {
        ui.label(t!("Content Information").to_uppercase());
        ui.label(format!("{} ({})", t!("Game content"), ui::bytes(d.shown().1)));
        for note in &d.notes {
            ui.label(i18n::tr_dyn(note));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::Event;
    use std::path::PathBuf;

    fn game(id: AppId) -> Item {
        Item { id, name: format!("Game {id}"), ..Default::default() }
    }

    #[test]
    fn the_hours_begin_again_tomorrow() {
        let noon = 20_000 * 86_400 + 12 * 3600;
        assert_eq!(next(noon, 14) - noon, 2 * 3600);
        assert_eq!(next(noon, 12) - noon, 86_400, "it has begun already, so the next one is tomorrow");
        assert_eq!(next(noon, 3) - noon, 15 * 3600);
    }

    #[test]
    fn a_planned_update_says_its_day_as_steam_does() {
        // Sunday 14 February 2027, 3:00.
        let now = 20_863 * 86_400 + 3 * 3600;
        let day = |days: u64| when(now + days * 86_400 + 5 * 3600 + 5 * 60, now);
        assert_eq!([0, 1, 2, 6].map(day), ["Today 8:05 AM", "Tomorrow 8:05 AM", "Tuesday 8:05 AM", "Saturday 8:05 AM"]);
        assert_eq!([7, 10].map(day), ["Sun, February 21 8:05 AM", "Wed, February 24 8:05 AM"]);
        assert_eq!(when(now - 9 * 86_400, now), "5 Feb 2027 3:00 AM", "what is past has the year");

        // Only in the hours that were chosen, also on a day that is far away.
        let mut page = Downloads::new(Default::default());
        let planned = now + 10 * 86_400;
        assert_eq!([page.begins(None, now), page.begins(Some(planned), now)], [now, planned]);
        (page.settings.schedule, page.settings.schedule_from, page.settings.schedule_to) = (true, 22, 2);
        assert_eq!([page.begins(None, now), page.begins(Some(planned), now)], [now + 19 * 3600, planned + 19 * 3600]);
        assert_eq!(page.begins(Some(planned - 2 * 3600), now), planned - 2 * 3600);
    }

    #[test]
    fn values_stand_in_a_line_with_their_own_look() {
        let (rest, value) = (bold(12.0, s::TEXT_DIM), bold(12.0, Color32::WHITE));
        let job = line("from \u{2} to \u{1}.", rest.clone(), &[("b".into(), value.clone()), ("a".into(), value.clone())]);
        assert_eq!(job.text, "from a to b.");
        let colors: Vec<Color32> = job.sections.iter().map(|s| s.format.color).collect();
        assert_eq!(colors, [rest.color, value.color, rest.color, value.color, rest.color]);
        assert_eq!(sizes((0, 1 << 30), 10.0).text, ui::bytes(1 << 30).to_uppercase());
    }

    #[test]
    fn a_row_does_what_the_list_it_is_dropped_on_means() {
        let mut shown = Shown::default();
        shown.lists[NEXT] = [1, 2, 3].map(game).into();
        shown.lists[WAITING] = vec![Item { installed: true, ..game(4) }];
        let from = |app, from| Held { app, from, at: Vec2::ZERO };
        let order = |acts: Vec<Act>| match &acts[..] {
            [Act::Order(order, _)] => order.clone(),
            [] => Vec::new(),
            _ => panic!("no order"),
        };
        assert_eq!(order(dropped(from(1, NEXT), NEXT, 2, &shown)), [2, 3, 1]);
        assert_eq!(order(dropped(from(3, NEXT), NEXT, 0, &shown)), [3, 1, 2]);
        assert!(matches!(dropped(from(1, NEXT), NEXT, 2, &shown)[..], [Act::Order(_, 1)]), "game 2 is first now, but this one was moved");
        assert!(order(dropped(from(2, NEXT), NEXT, 1, &shown)).is_empty(), "it is there already");
        assert!(matches!(dropped(from(2, NEXT), 0, 0, &shown)[..], [Act::Start(2)]));
        assert!(matches!(dropped(from(4, WAITING), 0, 0, &shown)[..], [Act::Fetch(4, 0)]));
        assert!(matches!(dropped(from(4, WAITING), NEXT, 1, &shown)[..], [Act::Fetch(4, 2)]));
        assert!(matches!(dropped(from(1, NEXT), WAITING, 0, &shown)[..], [Act::Remove { id: 1, top: false }]));
        // A check of files stands before the queue and is no part of it.
        shown.lists[NEXT].insert(0, Item { status: Some(status(9, DownloadPhase::Verifying)), ..game(9) });
        assert!(matches!(dropped(from(4, WAITING), NEXT, 1, &shown)[..], [Act::Fetch(4, 1)]), "before game 1");
        assert_eq!(order(dropped(from(3, NEXT), NEXT, 1, &shown)), [3, 1, 2]);
        shown.lists[NEXT].remove(0);

        // Only an update can wait: a new game would be gone from the page.
        let mut state = State { places: [None; 5], ..Default::default() };
        state.places[NEXT] = Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(900.0, 7.0 + 3.0 * ROW)));
        state.places[WAITING] = Some(Rect::from_min_size(pos2(0.0, 400.0), vec2(900.0, 7.0 + ROW)));
        state.held = Some(from(1, NEXT));
        assert_eq!(state.target(pos2(50.0, 420.0), &shown), None);
        assert_eq!(state.target(pos2(50.0, 7.0 + 1.5 * ROW), &shown), Some((NEXT, 1)));
        assert_eq!(state.target(pos2(50.0, 6.0 + 3.0 * ROW), &shown), Some((NEXT, 2)), "behind the two others");
        state.held = Some(from(4, WAITING));
        assert_eq!(state.target(pos2(50.0, 6.0 + 3.0 * ROW), &shown), Some((NEXT, 2)));
    }

    #[test]
    fn the_peak_is_of_one_game_and_the_graph_of_two_minutes() {
        let mut state = State::default();
        state.sample_at(1000, 1, 50, 5);
        state.sample_at(1001, 1, 20, 5);
        assert_eq!(state.peak, 50);
        state.sample_at(1002, 2, 10, 5);
        assert_eq!((state.peak, state.trace.len()), (10, 3));
        state.sample_at(1001 + SPAN, 2, 10, 5);
        assert_eq!(state.trace.len(), 3, "the first one is gone");
        state.sample_at(1003 + SPAN, 2, 10, 5);
        assert_eq!(state.trace.iter().map(|s| s.time - SPAN).collect::<Vec<_>>()[..], [1001, 1002, 1003], "without a gap");
    }

    /// The page with what it is shown and what it sends.
    pub(super) struct Bench {
        egui: egui::Context,
        pub(super) theme: Theme,
        pub(super) state: client::State,
        pub(super) local: local::LocalState,
        pub(super) registry: extensions::Registry,
        pub(super) page: Downloads,
        pub(super) sent: Vec<Command>,
        size: Vec2,
        shapes: Vec<egui::epaint::ClippedShape>,
        time: f64,
    }

    impl Bench {
        pub(super) fn new(state: client::State, local: local::LocalState) -> Self {
            let egui = egui::Context::default();
            ui::install_fonts(&egui);
            let theme = Theme { widget_style: ui::WidgetStyle::Steam, ..Theme::nevko() };
            theme.apply(&egui);
            let mut registry = extensions::Registry::default();
            registry.register(Library::default());
            let mut bench = Self { egui, theme, state, local, registry, page: Downloads::new(Default::default()), sent: Vec::new(), size: vec2(1268.0, 1254.0), shapes: Vec::new(), time: 0.0 };
            bench.frame(vec![]);
            bench.frame(vec![]);
            bench
        }

        pub(super) fn frame(&mut self, events: Vec<Event>) {
            self.time += 0.1;
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)), time: Some(self.time), events, ..Default::default() };
            let (sender, mut sent) = tokio::sync::mpsc::unbounded_channel();
            let (client, mut actions) = (client::Client::from_sender(sender), Vec::new());
            let Self { state, local, theme, registry, page, .. } = self;
            let mut out = self.egui.clone().run_ui(input, |ui| {
                let mut ctx = Ctx::new(state, local, theme, 1.0, &client, registry, &mut actions);
                assert!(page.steam_page(ui, theme, &mut ctx));
            });
            out.textures_delta.clear();
            self.shapes = out.shapes;
            self.sent.extend(std::iter::from_fn(|| sent.try_recv().ok()));
        }

        /// What a click sends, without the questions for news.
        pub(super) fn click(&mut self, at: Pos2) -> Vec<String> {
            self.sent.clear();
            let button = |pressed| Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            for events in [vec![Event::PointerMoved(at)], vec![], vec![button(true)], vec![button(false)]] {
                self.frame(events);
            }
            let named = |c: &Command| match c {
                Command::CancelDownload { app_id } => Some(format!("cancel {app_id}")),
                Command::StartDownload { app_id } => Some(format!("start {app_id}")),
                Command::HoldDownloads(on) => Some(format!("hold {on}")),
                Command::Install(r) => Some(format!("install {}", r.app_id)),
                _ => None,
            };
            self.sent.iter().filter_map(named).collect()
        }

        pub(super) fn texts(&self) -> Vec<(String, Rect)> {
            crate::steam::settings_window::texts(&self.shapes)
        }

        pub(super) fn text(&self, text: &str) -> Rect {
            let texts = self.texts();
            texts.iter().find(|t| t.0 == text).unwrap_or_else(|| panic!("no {text} in {:?}", texts.iter().map(|t| &t.0).collect::<Vec<_>>())).1
        }

        /// The middle of the row of a game in a list.
        pub(super) fn row(&self, name: &str) -> f32 {
            self.text(name).center().y + 11.5
        }
    }

    fn status(app_id: AppId, phase: DownloadPhase) -> DownloadStatus {
        DownloadStatus { app_id, phase, downloaded: 3 << 30, download_total: 4 << 30, disk_done: 1, disk_total: 2, speed: 1 << 20, ended: Some(now()), ..Default::default() }
    }

    /// The buttons of a row in a window of 1268 points.
    const CROSS: f32 = 1229.0;
    const MAIN: f32 = 1184.0;

    /// The page with a download, two games behind it and one that is done.
    #[test]
    fn the_page_has_the_places_of_steam() {
        let mut state = client::State { download_queue: vec![2, 3], ..Default::default() };
        for d in [status(1, DownloadPhase::Downloading), status(4, DownloadPhase::Done), DownloadStatus { error: Some("cancelled".into()), ..status(5, DownloadPhase::Failed) }] {
            state.downloads.insert(d.app_id, d);
        }
        let mut bench = Bench::new(state, Default::default());
        let fills: Vec<(Rect, Color32)> = bench.shapes.iter().filter_map(|s| if let Shape::Rect(r) = &s.shape { Some((r.rect, r.fill)) } else { None }).collect();
        assert!(fills.contains(&(Rect::from_min_size(Pos2::ZERO, vec2(1268.0, 200.0)), hex(0x0e141b))));
        assert!((bench.row("App 3") - bench.row("App 2") - 91.0).abs() < 1.0);
        let texts = bench.texts();
        assert!(texts.iter().any(|t| t.0 == "App 4") && !texts.iter().any(|t| t.0 == "App 5"), "a cancelled one is not listed");

        // The button of the download, then "Download now" of the second row in the queue.
        assert_eq!(bench.click(pos2(1268.0 - 24.0 - 18.0, 200.0 - 14.0 - 18.0)), ["hold true"]);
        let row = bench.row("App 3");
        assert_eq!(bench.click(pos2(MAIN, row)), ["start 3"]);
    }

    #[test]
    fn a_cache_on_the_home_network_is_named() {
        let mut state = client::State::default();
        state.downloads.insert(1, DownloadStatus { from_cache: true, ..status(1, DownloadPhase::Downloading) });
        let mut bench = Bench::new(state, Default::default());
        assert!(bench.texts().iter().any(|t| t.0 == "From a cache on your network"));
        bench.state.downloads.get_mut(&1).unwrap().from_cache = false;
        bench.frame(vec![]);
        assert!(bench.texts().iter().any(|t| t.0 == "Downloading data"));
    }

    #[test]
    fn the_pause_ends_only_with_the_game_it_is_about() {
        let mut state = client::State { download_queue: vec![2, 3], downloads_held: true, ..Default::default() };
        state.downloads.insert(1, DownloadStatus { paused: true, ..status(1, DownloadPhase::Downloading) });
        let mut bench = Bench::new(state, Default::default());
        let row = bench.row("App 2");
        assert_eq!(bench.click(pos2(CROSS, row)), ["cancel 2"], "game 1 is paused, not this one");
        // The cross beside the button that goes on.
        let cross = pos2(1268.0 - 24.0 - 14.0, 200.0 - 14.0 - 18.0);
        assert_eq!(bench.click(cross), ["cancel 1", "hold false"]);
        // Going on is asked for by the player: it waits for no hours.
        assert_eq!(bench.click(cross - vec2(14.0 + 12.0 + 18.0, 0.0)), ["hold false", "start 1"]);
        // Nothing runs: the first game of the queue stands at the top.
        let mut bench = Bench::new(client::State { download_queue: vec![2, 3], downloads_held: true, ..Default::default() }, Default::default());
        assert_eq!(bench.click(cross), ["cancel 2", "hold false"]);
    }

    #[test]
    fn a_check_of_files_does_not_hide_the_pause() {
        let mut state = client::State { download_queue: vec![2, 3], downloads_held: true, ..Default::default() };
        state.downloads.insert(9, DownloadStatus { download_total: 0, ..status(9, DownloadPhase::Verifying) });
        let mut bench = Bench::new(state, Default::default());
        assert!(bench.text("PAUSED").bottom() < HEAD);
        assert!(bench.row("App 9") < bench.row("App 3") && bench.text("NEXT").center().y > bench.row("App 9") + 40.0);
        assert_eq!(bench.click(pos2(1268.0 - 24.0 - 28.0 - 12.0 - 18.0, 200.0 - 14.0 - 18.0)), ["hold false", "start 2"]);
        // Without a pause the check is at the top, as the only thing that goes on.
        bench.state.downloads_held = false;
        bench.frame(vec![]);
        assert!(!bench.texts().iter().any(|t| t.0 == "PAUSED") && bench.row("App 2") > HEAD);
    }

    /// Games of an invented library, with the text of their records.
    fn library(name: &str, games: &[(AppId, &str)]) -> (PathBuf, local::LocalState) {
        let top = std::env::temp_dir().join(format!("sir-downloads-{name}-{}", std::process::id()));
        std::fs::create_dir_all(top.join("steamapps")).unwrap();
        for (id, more) in games {
            std::fs::write(top.join(format!("steamapps/appmanifest_{id}.acf")), format!(r#""AppState" {{ "appid" "{id}" "name" "App {id}" "installdir" "{id}" {more} }}"#)).unwrap();
        }
        let tools = local::installed_tools(std::slice::from_ref(&top));
        let local = local::LocalState { steam_root: top.clone(), games: local::scan_library(&top), tools, libraries: vec![top.clone()], ..Default::default() };
        (top, local)
    }

    #[test]
    fn a_game_in_the_queue_says_what_it_fetches() {
        let update = r#""StateFlags" "6" "BytesToDownload" "4194304" "BytesDownloaded" "1048576""#;
        let (top, local) = library("sizes", &[(2, update)]);
        let depot = model::DepotInfo { id: 31, manifests: vec![("public".into(), 1, 3 << 20)], ..Default::default() };
        let mut state = client::State { apps: Some([(3, model::OwnedApp { app_id: 3, name: "App 3".into(), depots: vec![depot], ..Default::default() })].into()), ..Default::default() };
        let request = |app_id| client::download::InstallRequest { app_id, ..Default::default() };
        let begun = client::download::InstallRequest { fetched: (3 << 30, 4 << 30), ..request(4) };
        state.apply(&client::Event::DownloadQueue(vec![begun, request(2), request(3)]));
        let mut bench = Bench::new(state, local);
        let beside = |bench: &Bench, name: &str| {
            let y = bench.row(name);
            bench.texts().into_iter().filter(|t| (t.1.center().y - y).abs() < 30.0 && t.0 != name).map(|t| t.0).collect::<Vec<_>>()
        };
        let has = |texts: Vec<String>, all: &[&str]| assert!(all.iter().all(|a| texts.iter().any(|t| t == a)), "{texts:?}");
        has(beside(&bench, "App 4"), &["3.0 GB / 4.0 GB DOWNLOADED", "NEXT", "75%"]);
        has(beside(&bench, "App 2"), &["1.0 MB / 4.0 MB DOWNLOADED", "25%"]);
        has(beside(&bench, "App 3"), &["3.0 MB"]);
        assert!(!beside(&bench, "App 3").iter().any(|t| t.ends_with('%')));
        // At the top during a pause, before the engine has looked at its files again.
        bench.state.downloads_held = true;
        bench.frame(vec![]);
        assert_eq!(bench.text("75%").center().y, bench.text("PAUSED").center().y);
        let _ = std::fs::remove_dir_all(&top);
    }

    #[test]
    fn a_failed_install_asks_for_its_place_before_anything_starts() {
        let mut state = client::State { downloads_held: true, ..Default::default() };
        state.downloads.insert(1, DownloadStatus { paused: true, ..status(1, DownloadPhase::Downloading) });
        state.downloads.insert(5, DownloadStatus { error: Some("no content servers available".into()), ..status(5, DownloadPhase::Failed) });
        let mut bench = Bench::new(state, Default::default());
        let row = bench.row("App 5");
        assert!(bench.click(pos2(MAIN, row)).is_empty(), "the pause of game 1 stays");
    }

    #[test]
    fn an_update_that_was_taken_out_waits_for_the_player() {
        let (top, local) = library("out", &[(2, r#""StateFlags" "6""#), (3, r#""StateFlags" "6""#), (4, r#""StateFlags" "6""#)]);
        let mut bench = Bench::new(client::State { download_queue: vec![2], ..Default::default() }, local);
        // The line at the right end of "Unscheduled" takes the two that wait.
        let all = bench.text("Download all").center();
        assert_eq!(bench.click(all), ["install 3", "install 4"]);
        let row = bench.row("App 2");
        assert_eq!(bench.click(pos2(CROSS, row)), ["cancel 2"]);
        bench.state.download_queue = Vec::new();
        let (client, mut actions) = (client::Client::from_sender(tokio::sync::mpsc::unbounded_channel().0), Vec::new());
        let Bench { state, local, theme, registry, .. } = &mut bench;
        let mut ctx = Ctx::new(state, local, theme, 1.0, &client, registry, &mut actions);
        let waiting = ctx.with_ext("library", |lib: &mut Library, cx| lib.steam_updates(cx)).unwrap();
        assert_eq!(waiting.iter().map(|u| (u.id, u.by_itself)).collect::<Vec<_>>(), [(2, false), (3, true), (4, true)]);
        let _ = std::fs::remove_dir_all(&top);
    }

    #[test]
    fn download_all_is_only_there_for_games_that_it_fetches() {
        let secret = r#""StateFlags" "6" "UserConfig" { "BetaKey" "secret" }"#;
        for plain in [1, 2] {
            let (top, local) = library("all", &[(2, secret), (3, secret), (4, r#""StateFlags" "6""#), (5, r#""StateFlags" "6""#)][..2 + plain]);
            let branches = vec![model::Branch { name: "secret".into(), password: true, ..Default::default() }];
            let apps = [2, 3].map(|app_id| (app_id, model::OwnedApp { app_id, name: format!("App {app_id}"), branches: branches.clone(), ..Default::default() }));
            let mut bench = Bench::new(client::State { apps: Some(apps.into()), ..Default::default() }, local);
            assert!(bench.texts().iter().any(|t| t.0 == "Unscheduled"));
            assert_eq!(bench.texts().iter().any(|t| t.0 == "Download all"), plain == 2);
            if plain == 2 {
                assert_eq!(bench.click(bench.text("Download all").center()), ["install 4", "install 5"]);
            }
            let _ = std::fs::remove_dir_all(&top);
        }
    }

    #[test]
    fn an_update_that_ran_out_of_its_hours_is_scheduled() {
        let (top, local) = library("hours", &[(2, r#""StateFlags" "6""#), (3, r#""StateFlags" "6""#)]);
        let mut bench = Bench::new(client::State::default(), local);
        let hour = (super::local(now()) / 3600 % 24) as u8;
        (bench.page.settings.schedule, bench.page.settings.schedule_from, bench.page.settings.schedule_to) = (true, (hour + 2) % 24, (hour + 3) % 24);
        let request = |app_id, waits| client::download::InstallRequest { app_id, auto: true, waits, fetched: (3 << 30, 4 << 30), ..Default::default() };
        bench.state.apply(&client::Event::DownloadQueue(vec![request(2, true)]));
        bench.frame(vec![]);
        // Beside the one that has not begun, with what it has fetched.
        assert!(bench.state.download_queue.is_empty(), "it isn't next");
        let (title, row) = (bench.text("Scheduled").bottom(), bench.row("App 2"));
        assert!(title < row && row < bench.row("App 3"));
        assert!((bench.text("3.0 GB / 4.0 GB DOWNLOADED").center().y - row).abs() < 12.0);
        assert!(!bench.texts().iter().any(|t| t.0 == "Unscheduled"));
        // At once, and out of the list.
        assert_eq!(bench.click(pos2(MAIN, row)), ["install 2", "start 2"]);
        assert!(bench.sent.iter().any(|c| matches!(c, Command::Install(r) if !r.auto)), "asked for by the player");
        assert_eq!(bench.click(pos2(CROSS, row)), ["cancel 2"]);
        let other = bench.row("App 3");
        assert!(bench.click(pos2(CROSS, other)).is_empty(), "the engine doesn't know it");
        let _ = std::fs::remove_dir_all(&top);
    }

    #[test]
    fn a_planned_update_is_scheduled_with_its_day() {
        let at = now() + 9 * 86_400;
        let (one, two) = (format!(r#""StateFlags" "6" "BytesToDownload" "50000" "ScheduledAutoUpdate" "{}""#, at + 3600), format!(r#""StateFlags" "6" "ScheduledAutoUpdate" "{at}""#));
        let (top, local) = library("planned", &[(2, &one), (3, &two), (4, r#""StateFlags" "6""#)]);
        let bench = Bench::new(client::State::default(), local);
        let (soon, later, any) = (bench.row("App 3"), bench.row("App 2"), bench.row("App 4"));
        assert!(bench.text("Scheduled").bottom() < soon && soon < later && later < bench.text("Unscheduled").top() && bench.text("Unscheduled").bottom() < any);
        let day = when(super::local(at), super::local(now())).to_uppercase();
        assert!((bench.text(&day).center().y - soon).abs() < 2.0);
        let _ = std::fs::remove_dir_all(&top);
    }

    /// The only update that Steam has planned is often that of a tool.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_tools_are_in_the_lists_too() {
        const PROTON: AppId = 1493710;
        let at = now() + 9 * 86_400;
        let (top, local) = library("tools", &[(PROTON, &format!(r#""StateFlags" "6" "BytesToDownload" "4096" "ScheduledAutoUpdate" "{at}""#))]);
        assert!(local.games.is_empty() && local.tools.len() == 1);
        let mut bench = Bench::new(client::State::default(), local);
        let row = bench.row("App 1493710");
        assert!(bench.text("Scheduled").bottom() < row);
        let day = when(super::local(at), super::local(now())).to_uppercase();
        assert!((bench.text(&day).center().y - row).abs() < 2.0);
        assert_eq!(bench.click(pos2(MAIN, row)), ["install 1493710", "start 1493710"]);
        // In the queue it is an update, not a new install.
        bench.state.apply(&client::Event::DownloadQueue(vec![client::download::InstallRequest { app_id: PROTON, ..Default::default() }]));
        bench.frame(vec![]);
        assert!(bench.text("Up Next").bottom() < bench.row("App 1493710"));
        let _ = std::fs::remove_dir_all(&top);
    }

    #[test]
    fn a_frame_is_drawn_when_the_next_update_begins() {
        let (top, local) = library("wake", &[(2, r#""StateFlags" "6""#)]);
        let plan = |at: u64| std::fs::write(top.join("steamapps/appmanifest_2.acf"), format!(r#""AppState" {{ "appid" "2" "name" "App 2" "installdir" "2" "StateFlags" "6" "ScheduledAutoUpdate" "{at}" }}{}"#, if at > now() { "" } else { " " })).unwrap(); // of another length: two files written at once can have the same time
        let mut bench = Bench::new(client::State { apps: Some(Default::default()), ..Default::default() }, local);
        let rt = tokio::runtime::Runtime::new().unwrap();
        let start = |bench: &mut Bench| {
            let flags = crate::builtin::settings::SharedFlags::default();
            flags.lock().unwrap().auto_updates = true;
            bench.registry = Default::default();
            bench.registry.register(Library::new(rt.handle().clone(), bench.egui.clone(), flags, Default::default(), Default::default()));
            Downloads::new(Default::default())
        };
        // What an idle frame sends, and when the next one is drawn.
        let tick = |bench: &mut Bench, page: &mut Downloads| {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, bench.size)), ..Default::default() };
            let (sender, mut sent) = tokio::sync::mpsc::unbounded_channel();
            let (client, mut actions) = (client::Client::from_sender(sender), Vec::new());
            let Bench { egui, state, local, theme, registry, .. } = bench;
            let mut out = egui.clone().run_ui(input, |_| page.steam_tick(&mut Ctx::new(state, local, theme, 1.0, &client, registry, &mut actions)));
            out.textures_delta.clear();
            let installs = std::iter::from_fn(|| sent.try_recv().ok()).filter(|c| matches!(c, Command::Install(_))).count();
            (installs, out.viewport_output[&egui::ViewportId::ROOT].repaint_delay.as_secs())
        };
        let mut page = start(&mut bench);
        plan(now() + 400);
        for _ in 0..4 {
            let (installs, wait) = tick(&mut bench, &mut page);
            assert!(installs == 0 && (398..=400).contains(&wait), "{wait}");
        }
        // The time has come, less than 30 s after the last look.
        plan(now() - 1);
        page.steam.wake = Some(now());
        page.steam.hours = Some((Instant::now(), false));
        assert_eq!(tick(&mut bench, &mut page).0, 1);
        assert!(page.steam.wake.is_none() && tick(&mut bench, &mut page).1 > 86_400, "nothing more to wait for");
        // Outside the hours it is the next hour that counts.
        let mut page = start(&mut bench);
        let hour = (super::local(now()) / 3600 % 24) as u8;
        (page.settings.schedule, page.settings.schedule_from, page.settings.schedule_to) = (true, (hour + 2) % 24, (hour + 3) % 24);
        let (installs, wait) = tick(&mut bench, &mut page);
        assert!(installs == 0 && (3600..=7200).contains(&wait), "{wait}");
        let _ = std::fs::remove_dir_all(&top);
    }

    #[test]
    fn the_engine_hears_the_rules_once() {
        let mut bench = Bench::new(client::State::default(), Default::default());
        let mut told = |from: Option<u8>| {
            let (sender, mut sent) = tokio::sync::mpsc::unbounded_channel();
            let (client, mut actions) = (client::Client::from_sender(sender), Vec::new());
            let Bench { state, local, theme, registry, page, .. } = &mut bench;
            (page.settings.schedule, page.settings.schedule_from) = (from.is_some(), from.unwrap_or(1));
            page.sync_rules(&mut Ctx::new(state, local, theme, 1.0, &client, registry, &mut actions));
            std::iter::from_fn(|| sent.try_recv().ok()).filter_map(|c| if let Command::UpdateRules(r) = c { Some(r.hours) } else { None }).collect::<Vec<_>>()
        };
        assert_eq!([told(None), told(None), told(Some(22)), told(Some(22)), told(None)], [vec![None], vec![], vec![Some((22, 7))], vec![], vec![None]]);
    }

    #[test]
    fn a_game_says_whether_the_others_go_on_downloading() {
        let mut state = client::State::default();
        state.downloads.insert(1, status(1, DownloadPhase::Downloading));
        let mut bench = Bench::new(state, Default::default());
        let mut started = |choice: u8, always: bool| {
            let (sender, mut sent) = tokio::sync::mpsc::unbounded_channel();
            let (client, mut actions) = (client::Client::from_sender(sender), Vec::new());
            let Bench { state, local, theme, registry, page, .. } = &mut bench;
            let mut ctx = Ctx::new(state, local, theme, 1.0, &client, registry, &mut actions);
            ctx.with_ext("library", |lib: &mut Library, _| lib.set_game_background_downloads(2, choice));
            page.settings.while_playing = always;
            page.on_event(&client::Event::GameStarted { app_id: 2 }, &mut ctx);
            std::iter::from_fn(|| sent.try_recv().ok()).any(|c| matches!(c, Command::PauseDownload { app_id: 1 }))
        };
        assert_eq!([started(0, false), started(0, true)], [true, false], "as the settings say");
        assert_eq!([started(1, false), started(2, true)], [false, true], "the choice for the game counts more");
    }

    #[test]
    fn figures_move_together_where_there_is_no_room() {
        assert_eq!(figure_places([60.0, 70.0, 90.0], 400.0), [0.0, 110.0, 220.0]);
        assert_eq!(figure_places([130.0, 70.0, 90.0], 400.0), [0.0, 140.0, 250.0]);
        // The smallest window in Russian: the third one ends with the room.
        let [_, second, third] = figure_places([91.0, 85.0, 86.0], 288.0);
        assert!((third - 202.0).abs() < 0.1 && second >= 95.0 && third - second >= 89.0, "{second} {third}");
        assert_eq!(figure_places([100.0, 100.0, 100.0], 200.0), [0.0, 104.0, 208.0], "never over each other");
    }
}
