//! Steam Cloud: keeps a game's saves the same on every PC, like Steam does.
//!
//! Two kinds of games:
//! - games that save through Steam's API keep files in
//!   `<Steam>/userdata/<account>/<app>/remote/`;
//! - Auto-Cloud games save into their own folders, which their app info
//!   lists (e.g. `%WinMyDocuments%My Games/Foo/*.sav`).
//!
//! Before a game starts, newer cloud files are downloaded; after it closes,
//! changed files are uploaded. A small record of the last sync tells
//! "changed here", "changed in the cloud" and "changed in both" (a conflict
//! the player decides) apart. Local files are backed up before replacing.

use model::{AppId, CloudConfig, CloudConflict, CloudReport};
use net::Connection;
use proto::*;
use sha1::{Digest, Sha1};
use std::collections::{BTreeMap, HashMap};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// What to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Look only: report what would change.
    Check,
    /// Before playing: bring down newer cloud files.
    Download,
    /// After playing: send up changed files.
    Upload,
    /// Both directions.
    Sync,
}

/// Whose saves the player keeps after a conflict. The answer goes for every
/// file that both sides have and that differs, or the saves of two computers
/// would mix. A file that only one side has comes to the other as always.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keep {
    /// Those of this PC, over the ones that the question showed: the
    /// [`CloudReport::change`] of its report.
    Here(u64),
    /// Those of the cloud, whichever it has by now.
    Cloud,
}

/// Everything a sync needs to know about the game on this PC.
#[derive(Debug, Clone)]
pub struct Target {
    pub app_id: AppId,
    pub steam_id: u64,
    pub install_dir: PathBuf,
    pub steam_root: Option<PathBuf>,
    pub config: Option<CloudConfig>,
    pub cell_id: u32,
    /// Linux, a game run with Proton: its Windows user folder inside the
    /// Proton prefix (`…/pfx/drive_c/users/steamuser`), where its Windows
    /// save locations really are.
    pub prefix_user: Option<PathBuf>,
}

impl Target {
    fn account(&self) -> u32 {
        (self.steam_id & 0xFFFF_FFFF) as u32
    }

    /// Where API-saved files live.
    fn remote_dir(&self) -> PathBuf {
        let root = self.steam_root.clone().unwrap_or_else(|| crate::store::config_dir().join("steam"));
        root.join("userdata").join(self.account().to_string()).join(self.app_id.to_string()).join("remote")
    }

    /// Folder for a Steam root name like "WinMyDocuments" or "%GameInstall%".
    fn root_dir(&self, root: &str) -> Option<PathBuf> {
        let key = root.trim_matches('%').to_lowercase();
        // A Proton game: Windows folders are inside its prefix.
        if let Some(u) = &self.prefix_user {
            let sub = match key.as_str() {
                "winmydocuments" => Some("Documents"),
                "winappdatalocal" => Some("AppData/Local"),
                "winappdataroaming" => Some("AppData/Roaming"),
                "winappdatalocallow" => Some("AppData/LocalLow"),
                "winsavedgames" => Some("Saved Games"),
                "winpictures" => Some("Pictures"),
                "winvideos" => Some("Videos"),
                "winmusic" => Some("Music"),
                _ => None,
            };
            if let Some(sub) = sub {
                return Some(u.join(sub));
            }
            if key.starts_with("linux") || key.starts_with("mac") {
                return None;
            }
        }
        let user = directories::UserDirs::new();
        let base = directories::BaseDirs::new();
        let home = base.as_ref().map(|b| b.home_dir().to_path_buf());
        Some(match key.as_str() {
            "gameinstall" => self.install_dir.clone(),
            "steamclouddocuments" => self.remote_dir(),
            "winmydocuments" if cfg!(target_os = "windows") => user.as_ref()?.document_dir()?.to_path_buf(),
            "winappdatalocal" if cfg!(target_os = "windows") => base.as_ref()?.data_local_dir().to_path_buf(),
            "winappdataroaming" if cfg!(target_os = "windows") => base.as_ref()?.data_dir().to_path_buf(),
            "winappdatalocallow" if cfg!(target_os = "windows") => home?.join("AppData").join("LocalLow"),
            "winsavedgames" if cfg!(target_os = "windows") => home?.join("Saved Games"),
            "winpictures" if cfg!(target_os = "windows") => user.as_ref()?.picture_dir()?.to_path_buf(),
            "winvideos" if cfg!(target_os = "windows") => user.as_ref()?.video_dir()?.to_path_buf(),
            "winmusic" if cfg!(target_os = "windows") => user.as_ref()?.audio_dir()?.to_path_buf(),
            // Steam's Linux roots, for native Linux games.
            "linuxhome" if cfg!(target_os = "linux") => home?,
            "linuxxdgdatahome" if cfg!(target_os = "linux") => base.as_ref()?.data_dir().to_path_buf(),
            "linuxxdgconfighome" if cfg!(target_os = "linux") => base.as_ref()?.config_dir().to_path_buf(),
            "linuxxdgcachehome" if cfg!(target_os = "linux") => base.as_ref()?.cache_dir().to_path_buf(),
            // Steam's macOS roots.
            "machome" if cfg!(target_os = "macos") => home?,
            "macappsupport" if cfg!(target_os = "macos") => base.as_ref()?.data_dir().to_path_buf(),
            "macdocuments" if cfg!(target_os = "macos") => user.as_ref()?.document_dir()?.to_path_buf(),
            "macdesktop" if cfg!(target_os = "macos") => user.as_ref()?.desktop_dir()?.to_path_buf(),
            "maccaches" if cfg!(target_os = "macos") => base.as_ref()?.cache_dir().to_path_buf(),
            _ => return None,
        })
    }

    /// Steam's placeholders in Auto-Cloud paths.
    fn expand(&self, path: &str) -> String {
        path.replace("{64BitSteamID}", &self.steam_id.to_string()).replace("{Steam3AccountID}", &self.account().to_string())
    }

    fn resolve_cloud_target(&self, name: &str) -> Option<(PathBuf, Vec<String>)> {
        if name.is_empty() || name.contains('\0') {
            return None;
        }
        if let Some(rest) = name.strip_prefix('%') {
            let end = rest.find('%')?;
            let raw_root = &rest[..end];
            let after_root = &rest[end + 1..];
            if raw_root.is_empty() {
                return None;
            }
            let cfg = self.config.as_ref()?;
            if cfg.save_files.is_empty() {
                return None;
            }
            cfg.save_files.iter().find_map(|rule| self.matches_save_rule(raw_root, after_root, rule))
        } else {
            let segs = safe_rel_segments(name)?;
            Some((self.remote_dir(), segs))
        }
    }

    fn effective_root_and_sub(&self, root: &str, sub: &str) -> Option<(PathBuf, String)> {
        if self.prefix_user.is_none()
            && let Some(ro) = self.config.as_ref().and_then(|c| {
                c.root_overrides
                    .iter()
                    .find(|ro| override_matches_current_os(ro) && canonical_root(&ro.root).eq_ignore_ascii_case(&canonical_root(root)))
            })
        {
            let base = self.root_dir(&ro.use_instead)?;
            return Some((base, self.apply_override_path(ro, sub)));
        }
        let base = self.root_dir(root)?;
        Some((base, rule_dir(sub)))
    }

    fn apply_override_path(&self, ro: &model::RootOverride, sub: &str) -> String {
        let mut cur = rule_dir(sub);
        for pt in &ro.path_transforms {
            let find = rule_dir(&self.expand(&pt.find));
            let replace = rule_dir(&self.expand(&pt.replace));
            if find.is_empty() {
                cur = if cur.is_empty() {
                    replace
                } else if replace.is_empty() {
                    cur
                } else {
                    format!("{replace}/{cur}")
                };
                break;
            }
            if cur.eq_ignore_ascii_case(&find) {
                cur = replace;
                break;
            }
            if cur.len() > find.len()
                && cur.is_char_boundary(find.len())
                && cur[..find.len()].eq_ignore_ascii_case(&find)
                && cur.as_bytes()[find.len()] == b'/'
            {
                let rest = &cur[find.len() + 1..];
                cur = if replace.is_empty() { rest.to_string() } else { format!("{replace}/{rest}") };
                break;
            }
        }
        let add = rule_dir(&self.expand(&ro.add_path));
        if !add.is_empty() {
            cur = if cur.is_empty() { add } else { format!("{add}/{cur}") };
        }
        cur
    }

    fn matches_save_rule(&self, raw_root: &str, after_root: &str, rule: &model::SaveRule) -> Option<(PathBuf, Vec<String>)> {
        if !canonical_root(raw_root).eq_ignore_ascii_case(&canonical_root(&rule.root)) {
            return None;
        }
        safe_rel_segments(after_root)?;
        let segs = safe_rel_segments(&self.expand(after_root))?;
        let rule_sub = rule_dir(&self.expand(&rule.path));
        let rule_segs = if rule_sub.is_empty() { Vec::new() } else { safe_rel_segments(&rule_sub)? };
        let file_dir = &segs[..segs.len() - 1];
        let file_name = &segs[segs.len() - 1];
        if file_dir.len() < rule_segs.len() {
            return None;
        }
        if !rule.recursive && file_dir.len() != rule_segs.len() {
            return None;
        }
        if !file_dir[..rule_segs.len()].iter().zip(&rule_segs).all(|(a, b)| a.eq_ignore_ascii_case(b)) {
            return None;
        }
        if !glob(&rule.pattern, file_name) {
            return None;
        }
        let (base, disk_sub) = self.effective_root_and_sub(&rule.root, &rule_sub)?;
        let mut out_segs = if disk_sub.is_empty() { Vec::new() } else { safe_rel_segments(&disk_sub)? };
        out_segs.extend_from_slice(&segs[rule_segs.len()..]);
        Some((base, out_segs))
    }

    /// Local file for a cloud name ("%Root%dir/file" or a plain API name),
    /// enforcing active `SaveRule`s and rejecting traversal or symlinks.
    pub fn local_path(&self, name: &str) -> Option<PathBuf> {
        let (base, segs) = self.resolve_cloud_target(name)?;
        resolve_under_root(&base, &segs)
    }

    /// Files on this PC that belong in the cloud: everything in the API
    /// folder plus files matching the Auto-Cloud rules. Cloud name -> path.
    fn scan_local(&self) -> BTreeMap<String, PathBuf> {
        let mut out = BTreeMap::new();
        let remote = self.remote_dir();
        for file in walk(&remote, true) {
            if let Ok(rel) = file.strip_prefix(&remote) {
                out.insert(slashes(rel), file);
            }
        }
        for rule in self.config.iter().flat_map(|c| c.save_files.iter()) {
            let sub = self.expand(&rule_dir(&rule.path));
            let Some((base, disk_sub)) = self.effective_root_and_sub(&rule.root, &sub) else { continue };
            let dir = join(&base, &disk_sub);
            for file in walk(&dir, rule.recursive) {
                let Some(fname) = file.file_name().and_then(|n| n.to_str()) else { continue };
                if !glob(&rule.pattern, fname) {
                    continue;
                }
                let Ok(rel) = file.strip_prefix(&dir) else { continue };
                let mut name = format!("%{}%", canonical_root(&rule.root));
                if !sub.is_empty() {
                    name.push_str(&sub);
                    name.push('/');
                }
                name.push_str(&slashes(rel));
                // Steam's own client makes a folder that is really called `{64BitSteamID}`
                // when it fetches a second copy (see `cloud_key`). The game doesn't know it.
                if self.expand(&name) != name {
                    continue;
                }
                out.insert(name, file);
            }
        }
        out
    }
}

fn override_matches_current_os(ro: &model::RootOverride) -> bool {
    let os = ro.os.trim().to_ascii_lowercase();
    if os.is_empty() {
        return true;
    }
    let same = if cfg!(target_os = "linux") {
        os == "linux"
    } else if cfg!(target_os = "macos") {
        os == "macos" || os == "osx"
    } else {
        os == "windows"
    };
    match ro.os_compare.trim() {
        "" | "=" => same,
        "!=" => !same,
        _ => false,
    }
}

/// An Auto-Cloud rule's folder with forward slashes and no slash at either
/// end: `KnightsEnd\Saved\SaveGames\` -> `KnightsEnd/Saved/SaveGames`.
/// (Trimming before converting left a trailing `\`, so files were named
/// `SaveGames//file.sav` in the cloud instead of Steam's `SaveGames/file.sav`.)
fn rule_dir(path: &str) -> String {
    path.replace('\\', "/").trim_matches('/').to_string()
}

fn join(base: &Path, rel: &str) -> PathBuf {
    let mut p = base.to_path_buf();
    for part in rel.split(['/', '\\']).filter(|s| !s.is_empty() && *s != "." && *s != "..") {
        p.push(part);
    }
    p
}

fn slashes(p: &Path) -> String {
    p.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/")
}

fn is_symlink_or_reparse(meta: &std::fs::Metadata) -> bool {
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

fn is_valid_cloud_segment(seg: &str) -> bool {
    if seg.is_empty() || seg == "." || seg == ".." || seg.ends_with('.') || seg.ends_with(' ') {
        return false;
    }
    if seg.contains(['/', '\\', ':', '\0']) || seg.chars().any(|c| (c as u32) < 0x20) {
        return false;
    }
    if seg.to_ascii_lowercase().ends_with(".sircloud") || is_windows_reserved(seg) {
        return false;
    }
    let mut comps = Path::new(seg).components();
    matches!((comps.next(), comps.next()), (Some(Component::Normal(s)), None) if !s.is_empty())
}

fn safe_rel_segments(rel: &str) -> Option<Vec<String>> {
    if rel.is_empty() || rel.contains('\0') {
        return None;
    }
    let norm = rel.replace('\\', "/");
    let mut out = Vec::new();
    for seg in norm.split('/') {
        if !is_valid_cloud_segment(seg) {
            return None;
        }
        out.push(seg.to_string());
    }
    (!out.is_empty()).then_some(out)
}

fn resolve_under_root(base: &Path, segs: &[String]) -> Option<PathBuf> {
    if segs.is_empty() {
        return None;
    }
    match std::fs::symlink_metadata(base) {
        Ok(m) if is_symlink_or_reparse(&m) || !m.is_dir() => return None,
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return None,
    }
    let mut cur = base.to_path_buf();
    for (idx, seg) in segs.iter().enumerate() {
        cur.push(seg);
        let is_last = idx + 1 == segs.len();
        match std::fs::symlink_metadata(&cur) {
            Ok(m) => {
                if is_symlink_or_reparse(&m) {
                    return None;
                }
                if !is_last && !m.is_dir() {
                    return None;
                }
                if is_last && m.is_dir() {
                    return None;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                for rest in &segs[idx + 1..] {
                    cur.push(rest);
                }
                break;
            }
            Err(_) => return None,
        }
    }
    Some(cur)
}

fn prepare_parent_under_root(base: &Path, segs: &[String]) -> Result<PathBuf, String> {
    if segs.is_empty() {
        return Err("empty cloud path".into());
    }
    std::fs::create_dir_all(base).map_err(|e| e.to_string())?;
    let base_meta = std::fs::symlink_metadata(base).map_err(|e| e.to_string())?;
    if is_symlink_or_reparse(&base_meta) || !base_meta.is_dir() {
        return Err("refusing symlink save root".into());
    }
    let mut cur = base.to_path_buf();
    for seg in &segs[..segs.len() - 1] {
        cur.push(seg);
        match std::fs::symlink_metadata(&cur) {
            Ok(m) => {
                if is_symlink_or_reparse(&m) || !m.is_dir() {
                    return Err("refusing symlink or non-directory component in cloud path".into());
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                std::fs::create_dir(&cur).map_err(|e| e.to_string())?;
            }
            Err(e) => return Err(e.to_string()),
        }
    }
    cur.push(&segs[segs.len() - 1]);
    if let Ok(m) = std::fs::symlink_metadata(&cur)
        && (is_symlink_or_reparse(&m) || m.is_dir())
    {
        return Err("refusing symlink or directory cloud target".into());
    }
    Ok(cur)
}

fn cloud_temp(parent: &Path) -> std::io::Result<tempfile::NamedTempFile> {
    tempfile::Builder::new().prefix(".aurora-").suffix(".sircloud").tempfile_in(parent)
}

/// Steam's spelling of root names in cloud file names.
fn canonical_root(root: &str) -> String {
    match root.trim_matches('%').to_lowercase().as_str() {
        "gameinstall" => "GameInstall".into(),
        "steamclouddocuments" => "SteamCloudDocuments".into(),
        "winmydocuments" => "WinMyDocuments".into(),
        "winappdatalocal" => "WinAppDataLocal".into(),
        "winappdataroaming" => "WinAppDataRoaming".into(),
        "winappdatalocallow" => "WinAppDataLocalLow".into(),
        "winsavedgames" => "WinSavedGames".into(),
        "winpictures" => "WinPictures".into(),
        "winvideos" => "WinVideos".into(),
        "winmusic" => "WinMusic".into(),
        "linuxhome" => "LinuxHome".into(),
        "linuxxdgdatahome" => "LinuxXdgDataHome".into(),
        "linuxxdgconfighome" => "LinuxXdgConfigHome".into(),
        "linuxxdgcachehome" => "LinuxXdgCacheHome".into(),
        "machome" => "MacHome".into(),
        "macappsupport" => "MacAppSupport".into(),
        "macdocuments" => "MacDocuments".into(),
        "macdesktop" => "MacDesktop".into(),
        "maccaches" => "MacCaches".into(),
        _ => root.trim_matches('%').to_string(),
    }
}

fn walk(dir: &Path, recursive: bool) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(meta) = std::fs::symlink_metadata(dir) else { return out };
    if is_symlink_or_reparse(&meta) || !meta.is_dir() {
        return out;
    }
    let Ok(entries) = std::fs::read_dir(dir) else { return out };
    for e in entries.flatten() {
        let p = e.path();
        let Ok(em) = std::fs::symlink_metadata(&p) else { continue };
        if is_symlink_or_reparse(&em) {
            continue;
        }
        if em.is_dir() {
            if recursive {
                out.extend(walk(&p, true));
            }
        } else if em.is_file() {
            out.push(p);
        }
    }
    out
}

/// `*` and `?` wildcards, case-insensitive (Windows file names).
pub fn glob(pattern: &str, name: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let n: Vec<char> = name.chars().collect();
    let (mut pi, mut ni) = (0usize, 0usize);
    let (mut star, mut match_ni) = (None, 0usize);

    while ni < n.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi].eq_ignore_ascii_case(&n[ni])) {
            pi += 1;
            ni += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            match_ni = ni;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            match_ni += 1;
            ni = match_ni;
        } else {
            return false;
        }
    }

    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

#[cfg(test)]
mod glob_tests {
    #[test]
    fn glob_pathological_wildcards_finish_linearly() {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let pat = format!("{}*b", "*a".repeat(30));
            let no_match = super::glob(&pat, &"a".repeat(40));
            let yes_match = super::glob(&pat, &format!("{}b", "a".repeat(40)));
            let _ = tx.send((no_match, yes_match));
        });
        let (no_match, yes_match) = rx
            .recv_timeout(std::time::Duration::from_millis(200))
            .expect("glob exhibited exponential backtracking");
        assert!(!no_match);
        assert!(yes_match);

        assert!(super::glob("***", ""));
        assert!(!super::glob("*?", ""));
        assert!(super::glob("a*b?c", "AxxBzc"));
        assert!(!super::glob("a*b?c", "AxxBc"));
        assert!(super::glob("save*.dat", "SAVE_01.DAT"));
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn sha1(data: &[u8]) -> Vec<u8> {
    Sha1::digest(data).to_vec()
}

/// The checksum of a file as [`upload`] takes it.
pub(crate) fn checksum(path: &Path) -> Result<String, String> {
    std::fs::read(path).map(|data| hex(&sha1(&data))).map_err(|e| format!("{}: {e}", path.display()))
}

fn mtime(p: &Path) -> u64 {
    std::fs::metadata(p).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0)
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// What each file was at the last successful sync (cloud name -> sha1 hex).
#[derive(serde::Serialize, serde::Deserialize, Default)]
struct Snapshot {
    files: BTreeMap<String, String>,
}

fn snapshot_path(t: &Target) -> PathBuf {
    crate::store::config_dir().join("cloud").join(t.account().to_string()).join(format!("{}.json", t.app_id))
}

fn load_snapshot(t: &Target, remote: &Listing) -> Snapshot {
    let snap: Snapshot = std::fs::read_to_string(snapshot_path(t)).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    // Older records may hold `dir//file` names (see `rule_dir`) and names with a
    // placeholder (see `cloud_key`); the proper name wins when both are there.
    let (proper, others): (BTreeMap<_, _>, BTreeMap<_, _>) = snap.files.into_iter().partition(|(k, _)| cloud_key(t, k) == *k);
    let mut files = BTreeMap::new();
    for (k, v) in others {
        let key = cloud_key(t, &k);
        // With another save under the proper name, the record is only about the second copy.
        if remote.get(&key).is_none_or(|r| r.raw != key || r.doubles.iter().all(|d| d.sha == r.sha)) {
            files.insert(key, v);
        }
    }
    files.extend(proper);
    Snapshot { files }
}

/// A cloud file name with doubled slashes collapsed (`dir//file` -> `dir/file`),
/// so files stored under the old names match the ones on this PC.
fn clean_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for c in name.chars() {
        if c == '/' && out.ends_with('/') {
            continue;
        }
        out.push(c);
    }
    out
}

/// The name that a save has on this PC. Aurora up to 1.0.0-rc8 sent saves
/// under the name of the rule itself, `{64BitSteamID}` included, where Steam
/// has the number of the account. Such a file is a second copy of the save,
/// and takes one of the few places that a game has.
fn cloud_key(t: &Target, name: &str) -> String {
    // A plain name comes from the game, which means it as it is.
    clean_name(&if name.starts_with('%') { t.expand(name) } else { name.to_string() })
}

/// Put `file` among the others. The one under the proper name is the save,
/// whatever the times say: they come from the clocks of several computers.
/// Without it a name with single slashes counts, which later versions gave.
fn add_remote(remote: &mut Listing, key: String, mut file: RemoteFile) {
    if let Some(mut other) = remote.remove(&key) {
        let rank = |f: &RemoteFile| (f.raw == key, clean_name(&f.raw) == f.raw, f.time);
        if rank(&other) >= rank(&file) {
            std::mem::swap(&mut file, &mut other);
        }
        file.doubles.append(&mut other.doubles);
        file.doubles.push(other);
    }
    remote.insert(key, file);
}

/// Each second copy that Aurora made, with the save that it is a copy of. A
/// plain name is the game's own, and stays.
fn second_copies(remote: &Listing) -> impl Iterator<Item = (&RemoteFile, &RemoteFile)> {
    remote.values().flat_map(|r| r.doubles.iter().map(move |d| (r, d))).filter(|(_, d)| d.raw.starts_with('%'))
}

/// Whether [`tidy`] has something to do.
pub(crate) fn untidy(remote: &Listing) -> bool {
    remote.iter().any(|(name, r)| r.raw != *name && r.raw.starts_with('%')) || second_copies(remote).next().is_some()
}

fn save_snapshot(t: &Target, s: &Snapshot) {
    let p = snapshot_path(t);
    if let Ok(text) = serde_json::to_string_pretty(s) {
        let _ = crate::store::write_private(&p, text.as_bytes());
    }
}

/// The game has other saves now than those of its last sync, so nothing says
/// which side is newer: the next sync asks, whatever account it is for.
pub(crate) fn forget_snapshots(app_id: AppId) {
    for account in std::fs::read_dir(crate::store::config_dir().join("cloud")).into_iter().flatten().flatten() {
        let _ = std::fs::remove_file(account.path().join(format!("{app_id}.json")));
    }
}

/// Copy a local file aside before it's replaced. Kept per app and time.
fn backup(t: &Target, name: &str, path: &Path, stamp: u64) -> Result<(), String> {
    match std::fs::symlink_metadata(path) {
        Ok(m) if is_symlink_or_reparse(&m) || !m.is_file() => {
            return Err("refusing to back up symlink or non-regular file".into());
        }
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.to_string()),
    }
    let dir = backups_dir(t.app_id).join(stamp.to_string());
    backup_into(&dir, name, path)
}

fn backup_into(dir: &Path, name: &str, path: &Path) -> Result<(), String> {
    crate::store::copy_private(path, &backup_place(dir, name)?).map_err(|e| e.to_string())
}

fn backup_place(dir: &Path, name: &str) -> Result<PathBuf, String> {
    let segs = backup_segments(name)?;
    crate::store::ensure_private_dir(dir).map_err(|e| e.to_string())?;
    prepare_parent_under_root(dir, &segs)
}

/// `dir//file` and `dir/file` are two files of the cloud, with a place each.
fn backup_segments(name: &str) -> Result<Vec<String>, String> {
    let name: Vec<&str> = name.split('/').map(|seg| if seg.is_empty() { "__" } else { seg }).collect();
    safe_rel_segments(&name.join("/")).ok_or_else(|| "invalid cloud backup path".into())
}

/// The time under which a sync keeps what it replaces. No two share a folder.
fn new_stamp(t: &Target) -> u64 {
    let dir = backups_dir(t.app_id);
    (now()..).find(|stamp| !dir.join(stamp.to_string()).exists()).expect("a free second")
}

pub fn backups_dir(app_id: AppId) -> PathBuf {
    crate::store::config_dir().join("cloud-backups").join(app_id.to_string())
}

pub(crate) struct RemoteFile {
    /// The name as stored in the cloud (may differ from the clean key).
    raw: String,
    sha: String,
    time: u64,
    size: u64,
    /// The same save under other names, see [`cloud_key`].
    doubles: Vec<RemoteFile>,
}

/// One planned action for a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Plan {
    Same,
    Download,
    Upload,
    Conflict,
    /// Only in the cloud's history (deleted there); leave it.
    Skip,
}

fn decide(local: Option<&str>, remote: Option<&str>, last: Option<&str>) -> Plan {
    match (local, remote) {
        (None, Some(_)) => Plan::Download,
        // Deleted there. What was played since then still goes up.
        (Some(l), None) if last == Some(l) => Plan::Skip,
        (Some(_), None) => Plan::Upload,
        (Some(l), Some(r)) if l == r => Plan::Same,
        (Some(l), Some(r)) => match last {
            Some(s) if s == l => Plan::Download,
            Some(s) if s == r => Plan::Upload,
            _ => Plan::Conflict,
        },
        (None, None) => Plan::Skip,
    }
}

fn hash_local(path: &Path) -> std::io::Result<(String, u64)> {
    let mut hasher = Sha1::new();
    let size = std::io::copy(&mut std::fs::File::open(path)?, &mut hasher)?;
    Ok((hex(&hasher.finalize()), size))
}

fn read_for_upload(path: &Path, expected: &str) -> Result<(Vec<u8>, Vec<u8>), String> {
    let data = std::fs::read(path).map_err(|e| e.to_string())?;
    let sha = sha1(&data);
    if hex(&sha) != expected {
        return Err("save changed during sync".into());
    }
    if data.len() > u32::MAX as usize {
        return Err("save exceeds Steam upload size limit".into());
    }
    Ok((data, sha))
}

/// Run a sync. Before and after a game, [`crate::cloud_game`] also tells Steam
/// about it.
pub async fn sync(conn: &Connection, t: &Target, mode: Mode, keep: Option<Keep>) -> CloudReport {
    let mut report = report(t);
    if let Some(list) = list(conn, t, &mut report).await {
        apply(conn, t, mode, keep, &list, &AtomicBool::new(false), &mut report).await;
        usage(conn, t, &mut report).await;
    }
    report
}

pub(crate) fn report(t: &Target) -> CloudReport {
    let (quota_bytes, max_files) = t.config.as_ref().map(|c| (c.quota, c.max_files)).unwrap_or_default();
    CloudReport { app_id: t.app_id, finished: now(), quota_bytes, max_files, ..Default::default() }
}

/// The files in a game's cloud, by their clean names.
pub(crate) type Listing = HashMap<String, RemoteFile>;

async fn changelist(conn: &Connection, t: &Target) -> net::Result<CCloudGetAppFileChangelistResponse> {
    conn.call("Cloud.GetAppFileChangelist#1", &CCloudGetAppFileChangelistRequest { appid: Some(t.app_id), synced_change_number: Some(0) }).await
}

/// What is in the cloud, or `None` with the error in the report.
pub(crate) async fn list(conn: &Connection, t: &Target, report: &mut CloudReport) -> Option<Listing> {
    let list = match changelist(conn, t).await {
        Ok(r) => r,
        Err(e) => {
            report.errors.push((String::new(), format!("Couldn't reach Steam Cloud: {e}")));
            return None;
        }
    };
    let mut remote = Listing::new();
    for f in &list.files {
        if f.persist_state() != ECloudStoragePersistState::KECloudStoragePersistStatePersisted {
            continue;
        }
        let prefix = f.path_prefix_index.and_then(|i| list.path_prefixes.get(i as usize)).cloned().unwrap_or_default();
        let name = format!("{prefix}{}", f.file_name());
        report.cloud_bytes += f.raw_file_size() as u64;
        report.cloud_files += 1;
        let file = RemoteFile { raw: name, sha: hex(f.sha_file()), time: f.time_stamp(), size: f.raw_file_size() as u64, doubles: Vec::new() };
        add_remote(&mut remote, cloud_key(t, &file.raw), file);
    }
    report.change = list.current_change_number();
    report.files = remote.iter().map(|(name, r)| model::CloudFile { raw: r.raw.clone(), name: name.clone(), size: r.size, time: r.time }).collect();
    report.files.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    Some(remote)
}

/// How much of its cloud the game uses, for the Properties. No start waits for it.
pub(crate) async fn usage(conn: &Connection, t: &Target, report: &mut CloudReport) {
    if let Ok(q) = conn.call::<_, CCloudClientGetAppQuotaUsageResponse>("Cloud.ClientGetAppQuotaUsage#1", &CCloudClientGetAppQuotaUsageRequest { appid: Some(t.app_id) }).await {
        if q.max_num_bytes() > 0 {
            report.quota_bytes = q.max_num_bytes();
        }
        report.cloud_bytes = report.cloud_bytes.max(q.existing_bytes());
    }
}

/// An error once the cloud isn't any more as [`list`] found it: another
/// computer may have sent its saves while the ones here were read.
async fn unchanged(conn: &Connection, t: &Target, change: u64) -> Result<(), String> {
    match changelist(conn, t).await {
        Ok(l) if l.current_change_number() == change => Ok(()),
        Ok(_) => Err("Steam Cloud changed during the sync. Try again.".into()),
        Err(e) => Err(format!("Couldn't reach Steam Cloud: {e}")),
    }
}

/// Bring this PC and the cloud, as [`list`] found it, in step. Once `stop` is
/// set, no other file is begun. Returns how many second copies left the cloud.
pub(crate) async fn apply(conn: &Connection, t: &Target, mode: Mode, keep: Option<Keep>, remote: &Listing, stop: &AtomicBool, report: &mut CloudReport) -> usize {
    // What's on this PC.
    let mut local: BTreeMap<String, PathBuf> = t.scan_local();
    for name in remote.keys() {
        if !local.contains_key(name) {
            if let Some(p) = t.local_path(name) {
                local.insert(name.clone(), p);
            }
        }
    }
    let mut snap = load_snapshot(t, remote);
    let stamp = new_stamp(t);
    // The saves of this PC replace the ones that the question showed. If the
    // cloud has others by now, the question comes again.
    let keep = keep.filter(|keep| *keep == Keep::Cloud || *keep == Keep::Here(report.change));
    let mut downloads: Vec<(&String, &PathBuf)> = Vec::new();
    let mut uploads: Vec<(String, PathBuf, String)> = Vec::new();

    for (name, path) in &local {
        let input = path.clone();
        let hashed = tokio::task::spawn_blocking(move || hash_local(&input)).await;
        let (local_sha, local_size) = match hashed.map_err(std::io::Error::other).and_then(|result| result) {
            Ok((sha, size)) => (Some(sha), size),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (None, 0),
            Err(e) => {
                report.errors.push((name.clone(), e.to_string()));
                report.waiting += 1;
                continue;
            }
        };
        let r = remote.get(name);
        let mut plan = decide(local_sha.as_deref(), r.map(|r| r.sha.as_str()), snap.files.get(name).map(|s| s.as_str()));
        if let Some(keep) = keep
            && plan != Plan::Same
            && local_sha.is_some()
            && r.is_some()
        {
            plan = if keep == Keep::Cloud { Plan::Download } else { Plan::Upload };
        }
        match plan {
            Plan::Same => {
                report.up_to_date += 1;
                if let Some(sha) = local_sha {
                    snap.files.insert(name.clone(), sha);
                }
            }
            Plan::Skip => {}
            Plan::Conflict => {
                let r = r.expect("conflict needs a cloud file");
                report.conflicts.push(CloudConflict { name: name.clone(), local_time: mtime(path), cloud_time: r.time, local_size: local_size, cloud_size: r.size });
            }
            Plan::Download => downloads.push((name, path)),
            Plan::Upload => uploads.extend(local_sha.map(|sha| (name.clone(), path.clone(), sha))),
        }
    }
    report.waiting += (uploads.len() + report.conflicts.len()) as u32;
    let in_the_way = leave_out(t, remote, &mut uploads, report);
    // The files of a game belong together: until the player has answered, all
    // of them stay as they are, here and there.
    if !report.conflicts.is_empty() || !matches!(mode, Mode::Download | Mode::Sync) {
        downloads.clear();
    }
    if !report.conflicts.is_empty() || !matches!(mode, Mode::Upload | Mode::Sync) {
        uploads.clear();
    }

    for (name, path) in downloads {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        match download(conn, t, remote.get(name).map_or(name, |r| &r.raw), path, stamp).await {
            Ok(sha) => {
                report.downloaded += 1;
                snap.files.insert(name.clone(), sha);
            }
            Err(e) => {
                let silent = e == timed_out();
                report.errors.push((name.clone(), e));
                // Steam wouldn't answer for the next file either.
                if silent {
                    break;
                }
            }
        }
    }
    // What the player gives up in the cloud is kept here.
    for (name, ..) in &uploads {
        let Some(r) = remote.get(name).filter(|r| snap.files.get(name) != Some(&r.sha)) else { continue };
        if stop.load(Ordering::Relaxed) {
            break;
        }
        if let Err(e) = backup_cloud(conn, t, r, stamp).await {
            report.errors.push((name.clone(), e));
            uploads.clear();
            break;
        }
    }
    let first = if uploads.is_empty() { Vec::new() } else { set_aside(conn, t, remote, in_the_way, stamp, stop).await };
    if stop.load(Ordering::Relaxed) {
        uploads.clear();
    }
    // Saves that came meanwhile are never written over: the next sync finds the conflict.
    if !uploads.is_empty()
        && let Err(why) = unchanged(conn, t, report.change).await
    {
        uploads.clear();
        report.errors.push((String::new(), why));
    }
    let mut dropped = 0;
    if !uploads.is_empty() {
        // The player's answer goes over the record. If the save doesn't arrive, the question comes back.
        for (name, _, sha) in &uploads {
            if snap.files.get(name) == Some(sha) {
                snap.files.remove(name);
            }
        }
        let misnamed = |name: &String| remote.get(name).filter(|r| r.raw != *name && r.raw.starts_with('%')).map(|r| (name.clone(), r.raw.clone()));
        let old_names = uploads.iter().filter_map(|(name, ..)| misnamed(name)).collect();
        match send(conn, t.app_id, t.cell_id, &uploads, &first, &old_names).await {
            Ok(sent) => {
                for (name, sha) in sent.done {
                    report.uploaded += 1;
                    report.waiting -= 1;
                    report.cloud_files += u32::from(remote.get(&name).is_none_or(|r| r.raw != name));
                    snap.files.insert(name, sha);
                }
                for (name, e) in sent.failed {
                    match e {
                        // More than the limit of the library says, or the bytes are used up.
                        Refused::Full => {
                            // An older one is in the cloud: the other computers have to know that it isn't the newest.
                            if !remote.contains_key(&name) {
                                report.waiting -= 1;
                            }
                            report.left_out.push(name);
                        }
                        Refused::Other(e) => report.errors.push((name, e)),
                    }
                }
                dropped = sent.dropped;
                report.cloud_files = report.cloud_files.saturating_sub(dropped as u32);
            }
            Err(e) => report.errors.push((String::new(), e)),
        }
    }
    if mode != Mode::Check {
        save_snapshot(t, &snap);
    }
    report.finished = now();
    dropped
}

/// Steam takes a certain number of files for each game and refuses the rest
/// one by one. Those stay here without a try. Saves that the cloud has go
/// first, as they need no other place, then the ones saved last. Returns how
/// many second copies are in the way of the new ones.
fn leave_out(t: &Target, remote: &Listing, uploads: &mut Vec<(String, PathBuf, String)>, report: &mut CloudReport) -> usize {
    let Some(most) = t.config.as_ref().map(|c| c.max_files as usize).filter(|most| *most > 0) else { return 0 };
    let there = report.cloud_files as usize;
    let room = most.saturating_sub(there - second_copies(remote).count());
    let mut new = 0;
    uploads.sort_by_key(|(name, path, _)| (!remote.contains_key(name), std::cmp::Reverse(mtime(path))));
    uploads.retain(|(name, ..)| {
        // A plain name that differs in its slashes is another file to Steam.
        if remote.get(name).is_some_and(|r| r.raw == *name || r.raw.starts_with('%')) {
            return true;
        }
        let fits = new < room;
        if fits {
            new += 1;
        } else {
            if !remote.contains_key(name) {
                report.waiting -= 1;
            }
            report.left_out.push(name.clone());
        }
        fits
    });
    (there + new).saturating_sub(most)
}

/// The names of second copies that may leave the cloud, at most `most`. A copy
/// with other bytes than the save is kept here first, or it stays there.
async fn set_aside(conn: &Connection, t: &Target, remote: &Listing, most: usize, stamp: u64, stop: &AtomicBool) -> Vec<String> {
    let mut copies: Vec<_> = second_copies(remote).collect();
    copies.sort_by_key(|(save, copy)| (copy.sha != save.sha, &copy.raw));
    let mut out = Vec::new();
    for (save, copy) in copies {
        if out.len() == most || stop.load(Ordering::Relaxed) {
            break;
        }
        if copy.sha != save.sha
            && let Err(e) = backup_cloud(conn, t, copy, stamp).await
        {
            tracing::warn!("a second copy of a save of {} stays in the cloud: {e}", t.app_id);
            // Steam wouldn't answer for the next one either.
            if e == timed_out() {
                break;
            }
            continue;
        }
        out.push(copy.raw.clone());
    }
    out
}

/// Second copies leave the cloud, as Steam's own client drops files that match
/// no rule, and a save that is only there under another name goes up under its
/// proper one if there is room for both. The other name goes at the next sync.
/// Nobody waits for any of it, so what fails is only written to the log and
/// tried again. Returns how many files left.
pub(crate) async fn tidy(conn: &Connection, t: &Target, report: &mut CloudReport) -> usize {
    let mut look = self::report(t);
    let Some(remote) = list(conn, t, &mut look).await else { return 0 };
    let drop = set_aside(conn, t, &remote, usize::MAX, new_stamp(t), &AtomicBool::new(false)).await;
    let room = match look.max_files as usize {
        0 => usize::MAX,
        most => most.saturating_sub(look.cloud_files as usize - drop.len()),
    };
    let snap = load_snapshot(t, &remote);
    // Those that are the same here and there. `send` looks again at the file.
    let in_step = |(name, r): (&String, &RemoteFile)| {
        let path = t.local_path(name).filter(|path| r.raw != *name && r.raw.starts_with('%') && snap.files.get(name) == Some(&r.sha) && path.exists())?;
        Some((name.clone(), path, r.sha.clone()))
    };
    let files: Vec<_> = remote.iter().filter_map(in_step).take(room).collect();
    if drop.is_empty() && files.is_empty() {
        return 0;
    }
    let sent = match unchanged(conn, t, look.change).await {
        Ok(()) => send(conn, t.app_id, t.cell_id, &files, &drop, &HashMap::new()).await,
        Err(e) => Err(e),
    };
    let sent = sent.unwrap_or_else(|e| {
        tracing::warn!("the names in the cloud of {} stay as they are: {e}", t.app_id);
        Sent::default()
    });
    for (name, why) in &sent.failed {
        let why = if let Refused::Other(why) = why { why } else { "there is no room" };
        tracing::warn!("{name} keeps its other name in the cloud: {why}");
    }
    report.cloud_files = look.cloud_files + sent.done.len() as u32 - sent.dropped as u32;
    // What Steam counts itself is higher as long as a copy is left, see `usage`.
    report.cloud_bytes = remote.values().map(|r| r.size).sum();
    sent.dropped
}

/// The error of a call that Steam didn't answer.
pub(crate) fn timed_out() -> String {
    net::Error::Timeout.to_string()
}

fn http_error(e: reqwest::Error) -> String {
    if e.is_timeout() { timed_out() } else { e.to_string() }
}

async fn bounded_body(mut response: reqwest::Response, limit: u64) -> Result<Vec<u8>, String> {
    if response.content_length().is_some_and(|length| length > limit) {
        return Err("Steam Cloud download exceeds size limit".into());
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(http_error)? {
        if chunk.len() as u64 > limit - bytes.len() as u64 {
            return Err("Steam Cloud download exceeds size limit".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

/// The body of a file, from where Steam says it is.
async fn fetch(r: &CCloudClientFileDownloadResponse) -> Result<Vec<u8>, String> {
    let url = cloud_https_url(r.use_https(), r.url_host(), r.url_path())?;
    #[cfg(all(test, target_os = "linux"))]
    if let Some(answer) = crate::cloud_game::tests::stored(&url) {
        return answer;
    }
    let mut req = http().get(url);
    for h in &r.request_headers {
        req = req.header(h.name(), h.value());
    }
    let resp = req.send().await.map_err(http_error)?;
    if resp.url().scheme() != "https" {
        return Err("Refusing non-HTTPS Steam Cloud redirect".into());
    }
    if !resp.status().is_success() {
        return Err(format!("Steam Cloud answered {}", resp.status()));
    }
    bounded_body(resp, MAX_CLOUD_UNCOMPRESSED_BYTES).await
}

/// One file of the cloud, by the name Steam stores it under: its bytes, their
/// checksum and its time.
async fn read_cloud(conn: &Connection, t: &Target, name: &str) -> Result<(Vec<u8>, Vec<u8>, u64), String> {
    let r: CCloudClientFileDownloadResponse = conn
        .call("Cloud.ClientFileDownload#1", &CCloudClientFileDownloadRequest { appid: Some(t.app_id), filename: Some(name.to_string()), ..Default::default() })
        .await
        .map_err(|e| e.to_string())?;
    if r.encrypted() {
        return Err("This file is encrypted by Steam and can only be synced by the official client".into());
    }
    if r.sha_file().len() != 20 {
        return Err("Steam Cloud file is missing a 20-byte SHA-1 checksum".into());
    }
    let (data, sha) = verify_cloud_download_bytes(&r, fetch(&r).await?)?;
    Ok((data, sha, r.time_stamp()))
}

/// Copy a file of the cloud aside before it's replaced, to the place of
/// [`backup`], unless an earlier copy there has the same bytes.
async fn backup_cloud(conn: &Connection, t: &Target, file: &RemoteFile, stamp: u64) -> Result<(), String> {
    let (dir, segs, sha) = (backups_dir(t.app_id), backup_segments(&file.raw)?, file.sha.clone());
    let kept = move || {
        let times = std::fs::read_dir(dir).into_iter().flatten().flatten();
        times.map(|time| time.path().join(segs.join("/"))).any(|copy| hash_local(&copy).is_ok_and(|(there, _)| there == sha))
    };
    if tokio::task::spawn_blocking(kept).await.map_err(|e| e.to_string())? {
        return Ok(());
    }
    let (data, ..) = read_cloud(conn, t, &file.raw).await?;
    let place = backup_place(&backups_dir(t.app_id).join(stamp.to_string()), &file.raw)?;
    crate::store::write_private(&place, &data).map_err(|e| e.to_string())
}

/// Fetch one file from the cloud into place (backing up what was there).
async fn download(conn: &Connection, t: &Target, name: &str, path: &Path, stamp: u64) -> Result<String, String> {
    let clean = clean_name(name);
    let (base, segs) = t.resolve_cloud_target(&clean).ok_or_else(|| "Cloud file is not allowed by save rules".to_string())?;
    let expected = resolve_under_root(&base, &segs).ok_or_else(|| "Cloud file path traverses a symlink".to_string())?;
    if expected != path {
        return Err("Cloud file target path mismatch".into());
    }
    let (data, sha, time) = read_cloud(conn, t, name).await?;
    backup(t, &cloud_key(t, name), path, stamp)?;
    let verified = prepare_parent_under_root(&base, &segs)?;
    let mut tmp = cloud_temp(verified.parent().ok_or("missing cloud target parent")?).map_err(|e| e.to_string())?;
    std::io::Write::write_all(&mut tmp, &data).map_err(|e| e.to_string())?;
    if let Ok(m) = std::fs::symlink_metadata(&verified)
        && (is_symlink_or_reparse(&m) || m.is_dir())
    {
        return Err("refusing symlink cloud target".into());
    }
    tmp.persist(&verified).map_err(|e| e.to_string())?;
    if time > 0 {
        if let Ok(f) = std::fs::File::options().write(true).open(&verified) {
            let _ = f.set_modified(UNIX_EPOCH + Duration::from_secs(time));
        }
    }
    Ok(hex(&sha))
}

/// Delete saves from the game's cloud, by a name Steam stores them under
/// (`CloudFile::raw`), and every second copy with them, or the save would come
/// back from it. Copies on this PC stay, and aren't uploaded again until they
/// change: the last-sync record has them as they are now, so the next sync
/// treats them as deleted in the cloud on purpose. Returns the names deleted.
pub async fn delete(conn: &Connection, t: &Target, names: &[String]) -> Result<Vec<String>, String> {
    let mut look = report(t);
    let Some(remote) = list(conn, t, &mut look).await else { return Err(look.errors.remove(0).1) };
    let keys: std::collections::BTreeSet<String> = names.iter().map(|name| cloud_key(t, name)).collect();
    let saves: Vec<(String, Vec<String>)> = keys
        .into_iter()
        .filter_map(|key| {
            let r = remote.get(&key)?;
            Some((key, std::iter::once(r).chain(&r.doubles).map(|r| r.raw.clone()).collect()))
        })
        .collect();
    let names: Vec<String> = saves.iter().flat_map(|(_, names)| names.clone()).collect();
    if names.is_empty() {
        return Ok(Vec::new());
    }
    let batch: CCloudBeginAppUploadBatchResponse = conn
        .call(
            "Cloud.BeginAppUploadBatch#1",
            &CCloudBeginAppUploadBatchRequest {
                appid: Some(t.app_id),
                machine_name: Some(crate::cloud_game::machine_name()),
                files_to_upload: Vec::new(),
                files_to_delete: names.clone(),
                client_id: Some(crate::cloud_game::client_id()),
                app_build_id: Some(0),
            },
        )
        .await
        .map_err(|e| e.to_string())?;
    let mut done = Vec::new();
    let mut failed = Vec::new();
    for name in &names {
        let r = conn
            .call::<_, CCloudClientDeleteFileResponse>(
                "Cloud.ClientDeleteFile#1",
                &CCloudClientDeleteFileRequest { appid: Some(t.app_id), filename: Some(name.clone()), is_explicit_delete: Some(true), upload_batch_id: batch.batch_id },
            )
            .await;
        match r {
            Ok(_) => done.push(name.clone()),
            Err(e) => failed.push(format!("{name}: {e}")),
        }
    }
    let mut snap = load_snapshot(t, &remote);
    for (key, _) in saves.iter().filter(|(_, names)| names.iter().all(|name| done.contains(name))) {
        if let Some(Ok(sha)) = t.local_path(key).map(|path| checksum(&path)) {
            snap.files.insert(key.clone(), sha);
        }
    }
    save_snapshot(t, &snap);
    let completion = conn
        .call::<_, CCloudCompleteAppUploadBatchResponse>(
            "Cloud.CompleteAppUploadBatchBlocking#1",
            &CCloudCompleteAppUploadBatchRequest { appid: Some(t.app_id), batch_id: batch.batch_id, batch_eresult: Some(if failed.is_empty() { 1 } else { 2 }) },
        )
        .await;
    finish_batch(done, failed, completion.map(|_| ()).map_err(|e| e.to_string()))
}

fn finish_batch<T>(done: Vec<T>, mut errors: Vec<String>, completion: Result<(), String>) -> Result<Vec<T>, String> {
    if let Err(e) = completion {
        errors.push(format!("completing cloud batch: {e}"));
    }
    if errors.is_empty() { Ok(done) } else { Err(errors.join("; ")) }
}

/// Why Steam didn't take a file.
enum Refused {
    /// The game has no room left in the cloud.
    Full,
    Other(String),
}

impl From<net::Error> for Refused {
    fn from(e: net::Error) -> Self {
        match e {
            net::Error::EResult(net::eresult::LIMIT_EXCEEDED, _) => Refused::Full,
            e => Refused::Other(e.to_string()),
        }
    }
}

#[derive(Default)]
struct Sent {
    /// (name, sha) of each file that arrived.
    done: Vec<(String, String)>,
    failed: Vec<(String, Refused)>,
    /// How many files left the cloud.
    dropped: usize,
    /// Steam didn't answer when a file had to go. It isn't asked for the next one.
    silent: bool,
}

impl Sent {
    /// Take a second copy of a save out of the cloud. One that stays takes a
    /// place and does no other harm, and the next sync tries again.
    async fn forget(&mut self, conn: &Connection, app_id: AppId, upload_batch_id: Option<u64>, name: &str) -> bool {
        if self.silent {
            return false;
        }
        // Not an explicit deletion: Steam's client on other computers leaves its file alone.
        let request = CCloudClientDeleteFileRequest { appid: Some(app_id), filename: Some(name.into()), is_explicit_delete: Some(false), upload_batch_id };
        let gone = conn.call::<_, CCloudClientDeleteFileResponse>("Cloud.ClientDeleteFile#1", &request).await;
        if let Err(e) = &gone {
            tracing::warn!("Steam Cloud keeps the second copy {name}: {e}");
            self.silent = matches!(e, net::Error::Timeout);
        }
        self.dropped += usize::from(gone.is_ok());
        gone.is_ok()
    }
}

/// Send files up in one batch: their names, paths and [`checksum`]s. All of
/// them have to arrive.
pub(crate) async fn upload(conn: &Connection, app_id: AppId, cell_id: u32, files: &[(String, PathBuf, String)]) -> Result<Vec<(String, String)>, String> {
    let sent = send(conn, app_id, cell_id, files, &[], &HashMap::new()).await?;
    let errors = sent.failed.into_iter().map(|(name, e)| match e {
        Refused::Full => format!("{name}: {}", net::eresult::describe(net::eresult::LIMIT_EXCEEDED, "")),
        Refused::Other(e) => format!("{name}: {e}"),
    });
    finish_batch(sent.done, errors.collect(), Ok(()))
}

/// One batch: first the files of `drop` leave the cloud, which makes room, then
/// `files` go up. One that is there under another name so far, see `old_names`,
/// loses that name once it has arrived, or before if there is no room for both.
/// A file that fails doesn't stop the others.
async fn send(conn: &Connection, app_id: AppId, cell_id: u32, files: &[(String, PathBuf, String)], drop: &[String], old_names: &HashMap<String, String>) -> Result<Sent, String> {
    let batch: CCloudBeginAppUploadBatchResponse = conn
        .call(
            "Cloud.BeginAppUploadBatch#1",
            &CCloudBeginAppUploadBatchRequest {
                appid: Some(app_id),
                machine_name: Some(crate::cloud_game::machine_name()),
                files_to_upload: files.iter().map(|f| f.0.clone()).collect(),
                files_to_delete: drop.iter().chain(old_names.values()).cloned().collect(),
                client_id: Some(crate::cloud_game::client_id()),
                app_build_id: Some(0),
            },
        )
        .await
        .map_err(|e| e.to_string())?;
    let mut sent = Sent::default();
    for name in drop {
        sent.forget(conn, app_id, batch.batch_id, name).await;
    }
    for (name, path, expected) in files {
        let (input, hash) = (path.clone(), expected.clone());
        let read = tokio::task::spawn_blocking(move || read_for_upload(&input, &hash)).await;
        let (data, sha) = match read.map_err(|e| e.to_string()).and_then(|r| r) {
            Ok(file) => file,
            Err(e) => {
                sent.failed.push((name.clone(), Refused::Other(e)));
                continue;
            }
        };
        let request = CCloudClientBeginFileUploadRequest {
            appid: Some(app_id),
            file_size: Some(data.len() as u32),
            raw_file_size: Some(data.len() as u32),
            file_sha: Some(sha.clone()),
            time_stamp: Some(mtime(path)),
            filename: Some(name.clone()),
            cell_id: Some(cell_id),
            can_encrypt: Some(false),
            is_shared_file: Some(false),
            upload_batch_id: batch.batch_id,
            ..Default::default()
        };
        let mut old_name = old_names.get(name);
        let mut begin: Result<CCloudClientBeginFileUploadResponse, _> = conn.call("Cloud.ClientBeginFileUpload#1", &request).await;
        if let (Err(net::Error::EResult(net::eresult::LIMIT_EXCEEDED, _)), Some(old)) = (&begin, old_name)
            && sent.forget(conn, app_id, batch.batch_id, old).await
        {
            old_name = None;
            begin = conn.call("Cloud.ClientBeginFileUpload#1", &request).await;
        }
        let ok = match begin {
            Ok(b) => send_blocks(&b, &data).await.map_err(Refused::Other),
            Err(net::Error::Timeout) => {
                sent.failed.push((name.clone(), Refused::Other(timed_out())));
                break;
            }
            Err(e) => Err(e.into()),
        };
        let commit: Result<CCloudClientCommitFileUploadResponse, _> = conn
            .call(
                "Cloud.ClientCommitFileUpload#1",
                &CCloudClientCommitFileUploadRequest { transfer_succeeded: Some(ok.is_ok()), appid: Some(app_id), file_sha: Some(sha.clone()), filename: Some(name.clone()) },
            )
            .await;
        match (ok, commit) {
            (Ok(()), Ok(c)) if c.file_committed() => {
                sent.done.push((name.clone(), hex(&sha)));
                if let Some(old) = old_name {
                    sent.forget(conn, app_id, batch.batch_id, old).await;
                }
            }
            (Err(e), _) => sent.failed.push((name.clone(), e)),
            (_, Err(e)) => sent.failed.push((name.clone(), e.into())),
            _ => sent.failed.push((name.clone(), Refused::Other("Steam didn't accept the file".into()))),
        }
    }
    let completion = conn
        .call::<_, CCloudCompleteAppUploadBatchResponse>(
            "Cloud.CompleteAppUploadBatchBlocking#1",
            &CCloudCompleteAppUploadBatchRequest { appid: Some(app_id), batch_id: batch.batch_id, batch_eresult: Some(if sent.failed.is_empty() { 1 } else { 2 }) },
        )
        .await;
    if let Err(e) = completion {
        return Err(format!("completing cloud batch: {e}"));
    }
    Ok(sent)
}

/// Upload a single shared file (e.g. Workshop content or preview image) via Steam Cloud.
pub(crate) async fn upload_shared_file(conn: &Connection, app_id: AppId, cell_id: u32, name: &str, data: &[u8]) -> Result<(), String> {
    if data.len() as u64 > MAX_CLOUD_UNCOMPRESSED_BYTES {
        return Err("file exceeds maximum upload size".into());
    }
    let sha = sha1(data);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let begin: CCloudClientBeginFileUploadResponse = conn
        .call(
            "Cloud.ClientBeginFileUpload#1",
            &CCloudClientBeginFileUploadRequest {
                appid: Some(app_id),
                file_size: Some(data.len() as u32),
                raw_file_size: Some(data.len() as u32),
                file_sha: Some(sha.clone()),
                time_stamp: Some(now),
                filename: Some(name.to_string()),
                cell_id: Some(cell_id),
                can_encrypt: Some(false),
                is_shared_file: Some(true),
                ..Default::default()
            },
        )
        .await
        .map_err(|e| e.to_string())?;
    let ok = send_blocks(&begin, data).await;
    let commit: Result<CCloudClientCommitFileUploadResponse, _> = conn
        .call(
            "Cloud.ClientCommitFileUpload#1",
            &CCloudClientCommitFileUploadRequest {
                transfer_succeeded: Some(ok.is_ok()),
                appid: Some(app_id),
                file_sha: Some(sha),
                filename: Some(name.to_string()),
            },
        )
        .await;
    match (ok, commit) {
        (Ok(()), Ok(c)) if c.file_committed() => Ok(()),
        (Err(e), _) => Err(e),
        (_, Err(e)) => Err(e.to_string()),
        _ => Err("Steam didn't commit the uploaded file".into()),
    }
}

const MAX_CLOUD_UNCOMPRESSED_BYTES: u64 = 256 * 1024 * 1024;

fn is_valid_cloud_host(host: &str) -> bool {
    if host.is_empty() || host.len() > 255 {
        return false;
    }
    if !host.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b':' | b'-')) {
        return false;
    }
    let name = match host.split_once(':') {
        Some((h, port)) => {
            if port.is_empty() || port.len() > 5 || !port.bytes().all(|b| b.is_ascii_digit()) {
                return false;
            }
            if port.parse::<u16>().ok().is_none_or(|p| p == 0) {
                return false;
            }
            h
        }
        None => host,
    };
    if name.is_empty() || name.starts_with('.') || name.ends_with('.') || name.contains("..") {
        return false;
    }
    name.split('.').all(|label| !label.is_empty() && !label.starts_with('-') && !label.ends_with('-'))
}

/// Always HTTPS, also where Steam offers plain HTTP.
fn cloud_https_url(use_https: bool, host: &str, path: &str) -> Result<reqwest::Url, String> {
    if !use_https {
        tracing::debug!("Steam Cloud offered plain HTTP for {host}; using HTTPS");
    }
    if !is_valid_cloud_host(host) {
        return Err("Invalid Steam Cloud host".into());
    }
    if !path.starts_with('/') || path.contains('\\') || path.chars().any(|c| c.is_control()) {
        return Err("Invalid Steam Cloud URL path".into());
    }
    let parsed = reqwest::Url::parse(&format!("https://{host}{path}")).map_err(|e| format!("Invalid Steam Cloud URL: {e}"))?;
    if parsed.scheme() != "https" || !parsed.username().is_empty() || parsed.password().is_some() || parsed.host_str().is_none_or(|h| h.is_empty()) {
        return Err("Invalid Steam Cloud HTTPS URL".into());
    }
    Ok(parsed)
}

fn verify_cloud_download_bytes(r: &CCloudClientFileDownloadResponse, mut data: Vec<u8>) -> Result<(Vec<u8>, Vec<u8>), String> {
    if r.sha_file().len() != 20 {
        return Err("Steam Cloud file is missing a 20-byte SHA-1 checksum".into());
    }
    // Compressed files come as a one-file ZIP.
    if r.file_size() != r.raw_file_size() && data.starts_with(b"PK") {
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(data)).map_err(|e| e.to_string())?;
        let entry = zip.by_index(0).map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        std::io::Read::read_to_end(&mut std::io::Read::take(entry, MAX_CLOUD_UNCOMPRESSED_BYTES + 1), &mut out).map_err(|e| e.to_string())?;
        if out.len() as u64 > MAX_CLOUD_UNCOMPRESSED_BYTES {
            return Err("Decompressed Steam Cloud file exceeds size limit".into());
        }
        data = out;
    }
    let sha = sha1(&data);
    if sha.as_slice() != r.sha_file() {
        return Err("The downloaded file didn't match Steam's checksum".into());
    }
    Ok((data, sha))
}

/// Upload the file body to wherever Steam said, block by block.
async fn send_blocks(b: &CCloudClientBeginFileUploadResponse, data: &[u8]) -> Result<(), String> {
    for block in &b.block_requests {
        let url = cloud_https_url(block.use_https(), block.url_host(), block.url_path())?;
        // Steam's EHTTPMethod: 3 POST, 4 PUT.
        let mut req = match block.http_method() {
            3 => http().post(url),
            _ => http().put(url),
        };
        for h in &block.request_headers {
            req = req.header(h.name(), h.value());
        }
        let body = if !block.explicit_body_data().is_empty() {
            block.explicit_body_data().to_vec()
        } else {
            let start = block.block_offset() as usize;
            let end = start.saturating_add(block.block_length() as usize).min(data.len());
            data.get(start..end).ok_or("bad block range")?.to_vec()
        };
        let resp = req.body(body).send().await.map_err(|e| e.to_string())?;
        if resp.url().scheme() != "https" {
            return Err("Refusing non-HTTPS Steam Cloud upload redirect".into());
        }
        if !resp.status().is_success() {
            return Err(format!("upload answered {}", resp.status()));
        }
    }
    Ok(())
}

fn http() -> &'static reqwest::Client {
    static HTTP: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
    HTTP.get_or_init(|| {
        reqwest::Client::builder()
            .timeout(Duration::from_secs(120))
            .https_only(true)
            .redirect(reqwest::redirect::Policy::custom(|attempt| {
                if attempt.previous().len() >= 5 {
                    attempt.error("too many redirects")
                } else if attempt.url().scheme() != "https" {
                    attempt.error("refusing non-HTTPS redirect")
                } else {
                    attempt.follow()
                }
            }))
            .build()
            .unwrap_or_default()
    })
}

/// A server without TLS, and the first bytes that somebody sends to it.
#[cfg(test)]
pub(crate) async fn first_bytes_sent() -> (std::net::SocketAddr, tokio::task::JoinHandle<Vec<u8>>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let first = tokio::spawn(async move {
        let mut sent = vec![0; 1024];
        let got = async {
            let (mut socket, _) = listener.accept().await?;
            let got = tokio::io::AsyncReadExt::read(&mut socket, &mut sent).await?;
            tokio::io::AsyncWriteExt::write_all(&mut socket, b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\ntest").await?;
            Ok::<_, std::io::Error>(got)
        };
        let got = tokio::time::timeout(Duration::from_secs(5), got).await.map_or(0, |r| r.unwrap_or(0));
        sent.truncate(got);
        sent
    });
    (addr, first)
}

#[cfg(test)]
mod https_tests {
    use super::*;

    #[test]
    fn cloud_files_are_exclusive_and_uploads_detect_changed_content() {
        let root = tempfile::tempdir().unwrap();
        let a = cloud_temp(root.path()).unwrap();
        let b = cloud_temp(root.path()).unwrap();
        assert_ne!(a.path(), b.path());
        std::fs::write(a.path(), b"one").unwrap();
        let (sha, size) = hash_local(a.path()).unwrap();
        assert_eq!(size, 3);
        assert!(read_for_upload(a.path(), &sha).is_ok());
        backup_into(root.path(), "slots/a.sav", a.path()).unwrap();
        std::fs::write(a.path(), b"two").unwrap();
        assert!(read_for_upload(a.path(), &sha).is_err());
        backup_into(root.path(), "slots_a.sav", a.path()).unwrap();
        assert!(backup_into(root.path(), "slots/a.sav", a.path()).is_err());
        assert_eq!(std::fs::read(root.path().join("slots/a.sav")).unwrap(), b"one");
        assert_eq!(std::fs::read(root.path().join("slots_a.sav")).unwrap(), b"two");
    }

    #[test]
    fn partial_batch_and_completion_errors_reach_caller() {
        assert_eq!(finish_batch(vec![1], vec![], Ok(())).unwrap(), [1]);
        assert!(finish_batch(vec![1], vec!["missing save".into()], Ok(())).is_err());
        assert!(finish_batch(vec![1], vec![], Err("timeout".into())).is_err());
    }

    #[tokio::test]
    async fn download_caps_announced_and_chunked_bodies() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        for (response, allowed) in [
            ("Content-Length: 4\r\n\r\n", false),
            ("Transfer-Encoding: chunked\r\n\r\n2\r\nab\r\n2\r\ncd\r\n0\r\n\r\n", false),
            ("Content-Length: 3\r\n\r\nabc", true),
        ] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let server = tokio::spawn(async move {
                let (mut stream, _) = listener.accept().await.unwrap();
                stream.read(&mut [0; 4096]).await.unwrap();
                stream.write_all(format!("HTTP/1.1 200 OK\r\n{response}").as_bytes()).await.unwrap();
            });
            let response = reqwest::Client::builder().no_proxy().build().unwrap().get(format!("http://{addr}")).send().await.unwrap();
            let result = bounded_body(response, 3).await;
            if allowed {
                assert_eq!(result.unwrap(), b"abc");
            } else {
                assert!(result.unwrap_err().contains("size limit"));
            }
            server.await.unwrap();
        }
    }

    #[test]
    fn send_blocks_refuses_plaintext_http() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(async {
            let (addr, first) = first_bytes_sent().await;

            let resp = CCloudClientBeginFileUploadResponse {
                block_requests: vec![ClientCloudFileUploadBlockDetails {
                    url_host: Some(addr.to_string()),
                    url_path: Some("/upload".into()),
                    use_https: Some(false),
                    http_method: Some(4),
                    explicit_body_data: Some(b"secret-save".to_vec()),
                    request_headers: vec![client_cloud_file_upload_block_details::HttpHeaders {
                        name: Some("Authorization".into()),
                        value: Some("Bearer top-secret".into()),
                    }],
                    ..Default::default()
                }],
                ..Default::default()
            };
            let res = send_blocks(&resp, b"secret-save").await;
            let first = first.await.unwrap();

            // A server without TLS can't take the save, and sees neither it nor the headers.
            assert!(res.is_err(), "an upload that should be HTTPS was accepted without TLS");
            assert_eq!(first.first(), Some(&0x16), "not a TLS handshake: {:?}", String::from_utf8_lossy(&first));
        });
    }

    #[test]
    fn cloud_download_requires_https_and_mandatory_20_byte_sha1() {
        assert!(cloud_https_url(true, "steamcloud-usw2.storage.googleapis.com", "/upload/1").is_ok());
        assert_eq!(cloud_https_url(false, "steamcloud-usw2.storage.googleapis.com", "/upload/1").unwrap().scheme(), "https");
        assert!(cloud_https_url(false, "user@evil.com", "/upload/1").is_err());
        assert!(cloud_https_url(true, "user@evil.com", "/upload/1").is_err());
        assert!(cloud_https_url(true, "evil.com/extra", "/upload/1").is_err());
        assert!(cloud_https_url(true, "steamcloud.local", "relative/path").is_err());

        let body = b"savegame-slot-1".to_vec();
        let good_sha = sha1(&body);

        let empty_sha_resp = CCloudClientFileDownloadResponse {
            file_size: Some(body.len() as u32),
            raw_file_size: Some(body.len() as u32),
            sha_file: Some(Vec::new()),
            use_https: Some(true),
            ..Default::default()
        };
        assert!(verify_cloud_download_bytes(&empty_sha_resp, body.clone()).is_err());

        let short_sha_resp = CCloudClientFileDownloadResponse {
            sha_file: Some(good_sha[..19].to_vec()),
            ..empty_sha_resp.clone()
        };
        assert!(verify_cloud_download_bytes(&short_sha_resp, body.clone()).is_err());

        let mut wrong_sha = good_sha.clone();
        wrong_sha[0] ^= 0xff;
        let mismatch_resp = CCloudClientFileDownloadResponse {
            sha_file: Some(wrong_sha),
            ..empty_sha_resp.clone()
        };
        assert!(verify_cloud_download_bytes(&mismatch_resp, body.clone()).is_err());

        let ok_resp = CCloudClientFileDownloadResponse {
            sha_file: Some(good_sha.clone()),
            ..empty_sha_resp
        };
        let (out_data, out_sha) = verify_cloud_download_bytes(&ok_resp, body.clone()).unwrap();
        assert_eq!(out_data, body);
        assert_eq!(out_sha, good_sha);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_double_slash_names_match() {
        assert_eq!(clean_name("%WinAppDataLocal%KnightsEnd/Saved/SaveGames//Save02.sav"), "%WinAppDataLocal%KnightsEnd/Saved/SaveGames/Save02.sav");
        assert_eq!(clean_name("profile.dat"), "profile.dat");
        assert_eq!(clean_name("a///b"), "a/b");
    }

    #[test]
    fn rule_folders_have_single_slashes() {
        assert_eq!(rule_dir(r"KnightsEnd\Saved\SaveGames\"), "KnightsEnd/Saved/SaveGames");
        assert_eq!(rule_dir("/Saves/"), "Saves");
        assert_eq!(rule_dir(""), "");
    }

    #[test]
    fn decides_like_steam() {
        // Never synced: missing locally -> download; only local -> upload.
        assert_eq!(decide(None, Some("a"), None), Plan::Download);
        assert_eq!(decide(Some("a"), None, None), Plan::Upload);
        // Deleted in the cloud: a copy here stays here until it changes.
        assert_eq!(decide(Some("a"), None, Some("a")), Plan::Skip);
        assert_eq!(decide(Some("b"), None, Some("a")), Plan::Upload);
        // Changed only in the cloud / only here.
        assert_eq!(decide(Some("a"), Some("b"), Some("a")), Plan::Download);
        assert_eq!(decide(Some("b"), Some("a"), Some("a")), Plan::Upload);
        // Changed in both, or no record: ask.
        assert_eq!(decide(Some("b"), Some("c"), Some("a")), Plan::Conflict);
        assert_eq!(decide(Some("b"), Some("c"), None), Plan::Conflict);
        assert_eq!(decide(Some("a"), Some("a"), None), Plan::Same);
    }

    #[test]
    fn matches_patterns_and_paths() {
        assert!(glob("*.sav", "slot1.SAV"));
        assert!(glob("save?.dat", "save3.dat"));
        assert!(!glob("*.sav", "slot1.bak"));
        let cfg = CloudConfig {
            quota: 1000,
            max_files: 10,
            save_files: vec![model::SaveRule { root: "GameInstall".into(), path: "saves".into(), pattern: "*.sav".into(), recursive: false }],
            ..Default::default()
        };
        let t = Target { app_id: 10, steam_id: 76561197960265729, install_dir: PathBuf::from("C:/Games/X"), steam_root: Some(PathBuf::from("C:/Steam")), config: Some(cfg), cell_id: 0, prefix_user: None };
        assert_eq!(t.local_path("%GameInstall%saves/a.sav").unwrap(), PathBuf::from("C:/Games/X").join("saves").join("a.sav"));
        assert_eq!(t.local_path("profile.dat").unwrap(), PathBuf::from("C:/Steam/userdata/1/10/remote/profile.dat"));
        assert_eq!(t.expand("{Steam3AccountID}/x"), "1/x");
    }

    #[test]
    fn enforces_save_rules_and_rejects_traversal() {
        let base_target = |config| Target {
            app_id: 10,
            steam_id: 76561197960265729, // account = 1
            install_dir: PathBuf::from("/tmp/sir-cloud-game"),
            steam_root: Some(PathBuf::from("/tmp/sir-cloud-steam")),
            config,
            cell_id: 0,
            prefix_user: None,
        };

        // No config or empty save_files: reject all %Root% prefixes, allow plain remote_dir files.
        let t_none = base_target(None);
        assert!(t_none.local_path("%GameInstall%version.dll").is_none());
        assert!(t_none.local_path("profile.dat").is_some());
        assert!(t_none.local_path("../escape.dat").is_none());
        assert!(t_none.local_path("").is_none());

        let t_empty = base_target(Some(CloudConfig { quota: 1000, max_files: 10, save_files: vec![], ..Default::default() }));
        assert!(t_empty.local_path("%GameInstall%saves/a.sav").is_none());

        // Configured rules: enforce canonical root, rule_dir prefix, recursive flag, and glob pattern.
        let cfg = CloudConfig {
            quota: 1000,
            max_files: 10,
            save_files: vec![
                model::SaveRule { root: "GameInstall".into(), path: "Saves/{Steam3AccountID}".into(), pattern: "*.sav".into(), recursive: false },
                model::SaveRule { root: "GameInstall".into(), path: "Profiles".into(), pattern: "*.cfg".into(), recursive: true },
            ],
            ..Default::default()
        };
        let t_ruled = base_target(Some(cfg));
        assert_eq!(
            t_ruled.local_path("%GameInstall%Saves/1/slot1.sav").unwrap(),
            PathBuf::from("/tmp/sir-cloud-game/Saves/1/slot1.sav")
        );
        assert_eq!(
            t_ruled.local_path("%GameInstall%Saves/{Steam3AccountID}/slot1.sav").unwrap(),
            PathBuf::from("/tmp/sir-cloud-game/Saves/1/slot1.sav")
        );
        assert_eq!(
            t_ruled.local_path("%GameInstall%Profiles/deep/sub/user.cfg").unwrap(),
            PathBuf::from("/tmp/sir-cloud-game/Profiles/deep/sub/user.cfg")
        );
        assert!(t_ruled.local_path("%GameInstall%version.dll").is_none());
        assert!(t_ruled.local_path("%GameInstall%Saves/1/evil.dll").is_none());
        assert!(t_ruled.local_path("%GameInstall%Saves/1/sub/slot1.sav").is_none());
        assert!(t_ruled.local_path("%GameInstall%Saves/2/slot1.sav").is_none());
        assert!(t_ruled.local_path("%GameInstall%Saves/1/../slot1.sav").is_none());
        assert!(t_ruled.local_path("%LinuxHome%.bashrc").is_none());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn gates_windows_and_mac_roots_unless_proton_prefix_is_set() {
        let mut t = Target {
            app_id: 10,
            steam_id: 76561197960265729,
            install_dir: PathBuf::from("/tmp/sir-cloud-game"),
            steam_root: Some(PathBuf::from("/tmp/sir-cloud-steam")),
            config: None,
            cell_id: 0,
            prefix_user: None,
        };
        assert!(t.root_dir("WinAppDataRoaming").is_none());
        assert!(t.root_dir("WinMyDocuments").is_none());
        assert!(t.root_dir("MacAppSupport").is_none());
        assert!(t.root_dir("LinuxXdgConfigHome").is_some());

        t.prefix_user = Some(PathBuf::from("/tmp/pfx/drive_c/users/steamuser"));
        assert_eq!(
            t.root_dir("WinAppDataRoaming").unwrap(),
            PathBuf::from("/tmp/pfx/drive_c/users/steamuser/AppData/Roaming")
        );
        assert!(t.root_dir("LinuxXdgConfigHome").is_none());
        assert!(t.root_dir("MacAppSupport").is_none());
        assert_eq!(t.root_dir("GameInstall").unwrap(), PathBuf::from("/tmp/sir-cloud-game"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn resolves_linux_root_overrides_for_native_games_only() {
        let cfg = CloudConfig {
            quota: 10_000_000,
            max_files: 100,
            save_files: vec![model::SaveRule {
                root: "WinAppDataLocalLow".into(),
                path: "Team Cherry/Hollow Knight".into(),
                pattern: "*.dat".into(),
                recursive: false,
            }],
            root_overrides: vec![model::RootOverride {
                root: "WinAppDataLocalLow".into(),
                os: "Linux".into(),
                os_compare: "=".into(),
                use_instead: "LinuxXdgConfigHome".into(),
                add_path: String::new(),
                path_transforms: vec![model::PathTransform {
                    find: "Team Cherry/Hollow Knight".into(),
                    replace: "unity3d/Team Cherry/Hollow Knight".into(),
                }],
            }],
        };

        let mut t = Target {
            app_id: 367520,
            steam_id: 76561197960265729,
            install_dir: PathBuf::from("/tmp/hk"),
            steam_root: Some(PathBuf::from("/tmp/steam")),
            config: Some(cfg),
            cell_id: 0,
            prefix_user: None,
        };
        let xdg_cfg = directories::BaseDirs::new().unwrap().config_dir().to_path_buf();
        assert_eq!(
            t.local_path("%WinAppDataLocalLow%Team Cherry/Hollow Knight/user1.dat").unwrap(),
            xdg_cfg.join("unity3d").join("Team Cherry").join("Hollow Knight").join("user1.dat")
        );

        // Proton games must ignore Linux rootoverrides and use the prefix Windows path.
        t.prefix_user = Some(PathBuf::from("/tmp/pfx/drive_c/users/steamuser"));
        assert_eq!(
            t.local_path("%WinAppDataLocalLow%Team Cherry/Hollow Knight/user1.dat").unwrap(),
            PathBuf::from("/tmp/pfx/drive_c/users/steamuser/AppData/LocalLow/Team Cherry/Hollow Knight/user1.dat")
        );
    }

    fn override_target(ro: model::RootOverride, install_dir: PathBuf) -> Target {
        Target {
            app_id: 10,
            steam_id: 76561197960265729,
            install_dir,
            steam_root: None,
            config: Some(CloudConfig { root_overrides: vec![ro], ..Default::default() }),
            cell_id: 0,
            prefix_user: None,
        }
    }

    fn transform(find: &str, replace: &str) -> model::PathTransform {
        model::PathTransform { find: find.into(), replace: replace.into() }
    }

    #[test]
    fn applies_path_transforms_and_add_path() {
        let ro = |add_path: &str, transforms| model::RootOverride { add_path: add_path.into(), path_transforms: transforms, ..Default::default() };
        let t = override_target(ro("", vec![]), PathBuf::new());
        let apply = |ro: &model::RootOverride, sub: &str| t.apply_override_path(ro, sub);

        assert_eq!(apply(&ro("", vec![transform("a/b", "x")]), "A/B"), "x");
        assert_eq!(apply(&ro("", vec![transform("a", "x")]), "a/b/c"), "x/b/c");
        assert_eq!(apply(&ro("", vec![transform("a", "")]), "a/b"), "b");
        assert_eq!(apply(&ro("", vec![transform("ab", "x")]), "abc/d"), "abc/d");
        assert_eq!(apply(&ro("", vec![transform("", "pre")]), "a/b"), "pre/a/b");
        assert_eq!(apply(&ro("", vec![transform("", "pre")]), ""), "pre");
        assert_eq!(apply(&ro("extra", vec![transform("", "pre")]), "a"), "extra/pre/a");
        assert_eq!(apply(&ro("extra", vec![]), ""), "extra");
    }

    #[test]
    fn compares_override_os() {
        let ro = |os: &str, cmp: &str| model::RootOverride { os: os.into(), os_compare: cmp.into(), ..Default::default() };
        let on_linux = cfg!(target_os = "linux");
        assert!(override_matches_current_os(&ro("", "=")));
        assert_eq!(override_matches_current_os(&ro("Linux", "=")), on_linux);
        assert_eq!(override_matches_current_os(&ro("linux", "")), on_linux);
        assert_eq!(override_matches_current_os(&ro("Linux", "!=")), !on_linux);
        assert!(!override_matches_current_os(&ro("Linux", "<")));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn scans_local_files_through_root_overrides() {
        let dir = std::env::temp_dir().join(format!("sir-cloud-scan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("unity/Team/1")).unwrap();
        std::fs::write(dir.join("unity/Team/1/save.dat"), b"x").unwrap();
        std::fs::write(dir.join("unity/Team/1/skip.txt"), b"x").unwrap();

        let ro = model::RootOverride {
            root: "WinAppDataLocalLow".into(),
            os: "Linux".into(),
            os_compare: "=".into(),
            use_instead: "GameInstall".into(),
            path_transforms: vec![transform("Team/{Steam3AccountID}", "unity/Team/{Steam3AccountID}")],
            ..Default::default()
        };
        let mut t = override_target(ro, dir.clone());
        t.steam_root = Some(dir.join("steam"));
        t.config.as_mut().unwrap().save_files =
            vec![model::SaveRule { root: "WinAppDataLocalLow".into(), path: "Team/{Steam3AccountID}".into(), pattern: "*.dat".into(), recursive: false }];

        let found = t.scan_local();
        let expected = dir.join("unity/Team/1/save.dat");
        assert_eq!(found.get("%WinAppDataLocalLow%Team/1/save.dat"), Some(&expected));
        assert_eq!(t.local_path("%WinAppDataLocalLow%Team/1/save.dat"), Some(expected));
        assert_eq!(found.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn rejects_intermediate_symlinks_under_save_root() {
        let root = std::env::temp_dir().join(format!("sir-cloud-sym-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let game = root.join("game");
        let outside = root.join("outside");
        std::fs::create_dir_all(&game).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, game.join("saves")).unwrap();

        let t = Target {
            app_id: 10,
            steam_id: 76561197960265729,
            install_dir: game,
            steam_root: Some(root.join("steam")),
            config: Some(CloudConfig {
                quota: 1000,
                max_files: 10,
                save_files: vec![model::SaveRule { root: "GameInstall".into(), path: "saves".into(), pattern: "*.sav".into(), recursive: false }],
                ..Default::default()
            }),
            cell_id: 0,
            prefix_user: None,
        };
        assert!(t.local_path("%GameInstall%saves/slot1.sav").is_none());
        assert!(prepare_parent_under_root(&t.install_dir, &["saves".into(), "slot1.sav".into()]).is_err());
        let sym_file = outside.join("real.txt");
        std::fs::write(&sym_file, b"secret").unwrap();
        std::os::unix::fs::symlink(&sym_file, t.install_dir.join("link.sav")).unwrap();
        assert!(backup(&t, "link.sav", &t.install_dir.join("link.sav"), 1).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }
}
