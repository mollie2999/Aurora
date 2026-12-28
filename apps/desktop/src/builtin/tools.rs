//! Steam Play's tools (Proton, the runtimes, the common redistributables):
//! their list in the settings, and the question before a game that misses one.

use crate::app::SteamApp;
use client::Command;
use client::tools::{Missing, Row};
use egui::{Margin, Ui};
use extensions::Ctx;
use i18n::t;
use model::{AppId, DownloadPhase, DownloadStatus, InstalledGame};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use ui::{Theme, steam_style as s, widgets as w};

// ---------- the list in the settings ----------

#[derive(Default)]
struct List {
    rows: Arc<Vec<Row>>,
    /// When it was last read; `None` once something in it changed.
    read: Option<Instant>,
    reading: bool,
}

fn list(egui: &egui::Context) -> Arc<Mutex<List>> {
    egui.data_mut(|d| d.get_temp_mut_or_default::<Arc<Mutex<List>>>(egui::Id::unique("steam-tools")).clone())
}

/// Something that the list shows has changed.
pub(crate) fn changed(egui: &egui::Context) {
    list(egui).lock().unwrap().read = None;
}

/// What the record of a tool lacks: when it was `used` last, which stands in
/// Steam's settings, and the name of the redistributables in this language.
fn complete(row: &mut Row, used: &HashMap<AppId, u64>) {
    if let Some(tool) = &mut row.installed {
        tool.last_played = used.get(&row.app_id).copied().or(tool.last_played);
    }
    if row.app_id == local::REDISTRIBUTABLES {
        row.name = t!("Steamworks Common Redistributables").into();
        row.installed.iter_mut().for_each(|tool| tool.name.clone_from(&row.name));
    }
}

/// The rows as they were last read. Reading looks at the app manifest of
/// everything installed, so it happens on a thread of its own: after a change
/// that Aurora hears of ([`changed`]), else every 30 seconds.
pub(crate) fn rows(ui: &Ui, ctx: &Ctx) -> Arc<Vec<Row>> {
    let list = list(ui.ctx());
    let mut now = list.lock().unwrap();
    if !now.reading && now.read.is_none_or(|at| at.elapsed() > Duration::from_secs(30)) {
        (now.read, now.reading) = (Some(Instant::now()), true);
        let (list, egui, games) = (list.clone(), ui.ctx().clone(), ctx.local.games.clone());
        let used: HashMap<AppId, u64> = ctx.local.tools.iter().filter_map(|t| Some((t.app_id, t.last_played?))).collect();
        let (tools, root) = (ctx.state.tools.clone(), ctx.local.steam_root.clone());
        let installed: HashSet<AppId> = games.iter().map(|g| g.app_id).collect();
        let apps = ctx.state.apps.iter().flatten().filter(|(id, a)| a.kind == "tool" || installed.contains(id)).map(|(id, a)| (*id, a.clone())).collect();
        std::thread::spawn(move || {
            let mut rows = client::tools::rows(&apps, &tools, &root, &games);
            rows.iter_mut().for_each(|row| complete(row, &used));
            let mut now = list.lock().unwrap();
            (now.rows, now.reading) = (Arc::new(rows), false);
            egui.request_repaint();
        });
    }
    now.rows.clone()
}

#[derive(Clone, Copy, PartialEq)]
enum Do {
    Install,
    Cancel,
    Uninstall,
}

/// The tools with a button to install, update or remove each. Linux only.
pub(crate) fn section(ui: &mut Ui, t: &Theme, ctx: &mut Ctx) {
    let found = local::find_steam_root().is_some();
    let rows = if found { rows(ui, ctx) } else { Default::default() };
    // Old versions stay out of the way until asked for.
    let all = egui::Id::unique("steam-tools-all");
    let mut show_all = ui.data(|d| d.get_temp(all)).unwrap_or(false);
    let old = rows.iter().filter(|r| r.legacy && r.installed.is_none()).count();
    if ui::steam(t) {
        if old > 0 && s::setting_switch(ui, t!("Show all compatibility tools"), "", &mut show_all) {
            ui.data_mut(|d| d.insert_temp(all, show_all));
        }
        s::group_title(ui, t!("Proton and runtimes"));
    } else {
        ui.add_space(18.0);
        ui.label(w::text_semibold(t!("Proton and runtimes"), 15.0, t.text));
        ui.add_space(6.0);
    }
    let note = |ui: &mut Ui, text: &str| {
        if ui::steam(t) {
            return s::note(ui, text);
        }
        ui.add(egui::Label::new(w::text(text, 12.5, t.text_dim)).wrap());
        ui.add_space(8.0);
    };
    if !found {
        note(ui, t!("Windows games run with Proton, which needs the folder of an installed Steam client. None was found on this computer."));
        return;
    }
    note(ui, t!("What Steam uses to run games on Linux. Aurora and the official client share these files, so each one is installed once."));
    if ctx.state.tools.is_empty() {
        note(ui, t!("The list of versions comes from Steam when you are online."));
    }
    let mut asked = None;
    let shown = |r: &&Row| r.installed.is_some() || (show_all || !r.legacy) && (r.app_id != local::REDISTRIBUTABLES || !r.depots.is_empty());
    for row in rows.iter().filter(shown) {
        if let Some(what) = tool_row(ui, t, ctx, row) {
            asked = Some((row.clone(), what));
        }
    }
    if old > 0 && !show_all && !ui::steam(t) && w::button(ui, t, None, &t!("Show older versions ({n})", n = old), w::Kind::Ghost, w::Size::Sm).clicked() {
        ui.data_mut(|d| d.insert_temp(all, true));
    }
    match asked {
        Some((row, Do::Install)) => {
            ctx.send(Command::Install(client::tools::request(row.app_id, &ctx.local.steam_root, row.depots)));
            ctx.toast(t!("Added to downloads"));
        }
        Some((row, Do::Cancel)) => ctx.send(Command::CancelDownload { app_id: row.app_id }),
        Some((Row { installed: Some(tool), .. }, Do::Uninstall)) => {
            ask_removal(ui.ctx(), &tool);
        }
        _ => {}
    }
    confirm_removal(ui.ctx(), t, ctx);
}

/// What the line under a tool's name says, and its buttons.
fn describe(row: &Row, download: Option<&DownloadStatus>, queued: bool) -> (String, Vec<(&'static str, Do)>) {
    let size = ui::bytes(row.size);
    let running = download.filter(|d| !matches!(d.phase, DownloadPhase::Done | DownloadPhase::Failed));
    if queued {
        return (t!("Queued").into(), vec![(t!("Cancel"), Do::Cancel)]);
    }
    if let Some(d) = running {
        let part = d.disk_done as f32 / d.disk_total.max(1) as f32;
        return (format!("{} · {:.0} %", t!("Downloading"), part * 100.0), vec![(t!("Cancel"), Do::Cancel)]);
    }
    let mut text = Vec::new();
    let mut buttons = Vec::new();
    if row.installed.is_some() {
        text.push(t!("{size} on disk", size = size));
        if !row.depots.is_empty() {
            text.push(t!("Your games need more of these").to_string());
        } else if row.update {
            text.push(t!("Update required").to_string());
        }
        if let Some(tool) = &row.needed_by {
            text.push(t!("Needed by {name}", name = tool));
        }
        if row.update || !row.depots.is_empty() {
            buttons.push((t!("Update"), Do::Install));
        }
        if row.needed_by.is_none() {
            buttons.push((t!("Uninstall"), Do::Uninstall));
        }
    } else {
        text.push(t!("Not installed").to_string());
        if row.size > 0 {
            text.push(size);
        }
        buttons.push((t!("Install"), Do::Install));
    }
    let mut text = text.join(" · ");
    if let Some(e) = download.and_then(|d| d.error.as_deref()) {
        text = format!("{text}\n{}", i18n::tr_dyn(e));
    }
    (text, buttons)
}

fn tool_row(ui: &mut Ui, t: &Theme, ctx: &Ctx, row: &Row) -> Option<Do> {
    let (text, buttons) = describe(row, ctx.state.downloads.get(&row.app_id), ctx.state.download_queue.contains(&row.app_id));
    let mut clicked = None;
    if ui::steam(t) {
        s::setting(ui, &row.name, &text, |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            for (label, what) in buttons.iter().rev() {
                if s::card_button(ui, label).clicked() {
                    clicked = Some(*what);
                }
            }
        });
        return clicked;
    }
    egui::Frame::new().fill(t.surface).corner_radius(t.corner_small()).inner_margin(Margin::symmetric(14, 10)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.set_max_width(ui.available_width() - 220.0);
                ui.label(w::text_medium(&row.name, 14.0, t.text));
                ui.add(egui::Label::new(w::text(text, 12.5, t.text_dim)).wrap());
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                for (label, what) in buttons.iter().rev() {
                    if w::button(ui, t, None, label, w::Kind::Secondary, w::Size::Sm).clicked() {
                        clicked = Some(*what);
                    }
                }
            });
        });
    });
    ui.add_space(6.0);
    clicked
}

/// Where the tool waits that a click on Uninstall chose.
fn removing() -> egui::Id {
    egui::Id::unique("steam-tool-to-uninstall")
}

/// Ask before `tool` is uninstalled. The page has to call [`confirm_removal`].
pub(crate) fn ask_removal(egui: &egui::Context, tool: &InstalledGame) {
    egui.data_mut(|d| d.insert_temp(removing(), Some(tool.clone())));
}

pub(crate) fn confirm_removal(egui: &egui::Context, t: &Theme, ctx: &mut Ctx) {
    let Some(tool) = egui.data(|d| d.get_temp::<Option<InstalledGame>>(removing())).flatten() else { return };
    let title = t!("Uninstall {name}?", name = tool.name);
    let text = t!("This frees {size}. Games that use it ask for it again the next time you start them.", size = ui::bytes(tool.size_on_disk));
    let answer = question(egui, t, "uninstall-tool", &title, &[text], &[(t!("Uninstall"), Look::Danger), (t!("Cancel"), Look::Other)]);
    let Some(answer) = answer else { return };
    if answer == 0 {
        ctx.send(Command::RemoveTool { tool });
    }
    egui.data_mut(|d| d.insert_temp(removing(), None::<InstalledGame>));
}

// ---------- before a game starts ----------

/// A game that waits for an answer.
pub(crate) struct Notice {
    pub app_id: AppId,
    pub install_dir: std::path::PathBuf,
    pub args: client::LaunchArgs,
    pub skip_cloud: bool,
    pub missing: Missing,
}

/// Ask whether to install what the first waiting game misses.
pub(crate) fn notice(app: &mut SteamApp, ctx: &egui::Context) {
    let Some(notice) = app.tools_notices.front() else { return };
    let app_id = notice.app_id;
    let name = app.state.app_name(app_id).unwrap_or_default();
    // Nothing is left to install: only the choice not to wait.
    let coming = notice.missing.coming;
    let mut text = vec![if coming { t!("What this game runs with is being downloaded. You can play when that finishes.") } else { t!("Steam's own files are missing for this game:") }.to_string()];
    let line = |i: &client::tools::Item| if i.size > 0 { format!("{} ({})", i.name, ui::bytes(i.size)) } else { i.name.clone() };
    text.push(notice.missing.items.iter().map(line).collect::<Vec<_>>().join("\n"));
    if !coming {
        text.push(t!("Aurora downloads them into your Steam folder, where the official client uses them too. Press Play again when the downloads are finished.").to_string());
    }
    if notice.missing.optional {
        text.push(t!("The game may also start with what is there, but some of it may not work.").to_string());
    }
    let mut buttons = Vec::new();
    if !coming {
        buttons.push((t!("Install"), Look::Main));
    }
    if notice.missing.optional {
        buttons.push((t!("Start without them"), Look::Other));
    }
    buttons.push((t!("Cancel"), Look::Other));
    let title = if coming { name.to_string() } else { t!("Install what {name} needs?", name = name) };
    let Some(answer) = question(ctx, &app.prefs.theme, "missing-tools", &title, &text, &buttons) else { return };

    let Notice { app_id, install_dir, mut args, skip_cloud, missing } = app.tools_notices.pop_front().unwrap();
    let start = missing.optional && answer == usize::from(!coming);
    crate::launch_popup::answered(&mut app.launch_popup, ctx.input(|i| i.time), app_id, start);
    if start {
        args.without_tools = true;
        app.client.send(if skip_cloud { Command::LaunchWithoutCloud { app_id, install_dir, args } } else { Command::Launch { app_id, install_dir, args } });
    } else if answer == 0 && !coming {
        for item in missing.items {
            app.client.send(Command::Install(client::tools::request(item.app_id, &app.local.steam_root, item.depots)));
        }
        app.toast(ctx.input(|i| i.time), t!("Added to downloads"), "");
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Look {
    Main,
    Danger,
    Other,
}

/// A dialog with a title, paragraphs and buttons, the main one first. The
/// number of the button that was clicked; closing it counts as the last one,
/// which also has the keyboard: the Enter that pressed Play may still be down.
pub(crate) fn question(ctx: &egui::Context, t: &Theme, id: &str, title: &str, text: &[String], buttons: &[(&str, Look)]) -> Option<usize> {
    let mut clicked = None;
    let modal = w::modal(ctx, egui::Id::unique(id)).show(ctx, |ui| {
        ui.set_width(500.0);
        if ui::steam(t) {
            s::dialog_title(ui, title, buttons[0].1 == Look::Danger);
            for text in text {
                s::gap(ui, 12.0);
                s::dialog_text(ui, text);
            }
            let look = |l| match l {
                Look::Main => s::Look::Blue,
                Look::Danger => s::Look::Red,
                Look::Other => s::Look::Grey,
            };
            clicked = s::dialog_choice(ui, &buttons.iter().map(|(label, l)| (*label, look(*l), true)).collect::<Vec<_>>(), Some(buttons.len() - 1));
            return;
        }
        ui.label(w::text_bold(title, 20.0, t.text));
        for text in text {
            ui.add_space(8.0);
            ui.add(egui::Label::new(w::text(text, 14.0, t.text_dim)).wrap());
        }
        ui.add_space(16.0);
        ui.horizontal_wrapped(|ui| {
            for (i, (label, look)) in buttons.iter().enumerate() {
                let kind = match look {
                    Look::Main => w::Kind::Primary,
                    Look::Danger => w::Kind::Danger,
                    Look::Other => w::Kind::Secondary,
                };
                let button = w::button(ui, t, None, label, kind, w::Size::Md);
                w::autofocus(&button, i + 1 == buttons.len());
                if button.clicked() {
                    clicked = Some(i);
                }
            }
        });
    });
    clicked.or_else(|| modal.should_close().then(|| buttons.len() - 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(installed: bool) -> Row {
        let tool = InstalledGame {
            app_id: 4628710, name: "Proton 11.0".into(), install_dir: "/none/Proton 11.0".into(), library: "/none".into(), size_on_disk: 0,
            last_updated: None, last_update_bytes: None, last_played: None, playtime_minutes: None, state: model::InstallState::Installed,
        };
        Row { app_id: 4628710, name: "Proton 11.0-3".into(), size: 1 << 30, installed: installed.then_some(tool), update: false, legacy: false, needed_by: None, depots: Vec::new() }
    }

    #[test]
    fn a_tool_says_when_it_was_used_last() {
        let used = HashMap::from([(4628710, 1_790_000_000)]);
        let mut proton = row(true);
        complete(&mut proton, &used);
        let tool = proton.installed.as_ref().unwrap();
        assert_eq!((tool.last_played, tool.name.as_str(), proton.name.as_str()), (Some(1_790_000_000), "Proton 11.0", "Proton 11.0-3"));
        let mut shared = Row { app_id: local::REDISTRIBUTABLES, ..row(true) };
        complete(&mut shared, &used);
        assert_eq!((shared.installed.unwrap().name, shared.name.as_str()), (shared.name.clone(), "Steamworks Common Redistributables"));
    }

    #[test]
    fn a_row_offers_what_can_be_done_with_the_tool() {
        let actions = |row: &Row, d: Option<&DownloadStatus>, queued| describe(row, d, queued).1.into_iter().map(|b| b.1).collect::<Vec<_>>();
        assert!(actions(&row(false), None, false) == [Do::Install]);
        assert!(actions(&row(true), None, false) == [Do::Uninstall]);
        assert!(actions(&Row { update: true, ..row(true) }, None, false) == [Do::Install, Do::Uninstall]);
        // A runtime that an installed Proton starts in stays.
        let runtime = Row { needed_by: Some("Proton 11.0".into()), ..row(true) };
        assert!(actions(&runtime, None, false).is_empty());
        assert!(describe(&runtime, None, false).0.contains("Proton 11.0"));
        // The redistributables, when a game needs one more.
        assert!(actions(&Row { depots: vec![228990], ..row(true) }, None, false) == [Do::Install, Do::Uninstall]);

        assert!(actions(&row(false), None, true) == [Do::Cancel]);
        let mut d = DownloadStatus { phase: DownloadPhase::Downloading, disk_done: 1, disk_total: 4, ..Default::default() };
        assert!(actions(&row(false), Some(&d), false) == [Do::Cancel]);
        assert!(describe(&row(false), Some(&d), false).0.ends_with("25 %"));
        d.phase = DownloadPhase::Failed;
        d.error = Some("Steam said no".into());
        assert!(actions(&row(false), Some(&d), false) == [Do::Install], "to try again");
        assert!(describe(&row(false), Some(&d), false).0.contains("Steam said no"));
    }

    #[test]
    fn closing_the_question_is_the_last_button() {
        for theme in [Theme::default(), Theme { widget_style: ui::theme::WidgetStyle::Steam, ..Theme::default() }] {
            let egui = egui::Context::default();
            theme.apply(&egui);
            ui::install_fonts_for_theme(&egui, false, theme.weight_preset, None);
            let mut answer = |id: &str, key: Option<egui::Key>| {
                let event = |key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() };
                let input = egui::RawInput { events: key.map(event).into_iter().collect(), ..Default::default() };
                let mut answer = None;
                let mut out = egui.run_ui(input, |ui| answer = question(ui.ctx(), &theme, id, "Install?", &["Text".into()], &[("Install", Look::Main), ("Cancel", Look::Other)]));
                out.textures_delta.clear();
                answer
            };
            for _ in 0..3 {
                assert_eq!(answer("closed", None), None);
            }
            assert_eq!(answer("closed", Some(egui::Key::Escape)), Some(1));
            // Enter held since the click on Play doesn't install anything.
            let held = (0..9).find_map(|_| answer("held", Some(egui::Key::Enter)));
            assert_eq!(held, Some(1));
        }
    }
}
