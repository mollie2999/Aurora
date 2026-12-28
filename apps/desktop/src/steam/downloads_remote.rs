//! The downloads of another computer of the account, on the page of the
//! downloads: the list that picks the computer, what the page shows then, and
//! what its buttons ask of it. The service behind it does not tell how fast the
//! disk there is, which hours that computer keeps and what it has finished, so
//! these are left out. Where Steam lists what is done, this lists what is
//! installed.

use super::*;
use client::client_comm::{Ask, Doing, Pc, RemoteApp};

/// The green of the list while another computer is picked, and its arrow.
const PICKED: [u32; 3] = [0x70d61d, 0x01a75b, 0xc1ffcb];
const HERE: [u32; 3] = [0x47bfff, 0x1a44c2, 0xcbeeff];
/// Width of the list.
const LIST: f32 = 225.0;

/// The page of another computer.
pub(super) struct Far {
    pub id: u64,
    /// Why there is nothing to show yet.
    pub note: Option<String>,
}

/// The games of `pc`, in the sections of the page.
pub(super) fn shown(state: &client::State, pc: &Pc) -> Shown {
    let item = |id: AppId, a: &RemoteApp| {
        let going = matches!(a.doing(), Doing::Loading | Doing::Paused);
        Item {
            id,
            name: state.app_name(id).unwrap_or(&a.name).to_owned(),
            installed: a.installed,
            size: Some(a.fetched).filter(|s| s.1 > 0),
            status: going.then(|| DownloadStatus {
                app_id: id,
                phase: DownloadPhase::Downloading,
                downloaded: a.fetched.0,
                download_total: a.fetched.1,
                disk_done: a.written.0,
                disk_total: a.written.1,
                speed: a.speed,
                paused: a.paused,
                ..Default::default()
            }),
            at: local(a.scheduled),
            ..Default::default()
        }
    };
    let mut out = Shown::default();
    let mut games: Vec<(&AppId, &RemoteApp)> = pc.apps.iter().flatten().filter(|(_, a)| !matches!(a.doing(), Doing::Absent | Doing::Unavailable)).collect();
    // What is downloaded, then the queue, then the rest by name.
    games.sort_by_cached_key(|(id, a)| (!a.downloading, a.queue as u32, state.app_name(**id).unwrap_or(&a.name).to_lowercase(), **id));
    for (&id, a) in games {
        let first = out.top.is_none() && out.lists[NEXT].is_empty();
        match a.doing() {
            Doing::Loading if first => out.top = Some(item(id, a)),
            Doing::Paused if first && a.queue != -1 => {
                out.paused = true;
                out.top = Some(item(id, a));
            }
            Doing::Loading => out.lists[NEXT].push(item(id, a)),
            Doing::Paused | Doing::Waiting => {
                let section = if a.queue != -1 {
                    NEXT
                } else if a.scheduled > 0 {
                    SCHEDULED
                } else {
                    WAITING
                };
                // Only what runs says how fast it is.
                out.lists[section].push(Item { status: None, ..item(id, a) });
            }
            // Under its name stands what it takes there.
            Doing::Here | Doing::Running | Doing::Leaving => out.lists[DONE].push(Item { size: (a.required > 0).then_some((0, a.required)), ..item(id, a) }),
            Doing::Absent | Doing::Unavailable => {}
        }
    }
    out.lists[SCHEDULED].sort_by_key(|i| i.at);
    let note = pc.apps.is_none().then(|| Library::steam_pc_silent(state, pc));
    out.far = Some(Far { id: pc.id, note });
    out
}

/// What a game does that isn't downloaded: under its name in the last section.
fn doing(state: &client::State, pc: u64, id: AppId) -> Option<Doing> {
    state.remote_pcs.iter().find(|p| p.id == pc)?.apps.as_ref()?.get(&id).map(RemoteApp::doing)
}

impl Downloads {
    /// The page was opened: "pc:7" is another computer, anything else this one.
    pub(in crate::builtin::downloads) fn steam_opened(&mut self, arg: Option<&str>) {
        self.steam.far = arg.and_then(|a| a.strip_prefix("pc:")?.parse().ok());
    }

    /// The computer that is picked. One that has gone gives way to this one, as
    /// in Steam. Without a connection they are all still listed.
    pub(super) fn far_pc<'a>(&mut self, state: &'a client::State) -> Option<&'a Pc> {
        let pc = self.steam.far.and_then(|id| state.remote_pcs.iter().find(|p| p.id == id));
        self.steam.far = pc.map(|p| p.id);
        pc
    }

    /// What the page asks of the computer `pc`. `id`: the game a question names.
    pub(super) fn act_far(&mut self, ctx: &mut Ctx, pc: u64, act: Act, top: Option<AppId>) {
        let (ask, id) = match act {
            Act::Hold(on) => (Ask::Downloads(!on), top.unwrap_or_default()),
            Act::Start(id) | Act::Fetch(id, _) => (Ask::Resume(id), id),
            Act::Far(ask, id) => (ask, id),
            // The page has no button for anything else then.
            act => return self.act(ctx, act),
        };
        ctx.with_ext("library", |lib: &mut Library, cx| lib.steam_ask_pc(cx, pc, ask, id));
    }

    /// The one figure that Steam tells: the speed of the network there.
    pub(super) fn far_figure(&self, ui: &Ui, column: Rect, shown: &Shown) {
        let speed = shown.top.iter().chain(&shown.lists[NEXT]).filter_map(|i| i.status.as_ref()).filter(|d| !d.paused).map(|d| d.speed).sum();
        let p = ui.painter_at(column);
        let value = s::cut_job(&p, LayoutJob::single_section(self.speed(speed), bold(12.0, Color32::WHITE)), f32::INFINITY);
        figure(&p, column.min, caps(&p, t!("Network|downloads"), 10.0, SOFT, f32::INFINITY), value, true);
    }

    /// The right click menu of a game on that computer.
    pub(super) fn far_menu(&mut self, ctx: &mut Ctx, pc: u64, resp: &Response, item: &Item, acts: &mut Vec<Act>) {
        let doing = doing(ctx.state, pc, item.id);
        ctx.with_ext("library", |lib: &mut Library, cx| {
            lib.steam_download_menu(cx, resp, item.id, Some(pc), |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let mut line = |ui: &mut Ui, label: &str, act: Act| {
                    if s::menu_item(ui, label).clicked() {
                        acts.push(act);
                        ui.close();
                    }
                };
                if matches!(doing, Some(Doing::Loading | Doing::Waiting)) {
                    line(ui, t!("Pause only this download"), Act::Far(Ask::Pause(item.id), item.id));
                }
                line(ui, t!("View in Library"), Act::Open("library", Some(item.id.to_string())));
            });
        });
    }

    /// The right end of the row of an installed game: a button that removes
    /// it, or what goes on. Returns the left end.
    pub(super) fn far_end(&self, ui: &Ui, ctx: &Ctx, pc: u64, at: Pos2, item: &Item, acts: &mut Vec<Act>) -> f32 {
        let words = match doing(ctx.state, pc, item.id) {
            Some(Doing::Running) => Some(t!("Running|steam")),
            Some(Doing::Leaving) => Some(t!("Uninstalling|steam")),
            _ => None,
        };
        if let Some(words) = words {
            let text = caps(ui.painter(), words, 12.0, s::TEXT_DIM, 240.0);
            return s::galley(ui.painter(), at, Align::Max, text, s::TEXT_DIM).left();
        }
        let (left, clicked) = grey_button(ui, ("uninstall", item.id), at, t!("Uninstall|steam"));
        if clicked {
            acts.push(Act::Far(Ask::Uninstall(item.id), item.id));
        }
        left
    }

    /// "Managing downloads for", at the bottom left of the block at the top.
    pub(super) fn picker(&mut self, ui: &mut Ui, ctx: &mut Ctx, head: Rect) {
        let pcs = &ctx.state.remote_pcs;
        if pcs.is_empty() {
            return;
        }
        let title = s::cut(ui.painter(), t!("MANAGING DOWNLOADS FOR"), w::font(14.0), Color32::WHITE, (head.width() - LIST - 36.0).max(0.0));
        let pill = Rect::from_min_size(pos2(head.left() + 10.0, head.bottom() - 33.0), vec2(title.size().x + LIST + 16.0, 30.0));
        ui.painter().rect_filled(pill, 5.0, Color32::from_black_alpha(0xaa));
        s::galley(ui.painter(), pos2(pill.left() + 4.0, pill.center().y), Align::Min, title, Color32::WHITE);
        let far = self.steam.far.and_then(|id| pcs.iter().find(|p| p.id == id));
        let now = far.map_or(t!("This Device|downloads"), |p| &p.name);
        let field = Rect::from_min_size(pos2(pill.right() - 4.0 - LIST, pill.top()), vec2(LIST, 30.0));
        let resp = hand(ui.interact(field, ui.scope_id().with("which computer"), Sense::click()));
        resp.widget_info(|| WidgetInfo::labeled(Role::ComboBox, true, format!("{} {now}", t!("MANAGING DOWNLOADS FOR"))));
        let k = ui.ctx().animate_bool_with_time(resp.id.with("over"), resp.hovered(), 0.2);
        let [a, b, arrow] = if far.is_some() { PICKED } else { HERE }.map(hex);
        s::sliding(ui.painter(), field, a, b, 0.25 * (1.0 - k), 2.0.into());
        let name = s::cut(ui.painter(), now, w::font(14.0), Color32::PLACEHOLDER, LIST - 50.0);
        s::galley(ui.painter(), pos2(field.left() + 12.0, field.center().y), Align::Min, name, w::mix(s::TEXT, Color32::WHITE, k));
        s::arrow_down(ui.painter(), pos2(field.right() - 21.5, field.center().y + 0.5), w::mix(arrow, Color32::WHITE, k));
        s::focus(ui, &resp, field, 2.0);
        let mut pick = None;
        s::drop_list(&resp, s::List::SETTINGS, |ui| {
            let mut row = |ui: &mut Ui, name: &str, id: Option<u64>| {
                if s::drop_row(ui, s::List::SETTINGS, name, id == self.steam.far).clicked() {
                    pick = Some(id);
                    ui.close();
                }
            };
            row(ui, t!("This Device|downloads"), None);
            pcs.iter().for_each(|p| row(ui, &p.name, Some(p.id)));
        });
        // As a place of its own the way back leads to it again.
        if let Some(id) = pick.filter(|id| *id != self.steam.far) {
            self.steam.far = id;
            ctx.navigate("downloads", id.map(|id| format!("pc:{id}")));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::Bench;
    use super::*;

    fn app(name: &str, queue: i32) -> RemoteApp {
        RemoteApp { name: name.into(), installed: true, available: true, queue, ..Default::default() }
    }

    fn attic(apps: Vec<(AppId, RemoteApp)>) -> Pc {
        Pc { id: 7, name: "attic".into(), apps: Some(apps.into_iter().collect()), error: None }
    }

    /// A download, one that comes next, one that is planned, one that waits,
    /// two that are installed and one that isn't.
    fn busy() -> Pc {
        attic(vec![
            (10, RemoteApp { installed: false, downloading: true, fetched: (1 << 20, 4 << 20), speed: 1 << 20, ..app("Ten", 0) }),
            (20, RemoteApp { fetched: (0, 1 << 20), ..app("Twenty", 1) }),
            (30, RemoteApp { fetched: (0, 1 << 20), scheduled: 2_000_000_000, ..app("Thirty", -1) }),
            (40, RemoteApp { fetched: (0, 1 << 20), ..app("Forty", -1) }),
            (50, app("Fifty", -1)),
            (60, RemoteApp { running: true, ..app("Sixty", -1) }),
            (70, RemoteApp { installed: false, ..app("Seventy", -1) }),
        ])
    }

    fn bench(pcs: Vec<Pc>) -> Bench {
        let state = client::State { link: client::Link::Online, remote_pcs: pcs, ..Default::default() };
        Bench::new(state, Default::default())
    }

    fn asks(bench: &mut Bench, at: Pos2) -> Vec<String> {
        bench.click(at);
        bench.sent.iter().map(|c| format!("{c:?}")).filter(|c| c.starts_with("AskRemotePc")).collect()
    }

    #[test]
    fn games_are_in_the_section_that_fits() {
        let page = shown(&Default::default(), &busy());
        let ids = |s: usize| page.lists[s].iter().map(|i| i.id).collect::<Vec<_>>();
        assert_eq!((page.top.as_ref().map(|i| i.id), page.paused), (Some(10), false));
        assert_eq!([NEXT, SCHEDULED, WAITING, DONE].map(ids), [vec![20], vec![30], vec![40], vec![50, 60]]);
        // The one that is paused at the head of the queue stands at the top.
        let page = shown(&Default::default(), &attic(vec![(10, RemoteApp { paused: true, fetched: (1, 9), ..app("Ten", 0) }), (20, RemoteApp { fetched: (0, 9), ..app("Twenty", 1) })]));
        assert_eq!((page.top.as_ref().map(|i| i.id), page.paused, page.lists[NEXT].len()), (Some(10), true, 1));
    }

    #[test]
    fn the_list_picks_the_computer() {
        let bench_ = bench(vec![]);
        assert!(!bench_.texts().iter().any(|t| t.0 == "MANAGING DOWNLOADS FOR"));
        let deck = Pc { id: 8, name: "deck".into(), apps: None, error: Some("request timed out".into()) };
        let mut bench = bench(vec![busy(), deck]);
        // 30 high, 3 over the end of the block, 10 from the left; the list is 225 wide.
        let title = bench.text("MANAGING DOWNLOADS FOR");
        assert!((title.left() - 14.0).abs() <= 1.0 && (title.center().y - 182.0).abs() <= 1.0, "{title:?}");
        let field = bench.text("This Device");
        bench.click(field.center());
        bench.frame(vec![]);
        let row = bench.text("attic").center();
        bench.click(row);
        bench.frame(vec![]);
        assert_eq!(bench.page.steam.far, Some(7));
        for (arg, far) in [(None, None), (Some("pc:8"), Some(8)), (Some("pc:"), None), (Some("pc:7"), Some(7))] {
            bench.page.steam_opened(arg);
            assert_eq!(bench.page.steam.far, far);
        }
        bench.frame(vec![]);
        for text in ["Twenty", "Thirty", "Forty", "Fifty", "Installed", "Uninstall"] {
            assert!(bench.texts().iter().any(|t| t.0.eq_ignore_ascii_case(text)), "{text}");
        }
        // Nothing that is about this computer only.
        for text in ["Auto-updates enabled", "Clear All", "PEAK", "DISK USAGE", "Seventy"] {
            assert!(!bench.texts().iter().any(|t| t.0.eq_ignore_ascii_case(text)), "{text}");
        }
        // One that does not answer says so.
        bench.page.steam.far = Some(8);
        bench.frame(vec![]);
        assert!(bench.texts().iter().any(|t| t.0 == "deck does not answer: request timed out"));
        // It signs out: the page is that of this computer again.
        bench.state.remote_pcs.truncate(1);
        bench.frame(vec![]);
        assert_eq!(bench.page.steam.far, None);
    }

    #[test]
    fn the_page_of_this_computer_does_not_know_what_was_picked_for_a_game() {
        let mut state = client::State { link: client::Link::Online, remote_pcs: vec![attic(vec![(50, app("Fifty", -1))])], ..Default::default() };
        state.downloads.insert(50, DownloadStatus { app_id: 50, phase: DownloadPhase::Done, downloaded: 4 << 20, download_total: 4 << 20, ended: Some(now()), ..Default::default() });
        let mut bench = Bench::new(state, Default::default());
        let env = extensions::Env { state: &bench.state, local: &bench.local, theme: &bench.theme, zoom: 1.0, client: &client::Client::from_sender(tokio::sync::mpsc::unbounded_channel().0), actions: &mut Vec::new() };
        bench.registry.with_ext("library", env, |lib: &mut Library, _| lib.steam_pick_pc(50, 7));
        let row = pos2(700.0, bench.row("App 50"));
        let press = |pressed| egui::Event::PointerButton { pos: row, button: egui::PointerButton::Secondary, pressed, modifiers: Default::default() };
        for events in [vec![egui::Event::PointerMoved(row)], vec![press(true)], vec![press(false)], vec![], vec![]] {
            bench.frame(events);
        }
        let texts: Vec<String> = bench.texts().into_iter().map(|t| t.0).collect();
        assert_eq!(texts.iter().filter(|t| *t == "PURCHASE").count(), 2, "the button and the first line of the menu: {texts:?}");
        assert!(texts.iter().any(|t| t == "View in Library") && !texts.iter().any(|t| t.contains("UNINSTALL") || t.contains("ATTIC")), "{texts:?}");
    }

    #[test]
    fn a_short_loss_of_the_connection_keeps_the_computer() {
        let mut bench = bench(vec![busy()]);
        bench.page.steam_opened(Some("pc:7"));
        let has = |bench: &mut Bench, event: client::Event, text: &str| {
            bench.state.apply(&event);
            bench.frame(vec![]);
            bench.frame(vec![]);
            let texts = bench.texts();
            assert!(bench.page.steam.far == Some(7) && texts.iter().any(|t| t.0 == "attic") && texts.iter().any(|t| t.0 == text), "{text}: {texts:?}");
            assert_eq!(texts.iter().any(|t| t.0 == "Fifty"), text == "Fifty");
        };
        has(&mut bench, client::Event::RemotePcs(vec![busy()]), "Fifty");
        has(&mut bench, client::Event::Link(client::Link::Reconnecting { attempt: 1, retry_in: 0 }), "No Connection");
        has(&mut bench, client::Event::Link(client::Link::Online), "Asking attic for its games…");
        has(&mut bench, client::Event::RemotePcs(vec![busy()]), "Fifty");
    }

    #[test]
    fn an_installed_game_shows_its_size() {
        let mut bench = bench(vec![attic(vec![(50, RemoteApp { required: 9 << 30, fetched: (5, 5), ..app("Fifty", -1) }), (60, app("Sixty", -1))])]);
        bench.page.steam.far = Some(7);
        bench.frame(vec![]);
        bench.frame(vec![]);
        // Where nothing is known the name stands in the middle, beside the button.
        let buttons: Vec<f32> = bench.texts().iter().filter(|t| t.0 == "Uninstall").map(|t| t.1.center().y).collect();
        let (size, fifty, sixty) = (bench.text("9.0 GB").center().y, bench.text("Fifty").center().y, bench.text("Sixty").center().y);
        assert!((size - fifty - 23.0).abs() <= 1.5 && (buttons[0] - fifty - 11.5).abs() <= 1.5 && (sixty - buttons[1]).abs() <= 1.5, "{size} {fifty} {sixty} {buttons:?}");
    }

    #[test]
    fn buttons_ask_that_computer() {
        let mut bench = bench(vec![busy()]);
        bench.page.steam.far = Some(7);
        bench.frame(vec![]);
        bench.frame(vec![]);
        // Download now: no question. The button is 36 points from where the cross would be.
        let at = |bench: &Bench, name: &str| pos2(1268.0 - 12.0 - 2.0 - 48.0 - 18.0, bench.row(name));
        let place = at(&bench, "Forty");
        assert_eq!(asks(&mut bench, place), ["AskRemotePc { pc: 7, ask: Resume(40) }"]);
        // Pause and uninstall wait for a yes, which the library asks for.
        let head = bench.page.steam.places[0].unwrap();
        let pause = head.max - vec2(24.0 + 18.0, 14.0 + 18.0);
        assert!(asks(&mut bench, pause).is_empty());
        let mut asked = || bench.registry.with_ext("library", extensions::Env { state: &bench.state, local: &bench.local, theme: &bench.theme, zoom: 1.0, client: &client::Client::from_sender(tokio::sync::mpsc::unbounded_channel().0), actions: &mut Vec::new() }, |lib: &mut Library, _| lib.steam_pc_asked()).flatten();
        assert_eq!(asked(), Some((7, Ask::Downloads(false), 10)));
    }
}
