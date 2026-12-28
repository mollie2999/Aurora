//! Steam Play's tools: Proton, the Steam Linux Runtimes it runs in, and the
//! common redistributables (Visual C++, DirectX, .NET).
//!
//! They are ordinary apps with depots. Package 0, which Steam puts in every
//! account's licenses, contains all of them, so Aurora downloads them like a
//! game. They go where the official client keeps them, with the same app
//! manifest, and both clients use one copy.

use crate::download::{InstallRequest, pick_depots, platform_for};
use local::compat;
use model::{AppId, InstallState, InstalledGame, OwnedApp};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::sync::Mutex;

use local::REDISTRIBUTABLES;

/// "SteamPlay 2.0 Manifests": its app info lists the tools.
pub(crate) const MANIFESTS: AppId = 891390;

/// Is it one of these? A game may have such a name too ("Proton Pulse").
pub fn is_tool(app: &OwnedApp) -> bool {
    app.kind == "tool" && local::is_tool(app.app_id, &app.name)
}

/// The tools whose files Aurora changes now, with what to tell a player who
/// starts a game that uses one. Non-Steam games start outside the session, so
/// it can't keep this for itself.
static CHANGING: Mutex<Vec<(AppId, &str)>> = Mutex::new(Vec::new());
pub(crate) const DOWNLOADING: &str = "What this game runs with is being downloaded. You can play when that finishes.";
pub(crate) const UNINSTALLING: &str = "What this game runs with is being uninstalled. Press Play again in a moment.";
pub(crate) const MOVING: &str = "What this game runs with is being moved. You can play when that finishes.";

/// Keeps a tool in [`CHANGING`].
pub(crate) struct Changing(AppId);

impl Changing {
    pub fn start(app_id: AppId, why: &'static str) -> Self {
        CHANGING.lock().unwrap().push((app_id, why));
        Self(app_id)
    }
}

impl Drop for Changing {
    fn drop(&mut self) {
        CHANGING.lock().unwrap().retain(|c| c.0 != self.0);
    }
}

pub(crate) fn changing(app_id: AppId) -> Option<&'static str> {
    CHANGING.lock().unwrap().iter().find(|c| c.0 == app_id).map(|c| c.1)
}

/// A Proton or a runtime, as Steam lists it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tool {
    pub app_id: AppId,
    /// As in config.vdf and [`compat::CompatTool::name`], e.g. `proton_11`.
    pub name: String,
    /// Other names a game's setting may have, e.g. `proton-stable`.
    pub aliases: Vec<String>,
    /// With its exact version, e.g. "Proton 11.0-3".
    pub display: String,
    /// Runs Windows games (the runtimes don't).
    pub proton: bool,
    /// An old Proton that Steam doesn't recommend any more.
    pub legacy: bool,
    /// The runtime it starts in. The installed tool's own files are newer.
    pub runtime: Option<AppId>,
}

/// The tools in the app info of [`MANIFESTS`], in Steam's order.
pub(crate) fn parse_list(info: &vdf::Obj) -> Vec<Tool> {
    let Some(list) = info.path(&["extended", "compat_tools"]) else { return Vec::new() };
    list.iter()
        .filter_map(|(name, v)| {
            let o = v.as_obj()?;
            Some(Tool {
                app_id: o.u64("appid")? as AppId,
                name: name.to_string(),
                aliases: o.str("aliases").unwrap_or_default().split(',').map(|a| a.trim().to_string()).filter(|a| !a.is_empty()).collect(),
                display: o.str("display_name").unwrap_or(name).to_string(),
                proton: o.str("from_oslist") == Some("windows"),
                legacy: o.str("legacy") == Some("1"),
                runtime: o.u64("require_tool_appid").map(|r| r as AppId),
            })
        })
        .collect()
}

/// The tool a setting names, by its own name or another one.
fn named<'a>(tools: &'a [Tool], name: &str) -> Option<&'a Tool> {
    let is = |n: &String| n.eq_ignore_ascii_case(name);
    tools.iter().find(|t| is(&t.name)).or_else(|| tools.iter().find(|t| t.aliases.iter().any(is)))
}

/// The Proton to install when nothing says which: the one Steam calls stable.
fn stable(tools: &[Tool]) -> Option<&Tool> {
    named(tools, "proton-stable").or_else(|| tools.iter().find(|t| t.proton && !t.legacy && t.name != "proton_experimental"))
}

/// A tool to install.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub app_id: AppId,
    pub name: String,
    /// Bytes on disk; 0 if Steam gave this account no info about it.
    pub size: u64,
    /// For the redistributables: which of them.
    pub depots: Vec<u32>,
}

fn item(apps: &HashMap<AppId, OwnedApp>, app_id: AppId, fallback: &str, depots: Vec<u32>) -> Item {
    let app = apps.get(&app_id);
    let size = app.map(|a| install_size(a, &depots)).unwrap_or(0);
    Item { app_id, name: app.map_or(fallback, |a| a.name.as_str()).to_string(), size, depots }
}

fn install_size(app: &OwnedApp, depots: &[u32]) -> u64 {
    let mut req = request(app.app_id, Path::new(""), depots.to_vec());
    req.platform = platform(app.app_id).into();
    pick_depots(app, &HashSet::new(), &req, &HashSet::new()).iter().filter_map(|d| d.manifest("public")).map(|(_, size)| size).sum()
}

/// What is missing for a game to start the way it should.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Missing {
    pub items: Vec<Item>,
    /// The game starts without them too, on what there is.
    pub optional: bool,
    /// All of them are in the downloads already.
    pub coming: bool,
}

/// What `app` needs and `root` (the Steam folder) lacks. `None`: nothing, or
/// something else keeps the game from starting.
#[cfg(not(windows))]
pub(crate) fn missing(app: &OwnedApp, install_dir: &Path, root: &Path, apps: &HashMap<AppId, OwnedApp>, tools: &[Tool]) -> Option<Missing> {
    use crate::launch::{DEFAULT_PROTON, NATIVE, Runs, app_proton, native_build, proton_override, runs_on};
    let runs = runs_on(app, install_dir, root)?;
    let mut items = Vec::new();
    let mut optional = true;

    // The Proton chosen for this game in Aurora, for all games there, or in
    // Steam, if it is one of Valve's and isn't installed.
    let windows_files = matches!(runs, Runs::Windows(_)) || native_build(app, install_dir).is_some_and(|(_, windows)| windows);
    let own = app_proton(app.app_id).filter(|c| windows_files && c != NATIVE && c != DEFAULT_PROTON);
    let asked = own.or_else(|| match runs {
        Runs::Windows(_) => proton_override().or_else(|| compat::mapped_tool(root, app.app_id).map(|(name, _)| name)),
        Runs::Native { .. } => None,
    });
    let installed = compat::compat_tools(root);
    let has = |name: &str| installed.iter().any(|t| t.name.eq_ignore_ascii_case(name));
    let mut proton = asked.filter(|name| !has(name)).and_then(|name| named(tools, &name)).filter(|t| t.proton && !has(&t.name));
    if proton.is_none() && matches!(runs, Runs::Windows(None)) {
        proton = Some(stable(tools)?);
        optional = false;
    }
    if let Some(t) = proton {
        items.push(item(apps, t.app_id, &t.display, Vec::new()));
    }

    let runtime = match (&runs, proton) {
        (_, Some(t)) => t.runtime,
        (Runs::Windows(tool), None) => tool.as_ref().and_then(|t| t.runtime_app),
        (Runs::Native { scout }, None) => Some(compat::LEGACY_RUNTIME).filter(|_| *scout && compat::scout_run_script(root).is_none()),
    };
    if let Some(id) = runtime.filter(|id| compat::app_dir(root, *id).is_none()) {
        let name = tools.iter().find(|t| t.app_id == id).map_or("Steam Linux Runtime", |t| t.display.as_str());
        items.push(item(apps, id, name, Vec::new()));
    }

    // Steam sets these up in the game's prefix before its first start.
    if proton.is_some() || matches!(runs, Runs::Windows(_)) {
        let depots = if compat::has_prefix(install_dir, app.app_id) { Vec::new() } else { missing_redistributables(std::iter::once(app), apps.get(&REDISTRIBUTABLES), root) };
        if !depots.is_empty() {
            items.push(item(apps, REDISTRIBUTABLES, "Steamworks Common Redistributables", depots));
        }
    }
    (!items.is_empty()).then_some(Missing { items, optional, coming: false })
}

/// The installed tools that a game uses when it starts with `tool`.
#[cfg(not(windows))]
pub(crate) fn with_runtime(tool: &compat::CompatTool, root: &Path) -> Vec<AppId> {
    tool.app_id.into_iter().chain(tool.runtime_app).filter(|id| compat::app_dir(root, *id).is_some()).collect()
}

/// What to tell when Aurora is changing files that `app` runs with now.
/// `shared`: the redistributables count too, if it has yet to set some up.
#[cfg(not(windows))]
pub(crate) fn busy(app: &OwnedApp, install_dir: &Path, root: &Path, shared: bool) -> Option<&'static str> {
    use crate::launch::{Runs, runs_on};
    match runs_on(app, install_dir, root)? {
        Runs::Windows(tool) => {
            let shared = changing(REDISTRIBUTABLES).filter(|_| shared && crate::installscript::runs_shared(app, install_dir, root));
            shared.or_else(|| with_runtime(&tool?, root).into_iter().find_map(changing))
        }
        Runs::Native { scout } => [compat::SCOUT, compat::LEGACY_RUNTIME].into_iter().filter(|id| scout && compat::app_dir(root, *id).is_some()).find_map(changing),
    }
}

/// The redistributables that these games name and that aren't installed. `all`
/// is their app: a game may name one that Steam doesn't have any more.
fn missing_redistributables<'a>(games: impl Iterator<Item = &'a OwnedApp>, all: Option<&OwnedApp>, root: &Path) -> Vec<u32> {
    let exists = |d: u32| all.is_none_or(|a| a.depots.iter().any(|x| x.id == d && !x.manifests.is_empty()));
    // .NET 3.5 to 4.8 and XNA 4.0: Proton has its own and marks them as done
    // in each new prefix, so their installers never run there.
    let in_proton = |d: u32| matches!(d, 229_000..=229_007 | 229_012);
    let installed: Vec<u32> = redistributables(root).map(|g| local::manage::installed_depots(&g).into_iter().map(|d| d.depot).collect()).unwrap_or_default();
    let mut depots: Vec<u32> = games
        .flat_map(|g| &g.depots)
        .filter(|d| d.from_app == Some(REDISTRIBUTABLES) && d.shared_install && (d.os.is_empty() || d.os.split(',').any(|o| o.trim() == "windows")))
        .map(|d| d.id)
        .filter(|d| !installed.contains(d) && !in_proton(*d) && exists(*d))
        .collect();
    depots.sort();
    depots.dedup();
    depots
}

/// The installed redistributables. Older clients put them in any library.
pub(crate) fn redistributables(root: &Path) -> Option<InstalledGame> {
    local::installed_tools(&local::library_folders(root).unwrap_or_default()).into_iter().find(|g| g.app_id == REDISTRIBUTABLES)
}

/// The command to install or update a tool. [`complete`] fills in the rest.
pub fn request(app_id: AppId, steam_root: &Path, depots: Vec<u32>) -> InstallRequest {
    InstallRequest {
        app_id,
        library: steam_root.to_path_buf(),
        steam_root: steam_root.to_path_buf(),
        branch: "public".into(),
        language: "english".into(),
        skip_dlc: Vec::new(),
        add_dlc: Vec::new(),
        platform: String::new(),
        depots,
        ..Default::default()
    }
}

fn platform(app_id: AppId) -> &'static str {
    if app_id == REDISTRIBUTABLES { "windows" } else { "linux" }
}

/// Whether a tool has its place in Steam's own folder
/// (`requiredefaultinstallfolder` in its app info), so that it isn't moved.
pub fn stays_with_steam(app_id: AppId) -> bool {
    matches!(app_id, REDISTRIBUTABLES | compat::LEGACY_RUNTIME)
}

/// Delete what the containers of earlier games have left in a runtime. The next
/// one makes it again. Some of it is links with the full path of the runtime,
/// which would break in another folder.
pub(crate) fn clear_runs(tool: &InstalledGame) {
    for old in std::fs::read_dir(tool.install_dir.join("var")).into_iter().flatten().flatten() {
        if old.file_type().is_ok_and(|t| t.is_dir())
            && let Err(e) = std::fs::remove_dir_all(old.path())
        {
            tracing::warn!("couldn't remove {}: {e}", old.path().display());
        }
    }
}

/// Make a request for a tool, from wherever it was started, one that the
/// official client agrees with: where the tool is now and in its branch, or a
/// new one in the folder that its app info asks for.
pub(crate) fn complete(req: &mut InstallRequest) {
    let libraries = local::library_folders(&req.steam_root).unwrap_or_default();
    if let Some(now) = local::installed_tools(&libraries).into_iter().find(|t| t.app_id == req.app_id) {
        req.branch = local::manage::installed_build(&now).1;
        req.library = now.library;
    } else if stays_with_steam(req.app_id) {
        req.library = req.steam_root.clone();
    }
    req.platform = platform(req.app_id).into();
}

/// Why a tool can't be changed now: a game may be using it, or the official
/// client looks after the same files. One that isn't there yet only has to be
/// left alone by the client. `playing`: a game that the session started runs
/// or is being prepared. Others, such as non-Steam games and those started
/// before a restart of Aurora, are found by their processes, which takes a
/// moment.
pub(crate) fn may_change(library: &Path, app_id: AppId, steam_open: bool, playing: bool) -> Result<(), String> {
    if compat::steam_is_updating(library, app_id) {
        return Err("The official Steam client has started to update this tool. Let it finish there first.".into());
    }
    if !library.join("steamapps").join(format!("appmanifest_{app_id}.acf")).exists() {
        return Ok(());
    }
    let dir = local::installed_tools(&[library.to_path_buf()]).into_iter().find(|t| t.app_id == app_id).map(|t| t.install_dir);
    if playing || dir.is_some_and(|d| crate::launch::in_use(&d)) {
        return Err("Close your game first: it may be using this tool.".into());
    }
    if steam_open {
        return Err("Close the official Steam client first. While it is open, it updates this tool by itself.".into());
    }
    Ok(())
}

/// What to tell when Steam doesn't give a tool to this account.
pub(crate) const REFUSED: &str = "Steam doesn't let this account download this tool. Install it in the official Steam client (Library, filter Tools): Aurora uses the same files.";

/// A line of the list in the settings.
#[derive(Debug, Clone)]
pub struct Row {
    pub app_id: AppId,
    pub name: String,
    /// Bytes on disk, now or once installed.
    pub size: u64,
    pub installed: Option<InstalledGame>,
    /// Steam has a newer build in the installed branch.
    pub update: bool,
    pub legacy: bool,
    /// An installed tool that starts in this runtime.
    pub needed_by: Option<String>,
    /// For the redistributables: the ones that installed games need and that
    /// aren't there.
    pub depots: Vec<u32>,
}

/// Whether Steam has a newer build in the branch of an installed tool. Aurora's
/// app info is up to an hour old. The official client may have installed a newer
/// build since, and an update would undo that.
pub fn outdated(tool: &InstalledGame, app: Option<&OwnedApp>) -> bool {
    let (build, branch) = local::manage::installed_build(tool);
    let latest = app.and_then(|a| a.branches.iter().find(|b| b.name == branch)).map_or(0, |b| b.build_id);
    let required = tool.state == InstallState::UpdateRequired;
    if build == 0 || latest == 0 { required } else { latest > build || latest == build && required }
}

/// Every tool that can be installed or is. `games` are the installed games.
pub fn rows(apps: &BTreeMap<AppId, OwnedApp>, tools: &[Tool], root: &Path, games: &[InstalledGame]) -> Vec<Row> {
    let mut installed = local::installed_tools(&local::library_folders(root).unwrap_or_default());
    installed.retain(|t| apps.get(&t.app_id).is_none_or(is_tool));
    // Valve's own tools, and those from `compatibilitytools.d`.
    let others = compat::compat_tools(root).into_iter().filter(|t| t.app_id.is_none()).filter_map(|t| Some((t.runtime_app?, t.display)));
    let runtimes: Vec<(AppId, String)> = installed.iter().filter_map(|t| Some((compat::runtime_of(&t.install_dir)?, t.name.clone()))).chain(others).collect();
    let row = |app_id: AppId, name: &str, legacy: bool, depots: Vec<u32>| {
        let app = apps.get(&app_id);
        let now = installed.iter().find(|t| t.app_id == app_id);
        Row {
            app_id,
            name: name.to_string(),
            size: now.map_or_else(|| app.map(|a| install_size(a, &depots)).unwrap_or(0), |t| t.size_on_disk),
            installed: now.cloned(),
            update: now.is_some_and(|t| outdated(t, app)),
            legacy,
            needed_by: runtimes.iter().find(|r| r.0 == app_id).map(|r| r.1.clone()),
            depots,
        }
    };
    // A game with only its Linux files needs none.
    let has_windows_files = |g: &InstalledGame, app: &OwnedApp| {
        let depots = local::manage::installed_depots(g).into_iter().map(|d| d.depot).collect();
        platform_for(app, &request(g.app_id, root, Vec::new()), &depots) == "windows"
    };
    let on_windows = games.iter().filter_map(|g| apps.get(&g.app_id).filter(|a| has_windows_files(g, a)));
    let needed = missing_redistributables(on_windows, apps.get(&REDISTRIBUTABLES), root);
    let mut rows: Vec<Row> = tools.iter().map(|t| row(t.app_id, &t.display, t.legacy, Vec::new())).collect();
    rows.push(row(REDISTRIBUTABLES, "Steamworks Common Redistributables", false, needed));
    // Tools that the list doesn't have, such as the anti-cheat runtimes.
    let others: Vec<Row> = installed.iter().filter(|t| !rows.iter().any(|r| r.app_id == t.app_id)).map(|t| row(t.app_id, &t.name, false, Vec::new())).collect();
    rows.extend(others);
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::{Branch, DepotInfo, LaunchOption};
    use std::path::PathBuf;

    const PROTON_11: AppId = 4628710;
    const PROTON_10: AppId = 3658110;
    const RUNTIME_4: AppId = 4183110;
    const SNIPER: AppId = 1628350;

    fn tools() -> Vec<Tool> {
        let info = vdf::parse(
            r#""appinfo" { "extended" { "compat_tools" {
                "proton_experimental" { "appid" "1493710" "require_tool_appid" "4183110" "display_name" "Proton Experimental" "from_oslist" "windows" "aliases" "proton-experimental" }
                "proton_11" { "appid" "4628710" "require_tool_appid" "4183110" "display_name" "Proton 11.0-3" "from_oslist" "windows" "aliases" "proton-9,proton-stable, proton-next" }
                "proton_10" { "appid" "3658110" "require_tool_appid" "1628350" "display_name" "Proton 10.0-4" "from_oslist" "windows" }
                "proton_5" { "appid" "1245040" "display_name" "Proton 5.0-10" "from_oslist" "windows" "legacy" "1" }
                "steamlinuxruntime_4" { "appid" "4183110" "display_name" "Steam Linux Runtime 4.0" "from_oslist" "linux" "unlisted" "1" }
                "legacysteamruntime" { "appid" "4690330" "display_name" "Legacy Steam Runtime" "from_oslist" "linux" }
                "broken" { "display_name" "No app" }
            } } }"#,
        )
        .unwrap();
        parse_list(info.obj("appinfo").unwrap())
    }

    /// What the account's library has: the tools with their sizes.
    fn apps() -> HashMap<AppId, OwnedApp> {
        let tool = |app_id: AppId, name: &str, os: &str, depots: &[(u32, u64)]| OwnedApp {
            app_id,
            name: name.into(),
            kind: "tool".into(),
            depots: depots.iter().map(|(id, size)| DepotInfo { id: *id, os: os.into(), manifests: vec![("public".into(), 7, *size)], ..Default::default() }).collect(),
            branches: vec![Branch { name: "public".into(), build_id: 200, ..Default::default() }],
            ..Default::default()
        };
        [
            tool(PROTON_11, "Proton 11.0", "", &[(PROTON_11 + 1, 1_465)]),
            tool(PROTON_10, "Proton 10.0", "", &[(PROTON_10 + 1, 1_404)]),
            tool(1493710, "Proton Experimental", "linux", &[(1493711, 1_477), (4862111, 65)]),
            tool(RUNTIME_4, "Steam Linux Runtime 4.0", "linux", &[(RUNTIME_4 + 1, 712)]),
            tool(compat::LEGACY_RUNTIME, "Legacy Steam Runtime", "", &[(4690331, 222)]),
            tool(REDISTRIBUTABLES, "Steamworks Common Redistributables", "windows", &[(228988, 29), (228989, 25), (228990, 102), (229006, 83)]),
        ]
        .into_iter()
        .map(|a| (a.app_id, a))
        .collect()
    }

    /// An invented Steam folder, gone at the end of the test.
    struct Steam(PathBuf);

    impl Drop for Steam {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    impl Steam {
        fn new(test: &str) -> Self {
            let root = std::env::temp_dir().join(format!("sir-tools-{test}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(root.join("steamapps/common")).unwrap();
            Self(root)
        }

        fn file(&self, path: &str, text: &str) {
            let path = self.0.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }

        fn install(&self, app_id: AppId, name: &str, folder: &str, build: u64, more: &str) {
            let text = format!("\"AppState\"\n{{\n\"appid\" \"{app_id}\"\n\"name\" \"{name}\"\n\"installdir\" \"{folder}\"\n\"StateFlags\" \"4\"\n\"SizeOnDisk\" \"5\"\n\"buildid\" \"{build}\"\n{more}\n}}\n");
            self.file(&format!("steamapps/appmanifest_{app_id}.acf"), &text);
            std::fs::create_dir_all(self.0.join("steamapps/common").join(folder)).unwrap();
        }

        fn install_proton(&self, app_id: AppId, name: &str, runtime: AppId) {
            self.install(app_id, name, name, 200, "");
            self.file(&format!("steamapps/common/{name}/proton"), "#!/usr/bin/env python3\n");
            self.file(&format!("steamapps/common/{name}/toolmanifest.vdf"), &format!("\"manifest\" {{ \"require_tool_appid\" \"{runtime}\" }}"));
        }

        /// A game with a program for one system, and the redistributables
        /// that it names.
        fn game(&self, app_id: AppId, os: &str) -> (OwnedApp, PathBuf) {
            let exe = if os == "windows" { "game.exe" } else { "game.x86_64" };
            self.file(&format!("steamapps/common/Game {app_id}/{exe}"), "MZ");
            let shared = |id, os: &str| DepotInfo { id, os: os.into(), shared_install: true, from_app: Some(REDISTRIBUTABLES), ..Default::default() };
            let app = OwnedApp {
                app_id,
                name: "Game".into(),
                launch: vec![LaunchOption { executable: exe.into(), os_list: os.into(), ..Default::default() }],
                // Visual C++ 2019, DirectX, .NET 4.7, one that isn't for
                // Windows and one that Steam doesn't have.
                depots: vec![
                    shared(228988, "windows"),
                    shared(228990, ""),
                    shared(229006, "windows"),
                    shared(228985, "macos"),
                    shared(228999, "windows"),
                    DepotInfo { id: app_id + 1, os: os.into(), ..Default::default() },
                ],
                ..Default::default()
            };
            (app, self.0.join(format!("steamapps/common/Game {app_id}")))
        }
    }

    #[test]
    fn reads_steams_list() {
        let list = tools();
        assert_eq!(list.iter().map(|t| t.app_id).collect::<Vec<_>>(), [1493710, PROTON_11, PROTON_10, 1245040, RUNTIME_4, 4690330], "Steam's order, without the one that has no app");
        let p = named(&list, "Proton-Next").unwrap();
        assert_eq!((p.name.as_str(), p.display.as_str(), p.proton, p.legacy, p.runtime), ("proton_11", "Proton 11.0-3", true, false, Some(RUNTIME_4)));
        assert!(!list[4].proton && list[3].legacy);
        assert_eq!(stable(&list).unwrap().app_id, PROTON_11);
        assert!(named(&list, "GE-Proton10-34").is_none());
        assert!(parse_list(&vdf::Obj::default()).is_empty());
    }

    #[cfg(not(windows))]
    #[test]
    fn a_windows_game_without_any_proton_needs_the_stable_one_with_its_runtime() {
        let steam = Steam::new("none");
        let (game, dir) = steam.game(4_000_100_001, "windows");
        let missing = missing(&game, &dir, &steam.0, &apps(), &tools()).unwrap();
        let items: Vec<_> = missing.items.iter().map(|i| (i.app_id, i.name.as_str(), i.size, i.depots.clone())).collect();
        assert_eq!(items, [
            (PROTON_11, "Proton 11.0", 1_465, vec![]),
            (RUNTIME_4, "Steam Linux Runtime 4.0", 712, vec![]),
            (REDISTRIBUTABLES, "Steamworks Common Redistributables", 131, vec![228988, 228990]),
        ]);
        assert!(!missing.optional, "nothing can start it");
        // A tool that Steam told this account nothing about is named all the same.
        let unknown = super::missing(&game, &dir, &steam.0, &HashMap::new(), &tools()).unwrap();
        assert_eq!((unknown.items[0].name.as_str(), unknown.items[0].size), ("Proton 11.0-3", 0));
        // Without Steam's list there is nothing to offer: the launch explains it.
        assert_eq!(super::missing(&game, &dir, &steam.0, &apps(), &[]), None);
    }

    #[cfg(not(windows))]
    #[test]
    fn only_what_is_missing_is_offered() {
        let steam = Steam::new("some");
        let (game, dir) = steam.game(4_000_100_002, "windows");
        let ids = || missing(&game, &dir, &steam.0, &apps(), &tools()).map(|m| (m.items.iter().map(|i| i.app_id).collect::<Vec<_>>(), m.optional));
        steam.install_proton(PROTON_11, "Proton 11.0", RUNTIME_4);
        assert_eq!(ids(), Some((vec![RUNTIME_4, REDISTRIBUTABLES], true)));
        steam.install(RUNTIME_4, "Steam Linux Runtime 4.0", "SteamLinuxRuntime_4", 200, "");
        assert_eq!(ids(), Some((vec![REDISTRIBUTABLES], true)));
        steam.install(REDISTRIBUTABLES, "Steamworks Common Redistributables", "Steamworks Shared", 200, r#""InstalledDepots" { "228988" { "manifest" "7" "size" "29" } }"#);
        assert_eq!(missing(&game, &dir, &steam.0, &apps(), &tools()).unwrap().items[0].depots, [228990]);
        // After the first start only a Proton or its runtime is worth a question.
        std::fs::create_dir_all(steam.0.join("steamapps/compatdata/4000100002/pfx")).unwrap();
        assert_eq!(ids(), None);

        // Steam's setting for the game names a Proton that isn't there.
        steam.file("config/config.vdf", r#""InstallConfigStore" { "Software" { "Valve" { "Steam" { "CompatToolMapping" { "4000100002" { "name" "proton_10" } } } } } }"#);
        assert_eq!(ids(), Some((vec![PROTON_10, SNIPER], true)), "Proton 11 could start it");
        // Another name of an installed one, or a tool that isn't Valve's: as before.
        for name in ["proton-stable", "GE-Proton10-34"] {
            steam.file("config/config.vdf", &format!(r#""InstallConfigStore" {{ "Software" {{ "Valve" {{ "Steam" {{ "CompatToolMapping" {{ "0" {{ "name" "{name}" }} }} }} }} }} }}"#));
            assert_eq!(ids(), None, "{name}");
        }

        // A game that isn't installed completely has another problem.
        std::fs::remove_file(dir.join("game.exe")).unwrap();
        std::fs::remove_dir_all(steam.0.join("steamapps/common/SteamLinuxRuntime_4")).unwrap();
        assert_eq!(ids(), None);
    }

    #[cfg(not(windows))]
    #[test]
    fn an_older_native_game_needs_the_legacy_runtime() {
        let steam = Steam::new("native");
        let (game, dir) = steam.game(4_000_100_003, "linux");
        // The client's own copy is a stub.
        steam.file("ubuntu12_32/legacy-run-stub.sh", "#!/bin/sh\n");
        std::fs::create_dir_all(steam.0.join("ubuntu12_32/steam-runtime")).unwrap();
        std::os::unix::fs::symlink("../legacy-run-stub.sh", steam.0.join("ubuntu12_32/steam-runtime/run.sh")).unwrap();
        let ids = |game: &OwnedApp| missing(game, &dir, &steam.0, &apps(), &tools()).map(|m| (m.items.iter().map(|i| i.app_id).collect::<Vec<_>>(), m.optional));
        assert_eq!(ids(&game), Some((vec![compat::LEGACY_RUNTIME], true)));
        assert_eq!(ids(&OwnedApp { newer_linux_runtime: true, ..game.clone() }), None);
        steam.install(compat::LEGACY_RUNTIME, "Legacy Steam Runtime", "LegacySteamRuntime", 200, "");
        steam.file("steamapps/common/LegacySteamRuntime/run.sh", "#!/bin/bash\n");
        assert_eq!(ids(&game), None);
    }

    #[test]
    fn requests_go_where_the_official_client_has_the_tool() {
        let steam = Steam::new("where");
        let other = steam.0.join("Games");
        std::fs::create_dir_all(other.join("steamapps")).unwrap();
        steam.file("steamapps/libraryfolders.vdf", &format!(r#""libraryfolders" {{ "1" {{ "path" "{}" }} }}"#, other.display().to_string().replace('\\', "\\\\")));
        let done = |app_id| {
            let mut req = InstallRequest { library: other.clone(), ..request(app_id, &steam.0, vec![]) };
            complete(&mut req);
            (req.library, req.branch, req.platform)
        };
        assert_eq!(done(PROTON_11), (other.clone(), "public".into(), "linux".into()), "a new one goes where the player wants it");
        // Its app info asks for Steam's own folder.
        assert_eq!(done(REDISTRIBUTABLES), (steam.0.clone(), "public".into(), "windows".into()));
        assert_eq!(done(compat::LEGACY_RUNTIME).0, steam.0);
        // An installed one stays where it is, in its branch.
        steam.install(PROTON_11, "Proton 11.0", "Proton 11.0", 100, r#""UserConfig" { "BetaKey" "release-candidate" }"#);
        assert_eq!(done(PROTON_11), (steam.0.clone(), "release-candidate".into(), "linux".into()));
    }

    #[test]
    fn a_tool_in_use_is_left_alone() {
        let steam = Steam::new("busy");
        let may = |steam_open, playing| may_change(&steam.0, PROTON_11, steam_open, playing).is_ok();
        assert!(may(true, true), "a new one is in nobody's way");
        steam.install(PROTON_11, "Proton 11.0", "Proton 11.0", 100, "");
        assert!(may(false, false));
        assert!(!may(true, false) && !may(false, true));
        std::fs::create_dir_all(steam.0.join("steamapps/downloading/4628710")).unwrap();
        assert!(!may(false, false), "Steam has an update of it under way");
        // Also while it installs the tool for the first time.
        std::fs::remove_file(steam.0.join("steamapps/appmanifest_4628710.acf")).unwrap();
        assert!(!may(false, false));
    }

    /// Non-Steam games and those started before a restart of Aurora: the
    /// session knows nothing of them.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_tool_is_in_use_while_a_process_runs_with_it() {
        use std::process::{Command, Stdio};
        let steam = Steam::new("process");
        steam.install_proton(PROTON_11, "Proton 11.0", RUNTIME_4);
        steam.install(compat::LEGACY_RUNTIME, "Legacy Steam Runtime", "LegacySteamRuntime", 100, "");
        let refused = |app_id| may_change(&steam.0, app_id, false, false).is_err();
        let used_by = |app_id, other, cmd: &mut Command| {
            let mut child = cmd.spawn().unwrap();
            // The new process has its own program and arguments a moment later.
            let seen = (0..100).any(|_| {
                std::thread::sleep(std::time::Duration::from_millis(20));
                refused(app_id)
            });
            assert!(seen && !refused(other), "{app_id} only");
            child.kill().unwrap();
            child.wait().unwrap();
            assert!(!refused(app_id), "free again");
        };
        // Proton is a script: the program is its interpreter.
        steam.file("steamapps/common/Proton 11.0/proton", "read line\n");
        used_by(PROTON_11, compat::LEGACY_RUNTIME, Command::new("sh").arg(steam.0.join("steamapps/common/Proton 11.0/proton")).stdin(Stdio::piped()));
        // A native game only has libraries of this one loaded. Any will do.
        let maps = std::fs::read_to_string("/proc/self/maps").unwrap();
        let Some(any) = maps.lines().find_map(|l| l.split_whitespace().last().filter(|p| p.contains("/libgcc_s.so"))) else { return };
        let lib = steam.0.join("steamapps/common/LegacySteamRuntime/libgcc_s.so.1");
        std::fs::copy(any, &lib).unwrap();
        used_by(compat::LEGACY_RUNTIME, PROTON_11, Command::new("sleep").arg("30").env("LD_PRELOAD", lib));
    }

    #[cfg(not(windows))]
    #[test]
    fn redistributables_of_another_library_are_installed_too() {
        let steam = Steam::new("elsewhere");
        steam.install_proton(PROTON_11, "Proton 11.0", RUNTIME_4);
        steam.install(RUNTIME_4, "Steam Linux Runtime 4.0", "SteamLinuxRuntime_4", 200, "");
        let other = steam.0.join("Games");
        steam.file("steamapps/libraryfolders.vdf", &format!(r#""libraryfolders" {{ "1" {{ "path" "{}" }} }}"#, other.display()));
        steam.install(REDISTRIBUTABLES, "Steamworks Common Redistributables", "Steamworks Shared", 200, r#""InstalledDepots" { "228988" { "manifest" "7" } "228990" { "manifest" "7" } }"#);
        std::fs::create_dir_all(other.join("steamapps/common/Steamworks Shared")).unwrap();
        std::fs::rename(steam.0.join("steamapps/appmanifest_228980.acf"), other.join("steamapps/appmanifest_228980.acf")).unwrap();
        let (game, dir) = steam.game(4_000_100_012, "windows");
        assert_eq!(missing(&game, &dir, &steam.0, &apps(), &tools()), None);
        assert_eq!(redistributables(&steam.0).unwrap().library, other);
    }

    #[test]
    fn a_game_may_be_named_like_a_proton() {
        let steam = Steam::new("pulse");
        let (mut game, _) = steam.game(4_000_100_013, "windows");
        (game.name, game.kind) = ("Proton Pulse".into(), "game".into());
        assert!(!is_tool(&game));
        let apps: BTreeMap<AppId, OwnedApp> = apps().into_iter().chain([(game.app_id, game.clone())]).collect();
        assert!(is_tool(&apps[&PROTON_11]) && is_tool(&apps[&REDISTRIBUTABLES]));
        steam.install(game.app_id, &game.name, "Proton Pulse", 1, "");
        assert!(rows(&apps, &tools(), &steam.0, &[]).iter().all(|r| r.app_id != game.app_id), "nor is it in the list");
    }

    #[test]
    fn an_update_never_goes_back() {
        let apps: BTreeMap<AppId, OwnedApp> = apps().into_iter().collect();
        let update = |build, state| {
            let steam = Steam::new(&format!("build-{build}-{state}"));
            let text = format!(r#""AppState" {{ "appid" "{PROTON_11}" "name" "Proton 11.0" "installdir" "Proton 11.0" "StateFlags" "{state}" "buildid" "{build}" }}"#);
            steam.file("steamapps/appmanifest_4628710.acf", &text);
            rows(&apps, &tools(), &steam.0, &[]).iter().find(|r| r.app_id == PROTON_11).unwrap().update
        };
        // Aurora knows of build 200.
        assert!(update(100, 4));
        assert!(!update(200, 4) && update(200, 2 | 4));
        assert!(!update(300, 4) && !update(300, 2 | 4), "the official client was here since");
    }

    #[test]
    fn lists_what_is_installed_and_what_can_be() {
        let steam = Steam::new("rows");
        steam.install_proton(PROTON_11, "Proton 11.0", RUNTIME_4);
        steam.install(RUNTIME_4, "Steam Linux Runtime 4.0", "SteamLinuxRuntime_4", 100, "");
        steam.install(1826330, "Proton EasyAntiCheat Runtime", "Proton EasyAntiCheat Runtime", 3, "");
        let mut apps: BTreeMap<AppId, OwnedApp> = apps().into_iter().collect();
        let mut installed = |app_id: AppId, os: &str| {
            let (game, dir) = steam.game(app_id, os);
            steam.install(app_id, "Game", &format!("Game {app_id}"), 1, &format!(r#""InstalledDepots" {{ "{}" {{ "manifest" "1" }} }}"#, app_id + 1));
            apps.insert(app_id, game);
            InstalledGame {
                app_id, name: "Game".into(), install_dir: dir, library: steam.0.clone(), size_on_disk: 0,
                last_updated: None, last_update_bytes: None, last_played: None, playtime_minutes: None, state: InstallState::Installed,
            }
        };
        let (windows, linux) = (installed(4_000_100_004, "windows"), installed(4_000_100_006, "linux"));
        assert!(super::rows(&apps, &tools(), &steam.0, &[linux]).iter().all(|r| r.depots.is_empty()), "the Linux build needs none");
        let rows = rows(&apps, &tools(), &steam.0, &[windows]);
        let row = |id: AppId| rows.iter().find(|r| r.app_id == id).unwrap();
        assert_eq!(rows.len(), 8, "Steam's six, the redistributables and one that the list doesn't have");
        assert!(row(PROTON_11).installed.is_some() && !row(PROTON_11).update);
        assert_eq!(row(PROTON_11).size, 5, "on disk");
        assert_eq!((row(PROTON_10).installed.is_none(), row(PROTON_10).size), (true, 1_404));
        assert!(row(RUNTIME_4).update, "build 200 is out");
        assert_eq!(row(RUNTIME_4).needed_by.as_deref(), Some("Proton 11.0"));
        assert_eq!((row(REDISTRIBUTABLES).depots.as_slice(), row(REDISTRIBUTABLES).size), (&[228988, 228990][..], 131));
        assert!(row(1826330).installed.is_some());
        assert!(row(1245040).legacy);
    }
}
