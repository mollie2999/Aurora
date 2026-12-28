//! The banner over the bottom bar that a new version is ready, and the updates
//! of Aurora in the settings. A child module of `updater`.

use super::*;
use crate::steam::shell;
use egui::{Color32, CornerRadius, Galley, Rect, Stroke, UiBuilder, Vec2, pos2, vec2};
use ui::steam_style::{self as s, hex};

/// In place of `updater::window`: the main window has the banner. The sign-in
/// window and Big Picture have no place for it and keep Aurora's notice.
pub(super) fn window(app: &mut SteamApp, _ctx: &egui::Context) -> bool {
    app.state.phase == client::state::Phase::LoggedIn && !app.bigpicture.active
}

/// What a button of the banner does.
#[derive(Clone, PartialEq, Debug)]
enum Act {
    Close,
    Retry,
    Download,
    Restart,
}

/// What the banner says about a state of the update.
struct Banner {
    /// `<1>…</1>` is a link to what is new.
    title: String,
    line: String,
    /// How far the download is.
    part: Option<f32>,
    busy: bool,
    wrong: bool,
    buttons: Vec<(&'static str, Act, bool)>,
}

fn describe(status: &Status) -> Option<Banner> {
    let later = (t!("Later"), Act::Close, true);
    let close = (t!("Close"), Act::Close, true);
    let say = |title: String, line: &str, buttons| Banner { title, line: line.into(), part: None, busy: false, wrong: false, buttons };
    let named = |r: &Release| t!("Aurora {v} - <1>View patch notes</1>", v = r.version);
    Some(match status {
        Status::Idle => return None,
        Status::Checking => Banner { busy: true, ..say(t!("Checking for updates…").into(), "", vec![close]) },
        Status::UpToDate(false) => say(t!("Your Aurora client is already up to date ({v}).", v = env!("CARGO_PKG_VERSION")), "", vec![close]),
        Status::UpToDate(true) => say(t!("Aurora {v} is the latest version - <1>View patch notes</1>", v = env!("CARGO_PKG_VERSION")), "", vec![close]),
        Status::Available(r) => say(named(r), t!("There is a new version of Aurora. Download it?"), vec![(t!("Download"), Act::Download, true), later]),
        Status::Downloading(_, part) => {
            Banner { part: Some(part.clamp(0.0, 1.0)), ..say(t!("Downloading the Aurora update").into(), "", vec![(t!("Apply and restart Aurora"), Act::Restart, false), later]) }
        }
        Status::Ready(r, ..) => {
            say(named(r), t!("The new version of Aurora is ready. Restart Aurora now to install it?"), vec![(t!("Apply and restart Aurora"), Act::Restart, true), later])
        }
        Status::Failed(e) => Banner { wrong: true, ..say(t!("Something went wrong with the Aurora update").into(), e, vec![(t!("Try again"), Act::Retry, true), close]) },
    })
}

/// The banner laid out for a width: its texts and where its buttons go.
pub(crate) struct Laid {
    banner: Banner,
    title: Arc<Galley>,
    line: Option<Arc<Galley>>,
    buttons: Vec<f32>,
    small: bool,
    /// Its height, of which `shown` is on screen.
    height: f32,
    pub(crate) shown: f32,
}

/// The banner for a window `width` wide, while there is one. In Small Mode its
/// buttons stand under the text. It opens and closes within 0.2 s.
pub(crate) fn banner(ui: &Ui, width: f32, small: bool) -> Option<Laid> {
    let (status, open) = {
        let g = STATE.lock().unwrap();
        (g.status.clone(), g.open)
    };
    let banner = describe(&status);
    let k = ui.ctx().animate_bool_with_time(egui::Id::unique("steam-update-banner"), open && banner.is_some(), 0.2);
    let mut laid = lay_out(ui, banner.filter(|_| k > 0.0)?, width, small);
    laid.shown = (laid.height * k).round();
    Some(laid)
}

fn lay_out(ui: &Ui, banner: Banner, width: f32, small: bool) -> Laid {
    let p = ui.painter();
    let buttons: Vec<f32> = banner.buttons.iter().map(|b| (p.layout_no_wrap(b.0.to_owned(), w::font(14.0), Color32::WHITE).size().x + 36.0).ceil()).collect();
    let row = buttons.iter().sum::<f32>() + 12.0 * (buttons.len() - 1) as f32;
    let room = (if small { width - 24.0 } else { width - 24.0 - 24.0 - row } - if banner.busy { 42.0 } else { 0.0 }).max(80.0);
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = room;
    let (before, link, after) = parts(&banner.title);
    for (part, size, underline) in [(before, 16.0, false), (link, 13.0, true), (after, 16.0, false)] {
        let line = if underline { Stroke::new(1.0, Color32::WHITE) } else { Stroke::NONE };
        let font = if underline { w::font(size) } else { w::font_medium(size) };
        job.append(part, 0.0, egui::TextFormat { underline: line, valign: Align::Center, ..egui::TextFormat::simple(font, Color32::WHITE) });
    }
    let title = p.layout_job(job);
    let line = (!banner.line.is_empty()).then(|| p.layout(banner.line.clone(), w::font(13.0), Color32::WHITE, room));
    let text = title.size().y + line.as_ref().map_or(0.0, |l| 2.0 + l.size().y);
    let text = if banner.busy { text.max(30.0) } else { text };
    let height = if small { 12.0 + text.max(20.0) + 12.0 + 34.0 + 12.0 } else { (text + 16.0).max(68.0) };
    Laid { banner, title, line, buttons, small, height: height.ceil(), shown: 0.0 }
}

/// The text before a link, the link and what follows.
fn parts(text: &str) -> (&str, &str, &str) {
    let (before, rest) = text.split_once("<1>").unwrap_or((text, ""));
    let (link, after) = rest.split_once("</1>").unwrap_or((rest, ""));
    (before, link, after)
}

/// Paints the banner in `rect`, whose height is `shown`, and does what is clicked.
pub(crate) fn show_banner(app: &mut SteamApp, ui: &mut Ui, rect: Rect, laid: &Laid) {
    let mut inner = ui.new_child(UiBuilder::new().id_salt("steam-update").max_rect(rect));
    inner.set_clip_rect(rect.intersect(ui.clip_rect()));
    let picked = paint(&mut inner, Rect::from_min_size(rect.min, vec2(rect.width(), laid.height)), laid);
    let (status, ctx) = (STATE.lock().unwrap().status.clone(), ui.ctx().clone());
    let asks_notes = egui::Id::unique("steam-update-notes");
    match picked {
        Some(Picked::Link) => match &status {
            Status::Available(_) | Status::Ready(..) => _ = ctx.data_mut(|d| d.insert_temp(asks_notes, true)),
            _ => _ = crate::links::open_http(&format!("https://github.com/{REPO}/releases/tag/v{}", env!("CARGO_PKG_VERSION"))),
        },
        Some(Picked::Button(Act::Close)) => STATE.lock().unwrap().open = false,
        Some(Picked::Button(Act::Retry)) => check(ctx.clone(), true),
        Some(Picked::Button(Act::Download)) => match &status {
            Status::Available(r) if is_installed() => download(ctx.clone(), r.clone()),
            // This copy can't replace itself: the page has the new one.
            Status::Available(r) => _ = crate::links::open_http(&r.page),
            _ => {}
        },
        Some(Picked::Button(Act::Restart)) => {
            STATE.lock().unwrap().open = false;
            app.update_after_saves(&ctx);
        }
        None => {}
    }
    if ctx.data(|d| d.get_temp::<bool>(asks_notes)).unwrap_or(false) && !notes_dialog(app, &ctx, &status) {
        ctx.data_mut(|d| d.remove::<bool>(asks_notes));
    }
}

enum Picked {
    Link,
    Button(Act),
}

fn paint(ui: &mut Ui, rect: Rect, laid: &Laid) -> Option<Picked> {
    let banner = &laid.banner;
    let round = CornerRadius::same(2);
    let mut picked = None;
    ui.painter().rect_filled(rect, round, if banner.wrong { hex(0xc15755) } else { s::BLUE });
    let row = laid.buttons.iter().sum::<f32>() + 12.0 * (laid.buttons.len() - 1) as f32;
    let (text, buttons) = if laid.small {
        let foot = Rect::from_min_size(pos2(rect.left() + 12.0, rect.bottom() - 46.0), vec2(row, 34.0));
        (Rect::from_min_max(rect.min + Vec2::splat(12.0), pos2(rect.right() - 12.0, foot.top() - 12.0)), foot)
    } else {
        let side = Rect::from_min_size(pos2(rect.right() - 12.0 - row, rect.center().y - 17.0), vec2(row, 34.0));
        (Rect::from_min_max(pos2(rect.left() + 12.0, rect.top()), pos2(side.left() - 24.0, rect.bottom())), side)
    };

    let mut left = text.left();
    if banner.busy {
        s::busy_ring(ui, pos2(left + 15.0, text.center().y), 13.0, 4.0);
        left += 42.0;
    }
    if let Some(part) = banner.part {
        download_state(ui, text, &banner.title, part);
    } else {
        let height = laid.title.size().y + laid.line.as_ref().map_or(0.0, |l| 2.0 + l.size().y);
        let at = pos2(left, (text.center().y - height / 2.0).round());
        ui.painter().galley(at, laid.title.clone(), Color32::WHITE);
        if let Some(line) = &laid.line {
            ui.painter().galley(at + vec2(0.0, laid.title.size().y + 2.0), line.clone(), Color32::WHITE);
        }
        let (before, link, _) = parts(&banner.title);
        if !link.is_empty() {
            let place = |n: usize| laid.title.pos_from_cursor(egui::text::CCursor::new(n)).translate(at.to_vec2());
            let (from, to) = (place(before.chars().count()), place(before.chars().count() + link.chars().count()));
            // A link on two lines counts as the whole title.
            let place = if to.left() > from.left() { from.union(to) } else { laid.title.rect.translate(at.to_vec2()) };
            let resp = shell::hand(shell::spot(ui, "notes", place, link));
            s::focus(ui, &resp, place, round);
            if resp.clicked() {
                picked = Some(Picked::Link);
            }
        }
    }

    let mut x = buttons.left();
    for (width, (label, act, enabled)) in laid.buttons.iter().zip(&banner.buttons) {
        let place = Rect::from_min_size(pos2(x, buttons.top()), vec2(*width, 34.0));
        x += width + 12.0;
        let resp = ui.interact(place, ui.scope_id().with(label), if *enabled { egui::Sense::click() } else { egui::Sense::hover() });
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, *enabled, *label));
        let fade = if *enabled { 1.0 } else { 0.5 };
        let ground = if *enabled && resp.hovered() { 0x4d } else { 0x33 };
        ui.painter().rect_filled(place, round, Color32::from_black_alpha(ground).gamma_multiply(fade));
        s::line(ui.painter(), place.center(), Align::Center, label, w::font(14.0), Color32::WHITE.gamma_multiply(fade));
        s::focus(ui, &resp, place, round);
        if *enabled && shell::hand(resp).clicked() {
            picked = Some(Picked::Button(act.clone()));
        }
    }
    picked
}

/// The words and the bar of a download. Steam also has the bytes and the time
/// that is left, which the updater does not know.
fn download_state(ui: &Ui, room: Rect, title: &str, part: f32) {
    let p = ui.painter();
    let y = room.center().y;
    let title = s::capitals(p, title, w::font_bold(12.0), 0.5, Color32::WHITE);
    let end = s::galley(p, pos2(room.left(), y - 8.0), Align::Min, title, Color32::WHITE).right();
    s::line(p, pos2(end + 12.0, y - 8.0), Align::Min, &format!("{}%", (part * 100.0) as u32), w::font_bold(12.0), s::MENU);
    let bar = Rect::from_min_size(pos2(room.left(), y + 6.0), vec2(room.width(), 4.0));
    p.rect_filled(bar, 2, Color32::from_black_alpha(0x33));
    p.rect_filled(bar.with_max_x(bar.left() + bar.width() * part), 2, s::MENU);
}

/// What is new. Returns whether it stays open.
fn notes_dialog(app: &SteamApp, ctx: &egui::Context, status: &Status) -> bool {
    let (release, offered) = match status {
        Status::Available(r) => (r, true),
        Status::Ready(r, ..) => (r, false),
        _ => return false,
    };
    let modal = w::modal(ctx, egui::Id::unique("steam-update-notes")).show(ctx, |ui| {
        ui.set_width(s::dialog_width(ui.ctx(), 600.0));
        s::dialog_title(ui, &t!("Aurora {v} is available", v = release.version), false);
        s::dialog_text(ui, &t!("You have {v}", v = env!("CARGO_PKG_VERSION")));
        ui.add_space(8.0);
        egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| notes(ui, &app.prefs.theme, &release.notes));
        let mut buttons = vec![(t!("Close"), s::Look::Blue, true), (t!("Release page"), s::Look::Grey, true)];
        if offered {
            buttons.push((t!("Skip this version"), s::Look::Grey, true));
        }
        s::dialog_buttons(ui, &buttons)
    });
    match modal.inner {
        Some(1) => _ = crate::links::open_http(&release.page),
        Some(2) => {
            let mut g = STATE.lock().unwrap();
            g.settings.skipped = Some(release.version.clone());
            save(&g.settings);
            g.open = false;
        }
        _ => {}
    }
    modal.inner.is_none_or(|i| i == 1) && !modal.should_close()
}

/// What stands under "About" in the settings, in place of `updater::settings_ui`.
pub(crate) fn settings(ui: &mut Ui) {
    use ui::steam_style as s;
    let (status, mut auto) = {
        let g = STATE.lock().unwrap();
        (g.status.clone(), g.settings.auto)
    };
    let line = match &status {
        Status::Idle => String::new(),
        Status::Checking => t!("Checking for updates…").to_string(),
        Status::UpToDate(_) => t!("You're up to date ({v})", v = env!("CARGO_PKG_VERSION")),
        Status::Available(r) => t!("Version {v} is available", v = r.version),
        Status::Downloading(r, f) => t!("Downloading {v}… {pct}%", v = r.version, pct = (f * 100.0) as u32),
        Status::Ready(r, _, _) => t!("Version {v} is ready to install", v = r.version),
        Status::Failed(e) => e.clone(),
    };
    s::setting(ui, t!("Updates"), &line, |ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let busy = matches!(status, Status::Checking | Status::Downloading(..));
        if ui.add_enabled_ui(!busy, |ui| s::card_button(ui, t!("Check for updates"))).inner.clicked() {
            check(ui.ctx().clone(), true);
        }
        if matches!(status, Status::Available(_) | Status::Ready(..)) && s::card_button(ui, t!("Show")).clicked() {
            STATE.lock().unwrap().open = true;
        }
    });
    let help = if is_installed() { "" } else { t!("This copy wasn't installed with the setup, so updates are only announced, not installed.") };
    if s::setting_switch(ui, t!("Download updates automatically and install them on restart"), help, &mut auto) {
        let mut g = STATE.lock().unwrap();
        g.settings.auto = auto;
        save(&g.settings);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release() -> Release {
        Release { version: "9.9.9".into(), notes: String::new(), page: String::new(), setup_url: String::new(), setup_name: String::new(), sums_url: None }
    }

    fn laid(width: f32, small: bool, status: &Status) -> (Laid, Vec<Rect>) {
        let ctx = egui::Context::default();
        ui::install_fonts(&ctx);
        let mut found = None;
        let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(width, 600.0));
        let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |ui| {
            let laid = lay_out(ui, describe(status).unwrap(), width, small);
            assert!(paint(ui, Rect::from_min_size(egui::Pos2::ZERO, vec2(width, laid.height)), &laid).is_none());
            found = Some(laid);
        });
        out.textures_delta.clear();
        let rects = out.shapes.iter().filter_map(|s| if let egui::Shape::Rect(r) = &s.shape { Some(r.rect) } else { None }).collect();
        (found.unwrap(), rects)
    }

    #[test]
    fn the_banner_is_68_high_and_higher_in_small_mode() {
        for status in [Status::Checking, Status::UpToDate(true), Status::UpToDate(false), Status::Available(release()), Status::Downloading(release(), 0.4), Status::Ready(release(), PathBuf::new(), String::new())] {
            let (wide, rects) = laid(1266.0, false, &status);
            assert_eq!(wide.height, 68.0, "{status:?}");
            // The last button ends 12 points before the edge and stands in the middle.
            let last = rects.iter().filter(|r| r.height() == 34.0).last().unwrap();
            assert_eq!((last.right(), last.center().y), (1254.0, 34.0));
            let (small, rects) = laid(400.0, true, &status);
            assert!(small.height > 90.0 && rects.iter().filter(|r| r.height() == 34.0).all(|r| r.bottom() == small.height - 12.0), "{status:?}");
        }
        assert!(describe(&Status::Idle).is_none());
    }

    #[test]
    fn the_banner_offers_what_can_be_done() {
        let acts = |status: Status| describe(&status).unwrap().buttons.iter().map(|b| (b.1.clone(), b.2)).collect::<Vec<_>>();
        assert_eq!(acts(Status::Available(release())), [(Act::Download, true), (Act::Close, true)]);
        assert_eq!(acts(Status::Downloading(release(), 0.1)), [(Act::Restart, false), (Act::Close, true)]);
        assert_eq!(acts(Status::Ready(release(), PathBuf::new(), String::new())), [(Act::Restart, true), (Act::Close, true)]);
        assert_eq!(acts(Status::Failed("no".into())), [(Act::Retry, true), (Act::Close, true)]);
        assert_eq!(parts("Aurora 2 - <1>notes</1>."), ("Aurora 2 - ", "notes", "."));
        assert_eq!(parts("Checking"), ("Checking", "", ""));
        // Without a release of this version there is no page to open.
        assert_eq!([true, false].map(|page| !parts(&describe(&Status::UpToDate(page)).unwrap().title).1.is_empty()), [true, false]);
    }
}
