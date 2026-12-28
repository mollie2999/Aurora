//! What the player can do with a library folder: give it a name, make it the
//! one new games go to, take it off the list, repair it, and see what fills it.
//!
//! The name and the list are Steam's own (`libraryfolders.vdf`), so both
//! clients agree. Steam must not be running for a change: it writes that file
//! from memory. The default folder is Aurora's own setting.

use crate::{dirs, libraries_file, read_vdf, same_library_path, same_path, scan_apps, steam_settings};
use model::AppId;
use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// The two copies of the list that Steam keeps.
fn lists(root: &Path) -> [PathBuf; 2] {
    ["steamapps", "config"].map(|dir| root.join(dir).join("libraryfolders.vdf"))
}

fn is(entry: &vdf::Value, lib: &Path) -> bool {
    entry.as_str().or_else(|| entry.get("path")?.as_str()).is_some_and(|p| same_library_path(Path::new(p), lib))
}

/// Change the list in both places. `edit` says whether it changed something.
fn edit_lists(root: &Path, edit: impl Fn(&mut vdf::Obj) -> bool) -> io::Result<()> {
    for file in lists(root) {
        let Ok(mut doc) = read_vdf(&file) else { continue };
        let Some((_, vdf::Value::Obj(list))) = doc.0.iter_mut().find(|(k, _)| k.eq_ignore_ascii_case("libraryfolders")) else { continue };
        if !edit(list) {
            continue;
        }
        if fs::symlink_metadata(&file)?.file_type().is_symlink() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, format!("{}: refusing to overwrite symlink", file.display())));
        }
        steam_settings::write_vdf_atomic(&file, vdf::write(&doc).as_bytes())?;
    }
    Ok(())
}

fn set(entry: &mut vdf::Obj, key: &str, value: &str) {
    match entry.0.iter_mut().find(|(k, _)| k.eq_ignore_ascii_case(key)) {
        Some((_, v)) => *v = vdf::Value::Str(value.into()),
        None => entry.0.push((key.into(), vdf::Value::Str(value.into()))),
    }
}

/// The name the player gave a library folder, here or in Steam. Empty: none.
pub fn label(root: &Path, lib: &Path) -> String {
    let listed = lists(root).iter().find_map(|file| {
        let doc = read_vdf(file).ok()?;
        let entry = doc.obj("libraryfolders")?.iter().find(|(_, v)| is(v, lib))?.1.get("label")?.as_str()?.to_owned();
        Some(entry)
    });
    listed.or_else(|| crate::read_library_folder_meta(lib).1).unwrap_or_default().trim().to_owned()
}

/// Give a library folder a name, or none.
pub fn set_label(root: &Path, lib: &Path, name: &str) -> io::Result<()> {
    crate::sync_steam_library_folders(root, &[lib.to_path_buf()])?;
    edit_lists(root, |list| {
        let mut changed = false;
        for (_, entry) in list.0.iter_mut().filter(|(_, v)| is(v, lib)) {
            if let vdf::Value::Obj(entry) = entry {
                set(entry, "label", name.trim());
                changed = true;
            }
        }
        changed
    })?;
    // The copy that goes along with the drive.
    let own = lib.join("libraryfolder.vdf");
    if let Ok(mut doc) = read_vdf(&own)
        && let Some((_, vdf::Value::Obj(entry))) = doc.0.iter_mut().find(|(k, _)| k.eq_ignore_ascii_case("libraryfolder"))
        && !fs::symlink_metadata(&own)?.file_type().is_symlink()
    {
        set(entry, "label", name.trim());
        steam_settings::write_vdf_atomic(&own, vdf::write(&doc).as_bytes())?;
    }
    Ok(())
}

fn default_file() -> Option<PathBuf> {
    Some(dirs()?.config_dir().join("default-library.txt"))
}

/// The folder new games go to, if the player chose one and it is there.
pub fn default_library() -> Option<PathBuf> {
    let path = PathBuf::from(fs::read_to_string(default_file()?).ok()?.trim());
    path.join("steamapps").is_dir().then_some(path)
}

pub fn set_default_library(lib: &Path) -> io::Result<()> {
    let file = default_file().ok_or_else(|| io::Error::other("no settings folder"))?;
    fs::create_dir_all(file.parent().expect("a file in a folder"))?;
    fs::write(file, lib.to_string_lossy().as_bytes())
}

/// Take a library folder off the list, in Steam's too. Nothing in the folder
/// is touched: adding it again brings its games back. The folder of Steam
/// itself has to stay.
pub fn remove_library(root: &Path, lib: &Path) -> io::Result<()> {
    if same_library_path(root, lib) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "the folder of Steam itself"));
    }
    edit_lists(root, |list| forget(list, lib))?;
    if let Some(file) = libraries_file()
        && let Ok(text) = fs::read_to_string(&file)
    {
        let kept: String = text.lines().filter(|l| !same_path(Path::new(l.trim()), lib)).map(|l| format!("{l}\n")).collect();
        fs::write(file, kept)?;
    }
    if default_library().is_some_and(|d| same_library_path(&d, lib))
        && let Some(file) = default_file()
    {
        fs::remove_file(file)?;
    }
    Ok(())
}

/// Without `lib`, and numbered from 0 without a gap as Steam has it.
fn forget(list: &mut vdf::Obj, lib: &Path) -> bool {
    let before = list.0.len();
    list.0.retain(|(_, v)| !is(v, lib));
    for (i, (key, _)) in list.0.iter_mut().filter(|(k, _)| k.parse::<usize>().is_ok()).enumerate() {
        *key = i.to_string();
    }
    list.0.len() != before
}

/// Make a library folder work again: the folders it needs exist, every folder
/// in it can be opened and written to, every file can be read, and so can the
/// records of the games be changed. Returns how much had to be repaired.
///
/// A file that is only protected from writing stays so: updates replace files,
/// and somebody may have protected it on purpose.
pub fn repair_library(lib: &Path) -> Result<usize, String> {
    let said = |path: &Path, e: io::Error| format!("{}: {e}", path.display());
    let apps = lib.join("steamapps");
    let mut repaired = 0;
    for dir in [&apps, &apps.join("common")] {
        if !dir.is_dir() {
            fs::create_dir_all(dir).map_err(|e| said(dir, e))?;
            repaired += 1;
        }
    }
    let mut folders = vec![apps.clone()];
    while let Some(dir) = folders.pop() {
        repaired += usize::from(allow(&dir, 0o700).map_err(|e| said(&dir, e))?);
        for entry in fs::read_dir(&dir).map_err(|e| said(&dir, e))? {
            let entry = entry.map_err(|e| said(&dir, e))?;
            let (path, meta) = (entry.path(), entry.metadata().map_err(|e| said(&entry.path(), e))?);
            if crate::is_symlink_or_reparse(&meta) {
                continue;
            }
            if meta.is_dir() {
                folders.push(path);
            } else if meta.is_file() {
                let record = dir == apps && path.extension().is_some_and(|e| e == "acf" || e == "vdf");
                repaired += usize::from(allow(&path, if record { 0o600 } else { 0o400 }).map_err(|e| said(&path, e))?);
            }
        }
    }
    Ok(repaired)
}

/// Give the owner of `path` these rights if they are missing.
#[cfg(unix)]
fn allow(path: &Path, rights: u32) -> io::Result<bool> {
    use std::os::unix::fs::PermissionsExt;
    let mode = fs::metadata(path)?.permissions().mode();
    let missing = mode & rights != rights;
    if missing {
        fs::set_permissions(path, fs::Permissions::from_mode(mode | rights))?;
    }
    Ok(missing)
}

/// Windows has one switch for this: "read-only". On a folder it means nothing.
#[cfg(not(unix))]
fn allow(path: &Path, rights: u32) -> io::Result<bool> {
    let mut permissions = fs::metadata(path)?.permissions();
    let missing = rights == 0o600 && permissions.readonly();
    if missing {
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        fs::set_permissions(path, permissions)?;
    }
    Ok(missing)
}

/// Bytes on the disk by what they are, as Steam's storage page has them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Parts {
    /// Games and tools without their DLC.
    pub games: u64,
    pub dlc: u64,
    pub workshop: u64,
    /// What Steam has downloaded of updates that aren't installed yet.
    /// shortcut: Aurora's own unfinished files lie in the folder of the game
    /// and are not in here; count them when they get a folder of their own.
    pub updates: u64,
    pub shaders: u64,
}

impl Parts {
    pub fn total(&self) -> u64 {
        self.games + self.dlc + self.workshop + self.updates + self.shaders
    }

    fn add(&mut self, o: &Parts) {
        self.games += o.games;
        self.dlc += o.dlc;
        self.workshop += o.workshop;
        self.updates += o.updates;
        self.shaders += o.shaders;
    }
}

/// What fills a library folder, in all and for each app. It goes through
/// folders with many files: not for the thread that draws.
pub fn usage(lib: &Path) -> (Parts, HashMap<AppId, Parts>) {
    let apps = lib.join("steamapps");
    let mut each: HashMap<AppId, Parts> = HashMap::new();
    for game in scan_apps(lib) {
        let depots = crate::manage::installed_depots(&game);
        let dlc: u64 = depots.iter().filter(|d| d.dlc_app.is_some()).map(|d| d.size).sum();
        let parts = each.entry(game.app_id).or_default();
        parts.dlc = dlc.min(game.size_on_disk);
        parts.games = game.size_on_disk - parts.dlc;
    }
    let mut of = |folder: &str, part: fn(&mut Parts) -> &mut u64| {
        for entry in fs::read_dir(apps.join(folder)).into_iter().flatten().flatten() {
            let id = entry.file_name().to_string_lossy().parse().unwrap_or(0);
            *part(each.entry(id).or_default()) += size_of(&entry.path());
        }
    };
    of("workshop/content", |p| &mut p.workshop);
    of("workshop/downloads", |p| &mut p.updates);
    of("downloading", |p| &mut p.updates);
    of("temp", |p| &mut p.updates);
    of("shadercache", |p| &mut p.shaders);
    let mut all = Parts::default();
    each.values().for_each(|p| all.add(p));
    // Files that belong to no app only count in all.
    each.remove(&0);
    (all, each)
}

/// Size of a file, or of all files in a folder. Links are not followed.
fn size_of(path: &Path) -> u64 {
    let mut total = 0;
    let mut stack = vec![path.to_path_buf()];
    while let Some(path) = stack.pop() {
        let Ok(meta) = fs::symlink_metadata(&path) else { continue };
        if crate::is_symlink_or_reparse(&meta) {
            continue;
        }
        if meta.is_dir() {
            stack.extend(fs::read_dir(&path).into_iter().flatten().flatten().map(|e| e.path()));
        } else {
            total += meta.len();
        }
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Folder(PathBuf);

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// A Steam folder and two more libraries, all in Steam's list.
    fn steam(name: &str) -> (Folder, PathBuf, [PathBuf; 2]) {
        let top = std::env::temp_dir().join(format!("sir-libraries-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&top);
        let (root, libs) = (top.join("Steam"), ["one", "two"].map(|l| top.join(l)));
        for dir in [root.join("steamapps"), root.join("config"), libs[0].join("steamapps"), libs[1].join("steamapps")] {
            fs::create_dir_all(dir).unwrap();
        }
        crate::sync_steam_library_folders(&root, &libs).unwrap();
        (Folder(top), root, libs)
    }

    #[test]
    fn a_library_has_the_name_that_was_given_in_either_client() {
        let (_top, root, libs) = steam("name");
        assert_eq!(label(&root, &libs[0]), "");
        fs::write(libs[0].join("libraryfolder.vdf"), "\"libraryfolder\"\n{\n\t\"contentid\"\t\"7\"\n\t\"label\"\t\"\"\n}\n").unwrap();
        set_label(&root, &libs[0], " Fast drive ").unwrap();
        assert_eq!([&root, &libs[0], &libs[1]].map(|l| label(&root, l)), ["", "Fast drive", ""]);
        for file in lists(&root) {
            assert!(fs::read_to_string(file).unwrap().contains("Fast drive"));
        }
        let own = fs::read_to_string(libs[0].join("libraryfolder.vdf")).unwrap();
        assert!(own.contains("Fast drive") && own.contains("\"7\""));
        // Steam doesn't list it: the name on the drive counts.
        remove_library(&root, &libs[0]).unwrap();
        assert_eq!(label(&root, &libs[0]), "Fast drive");
    }

    #[test]
    fn a_library_leaves_the_list_and_keeps_its_files() {
        let (_top, root, libs) = steam("remove");
        fs::write(libs[0].join("steamapps/appmanifest_7.acf"), "").unwrap();
        remove_library(&root, &libs[0]).unwrap();
        let mut left = vec![root.clone(), libs[1].clone()];
        left.sort();
        assert_eq!(crate::library_folders(&root).unwrap(), left);
        assert!(libs[0].join("steamapps/appmanifest_7.acf").exists());
        for file in lists(&root) {
            let doc = read_vdf(&file).unwrap();
            let keys: Vec<_> = doc.obj("libraryfolders").unwrap().iter().map(|(k, _)| k.to_owned()).collect();
            assert_eq!(keys, ["0", "1"]);
        }
        assert!(remove_library(&root, &root).is_err(), "the folder of Steam");
    }

    #[cfg(unix)]
    #[test]
    fn a_repair_gives_back_what_the_owner_may_do() {
        use std::os::unix::fs::PermissionsExt;
        let (_top, _, libs) = steam("repair");
        let apps = libs[0].join("steamapps");
        assert_eq!(repair_library(&libs[0]), Ok(1), "the folder of the games was missing");
        let game = apps.join("common/Game");
        fs::create_dir_all(&game).unwrap();
        let mode = |path: &Path, mode| fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
        let of = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        for (name, was) in [("common/Game/protected.ini", 0o444), ("common/Game/closed.bin", 0o200), ("appmanifest_7.acf", 0o444)] {
            fs::write(apps.join(name), "x").unwrap();
            mode(&apps.join(name), was);
        }
        mode(&game, 0o500);
        assert_eq!(repair_library(&libs[0]), Ok(3));
        assert_eq!([of(&game), of(&game.join("protected.ini")), of(&game.join("closed.bin")), of(&apps.join("appmanifest_7.acf"))], [0o700, 0o444, 0o600, 0o644]);
        assert_eq!(repair_library(&libs[0]), Ok(0));
    }

    #[test]
    fn the_space_is_told_apart_by_what_it_is_for() {
        let (_top, _, libs) = steam("usage");
        let apps = libs[0].join("steamapps");
        fs::write(apps.join("appmanifest_7.acf"), r#""AppState" { "appid" "7" "name" "Game" "installdir" "Game" "StateFlags" "4" "SizeOnDisk" "100"
            "InstalledDepots" { "8" { "manifest" "1" "size" "70" } "9" { "manifest" "2" "size" "30" "dlcappid" "9" } } }"#).unwrap();
        for (name, size) in [("workshop/content/7/55/mod.pak", 5), ("downloading/7/a", 3), ("shadercache/7/fozpipelinesv6/b", 2), ("shadercache/8/c", 4), ("temp/scratch/d", 1)] {
            let file = apps.join(name);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, vec![0; size]).unwrap();
        }
        let (all, each) = usage(&libs[0]);
        assert_eq!(all, Parts { games: 70, dlc: 30, workshop: 5, updates: 4, shaders: 6 });
        assert_eq!((all.total(), each.len()), (115, 2));
        assert_eq!(each[&7], Parts { games: 70, dlc: 30, workshop: 5, updates: 3, shaders: 2 });
    }
}
