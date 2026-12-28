//! Everything that touches the local Steam installation on disk.
//!
//! We never modify Steam's files. Actions such as launching or installing are
//! handed to the official client through `steam://` URLs.

pub mod shortcuts;
pub mod libraries;
pub mod manage;
pub mod programs;
pub mod servers;

pub mod compat;
pub mod recordings;
pub mod screenshots;
pub mod steam_settings;
pub mod subscriptions;

use model::{AppId, InstallState, InstalledGame, LocalAccount};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::RwLock;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Steam installation not found")]
    NotFound,
    #[error("io error reading {0}: {1}")]
    Io(PathBuf, std::io::Error),
    #[error("could not parse {0}: {1}")]
    Parse(PathBuf, vdf::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

/// Snapshot of everything we know about the local install.
#[derive(Debug, Clone, Default)]
pub struct LocalState {
    pub steam_root: PathBuf,
    pub libraries: Vec<PathBuf>,
    pub games: Vec<InstalledGame>,
    /// Proton, the runtimes and the redistributables, see [`is_tool`].
    pub tools: Vec<InstalledGame>,
    pub accounts: Vec<LocalAccount>,
    /// Per-app `LaunchOptions` read from Steam's `localconfig.vdf` (trimmed, non-empty).
    pub steam_launch_options: HashMap<AppId, String>,
}

impl LocalState {
    /// The game or the tool with this id, if it is installed.
    pub fn installed(&self, id: AppId) -> Option<&InstalledGame> {
        self.games.iter().chain(&self.tools).find(|g| g.app_id == id)
    }
}

/// Find the Steam install folder for this machine.
pub fn find_steam_root() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("STEAM_ROOT") {
        return Some(PathBuf::from(p));
    }
    let mut candidates: Vec<PathBuf> = Vec::new();

    #[cfg(windows)]
    {
        if let Some(p) = windows_registry_path() {
            candidates.push(p);
        }
        candidates.push(r"C:\Program Files (x86)\Steam".into());
        candidates.push(r"C:\Program Files\Steam".into());
    }
    #[cfg(not(windows))]
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        candidates.push(home.join(".local/share/Steam"));
        candidates.push(home.join(".steam/steam"));
        candidates.push(home.join("Library/Application Support/Steam"));
        candidates.push(home.join(".var/app/com.valvesoftware.Steam/.local/share/Steam"));
    }

    candidates
        .into_iter()
        .find(|p| p.join("steamapps").is_dir())
}

#[cfg(windows)]
fn windows_registry_path() -> Option<PathBuf> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let out = std::process::Command::new("reg")
        .args(["query", r"HKCU\Software\Valve\Steam", "/v", "SteamPath"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text.lines().find(|l| l.contains("SteamPath"))?;
    let value = line.split("REG_SZ").nth(1)?.trim();
    Some(PathBuf::from(value.replace('/', "\\")))
}

fn read_vdf(path: &Path) -> Result<vdf::Obj> {
    let text = fs::read_to_string(path).map_err(|e| Error::Io(path.into(), e))?;
    vdf::parse(&text).map_err(|e| Error::Parse(path.into(), e))
}

/// Load the full local state. Missing optional files are skipped, not errors.
pub fn load(steam_root: Option<PathBuf>) -> Result<LocalState> {
    // No Steam installed: games go to a Steam-shaped folder of our own.
    let root = match steam_root.filter(|p| !p.as_os_str().is_empty()).or_else(find_steam_root) {
        Some(r) => r,
        None => own_root().ok_or(Error::NotFound)?,
    };
    let mut libraries = library_folders(&root)?;
    for lib in extra_libraries() {
        if !libraries.iter().any(|l| same_path(l, &lib)) {
            libraries.push(lib);
        }
    }
    let accounts = accounts(&root).unwrap_or_else(|e| {
        tracing::warn!("could not read accounts: {e}");
        Vec::new()
    });

    let usage = accounts
        .iter()
        .find(|a| a.most_recent)
        .or(accounts.first())
        .map(|a| playtime(&root, model::account_id(a.steam_id)))
        .unwrap_or_default();

    let (mut tools, mut games): (Vec<_>, Vec<_>) = libraries.iter().flat_map(|lib| scan_apps(lib)).partition(|g| is_tool(g.app_id, &g.name));
    for g in games.iter_mut().chain(&mut tools) {
        if let Some(u) = usage.get(&g.app_id) {
            g.playtime_minutes = u.playtime_minutes;
            g.last_played = u.last_played.or(g.last_played);
        }
    }
    let steam_launch_options: HashMap<AppId, String> = usage
        .iter()
        .filter_map(|(&id, u)| Some((id, u.launch_options.clone()?)))
        .collect();
    games.sort_by_key(|g| g.name.to_lowercase());
    games.dedup_by_key(|g| g.app_id);

    Ok(LocalState { steam_root: root, libraries, games, tools, accounts, steam_launch_options })
}

fn dirs() -> Option<directories::ProjectDirs> {
    // The names the app's other settings folders use.
    directories::ProjectDirs::from("dev", "SteamInRust", "SteamInRust")
}

/// Where games and Steam's caches go when no Steam is installed (a folder
/// shaped like a Steam install), created on first use.
pub fn own_root() -> Option<PathBuf> {
    let root = dirs()?.data_local_dir().join("Steam");
    fs::create_dir_all(root.join("steamapps")).ok()?;
    Some(root)
}

fn libraries_file() -> Option<PathBuf> {
    Some(dirs()?.config_dir().join("libraries.txt"))
}

/// Library folders added in Aurora (one per line), on top of the ones
/// Steam lists. They work with or without a Steam install.
pub fn extra_libraries() -> Vec<PathBuf> {
    let Some(text) = libraries_file().and_then(|f| fs::read_to_string(f).ok()) else { return Vec::new() };
    text.lines().map(str::trim).filter(|l| !l.is_empty()).map(PathBuf::from).filter(|p| p.is_dir()).collect()
}

/// The library folder for a folder the player picked: the picked folder
/// itself, or, when they picked something inside a library (its
/// `steamapps`, `steamapps/common` or a game's folder), that library.
pub fn library_root_of(picked: &Path) -> PathBuf {
    picked
        .ancestors()
        .find(|a| is_steamapps(a))
        .and_then(Path::parent)
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(picked)
        .to_path_buf()
}

/// `SteamApps` counts only on a drive where that is the same folder: elsewhere
/// it is a folder of the player's own.
fn is_steamapps(dir: &Path) -> bool {
    let Some(name) = dir.file_name() else { return false };
    #[cfg(unix)]
    let same = || {
        use std::os::unix::fs::MetadataExt;
        let id = |dir: &Path| fs::metadata(dir).ok().map(|m| (m.dev(), m.ino()));
        id(dir).is_some_and(|own| id(&dir.with_file_name("steamapps")) == Some(own))
    };
    #[cfg(not(unix))]
    let same = || true;
    name == "steamapps" || name.eq_ignore_ascii_case("steamapps") && same()
}

/// Remember a library folder (and give it a `steamapps` folder). A folder
/// inside a library stands for it, see [`library_root_of`].
pub fn add_library(picked: &Path) -> std::io::Result<()> {
    let path = &library_root_of(picked);
    fs::create_dir_all(path.join("steamapps"))?;
    let file = libraries_file().ok_or_else(|| std::io::Error::other("no settings folder"))?;
    let mut list: Vec<PathBuf> = fs::read_to_string(&file).unwrap_or_default().lines().map(str::trim).filter(|l| !l.is_empty()).map(PathBuf::from).collect();
    if !list.iter().any(|l| same_path(l, path)) {
        list.push(path.to_path_buf());
        if let Some(dir) = file.parent() {
            fs::create_dir_all(dir)?;
        }
        let text: String = list.iter().map(|p| format!("{}\n", p.display())).collect();
        fs::write(file, text)?;
    }
    if let Some(root) = find_steam_root() {
        if let Err(e) = sync_steam_library_folders(&root, std::slice::from_ref(path)) {
            tracing::warn!("couldn't sync {} into Steam's libraryfolders.vdf: {e}", path.display());
        }
    }
    Ok(())
}

/// Derive the Steam library root (`<lib>`) from a game's install directory
/// (`<lib>/steamapps/common/<game>`, or `music` for a soundtrack).
pub fn library_of_install_dir(install_dir: &Path) -> Option<PathBuf> {
    let common = install_dir.parent()?;
    if !["common", MUSIC].iter().any(|name| common.file_name().is_some_and(|f| f.eq_ignore_ascii_case(name))) {
        return None;
    }
    let steamapps = common.parent()?;
    if !steamapps.file_name()?.to_string_lossy().eq_ignore_ascii_case("steamapps") {
        return None;
    }
    let lib = steamapps.parent()?;
    if lib.as_os_str().is_empty() {
        return None;
    }
    Some(lib.to_path_buf())
}

fn read_library_folder_meta(lib: &Path) -> (Option<String>, Option<String>) {
    let Ok(doc) = read_vdf(&lib.join("libraryfolder.vdf")) else {
        return (None, None);
    };
    let Some(lf) = doc.obj("libraryfolder") else {
        return (None, None);
    };
    let contentid = lf.str("contentid").map(str::trim).filter(|s| !s.is_empty() && *s != "0").map(String::from);
    let label = lf.str("label").map(String::from);
    (contentid, label)
}

fn same_library_path(a: &Path, b: &Path) -> bool {
    if same_path(a, b) {
        return true;
    }
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(ca), Ok(cb)) => same_path(&ca, &cb),
        _ => false,
    }
}

/// Ensure `libraries` are registered in Steam's `libraryfolders.vdf`
/// (`steamapps/libraryfolders.vdf` and `config/libraryfolders.vdf`) so
/// Valve's engine (`steamhost` / `steamclient`) finds installed games and
/// their Workshop content (`steamapps/workshop/appworkshop_<appid>.acf`).
///
/// For each valid library (one with an existing `steamapps/` directory):
/// - If an entry already points to that path, it is left unchanged.
/// - Otherwise, if `<lib>/libraryfolder.vdf` has a non-zero `contentid`
///   matching an existing entry whose recorded path is no longer mounted
///   (no `steamapps/` directory), that entry's `"path"` is updated in place
///   so Steam keeps its metadata and avoids duplicate `contentid`s.
/// - Otherwise, a new numbered entry is appended.
///
/// Returns `Ok(true)` if any `libraryfolders.vdf` file was updated.
pub fn sync_steam_library_folders(steam_root: &Path, libraries: &[PathBuf]) -> std::io::Result<bool> {
    let valid_libs: Vec<&Path> = libraries
        .iter()
        .map(PathBuf::as_path)
        .filter(|lib| lib.join("steamapps").is_dir())
        .collect();
    if valid_libs.is_empty() {
        return Ok(false);
    }

    let steamapps_vdf = steam_root.join("steamapps").join("libraryfolders.vdf");
    let config_vdf = steam_root.join("config").join("libraryfolders.vdf");

    let mut doc = read_vdf(&steamapps_vdf)
        .or_else(|_| read_vdf(&config_vdf))
        .unwrap_or_else(|_| {
            let root_entry = vdf::Obj::default()
                .with("path", steam_root.to_string_lossy().into_owned())
                .with("label", "")
                .with("contentid", "0")
                .with("totalsize", "0")
                .with_obj("apps", vdf::Obj::default());
            let lf = vdf::Obj::default().with_obj("0", root_entry);
            vdf::Obj::default().with_obj("libraryfolders", lf)
        });

    let lf_idx = match doc.0.iter().position(|(k, _)| k.eq_ignore_ascii_case("libraryfolders")) {
        Some(i) => i,
        None => {
            doc.0.push(("libraryfolders".into(), vdf::Value::Obj(vdf::Obj::default())));
            doc.0.len() - 1
        }
    };
    let vdf::Value::Obj(ref mut lf) = doc.0[lf_idx].1 else {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "libraryfolders is not a VDF object"));
    };

    let mut changed = false;

    for lib in valid_libs {
        let already_present = lf.0.iter().any(|(_, v)| {
            let existing = v.as_str().or_else(|| v.get("path").and_then(|p| p.as_str()));
            existing.is_some_and(|p| same_library_path(Path::new(p), lib))
        });
        if already_present {
            continue;
        }

        let (contentid, label) = read_library_folder_meta(lib);
        let lib_str = lib.to_string_lossy().into_owned();

        // If the same library (by contentid) is recorded under an unmounted/stale path,
        // update its "path" in place instead of creating a duplicate contentid entry.
        let mut updated_in_place = false;
        if let Some(ref cid) = contentid {
            for (_, v) in &mut lf.0 {
                let vdf::Value::Obj(entry) = v else { continue };
                let entry_cid = entry.str("contentid").map(str::trim);
                if entry_cid != Some(cid.as_str()) {
                    continue;
                }
                let old_mounted = entry
                    .str("path")
                    .is_some_and(|p| Path::new(p).join("steamapps").is_dir());
                if old_mounted {
                    continue;
                }
                if let Some((_, val)) = entry.0.iter_mut().find(|(k, _)| k.eq_ignore_ascii_case("path")) {
                    *val = vdf::Value::Str(lib_str.clone());
                } else {
                    entry.0.insert(0, ("path".into(), vdf::Value::Str(lib_str.clone())));
                }
                updated_in_place = true;
                changed = true;
                break;
            }
        }
        if updated_in_place {
            continue;
        }

        let next_key = lf
            .0
            .iter()
            .filter_map(|(k, _)| k.parse::<usize>().ok())
            .max()
            .map_or(0, |m| m + 1)
            .to_string();

        let entry = vdf::Obj::default()
            .with("path", lib_str)
            .with("label", label.unwrap_or_default())
            .with("contentid", contentid.unwrap_or_else(|| "0".into()))
            .with("totalsize", "0")
            .with_obj("apps", vdf::Obj::default());
        lf.0.push((next_key, vdf::Value::Obj(entry)));
        changed = true;
    }

    if !changed {
        return Ok(false);
    }

    let serialized = vdf::write(&doc);
    vdf::parse(&serialized).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, format!("generated invalid libraryfolders.vdf: {e}")))?;

    let mut targets = Vec::with_capacity(2);
    if steam_root.join("steamapps").is_dir() {
        targets.push(steamapps_vdf);
    }
    if steam_root.join("config").is_dir() {
        targets.push(config_vdf);
    }

    let mut wrote_any = false;
    for target in targets {
        if fs::symlink_metadata(&target).is_ok_and(|m| m.file_type().is_symlink()) {
            continue;
        }
        steam_settings::write_vdf_atomic(&target, serialized.as_bytes())?;
        wrote_any = true;
    }
    Ok(wrote_any)
}

/// All library folders listed in `steamapps/libraryfolders.vdf`.
pub fn library_folders(root: &Path) -> Result<Vec<PathBuf>> {
    let path = root.join("steamapps").join("libraryfolders.vdf");
    let mut libs = vec![root.to_path_buf()];
    if let Ok(doc) = read_vdf(&path) {
        if let Some(lf) = doc.obj("libraryfolders") {
            for (_, v) in lf.iter() {
                // Old format: "1" "D:\\Games". New format: "1" { "path" "..." }
                let p = v.as_str().or_else(|| v.get("path").and_then(|p| p.as_str()));
                if let Some(p) = p {
                    libs.push(PathBuf::from(p));
                }
            }
        }
    }
    libs.sort();
    libs.dedup_by(|a, b| same_path(a, b));
    libs.retain(|p| p.join("steamapps").is_dir());
    Ok(libs)
}

fn same_path(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| p.to_string_lossy().to_lowercase().replace('/', "\\");
    norm(a).trim_end_matches('\\') == norm(b).trim_end_matches('\\')
}

/// The games installed in one library.
pub fn scan_library(lib: &Path) -> Vec<InstalledGame> {
    scan_apps(lib).into_iter().filter(|g| !is_tool(g.app_id, &g.name)).collect()
}

/// The tools and runtimes installed in these libraries ([`is_tool`]).
pub fn installed_tools(libraries: &[PathBuf]) -> Vec<InstalledGame> {
    libraries.iter().flat_map(|lib| scan_apps(lib)).filter(|g| is_tool(g.app_id, &g.name)).collect()
}

/// What the record of this app in a library says.
pub fn installed_in(lib: &Path, app_id: AppId) -> Option<InstalledGame> {
    parse_manifest(&lib.join("steamapps").join(format!("appmanifest_{app_id}.acf")), lib).ok()?
}

/// Every `appmanifest_*.acf` in one library.
fn records(lib: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(lib.join("steamapps")) else { return Vec::new() };
    entries
        .flatten()
        .filter(|e| {
            let name = e.file_name();
            let name = name.to_string_lossy();
            name.starts_with("appmanifest_") && name.ends_with(".acf")
        })
        .map(|e| e.path())
        .collect()
}

/// Read every record in one library.
fn scan_apps(lib: &Path) -> Vec<InstalledGame> {
    records(lib)
        .into_iter()
        .filter_map(|path| match parse_manifest(&path, lib) {
            Ok(g) => g,
            Err(err) => {
                tracing::warn!("{err}");
                None
            }
        })
        .collect()
}

/// "Steamworks Common Redistributables": Visual C++, DirectX, .NET.
pub const REDISTRIBUTABLES: AppId = 228980;

/// The folder of `steamapps` that Steam keeps soundtracks in, beside `common` with the games.
pub const MUSIC: &str = "music";

/// Whether an app is a soundtrack, for those the client knows. The records on
/// the disk do not say it.
static SOUNDTRACKS: RwLock<BTreeMap<AppId, bool>> = RwLock::new(BTreeMap::new());

/// Say of these apps whether they are soundtracks.
pub fn know_apps(apps: impl IntoIterator<Item = (AppId, bool)>) {
    SOUNDTRACKS.write().unwrap_or_else(|e| e.into_inner()).extend(apps);
}

/// `None` as long as nobody has said it.
pub fn is_soundtrack(app_id: AppId) -> Option<bool> {
    SOUNDTRACKS.read().unwrap_or_else(|e| e.into_inner()).get(&app_id).copied()
}

/// The folder of a library that has, or gets, the folder `name` of an app.
/// Earlier versions of Aurora put soundtracks with the games. One stays there,
/// unless it shares the name with a game: Vampire's Fall 2 and its soundtrack do.
pub fn content_dir(library: &Path, app_id: AppId, name: &str, soundtrack: Option<bool>) -> PathBuf {
    let steamapps = library.join("steamapps");
    let (games, music) = (steamapps.join("common"), steamapps.join(MUSIC));
    let there = |folder: &Path| folder.join(name).is_dir();
    let with_games = match soundtrack {
        Some(false) => true,
        Some(true) => there(&games) && !there(&music) && recorded_as(library, name) == [app_id],
        None => there(&games) || !there(&music),
    };
    if with_games { games } else { music }
}

/// The apps of a library whose records name this folder.
fn recorded_as(library: &Path, name: &str) -> Vec<AppId> {
    let read = |path: PathBuf| {
        let doc = read_vdf(&path).ok()?;
        let app = doc.obj("AppState")?;
        app.str("installdir")?.eq_ignore_ascii_case(name).then(|| app.u64("appid"))?.map(|id| id as AppId)
    };
    records(library).into_iter().filter_map(read).collect()
}

/// Which of the two folders `install_dir` is in, by its name.
pub fn content_folder(install_dir: &Path) -> &'static str {
    if install_dir.parent().and_then(Path::file_name).is_some_and(|name| name == MUSIC) { MUSIC } else { "common" }
}

/// Tools and runtimes that show up as "apps" but aren't games.
pub fn is_tool(app_id: AppId, name: &str) -> bool {
    const TOOLS: &[AppId] = &[REDISTRIBUTABLES, 1070560, 1391110, 1628350, 1493710, 1826330, 2180100, compat::LEGACY_RUNTIME];
    TOOLS.contains(&app_id)
        || name.starts_with("Proton ")
        || name.starts_with("Steam Linux Runtime")
        || name == "Steamworks Common Redistributables"
}

fn is_windows_reserved(seg: &str) -> bool {
    let stem = seg.split('.').next().unwrap_or("");
    let upper = stem.to_ascii_uppercase();
    if matches!(
        upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "CONIN$"
            | "CONOUT$"
            | "COM0"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT0"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    ) {
        return true;
    }
    if stem.len() > 3
        && stem.is_char_boundary(3)
        && (stem[..3].eq_ignore_ascii_case("COM") || stem[..3].eq_ignore_ascii_case("LPT"))
        && matches!(&stem[3..], "\u{00b9}" | "\u{00b2}" | "\u{00b3}")
    {
        return true;
    }
    false
}

/// True when `name` is a single safe directory entry name (never empty, `.`,
/// `..`, a path containing `/` or `\`, or control characters).
pub fn is_valid_folder_name(name: &str) -> bool {
    if name.is_empty() || name == "." || name == ".." {
        return false;
    }
    if name.contains(['/', '\\', '\0']) || name.chars().any(|c| (c as u32) < 0x20) {
        return false;
    }
    // Names only Windows can't hold (a trailing dot or space, a drive or
    // stream colon, CON/NUL/COM1...): fine as Mac and Linux folder names.
    if cfg!(windows) && (name.ends_with([' ', '.']) || name.contains(':') || is_windows_reserved(name)) {
        return false;
    }
    let mut comps = Path::new(name).components();
    matches!((comps.next(), comps.next()), (Some(Component::Normal(s)), None) if !s.is_empty())
}

/// True when `meta` describes a symlink or Windows reparse point / junction.
pub fn is_symlink_or_reparse(meta: &fs::Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return true;
        }
    }
    false
}

/// Remove only the symlink or NTFS junction at `path` without recursing into
/// its target directory.
pub fn unlink_symlink_or_junction(path: &Path, meta: &fs::Metadata) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
        if meta.file_attributes() & FILE_ATTRIBUTE_DIRECTORY != 0 {
            return fs::remove_dir(path);
        }
    }
    let _ = meta;
    fs::remove_file(path)
}

pub(crate) fn has_only_normal_components(path: &Path) -> bool {
    let raw = path.as_os_str().to_string_lossy();
    if raw.is_empty() || raw.split(['/', '\\']).any(|seg| seg == "." || seg == "..") {
        return false;
    }
    path.components().all(|c| matches!(c, Component::Prefix(_) | Component::RootDir | Component::Normal(_)))
}

/// Verify lexically that `dir` is a direct single-folder child of `common`
/// with no `.` / `..` / non-`Normal` path segments.
pub fn validate_common_child(common: &Path, dir: &Path) -> std::result::Result<(), String> {
    if !has_only_normal_components(common) || !has_only_normal_components(dir) {
        return Err(format!("refusing to delete {}: unsafe path components", dir.display()));
    }
    let Some(fname) = dir.file_name().and_then(|n| n.to_str()) else {
        return Err(format!("refusing to delete {}: missing valid folder name", dir.display()));
    };
    if !is_valid_folder_name(fname) {
        return Err(format!("refusing to delete {}: unsafe folder name {fname:?}", dir.display()));
    }
    if dir == common || dir.parent() != Some(common) {
        return Err(format!("refusing to delete {}: not a game folder in {}", dir.display(), common.display()));
    }
    let Ok(rel) = dir.strip_prefix(common) else {
        return Err(format!("refusing to delete {}: not inside {}", dir.display(), common.display()));
    };
    let mut comps = rel.components();
    if !matches!((comps.next(), comps.next()), (Some(Component::Normal(s)), None) if s == fname) {
        return Err(format!("refusing to delete {}: not a direct child of {}", dir.display(), common.display()));
    }
    Ok(())
}

fn parse_manifest(path: &Path, lib: &Path) -> Result<Option<InstalledGame>> {
    let doc = read_vdf(path)?;
    let Some(app) = doc.obj("AppState") else { return Ok(None) };
    let Some(app_id) = app.u64("appid").map(|v| v as AppId) else { return Ok(None) };
    let name = app.str("name").unwrap_or("Unknown").to_string();
    let Some(raw_install_dir) = app.str("installdir").filter(|s| is_valid_folder_name(s)) else {
        tracing::warn!("ignoring {}: unsafe installdir {:?}", path.display(), app.str("installdir"));
        return Ok(None);
    };
    let install_dir = content_dir(lib, app_id, raw_install_dir, is_soundtrack(app_id)).join(raw_install_dir);
    Ok(Some(InstalledGame {
        app_id,
        name,
        install_dir,
        library: lib.to_path_buf(),
        size_on_disk: app.u64("SizeOnDisk").unwrap_or(0),
        last_updated: app.u64("LastUpdated").filter(|&t| t > 0),
        last_update_bytes: app.u64("BytesDownloaded").filter(|&b| b > 0),
        last_played: app.u64("LastPlayed").filter(|&t| t > 0),
        playtime_minutes: None,
        state: InstallState::from_flags(app.u64("StateFlags").unwrap_or(0)),
    }))
}

/// Accounts from `config/loginusers.vdf`, most recent first.
pub fn accounts(root: &Path) -> Result<Vec<LocalAccount>> {
    let doc = read_vdf(&root.join("config").join("loginusers.vdf"))?;
    let mut out: Vec<LocalAccount> = doc
        .obj("users")
        .map(|users| {
            users
                .iter()
                .filter_map(|(id, v)| {
                    let o = v.as_obj()?;
                    Some(LocalAccount {
                        steam_id: id.parse().ok()?,
                        account_name: o.str("AccountName").unwrap_or_default().into(),
                        persona_name: o.str("PersonaName").unwrap_or_default().into(),
                        most_recent: o.str("MostRecent") == Some("1"),
                        last_login: o.u64("Timestamp"),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    out.sort_by_key(|a| (!a.most_recent, std::cmp::Reverse(a.last_login)));
    Ok(out)
}

#[derive(Debug, Default, Clone)]
pub struct Usage {
    pub playtime_minutes: Option<u64>,
    pub last_played: Option<u64>,
    pub launch_options: Option<String>,
}

/// Per-app playtime and launch options from `userdata/<account>/config/localconfig.vdf`.
pub fn playtime(root: &Path, account_id: u32) -> HashMap<AppId, Usage> {
    let path = root
        .join("userdata")
        .join(account_id.to_string())
        .join("config")
        .join("localconfig.vdf");
    let Ok(doc) = read_vdf(&path) else { return HashMap::new() };
    let Some(apps) = doc.path(&["UserLocalConfigStore", "Software", "Valve", "Steam", "apps"])
    else {
        return HashMap::new();
    };
    apps.iter()
        .filter_map(|(id, v)| {
            let o = v.as_obj()?;
            Some((
                id.parse().ok()?,
                Usage {
                    playtime_minutes: o.u64("Playtime"),
                    last_played: o.u64("LastPlayed").filter(|&t| t > 0),
                    launch_options: o.str("LaunchOptions").map(str::trim).filter(|s| !s.is_empty()).map(String::from),
                },
            ))
        })
        .collect()
}

/// The license agreements that the account accepted in the official client: their
/// names ("377160_eula_0") and versions, from the same file as [`playtime`].
pub fn accepted_agreements(root: &Path, account_id: u32) -> HashMap<String, u32> {
    let path = root.join("userdata").join(account_id.to_string()).join("config").join("localconfig.vdf");
    let Ok(doc) = read_vdf(&path) else { return HashMap::new() };
    let Some(apps) = doc.path(&["UserLocalConfigStore", "Software", "Valve", "Steam", "apps"]) else { return HashMap::new() };
    // Everything else in there with a number as its value does no harm: only
    // the names of agreements are looked up.
    apps.iter()
        .filter_map(|(_, v)| v.as_obj())
        .flat_map(|o| o.iter())
        .filter_map(|(name, v)| Some((name.to_owned(), v.as_str()?.parse().ok()?)))
        .collect()
}

/// Open a folder in the system file browser.
pub fn open_folder(path: &Path) {
    if let Err(e) = open::that_detached(path) {
        tracing::error!("failed to open {}: {e}", path.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_unsafe_installdir_in_appmanifest() {
        let lib = std::env::temp_dir().join(format!("sir-local-manifest-{}", std::process::id()));
        let _ = fs::remove_dir_all(&lib);
        let apps = lib.join("steamapps");
        fs::create_dir_all(apps.join("common")).unwrap();

        // Folders that Linux has and Windows can't have: Proton's `c:`, a game called `Name.`
        let foreign = ["C:evil", "CON", "trailing.", "trailing "];
        assert!(foreign.iter().all(|name| is_valid_folder_name(name) != cfg!(windows)));
        let foreign = foreign.iter().filter(|_| cfg!(windows));
        for (idx, bad) in ["..", ".", "", "../outside", "a/b", r"a\b", "/etc", "a\0b", "a\nb"].iter().chain(foreign).enumerate() {
            assert!(!is_valid_folder_name(bad), "accepted {bad:?}");
            let id = 1000 + idx as u32;
            let state = vdf::Obj::default()
                .with("appid", id.to_string())
                .with("name", format!("Bad {idx}"))
                .with("installdir", *bad)
                .with("StateFlags", "4");
            let doc = vdf::Obj::default().with_obj("AppState", state);
            fs::write(apps.join(format!("appmanifest_{id}.acf")), vdf::write(&doc)).unwrap();
        }
        let good = "\"AppState\"\n{\n\t\"appid\"\t\"2000\"\n\t\"name\"\t\"Good Game\"\n\t\"installdir\"\t\"Good Game\"\n\t\"StateFlags\"\t\"4\"\n}\n";
        fs::write(apps.join("appmanifest_2000.acf"), good).unwrap();

        let tool = good.replace("2000", "4183110").replace("Good Game", "Steam Linux Runtime 4.0");
        fs::write(apps.join("appmanifest_4183110.acf"), tool).unwrap();

        let games = scan_library(&lib);
        assert_eq!(games.len(), 1, "unsafe installdir entries were not rejected: {games:?}");
        let tools = installed_tools(std::slice::from_ref(&lib));
        assert_eq!(tools.iter().map(|t| t.app_id).collect::<Vec<_>>(), [4183110], "a tool isn't a game");
        assert_eq!(games[0].app_id, 2000);
        assert_eq!(games[0].install_dir, apps.join("common").join("Good Game"));
        let _ = fs::remove_dir_all(&lib);
    }

    #[test]
    fn a_soundtrack_is_found_and_removed_where_steam_keeps_it() {
        let lib = std::env::temp_dir().join(format!("sir-local-music-{}", std::process::id()));
        let _ = fs::remove_dir_all(&lib);
        let album = lib.join("steamapps").join(MUSIC).join("Songs");
        fs::create_dir_all(&album).unwrap();
        fs::create_dir_all(lib.join("steamapps").join("common")).unwrap();
        fs::write(album.join("1.mp3"), b"").unwrap();
        fs::write(lib.join("steamapps").join("appmanifest_7.acf"), r#""AppState" { "appid" "7" "name" "Songs" "installdir" "Songs" "StateFlags" "4" }"#).unwrap();
        let game = scan_apps(&lib).pop().unwrap();
        assert_eq!((&game.install_dir, library_of_install_dir(&game.install_dir)), (&album, Some(lib.clone())));

        let other = lib.join("other");
        let there = other.join("steamapps").join(MUSIC).join("Songs");
        fs::create_dir_all(&there).unwrap();
        let moved = || manage::move_game(&game, &other, &Default::default(), &|_| false);
        assert!(moved().is_err() && album.exists(), "that place is taken");
        fs::remove_dir(&there).unwrap();
        assert_eq!(moved().unwrap().new_install_dir, there);
        let game = scan_apps(&other).pop().unwrap();
        assert_eq!(game.install_dir, there);
        manage::uninstall(&game).unwrap();
        assert!(!there.exists() && other.join("steamapps").join(MUSIC).is_dir());
        let _ = fs::remove_dir_all(&lib);
    }

    #[test]
    fn uninstalling_a_soundtrack_keeps_the_game_with_the_same_folder() {
        // As with Vampire's Fall 2 and its soundtrack.
        const GAME: AppId = 4264230;
        const SOUNDTRACK: AppId = 4268190;
        let lib = std::env::temp_dir().join(format!("sir-local-same-folder-{}", std::process::id()));
        let _ = fs::remove_dir_all(&lib);
        let apps = lib.join("steamapps");
        let (game, album) = (apps.join("common").join("Vampire's Fall 2"), apps.join(MUSIC).join("Vampire's Fall 2"));
        fs::create_dir_all(&game).unwrap();
        fs::create_dir_all(&album).unwrap();
        fs::write(game.join("game.exe"), b"x").unwrap();
        fs::write(album.join("1.mp3"), b"x").unwrap();
        for (id, name) in [(GAME, "Vampire's Fall 2"), (SOUNDTRACK, "Vampire's Fall 2 Soundtrack")] {
            fs::write(apps.join(format!("appmanifest_{id}.acf")), format!(r#""AppState" {{ "appid" "{id}" "name" "{name}" "installdir" "Vampire's Fall 2" "StateFlags" "4" }}"#)).unwrap();
        }
        let read = |id| installed_in(&lib, id).unwrap();

        // Nobody has said yet which one is the soundtrack: neither goes, nor moves.
        assert_eq!(manage::uninstall(&read(SOUNDTRACK)), Err(manage::SAME_FOLDER.into()));
        let other = lib.join("other");
        fs::create_dir_all(other.join("steamapps")).unwrap();
        assert_eq!(manage::move_game(&read(GAME), &other, &Default::default(), &|_| false).unwrap_err(), manage::SAME_FOLDER);
        assert!(game.join("game.exe").exists() && album.join("1.mp3").exists());

        know_apps([(GAME, false), (SOUNDTRACK, true)]);
        assert_eq!((read(GAME).install_dir, read(SOUNDTRACK).install_dir), (game.clone(), album.clone()));
        manage::uninstall(&read(SOUNDTRACK)).unwrap();
        assert!(game.join("game.exe").exists() && !album.exists());

        // The album was put into the folder of the game: that one is never its own.
        assert_eq!(content_dir(&lib, SOUNDTRACK, "Vampire's Fall 2", Some(true)), apps.join(MUSIC));
        manage::uninstall(&read(GAME)).unwrap();
        assert!(!game.exists());
        let _ = fs::remove_dir_all(&lib);
    }

    #[test]
    fn reads_launch_options_from_localconfig() {
        let root = std::env::temp_dir().join(format!("sir-local-launchopts-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let cfg = root.join("userdata").join("42").join("config");
        fs::create_dir_all(&cfg).unwrap();
        let vdf_text = concat!(
            "\"UserLocalConfigStore\"\n{\n\t\"Software\"\n\t{\n\t\t\"Valve\"\n\t\t{\n\t\t\t\"Steam\"\n\t\t\t{\n\t\t\t\t\"apps\"\n\t\t\t\t{\n",
            "\t\t\t\t\t\"2552430\"\n\t\t\t\t\t{\n",
            "\t\t\t\t\t\t\"Playtime\"\t\"120\"\n",
            "\t\t\t\t\t\t\"LaunchOptions\"\t\"WINEDLLOVERRIDES=\\\"dinput8=n,b;dbghelp=n,b\\\" %COMMAND%\"\n",
            "\t\t\t\t\t}\n",
            "\t\t\t\t\t\"400\"\n\t\t\t\t\t{\n",
            "\t\t\t\t\t\t\"LaunchOptions\"\t\"   \"\n",
            "\t\t\t\t\t}\n",
            "\t\t\t\t}\n\t\t\t}\n\t\t}\n\t}\n}\n",
        );
        fs::write(cfg.join("localconfig.vdf"), vdf_text).unwrap();

        let map = playtime(&root, 42);
        let kh = map.get(&2552430).expect("KH entry");
        assert_eq!(kh.playtime_minutes, Some(120));
        assert_eq!(kh.launch_options.as_deref(), Some(r#"WINEDLLOVERRIDES="dinput8=n,b;dbghelp=n,b" %COMMAND%"#));
        assert_eq!(map.get(&400).and_then(|u| u.launch_options.as_deref()), None);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn sync_updates_stale_mount_in_place_by_contentid() {
        let base = std::env::temp_dir().join(format!("sir-local-sync-remount-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let root = base.join("Steam");
        let mounted_lib = base.join("sdb1").join("SteamLibrary");
        let stale_lib = base.join("usb-unmounted").join("SteamLibrary");
        fs::create_dir_all(root.join("steamapps")).unwrap();
        fs::create_dir_all(root.join("config")).unwrap();
        fs::create_dir_all(mounted_lib.join("steamapps")).unwrap();

        fs::write(
            mounted_lib.join("libraryfolder.vdf"),
            "\"libraryfolder\"\n{\n\t\"contentid\"\t\t\"493018040229869730\"\n\t\"label\"\t\t\"\"\n}\n",
        )
        .unwrap();

        let vdf_path = |p: &Path| p.to_string_lossy().replace('\\', "\\\\").replace('"', "\\\"");
        let initial = format!(
            "\"libraryfolders\"\n{{\n\t\"0\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t\t\"contentid\"\t\t\"111\"\n\t}}\n\t\"1\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t\t\"label\"\t\t\"\"\n\t\t\"contentid\"\t\t\"493018040229869730\"\n\t\t\"apps\"\n\t\t{{\n\t\t\t\"346010\"\t\t\"6992189761\"\n\t\t}}\n\t}}\n}}\n",
            vdf_path(&root),
            vdf_path(&stale_lib),
        );
        fs::write(root.join("steamapps/libraryfolders.vdf"), &initial).unwrap();
        fs::write(root.join("config/libraryfolders.vdf"), &initial).unwrap();

        let changed = sync_steam_library_folders(&root, std::slice::from_ref(&mounted_lib)).unwrap();
        assert!(changed);

        for rel in ["steamapps/libraryfolders.vdf", "config/libraryfolders.vdf"] {
            let doc = read_vdf(&root.join(rel)).unwrap();
            let lf = doc.obj("libraryfolders").unwrap();
            assert_eq!(lf.0.len(), 2, "should update in place rather than duplicate");
            let entry1 = lf.obj("1").unwrap();
            assert_eq!(entry1.str("path"), Some(mounted_lib.to_string_lossy().as_ref()));
            assert_eq!(entry1.str("contentid"), Some("493018040229869730"));
            assert_eq!(entry1.obj("apps").and_then(|a| a.str("346010")), Some("6992189761"));
        }

        // Running again is a no-op.
        assert!(!sync_steam_library_folders(&root, std::slice::from_ref(&mounted_lib)).unwrap());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn sync_appends_new_library_without_clobbering_existing() {
        let base = std::env::temp_dir().join(format!("sir-local-sync-append-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let root = base.join("Steam");
        let existing_lib = base.join("lib1");
        let new_lib = base.join("lib2");
        fs::create_dir_all(root.join("steamapps")).unwrap();
        fs::create_dir_all(existing_lib.join("steamapps")).unwrap();
        fs::create_dir_all(new_lib.join("steamapps")).unwrap();

        let vdf_path = |p: &Path| p.to_string_lossy().replace('\\', "\\\\").replace('"', "\\\"");
        let initial = format!(
            "\"libraryfolders\"\n{{\n\t\"0\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t\t\"contentid\"\t\t\"111\"\n\t}}\n\t\"1\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t\t\"contentid\"\t\t\"222\"\n\t}}\n}}\n",
            vdf_path(&root),
            vdf_path(&existing_lib),
        );
        fs::write(root.join("steamapps/libraryfolders.vdf"), &initial).unwrap();

        assert!(sync_steam_library_folders(&root, std::slice::from_ref(&new_lib)).unwrap());
        let doc = read_vdf(&root.join("steamapps/libraryfolders.vdf")).unwrap();
        let lf = doc.obj("libraryfolders").unwrap();
        assert_eq!(lf.0.len(), 3);
        assert_eq!(lf.obj("1").and_then(|e| e.str("path")), Some(existing_lib.to_string_lossy().as_ref()));
        assert_eq!(lf.obj("2").and_then(|e| e.str("path")), Some(new_lib.to_string_lossy().as_ref()));
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn a_folder_inside_a_library_means_the_library() {
        let library = Path::new("/mnt/games/SteamLibrary");
        for inside in ["steamapps", "steamapps/common", "steamapps/common/Besiege", ""] {
            assert_eq!(library_root_of(&library.join(inside)), library, "{inside:?}");
        }
        assert_eq!(library_root_of(Path::new("steamapps")), Path::new("steamapps"), "nothing above it is known");
        // A drive of that name: games must not go to the drive around it.
        #[cfg(unix)]
        {
            let top = std::env::temp_dir().join(format!("sir-capitals-{}", std::process::id()));
            let drive = top.join("SteamApps");
            fs::create_dir_all(&drive).unwrap();
            assert_eq!(library_root_of(&drive), drive);
            // What a drive that takes both for the same looks like from here.
            std::os::unix::fs::symlink("SteamApps", top.join("steamapps")).unwrap();
            assert_eq!(library_root_of(&drive.join("common")), top);
            fs::remove_dir_all(&top).unwrap();
        }
    }

    #[test]
    fn extracts_library_from_install_dir() {
        assert_eq!(
            library_of_install_dir(Path::new("/mnt/sdb1/SteamLibrary/steamapps/common/Besiege")),
            Some(PathBuf::from("/mnt/sdb1/SteamLibrary"))
        );
        assert_eq!(library_of_install_dir(Path::new("/tmp/some/other/dir")), None);
    }
}
