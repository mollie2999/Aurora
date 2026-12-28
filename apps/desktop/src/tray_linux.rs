//! Linux tray icon: a StatusNotifierItem over D-Bus (KDE Plasma, GNOME with
//! the AppIndicator extension, Cinnamon, XFCE, waybar…) with the desktop's own
//! menu. No GTK loop needed, unlike tray-icon.
//!
//! Capture activation tokens during ksni callbacks and send them to the UI thread.

use crate::tray::{TrayCmd, TrayEvent};
use i18n::t;
use ksni::blocking::{Handle, TrayMethods};
use ksni::menu::{RadioGroup, RadioItem, StandardItem, SubMenu};
use ksni::{MenuItem, OfflineReason};
use model::PersonaState;
use model::parental::Feature;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};

/// What the menu shows (updated only when it changes).
#[derive(Clone, PartialEq, Default)]
pub struct MenuInfo {
    pub signed_in: bool,
    pub name: String,
    pub state: PersonaState,
    pub online: usize,
    pub download: Option<String>,
    pub language: String,
    /// The games played last, newest first.
    pub recent: Vec<(model::AppId, String)>,
    /// Parts of Steam that are closed for this account. The menu leaves them out.
    pub closed: Vec<model::parental::Feature>,
}

pub struct LinuxTray {
    handle: Handle<Sni>,
    online: Arc<AtomicBool>,
    shown: MenuInfo,
}

struct Sni {
    tx: mpsc::Sender<TrayEvent>,
    ctx: egui::Context,
    info: MenuInfo,
    icons: Vec<ksni::Icon>,
    wayland: bool,
    online: Arc<AtomicBool>,
}

const STATES: [PersonaState; 4] = [PersonaState::Online, PersonaState::Away, PersonaState::Busy, PersonaState::Invisible];

impl LinuxTray {
    /// `None` when no tray host is running (e.g. GNOME without the
    /// AppIndicator extension): closing then quits as before. With `wait` the
    /// icon appears once a host does (`available` says when).
    pub fn spawn(tx: mpsc::Sender<TrayEvent>, ctx: egui::Context, wayland: bool, wait: bool) -> Option<Self> {
        let online = Arc::new(AtomicBool::new(true));
        let icons = [22, 32, 48, 64].into_iter().map(icon).collect();
        let sni = Sni { tx, ctx, info: MenuInfo::default(), icons, wayland, online: online.clone() };
        match sni.assume_sni_available(wait).spawn() {
            Ok(handle) => Some(Self { handle, online, shown: MenuInfo::default() }),
            Err(e) => {
                tracing::info!("no tray icon: {e}");
                None
            }
        }
    }

    /// A tray host shows the icon right now.
    pub fn available(&self) -> bool {
        self.online.load(Ordering::Relaxed) && !self.handle.is_closed()
    }

    pub fn set_info(&mut self, info: MenuInfo) {
        if info != self.shown {
            // The entries have numbers by their place. A menu that is open keeps
            // the old names, and a click in it would start the game that has the
            // place by now. Once the games are gone, the next ones get new numbers.
            if info.recent != self.shown.recent {
                self.handle.update(|s| s.info.recent.clear());
            }
            self.shown = info.clone();
            self.handle.update(|s| s.info = info);
        }
    }
}

impl Sni {
    fn pick(&mut self, command: TrayCmd, raise: bool) {
        let activation_token = if raise && self.wayland { click_activation_token() } else { None };
        let _ = self.tx.send(TrayEvent { command, activation_token });
        self.ctx.request_repaint_of(egui::ViewportId::ROOT);
    }
}

/// GNOME sends the token before the click. KDE may deliver it shortly after.
fn click_activation_token() -> Option<String> {
    for _ in 0..5 {
        if let Some(token) = ksni::current_xdg_activation_token() {
            return Some(token);
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    tracing::debug!("tray click came without an activation token");
    None
}

/// Labels treat `_` as an access-key marker.
fn label(s: impl AsRef<str>) -> String {
    s.as_ref().replace('_', "__")
}

fn item(text: impl AsRef<str>, cmd: TrayCmd, raise: bool) -> MenuItem<Sni> {
    StandardItem { label: label(text), activate: Box::new(move |s: &mut Sni| s.pick(cmd, raise)), ..Default::default() }.into()
}

impl ksni::Tray for Sni {
    fn id(&self) -> String {
        "aurora".into()
    }

    fn title(&self) -> String {
        i18n::BRAND.into()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        self.icons.clone()
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        let mut description = String::new();
        if self.info.signed_in {
            description = self.info.name.clone();
        }
        if let Some(d) = &self.info.download {
            description = format!("{description}\n{} {d}", t!("Downloads"));
        }
        ksni::ToolTip { title: i18n::BRAND.into(), description: description.trim().into(), ..Default::default() }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        self.pick(TrayCmd::Show, true);
    }

    fn watcher_online(&self) {
        self.online.store(true, Ordering::Relaxed);
        self.ctx.request_repaint_of(egui::ViewportId::ROOT);
    }

    fn watcher_offline(&self, _reason: OfflineReason) -> bool {
        // Keep waiting: the shell may restart (or the extension get enabled).
        self.online.store(false, Ordering::Relaxed);
        self.ctx.request_repaint_of(egui::ViewportId::ROOT);
        true
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let d = &self.info;
        let mut menu = vec![item(t!("Open {brand}", brand = i18n::BRAND), TrayCmd::Show, true)];
        let open = |part| !d.closed.contains(&part);
        if d.signed_in && open(Feature::Friends) {
            let options = STATES.iter().map(|s| RadioItem { label: label(i18n::tr_dyn(s.label())), ..Default::default() }).collect();
            menu.push(
                SubMenu {
                    label: label(format!("{} — {}", d.name, i18n::tr_dyn(d.state.label()))),
                    submenu: vec![
                        RadioGroup { selected: STATES.iter().position(|s| *s == d.state).unwrap_or(usize::MAX), select: Box::new(|s: &mut Sni, i| s.pick(TrayCmd::Status(STATES[i]), false)), options }
                            .into(),
                    ],
                    ..Default::default()
                }
                .into(),
            );
        }
        menu.push(MenuItem::Separator);
        if !d.recent.is_empty() {
            menu.extend(d.recent.iter().map(|(id, name)| item(name, TrayCmd::Play(*id), true)));
            menu.push(MenuItem::Separator);
        }
        let with = |text: &str, extra: Option<String>| match extra {
            Some(e) => format!("{text}  ({e})"),
            None => text.to_string(),
        };
        let online = (d.online > 0).then(|| t!("{n} online", n = d.online));
        if open(Feature::Store) {
            menu.push(item(t!("Store"), TrayCmd::Page("store"), true));
        }
        menu.push(item(t!("Library"), TrayCmd::Page("library"), true));
        // Steam keeps this one in sight. A click says that it is closed.
        menu.push(item(t!("Community"), TrayCmd::Page("community_home"), true));
        if open(Feature::Friends) {
            menu.push(item(with(t!("Friends"), online), TrayCmd::Friends, false));
        }
        if open(Feature::Profile) {
            menu.push(item(t!("Profile"), TrayCmd::Page("profile"), true));
        }
        menu.extend([
            item(with(t!("Downloads"), d.download.clone()), TrayCmd::Page("downloads"), true),
            item(t!("Settings"), TrayCmd::Page("settings"), true),
            MenuItem::Separator,
            item(t!("Exit Aurora"), TrayCmd::Exit, true),
        ]);
        menu
    }
}

/// The app icon as ARGB32 (network byte order).
fn icon(size: u32) -> ksni::Icon {
    let mut data = ui::brand::icon_rgba(size);
    for px in data.chunks_exact_mut(4) {
        px.rotate_right(1); // RGBA → ARGB
    }
    ksni::Icon { width: size as i32, height: size as i32, data }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ksni::Tray;

    #[test]
    fn the_games_played_last_stand_above_the_pages() {
        let (tx, rx) = mpsc::channel();
        let mut sni = Sni { tx, ctx: Default::default(), info: MenuInfo::default(), icons: Vec::new(), wayland: false, online: Default::default() };
        let labels = |sni: &Sni| sni.menu().into_iter().map(|entry| match entry {
            MenuItem::Standard(entry) => entry.label,
            MenuItem::Separator => "-".into(),
            _ => "?".into(),
        }).collect::<Vec<_>>();
        assert_eq!(labels(&sni)[..3], ["Open Aurora", "-", "Store"]);

        sni.info.recent = vec![(620, "Portal 2".into()), (4000, "Half_Life".into())];
        assert_eq!(labels(&sni)[..6], ["Open Aurora", "-", "Portal 2", "Half__Life", "-", "Store"]);
        let Some(MenuItem::Standard(game)) = sni.menu().into_iter().nth(2) else { panic!("no entry") };
        (game.activate)(&mut sni);
        assert!(matches!(rx.try_recv().unwrap().command, TrayCmd::Play(620)));
    }

    #[test]
    fn what_family_view_closes_is_not_in_the_menu() {
        let texts = |closed: Vec<Feature>| {
            let (tx, _rx) = mpsc::channel();
            let info = MenuInfo { signed_in: true, closed, ..Default::default() };
            let sni = Sni { tx, ctx: egui::Context::default(), info, icons: Vec::new(), wayland: true, online: Default::default() };
            sni.menu().iter().filter_map(|m| if let MenuItem::Standard(i) = m { Some(i.label.clone()) } else { None }).collect::<Vec<_>>()
        };
        let all = texts(Vec::new());
        let some = texts(vec![Feature::Store, Feature::Friends, Feature::Profile]);
        assert_eq!(all.len(), some.len() + 3);
        assert!(["Store", "Friends", "Profile"].iter().all(|l| all.iter().any(|t| t == l) && !some.iter().any(|t| t == l)), "{some:?}");
    }

    #[test]
    fn a_click_in_a_menu_that_is_out_of_date_starts_no_other_game() {
        use std::collections::HashMap;
        use zbus::zvariant::{OwnedValue, Value};
        if !crate::notify::on_a_private_bus("tray_linux::tests::a_click_in_a_menu_that_is_out_of_date_starts_no_other_game") {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let mut tray = LinuxTray::spawn(tx, Default::default(), false, true).unwrap();
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().unwrap();
        let bus = rt.block_on(zbus::Connection::session()).unwrap();
        let service = format!("org.kde.StatusNotifierItem-{}-1", std::process::id());
        let menu = rt.block_on(zbus::Proxy::new(&bus, service, "/MenuBar", "com.canonical.dbusmenu")).unwrap();
        // The number under which the desktop knows an entry.
        let entry = |label: &str| {
            type Entry = (i32, HashMap<String, OwnedValue>, Vec<OwnedValue>);
            let (_, (_, _, entries)): (u32, Entry) = rt.block_on(menu.call("GetLayout", &(0i32, 1i32, vec!["label"]))).unwrap();
            entries.into_iter().find_map(|entry| {
                let (id, about, _) = Entry::try_from(entry).unwrap();
                (<&str>::try_from(about.get("label")?) == Ok(label)).then_some(id)
            }).unwrap()
        };
        let click = |id: i32| rt.block_on(menu.call::<_, _, ()>("Event", &(id, "clicked", Value::from(""), 0u32)));

        let games = [(1145360, "Hades"), (292030, "The Witcher 3")].map(|(id, name)| (id, name.to_string()));
        tray.set_info(MenuInfo { recent: games.to_vec(), ..Default::default() });
        let hades = entry("Hades");
        // The other one is played while the menu is open.
        tray.set_info(MenuInfo { recent: games.iter().rev().cloned().collect(), ..Default::default() });
        assert!(click(hades).is_err() && rx.try_recv().is_err());
        click(entry("Hades")).unwrap();
        assert!(matches!(rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap().command, TrayCmd::Play(1145360)));
    }
}
