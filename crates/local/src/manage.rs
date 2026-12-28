//! Managing installed games: installed depots / DLC, file verification, uninstall.
//!
//! Verification uses the depot manifests Steam keeps in `<steam>/depotcache`
//! (`<depot>_<manifest>.manifest`). Each lists every file with its size and
//! SHA-1, so we can check an install without any network access.

use model::{AppId, InstallState, InstalledGame};
use prost::Message;
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use sha2::Sha256;
use std::collections::HashSet;
use std::fs;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

#[path = "move_journal.rs"]
mod journal;
use journal::Journal;
pub use journal::{CutOffMove, cut_off_moves};

/// A depot listed under `InstalledDepots` in an app manifest.
#[derive(Debug, Clone)]
pub struct InstalledDepot {
    pub depot: u32,
    pub manifest: u64,
    pub size: u64,
    /// Set when the depot belongs to a DLC.
    pub dlc_app: Option<AppId>,
}

fn manifest_file(game: &InstalledGame) -> PathBuf {
    game.library.join("steamapps").join(format!("appmanifest_{}.acf", game.app_id))
}

pub fn installed_depots(game: &InstalledGame) -> Vec<InstalledDepot> {
    static CACHE: std::sync::Mutex<Option<std::collections::HashMap<PathBuf, (Option<std::time::SystemTime>, u64, Vec<InstalledDepot>)>>> = std::sync::Mutex::new(None);
    cached_read(&CACHE, &manifest_file(game), parse_installed_depots)
}

fn parse_installed_depots(text: Option<String>) -> Vec<InstalledDepot> {
    let Some(doc) = text.and_then(|t| vdf::parse(&t).ok()) else { return Vec::new() };
    let Some(depots) = doc.path(&["AppState", "InstalledDepots"]) else { return Vec::new() };
    depots
        .iter()
        .filter_map(|(id, v)| {
            let o = v.as_obj()?;
            Some(InstalledDepot {
                depot: id.parse().ok()?,
                manifest: o.u64("manifest")?,
                size: o.u64("size").unwrap_or(0),
                dlc_app: o.u64("dlcappid").map(|v| v as AppId),
            })
        })
        .collect()
}

/// DLC app ids that have content installed for this game.
pub fn installed_dlc(game: &InstalledGame) -> Vec<AppId> {
    let mut v: Vec<AppId> = installed_depots(game).into_iter().filter_map(|d| d.dlc_app).collect();
    v.sort();
    v.dedup();
    v
}

#[derive(Debug, Clone)]
pub struct FileEntry {
    pub path: String,
    pub size: u64,
    pub sha1: Vec<u8>,
}

const PAYLOAD_MAGIC: u32 = 0x71F6_17D0;
const METADATA_MAGIC: u32 = 0x1F48_12BE;
const SIGNATURE_MAGIC: u32 = 0x1B81_B817;
const END_MAGIC: u32 = 0x32C4_15AB;

/// Parse a depot manifest. Returns `None` if filenames are encrypted
/// (Steam stores those decrypted, so this is rare).
pub fn read_manifest(data: &[u8]) -> Result<Option<Vec<FileEntry>>, String> {
    let mut pos = 0;
    let mut payload = None;
    let mut encrypted = false;
    let u32_at = |p: usize| data.get(p..p + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()));
    while let Some(magic) = u32_at(pos) {
        pos += 4;
        if magic == END_MAGIC {
            break;
        }
        let len = u32_at(pos).ok_or("truncated manifest")? as usize;
        pos += 4;
        let body = data.get(pos..pos + len).ok_or("truncated manifest section")?;
        pos += len;
        match magic {
            PAYLOAD_MAGIC => payload = Some(proto::ContentManifestPayload::decode(body).map_err(|e| e.to_string())?),
            METADATA_MAGIC => {
                encrypted = proto::ContentManifestMetadata::decode(body).map(|m| m.filenames_encrypted()).unwrap_or(false);
            }
            SIGNATURE_MAGIC => {}
            other => return Err(format!("unknown manifest section {other:#x}")),
        }
    }
    if encrypted {
        return Ok(None);
    }
    let payload = payload.ok_or("manifest has no file list")?;
    const DIRECTORY: u32 = 64;
    Ok(Some(
        payload
            .mappings
            .into_iter()
            .filter(|m| m.flags() & DIRECTORY == 0 && m.linktarget().is_empty())
            .map(|m| FileEntry { path: m.filename().replace('\\', "/"), size: m.size(), sha1: m.sha_content().to_vec() })
            .collect(),
    ))
}

/// Shared progress for a running verification.
#[derive(Debug, Default)]
pub struct Progress {
    pub total_bytes: AtomicU64,
    pub done_bytes: AtomicU64,
    pub cancel: AtomicBool,
}

impl Progress {
    pub fn fraction(&self) -> f32 {
        let total = self.total_bytes.load(Ordering::Relaxed).max(1);
        self.done_bytes.load(Ordering::Relaxed) as f32 / total as f32
    }
}

#[derive(Debug, Clone, Default)]
pub struct VerifyReport {
    pub files: usize,
    pub ok: usize,
    pub missing: Vec<String>,
    pub corrupt: Vec<String>,
    /// Depots whose manifest isn't on disk (needs the downloader to fetch it).
    pub unchecked_depots: Vec<u32>,
    pub cancelled: bool,
}

impl VerifyReport {
    pub fn healthy(&self) -> bool {
        self.missing.is_empty() && self.corrupt.is_empty()
    }
}

/// Hash every file of every installed depot and compare with the manifests.
pub fn verify(steam_root: &Path, game: &InstalledGame, progress: &Progress) -> VerifyReport {
    let mut report = VerifyReport::default();
    let mut work: Vec<FileEntry> = Vec::new();
    for d in installed_depots(game) {
        let path = steam_root.join("depotcache").join(format!("{}_{}.manifest", d.depot, d.manifest));
        match fs::read(&path).map_err(|e| e.to_string()).and_then(|b| read_manifest(&b)) {
            Ok(Some(files)) => work.extend(files),
            Ok(None) | Err(_) => report.unchecked_depots.push(d.depot),
        }
    }
    work.sort_by(|a, b| a.path.cmp(&b.path));
    work.dedup_by(|a, b| a.path == b.path);
    progress.total_bytes.store(work.iter().map(|f| f.size).sum(), Ordering::Relaxed);
    report.files = work.len();

    let canon_install = ensure_real_dir(&game.install_dir, "install_dir").ok();
    let mut buf = vec![0u8; 256 * 1024];
    for f in work {
        if progress.cancel.load(Ordering::Relaxed) {
            report.cancelled = true;
            break;
        }
        let Ok(rel) = validate_rel_path(&f.path) else {
            report.corrupt.push(f.path);
            progress.done_bytes.fetch_add(f.size, Ordering::Relaxed);
            continue;
        };
        let Some(ref canon_root) = canon_install else {
            report.corrupt.push(f.path);
            progress.done_bytes.fetch_add(f.size, Ordering::Relaxed);
            continue;
        };
        let Ok(full) = resolve_inside_no_symlinks(&game.install_dir, canon_root, &rel) else {
            report.corrupt.push(f.path);
            progress.done_bytes.fetch_add(f.size, Ordering::Relaxed);
            continue;
        };
        let Ok(meta_pre) = fs::symlink_metadata(&full) else {
            report.missing.push(f.path);
            progress.done_bytes.fetch_add(f.size, Ordering::Relaxed);
            continue;
        };
        if crate::is_symlink_or_reparse(&meta_pre) || !meta_pre.is_file() {
            report.corrupt.push(f.path);
            progress.done_bytes.fetch_add(f.size, Ordering::Relaxed);
            continue;
        }
        let Ok(mut file) = fs::File::open(&full) else {
            report.missing.push(f.path);
            progress.done_bytes.fetch_add(f.size, Ordering::Relaxed);
            continue;
        };
        let Ok(fmeta) = file.metadata() else {
            report.corrupt.push(f.path);
            progress.done_bytes.fetch_add(f.size, Ordering::Relaxed);
            continue;
        };
        if !fmeta.is_file() || fmeta.len() != f.size {
            report.corrupt.push(f.path);
            progress.done_bytes.fetch_add(f.size, Ordering::Relaxed);
            continue;
        }
        let mut hasher = Sha1::new();
        loop {
            match file.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    hasher.update(&buf[..n]);
                    progress.done_bytes.fetch_add(n as u64, Ordering::Relaxed);
                }
                Err(_) => break,
            }
        }
        if f.sha1.is_empty() || hasher.finalize().as_slice() == f.sha1.as_slice() {
            report.ok += 1;
        } else {
            report.corrupt.push(f.path);
        }
    }
    report
}

/// Where Aurora keeps what downloads of an app have left in its folder that
/// didn't get to their end.
pub fn download_traces(library: &Path, app_id: AppId) -> PathBuf {
    library.join("steamapps").join(format!(".aurora-download-{app_id}.json"))
}

/// Several games can share a folder: Half-Life and Counter-Strike do.
/// shortcut: the depot manifests say which files belong to which game; with
/// them one game could go and leave the others.
pub const SAME_FOLDER: &str = "Another installed game is in the same folder, so Aurora can't uninstall or move this one alone. Use the official Steam client.";

/// Whether another app of the library is installed in `dir`, the folder of this one.
pub fn shares_folder(library: &Path, app_id: AppId, dir: &Path) -> bool {
    crate::scan_apps(library).into_iter().any(|g| g.app_id != app_id && crate::same_path(&g.install_dir, dir))
}

fn alone_in_folder(game: &InstalledGame) -> Result<(), String> {
    if shares_folder(&game.library, game.app_id, &game.install_dir) { Err(SAME_FOLDER.into()) } else { Ok(()) }
}

/// Delete a game's files and its app manifest. Refuses anything that isn't
/// a folder inside `<library>/steamapps/common`, or `music` for a soundtrack,
/// and a folder that another game is in as well.
pub fn uninstall(game: &InstalledGame) -> Result<(), String> {
    uninstall_with(game, &Progress::default())
}

/// Uninstall file by file, counting deleted bytes in `progress` (run it
/// off the UI thread: a big game takes a while).
pub fn uninstall_with(game: &InstalledGame, progress: &Progress) -> Result<(), String> {
    let common = game.library.join("steamapps").join(crate::content_folder(&game.install_dir));
    let dir = &game.install_dir;
    crate::validate_common_child(&common, dir)?;
    alone_in_folder(game)?;

    match fs::symlink_metadata(&common) {
        Ok(cm) => {
            if crate::is_symlink_or_reparse(&cm) || !cm.is_dir() {
                return Err(format!("refusing to delete {}: {} is not a real directory", dir.display(), common.display()));
            }
            match fs::symlink_metadata(dir) {
                Ok(dm) if crate::is_symlink_or_reparse(&dm) => {
                    // Never walk or recurse into a symlink/junction target: unlink only the link itself.
                    crate::unlink_symlink_or_junction(dir, &dm)
                        .map_err(|e| format!("could not unlink {}: {e}", dir.display()))?;
                }
                Ok(dm) if dm.is_dir() => {
                    let canon_common = common
                        .canonicalize()
                        .map_err(|e| format!("could not resolve {}: {e}", common.display()))?;
                    let canon_dir = dir
                        .canonicalize()
                        .map_err(|e| format!("could not resolve {}: {e}", dir.display()))?;
                    if canon_dir == canon_common || canon_dir.parent() != Some(canon_common.as_path()) {
                        return Err(format!(
                            "refusing to delete {}: canonical path escapes {}",
                            dir.display(),
                            common.display()
                        ));
                    }

                    // List the files first, so the total is known before deleting.
                    let mut files = Vec::new();
                    let mut stack = vec![dir.clone()];
                    while let Some(d) = stack.pop() {
                        let Ok(dm) = fs::symlink_metadata(&d) else { continue };
                        if crate::is_symlink_or_reparse(&dm) || !dm.is_dir() {
                            continue;
                        }
                        let Ok(entries) = fs::read_dir(&d) else { continue };
                        for e in entries.flatten() {
                            let p = e.path();
                            let Ok(em) = fs::symlink_metadata(&p) else { continue };
                            if crate::is_symlink_or_reparse(&em) {
                                files.push((p, 0, true));
                            } else if em.is_dir() {
                                stack.push(p);
                            } else {
                                files.push((p, em.len(), false));
                            }
                        }
                    }
                    progress.total_bytes.store(files.iter().map(|f| f.1).sum::<u64>().max(1), Ordering::Relaxed);
                    for (path, size, is_link) in files {
                        if is_link {
                            if let Ok(m) = fs::symlink_metadata(&path)
                                && crate::is_symlink_or_reparse(&m)
                            {
                                let _ = crate::unlink_symlink_or_junction(&path, &m);
                            }
                        } else if fs::remove_file(&path).is_err() {
                            // Read-only files: clear the flag (only if not a symlink) and try again.
                            if let Ok(m) = fs::symlink_metadata(&path)
                                && !crate::is_symlink_or_reparse(&m)
                            {
                                let mut perms = m.permissions();
                                #[allow(clippy::permissions_set_readonly_false)]
                                perms.set_readonly(false);
                                let _ = fs::set_permissions(&path, perms);
                                let _ = fs::remove_file(&path);
                            }
                        }
                        progress.done_bytes.fetch_add(size, Ordering::Relaxed);
                    }
                    fs::remove_dir_all(dir).map_err(|e| format!("could not delete {}: {e}", dir.display()))?;
                }
                Ok(_) => {
                    return Err(format!("refusing to delete {}: not a directory", dir.display()));
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(format!("could not inspect {}: {e}", dir.display())),
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("could not inspect {}: {e}", common.display())),
    }

    let manifest = manifest_file(game);
    if fs::symlink_metadata(&manifest).is_ok() {
        fs::remove_file(&manifest).map_err(|e| format!("could not delete {}: {e}", manifest.display()))?;
    }
    let _ = fs::remove_file(download_traces(&game.library, game.app_id));
    Ok(())
}

/// Metadata written to `aurora-backup.json` inside an Aurora game backup folder.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BackupManifest {
    pub version: u32,
    pub app_id: AppId,
    pub name: String,
    pub install_dir: String,
    pub build_id: u64,
    pub created_at: u64,
    pub total_bytes: u64,
    pub appmanifest: String,
    pub appmanifest_sha256: String,
    #[serde(default)]
    pub dirs: Vec<String>,
    pub files: Vec<BackupFile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub appworkshop: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub appworkshop_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub workshop_dirs: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub workshop_files: Vec<BackupFile>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<BackupLink>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub workshop_links: Vec<BackupLink>,
}

/// A link recorded in [`BackupManifest`]. It is only written down there, so
/// that a backup also fits on a drive that can't hold links.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BackupLink {
    pub path: String,
    pub target: String,
}

/// Single file entry recorded in [`BackupManifest`].
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BackupFile {
    pub path: String,
    pub size: u64,
    pub sha256: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub executable: bool,
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// Summary returned by [`inspect_backup`] without copying or walking all game files for Aurora backups.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupInfo {
    pub app_id: AppId,
    pub name: String,
    pub install_dir: String,
    pub build_id: u64,
    pub total_bytes: u64,
    pub is_aurora: bool,
    pub file_count: usize,
}

#[derive(Debug, Clone)]
pub struct MoveReport {
    pub app_id: AppId,
    pub from_library: PathBuf,
    pub to_library: PathBuf,
    pub new_install_dir: PathBuf,
    pub bytes_moved: u64,
    pub files_moved: usize,
    pub workshop_moved: bool,
    pub used_rename: bool,
    /// Each library has a prefix of the game, see [`prefix_moves`].
    pub prefix_stayed: bool,
    /// The game uses a prefix now that was in the new library before.
    pub other_prefix: bool,
    /// Why some of the old files are still there, although the game has moved.
    pub left_behind: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct BackupReport {
    pub app_id: AppId,
    pub backup_dir: PathBuf,
    pub manifest_path: PathBuf,
    pub bytes_copied: u64,
    pub files_copied: usize,
}

#[derive(Debug, Clone)]
pub struct RestoreReport {
    pub app_id: AppId,
    pub name: String,
    pub library: PathBuf,
    pub install_dir: PathBuf,
    pub bytes_restored: u64,
    pub files_restored: usize,
    /// Links that point outside the game. They are not made again.
    pub links_left_out: Vec<String>,
    pub verified_aurora: bool,
}

/// Free disk space in bytes on the volume containing `path` (walking up missing components).
pub fn available_space(path: &Path) -> Option<u64> {
    let mut cur = path;
    loop {
        if cur.exists() {
            return fs4::available_space(cur).ok();
        }
        cur = cur.parent()?;
    }
}

/// Size in bytes of the volume containing `path`, like [`available_space`].
pub fn total_space(path: &Path) -> Option<u64> {
    fs4::total_space(path.ancestors().find(|p| p.exists())?).ok()
}

fn next_temp_tag() -> String {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    format!("{}-{seq}", std::process::id())
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0F) as usize] as char);
    }
    out
}

fn is_valid_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn ensure_safe_input_path(path: &Path, what: &str) -> Result<(), String> {
    if !crate::has_only_normal_components(path) {
        return Err(format!("refusing {what}: unsafe path components in {}", path.display()));
    }
    Ok(())
}

fn ensure_real_dir(path: &Path, what: &str) -> Result<PathBuf, String> {
    let meta = fs::symlink_metadata(path).map_err(|e| format!("could not inspect {what} {}: {e}", path.display()))?;
    if crate::is_symlink_or_reparse(&meta) || !meta.is_dir() {
        return Err(format!("refusing {what} {}: not a real directory", path.display()));
    }
    path.canonicalize().map_err(|e| format!("could not resolve {what} {}: {e}", path.display()))
}

fn ensure_real_file(path: &Path, what: &str) -> Result<PathBuf, String> {
    let meta = fs::symlink_metadata(path).map_err(|e| format!("could not inspect {what} {}: {e}", path.display()))?;
    if crate::is_symlink_or_reparse(&meta) || !meta.is_file() {
        return Err(format!("refusing {what} {}: not a regular file", path.display()));
    }
    path.canonicalize().map_err(|e| format!("could not resolve {what} {}: {e}", path.display()))
}

fn ensure_not_exists_or_symlink(path: &Path, what: &str) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(m) if crate::is_symlink_or_reparse(&m) => Err(format!("refusing {what} {}: path is a symlink", path.display())),
        Ok(_) => Err(format!("{what} already exists at {}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("could not inspect {what} {}: {e}", path.display())),
    }
}

fn ensure_real_subdir(parent: &Path, canon_parent: &Path, name: &str, what: &str) -> Result<(PathBuf, PathBuf), String> {
    if !crate::is_valid_folder_name(name) {
        return Err(format!("unsafe folder name {name:?} for {what}"));
    }
    let child = parent.join(name);
    match fs::symlink_metadata(&child) {
        Ok(m) if crate::is_symlink_or_reparse(&m) || !m.is_dir() => {
            return Err(format!("refusing {what} {}: not a real directory", child.display()));
        }
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir(&child).map_err(|e| format!("could not create {what} {}: {e}", child.display()))?;
        }
        Err(e) => return Err(format!("could not inspect {what} {}: {e}", child.display())),
    }
    let canon_child = ensure_real_dir(&child, what)?;
    if canon_child == *canon_parent || canon_child.parent() != Some(canon_parent) {
        return Err(format!("refusing {what} {}: canonical path escapes {}", child.display(), parent.display()));
    }
    Ok((child, canon_child))
}

fn validate_rel_path(rel: &str) -> Result<PathBuf, String> {
    if rel.is_empty() || rel.contains('\0') {
        return Err(format!("unsafe relative path {rel:?}"));
    }
    let norm = rel.replace('\\', "/");
    let mut out = PathBuf::new();
    for seg in norm.split('/') {
        if !crate::is_valid_folder_name(seg) {
            return Err(format!("unsafe relative path segment {seg:?} in {rel:?}"));
        }
        out.push(seg);
    }
    if out.as_os_str().is_empty() || !out.components().all(|c| matches!(c, Component::Normal(s) if !s.is_empty())) {
        return Err(format!("unsafe relative path {rel:?}"));
    }
    Ok(out)
}

fn resolve_inside_no_symlinks(root: &Path, canon_root: &Path, rel: &Path) -> Result<PathBuf, String> {
    let mut cur = root.to_path_buf();
    let mut comps = rel.components().peekable();
    while let Some(c) = comps.next() {
        let Component::Normal(seg) = c else {
            return Err(format!("unsafe path component in {}", rel.display()));
        };
        cur.push(seg);
        let is_last = comps.peek().is_none();
        match fs::symlink_metadata(&cur) {
            Ok(m) => {
                if crate::is_symlink_or_reparse(&m) {
                    return Err(format!("refusing symlink at {}", cur.display()));
                }
                if !is_last && !m.is_dir() {
                    return Err(format!("non-directory ancestor at {}", cur.display()));
                }
                let canon = cur.canonicalize().map_err(|e| format!("could not resolve {}: {e}", cur.display()))?;
                if !canon.starts_with(canon_root) || canon == *canon_root {
                    return Err(format!("path escapes root: {}", cur.display()));
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                for rest in comps {
                    let Component::Normal(s) = rest else {
                        return Err(format!("unsafe path component in {}", rel.display()));
                    };
                    cur.push(s);
                }
                break;
            }
            Err(e) => return Err(format!("could not inspect {}: {e}", cur.display())),
        }
    }
    Ok(cur)
}

fn create_dirs_inside(root: &Path, canon_root: &Path, rel: &Path) -> Result<PathBuf, String> {
    let mut cur = root.to_path_buf();
    for c in rel.components() {
        let Component::Normal(seg) = c else {
            return Err(format!("unsafe path component in {}", rel.display()));
        };
        cur.push(seg);
        match fs::symlink_metadata(&cur) {
            Ok(m) if crate::is_symlink_or_reparse(&m) || !m.is_dir() => {
                return Err(format!("refusing non-directory or symlink at {}", cur.display()));
            }
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                fs::create_dir(&cur).map_err(|e| format!("could not create {}: {e}", cur.display()))?;
            }
            Err(e) => return Err(format!("could not inspect {}: {e}", cur.display())),
        }
        let canon = cur.canonicalize().map_err(|e| format!("could not resolve {}: {e}", cur.display()))?;
        if !canon.starts_with(canon_root) || canon == *canon_root {
            return Err(format!("directory escapes target root: {}", cur.display()));
        }
    }
    Ok(cur)
}

#[derive(Debug, Clone, Default, PartialEq)]
struct WalkedTree {
    dirs: Vec<PathBuf>,
    /// Path, size, whether it is a program, and when it was changed.
    files: Vec<(PathBuf, u64, bool, Option<SystemTime>)>,
    /// Where each link is and what it points at.
    links: Vec<(PathBuf, PathBuf)>,
    total_bytes: u64,
}

fn walk_dir_no_symlinks(root: &Path) -> Result<WalkedTree, String> {
    let tree = walk_dir(root)?;
    match tree.links.first() {
        Some((rel, _)) => Err(format!("refusing symlink at {}", root.join(rel).display())),
        None => Ok(tree),
    }
}

/// Everything in a folder. Links are listed and never followed.
fn walk_dir(root: &Path) -> Result<WalkedTree, String> {
    walk(root, true)
}

/// [`walk_dir`]. A prefix may hold any name that the system allows, and pipes
/// and sockets, which are left out: without `strict` they are no reason to stop.
fn walk(root: &Path, strict: bool) -> Result<WalkedTree, String> {
    let canon_root = ensure_real_dir(root, "directory")?;
    let mut dirs = Vec::new();
    let mut files = Vec::new();
    let mut links = Vec::new();
    let mut total_bytes = 0u64;
    let mut stack: Vec<(PathBuf, PathBuf)> = vec![(root.to_path_buf(), PathBuf::new())];

    while let Some((abs_dir, rel_dir)) = stack.pop() {
        let canon_dir = ensure_real_dir(&abs_dir, "subdirectory")?;
        if canon_dir != canon_root && !canon_dir.starts_with(&canon_root) {
            return Err(format!("directory escapes root: {}", abs_dir.display()));
        }
        let entries = fs::read_dir(&abs_dir).map_err(|e| format!("could not read {}: {e}", abs_dir.display()))?;
        for entry in entries {
            let entry = entry.map_err(|e| format!("could not read {}: {e}", abs_dir.display()))?;
            let name = entry.file_name();
            if strict {
                let Some(name_str) = name.to_str() else {
                    return Err(format!("non-UTF8 file name in {}", abs_dir.display()));
                };
                if !crate::is_valid_folder_name(name_str) {
                    return Err(format!("unsafe file or folder name {name_str:?} in {}", abs_dir.display()));
                }
            }
            let abs_path = entry.path();
            let rel_path = rel_dir.join(&name);
            let meta = fs::symlink_metadata(&abs_path).map_err(|e| format!("could not inspect {}: {e}", abs_path.display()))?;
            if crate::is_symlink_or_reparse(&meta) {
                let target = fs::read_link(&abs_path).map_err(|e| format!("could not read {}: {e}", abs_path.display()))?;
                links.push((rel_path, target));
                continue;
            }
            let canon_entry = abs_path.canonicalize().map_err(|e| format!("could not resolve {}: {e}", abs_path.display()))?;
            if canon_entry == canon_root || !canon_entry.starts_with(&canon_root) {
                return Err(format!("entry escapes root: {}", abs_path.display()));
            }
            if meta.is_dir() {
                dirs.push(rel_path.clone());
                stack.push((abs_path, rel_path));
            } else if meta.is_file() {
                let len = meta.len();
                #[cfg(unix)]
                let executable = {
                    use std::os::unix::fs::PermissionsExt;
                    meta.permissions().mode() & 0o111 != 0
                };
                #[cfg(not(unix))]
                let executable = false;
                total_bytes = total_bytes.checked_add(len).ok_or("directory size overflow")?;
                files.push((rel_path, len, executable, meta.modified().ok()));
            } else if strict {
                return Err(format!("refusing non-regular file at {}", abs_path.display()));
            }
        }
    }

    dirs.sort();
    files.sort_by(|a, b| a.0.cmp(&b.0));
    links.sort();
    Ok(WalkedTree { dirs, files, links, total_bytes })
}

/// Does the link at `rel` in the folder `root` point into that folder?
fn link_inside(root: &Path, rel: &Path, target: &Path) -> bool {
    let inner = if target.is_absolute() {
        let Ok(inner) = target.strip_prefix(root) else { return false };
        inner.to_path_buf()
    } else {
        rel.parent().unwrap_or(Path::new("")).join(target)
    };
    let mut depth = 0usize;
    for part in inner.components() {
        match part {
            Component::Normal(_) => depth += 1,
            Component::CurDir => {}
            Component::ParentDir if depth > 0 => depth -= 1,
            _ => return false,
        }
    }
    true
}

/// Stops the move of these folders for a link that would break: one that goes
/// into them by a full path, or a relative one that leaves its own folder. The
/// others are right as they are in the new place too.
fn check_links(parts: &[Part]) -> Result<(), String> {
    let real: Vec<PathBuf> = parts.iter().filter(|p| p.link.is_none()).filter_map(|p| p.from.canonicalize().ok()).collect();
    let into_them = |target: &Path| {
        // The link may know the folder by another path.
        let end = target.canonicalize().unwrap_or_else(|_| target.to_path_buf());
        parts.iter().any(|p| link_inside(&p.from, Path::new(""), target)) || real.iter().any(|dir| end.starts_with(dir))
    };
    for part in parts {
        let own = part.link.as_deref().filter(|target| into_them(target)).map(|_| part.from.clone());
        let breaks = |(rel, target): &&(PathBuf, PathBuf)| if target.is_absolute() { into_them(target) } else { !link_inside(&part.from, rel, target) };
        if let Some(link) = own.or_else(|| part.tree.links.iter().find(breaks).map(|(rel, _)| part.from.join(rel))) {
            return Err(format!("{} is a link that would break in another folder. Nothing was moved.", link.display()));
        }
    }
    Ok(())
}

/// Takes the links out of `links` that may leave the folder they are in, and
/// returns where they were.
fn drop_outside_links(links: &mut Vec<(PathBuf, PathBuf)>) -> Vec<String> {
    let mut dropped = Vec::new();
    links.retain(|(rel, target)| {
        // A ".." behind a name can lead out by way of another link.
        let mut way = target.components().skip_while(|c| matches!(c, Component::ParentDir | Component::CurDir));
        let stays = !target.is_absolute() && link_inside(Path::new(""), rel, target) && !way.any(|c| c == Component::ParentDir);
        if !stays {
            dropped.push(rel.display().to_string());
        }
        stays
    });
    dropped
}

/// Make a link that points at `target`, whether or not that exists.
fn make_link(target: &Path, at: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, at)
    }
    #[cfg(windows)]
    {
        let full = at.parent().unwrap_or(Path::new("")).join(target);
        if full.is_dir() { std::os::windows::fs::symlink_dir(target, at) } else { std::os::windows::fs::symlink_file(target, at) }
    }
}

/// Make these links in `root`. Before its files: a drive that can't hold links
/// says so at once, and no file can be written through one of them.
fn make_links(root: &Path, canon_root: &Path, links: &[(PathBuf, PathBuf)]) -> Result<(), String> {
    for (rel, target) in links {
        if let Some(parent) = rel.parent()
            && !parent.as_os_str().is_empty()
        {
            create_dirs_inside(root, canon_root, parent)?;
        }
        let at = resolve_inside_no_symlinks(root, canon_root, rel)?;
        make_link(target, &at).map_err(|e| no_link(rel, e))?;
    }
    Ok(())
}

fn no_link(link: &Path, e: std::io::Error) -> String {
    format!("Could not make the link {} ({e}). Drives with exFAT or FAT can't hold links.", link.display())
}

const IO_BUF_BYTES: usize = 256 * 1024;

fn sha256_file(path: &Path) -> Result<(u64, String), String> {
    let mut buf = vec![0u8; IO_BUF_BYTES];
    sha256_file_with_buf(path, &mut buf)
}

fn sha256_file_with_buf(path: &Path, buf: &mut [u8]) -> Result<(u64, String), String> {
    let meta = fs::symlink_metadata(path).map_err(|e| format!("could not inspect {}: {e}", path.display()))?;
    if crate::is_symlink_or_reparse(&meta) || !meta.is_file() {
        return Err(format!("refusing non-regular file or symlink at {}", path.display()));
    }
    let mut f = fs::File::open(path).map_err(|e| format!("could not open {}: {e}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut len = 0u64;
    loop {
        let n = f.read(buf).map_err(|e| format!("could not read {}: {e}", path.display()))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        len += n as u64;
    }
    Ok((len, hex_encode(&hasher.finalize())))
}

fn copy_file_verified_with_buf(
    src: &Path,
    dst: &Path,
    expected_len: u64,
    executable: bool,
    progress: &Progress,
    buf: &mut [u8],
) -> Result<String, String> {
    if progress.cancel.load(Ordering::Relaxed) {
        return Err("Operation cancelled.".into());
    }
    let src_meta = fs::symlink_metadata(src).map_err(|e| format!("could not inspect {}: {e}", src.display()))?;
    if crate::is_symlink_or_reparse(&src_meta) || !src_meta.is_file() {
        return Err(format!("refusing symlink or non-regular file {}", src.display()));
    }
    if src_meta.len() != expected_len {
        return Err(format!("file size changed for {} (expected {expected_len}, found {})", src.display(), src_meta.len()));
    }
    let mut src_file = fs::File::open(src).map_err(|e| format!("could not open {}: {e}", src.display()))?;
    let mut dst_file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dst)
        .map_err(|e| format!("could not create {}: {e}", dst.display()))?;

    let mut hasher = Sha256::new();
    let mut copied = 0u64;
    loop {
        if progress.cancel.load(Ordering::Relaxed) {
            drop(dst_file);
            let _ = fs::remove_file(dst);
            return Err("Operation cancelled.".into());
        }
        let n = src_file.read(buf).map_err(|e| format!("could not read {}: {e}", src.display()))?;
        if n == 0 {
            break;
        }
        dst_file.write_all(&buf[..n]).map_err(|e| format!("could not write {}: {e}", dst.display()))?;
        hasher.update(&buf[..n]);
        copied += n as u64;
        progress.done_bytes.fetch_add(n as u64, Ordering::Relaxed);
    }
    dst_file.flush().map_err(|e| format!("could not flush {}: {e}", dst.display()))?;
    // Steam Cloud tells the newer save by its time.
    if let Ok(modified) = src_meta.modified() {
        let _ = dst_file.set_modified(modified);
    }
    drop(dst_file);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut mode = src_meta.permissions().mode() & 0o777;
        if executable {
            mode |= 0o111;
        }
        let _ = fs::set_permissions(dst, fs::Permissions::from_mode(mode));
    }
    #[cfg(not(unix))]
    let _ = executable;

    if copied != expected_len {
        let _ = fs::remove_file(dst);
        return Err(format!("short copy for {} ({copied} of {expected_len} bytes)", dst.display()));
    }
    let src_sha = hex_encode(&hasher.finalize());
    let (dst_len, dst_sha) = sha256_file_with_buf(dst, buf)?;
    if dst_len != expected_len || dst_sha != src_sha {
        let _ = fs::remove_file(dst);
        return Err(format!("destination verification failed for {}", dst.display()));
    }
    Ok(src_sha)
}

fn write_bytes_new_verified(dst: &Path, bytes: &[u8]) -> Result<String, String> {
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dst)
        .map_err(|e| format!("could not create {}: {e}", dst.display()))?;
    f.write_all(bytes).map_err(|e| format!("could not write {}: {e}", dst.display()))?;
    f.sync_all().map_err(|e| format!("could not sync {}: {e}", dst.display()))?;
    drop(f);
    let expected = hex_encode(&Sha256::digest(bytes));
    let (len, got) = sha256_file(dst)?;
    if len != bytes.len() as u64 || got != expected {
        let _ = fs::remove_file(dst);
        return Err(format!("verification failed for {}", dst.display()));
    }
    Ok(expected)
}

fn remove_tree_safe(root: &Path) -> Result<(), String> {
    match fs::symlink_metadata(root) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("could not inspect {}: {e}", root.display())),
        Ok(m) if crate::is_symlink_or_reparse(&m) => return Err(format!("refusing to remove symlink {}", root.display())),
        Ok(m) if !m.is_dir() => return Err(format!("refusing to remove non-directory {}", root.display())),
        Ok(_) => {}
    }
    let canon_root = root.canonicalize().map_err(|e| format!("could not resolve {}: {e}", root.display()))?;
    let mut dirs = vec![root.to_path_buf()];
    let mut post_order = Vec::new();
    while let Some(d) = dirs.pop() {
        let dm = fs::symlink_metadata(&d).map_err(|e| format!("could not inspect {}: {e}", d.display()))?;
        if crate::is_symlink_or_reparse(&dm) || !dm.is_dir() {
            continue;
        }
        let canon_d = d.canonicalize().map_err(|e| format!("could not resolve {}: {e}", d.display()))?;
        if canon_d != canon_root && !canon_d.starts_with(&canon_root) {
            return Err(format!("refusing directory outside root: {}", d.display()));
        }
        post_order.push(d.clone());
        let entries = fs::read_dir(&d).map_err(|e| format!("could not read {}: {e}", d.display()))?;
        for e in entries.flatten() {
            let p = e.path();
            let em = fs::symlink_metadata(&p).map_err(|err| format!("could not inspect {}: {err}", p.display()))?;
            may_stop_here();
            if crate::is_symlink_or_reparse(&em) {
                crate::unlink_symlink_or_junction(&p, &em).map_err(|err| format!("could not unlink {}: {err}", p.display()))?;
            } else if em.is_dir() {
                dirs.push(p);
            } else if fs::remove_file(&p).is_err() {
                let mut perms = em.permissions();
                #[allow(clippy::permissions_set_readonly_false)]
                perms.set_readonly(false);
                let _ = fs::set_permissions(&p, perms);
                fs::remove_file(&p).map_err(|err| format!("could not remove {}: {err}", p.display()))?;
            }
        }
    }
    for d in post_order.into_iter().rev() {
        may_stop_here();
        if fs::remove_dir(&d).is_err() {
            if let Ok(m) = fs::symlink_metadata(&d) {
                let mut perms = m.permissions();
                #[allow(clippy::permissions_set_readonly_false)]
                perms.set_readonly(false);
                let _ = fs::set_permissions(&d, perms);
            }
            fs::remove_dir(&d).map_err(|e| format!("could not remove {}: {e}", d.display()))?;
        }
    }
    Ok(())
}

fn same_filesystem(a: &Path, b: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if let (Ok(ma), Ok(mb)) = (fs::metadata(a), fs::metadata(b)) {
            return ma.dev() == mb.dev();
        }
    }
    #[cfg(windows)]
    {
        if let (Ok(ca), Ok(cb)) = (a.canonicalize(), b.canonicalize()) {
            return ca.components().next() == cb.components().next();
        }
    }
    let _ = (a, b);
    false
}

fn is_cross_device_err(e: &std::io::Error) -> bool {
    if e.kind() == std::io::ErrorKind::CrossesDevices {
        return true;
    }
    #[cfg(unix)]
    if e.raw_os_error() == Some(18) {
        return true;
    }
    #[cfg(windows)]
    if e.raw_os_error() == Some(17) {
        return true;
    }
    false
}

struct ValidatedSource {
    folder_name: String,
    canon_lib: PathBuf,
    canon_dir: PathBuf,
    src_manifest: PathBuf,
    manifest_bytes: Vec<u8>,
    build_id: u64,
    game_name: String,
    game_tree: WalkedTree,
    ws_acf: Option<(PathBuf, Vec<u8>)>,
    ws_content: Option<(PathBuf, WalkedTree)>,
}

fn parse_and_validate_acf(path: &Path, expected_app: Option<AppId>) -> Result<(AppId, String, String, u64, InstallState, Vec<u8>), String> {
    let _ = ensure_real_file(path, "appmanifest")?;
    let bytes = fs::read(path).map_err(|e| format!("could not read {}: {e}", path.display()))?;
    let text = std::str::from_utf8(&bytes).map_err(|_| format!("{} is not valid UTF-8", path.display()))?;
    let doc = vdf::parse(text).map_err(|e| format!("could not parse {}: {e}", path.display()))?;
    let app = doc.obj("AppState").ok_or_else(|| format!("{} has no AppState section", path.display()))?;
    let app_id = app.u64("appid").and_then(|v| AppId::try_from(v).ok()).ok_or_else(|| format!("{} has no valid appid", path.display()))?;
    if let Some(exp) = expected_app
        && app_id != exp
    {
        return Err(format!("{} appid mismatch (expected {exp}, found {app_id})", path.display()));
    }
    let installdir = app.str("installdir").ok_or_else(|| format!("{} has no installdir", path.display()))?.to_string();
    if !crate::is_valid_folder_name(&installdir) {
        return Err(format!("{} has unsafe installdir {installdir:?}", path.display()));
    }
    let name = app.str("name").filter(|s| !s.is_empty()).unwrap_or("Unknown").to_string();
    let build_id = app.u64("buildid").unwrap_or(0);
    let state = InstallState::from_flags(app.u64("StateFlags").unwrap_or(0));
    Ok((app_id, name, installdir, build_id, state, bytes))
}

fn validate_game_source(game: &InstalledGame) -> Result<ValidatedSource, String> {
    if game.state == InstallState::Downloading || crate::compat::steam_is_updating(&game.library, game.app_id) {
        return Err("Wait for the download to finish before modifying this game.".into());
    }
    ensure_safe_input_path(&game.library, "source library")?;
    ensure_safe_input_path(&game.install_dir, "install folder")?;

    let src_steamapps = game.library.join("steamapps");
    let src_common = src_steamapps.join(crate::content_folder(&game.install_dir));
    crate::validate_common_child(&src_common, &game.install_dir)?;
    let folder_name = game
        .install_dir
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| "invalid install folder name".to_string())?
        .to_string();

    let canon_lib = ensure_real_dir(&game.library, "source library")?;
    let canon_steamapps = ensure_real_dir(&src_steamapps, "source steamapps")?;
    let canon_common = ensure_real_dir(&src_common, "source common")?;
    let canon_dir = ensure_real_dir(&game.install_dir, "install folder")?;

    if canon_steamapps.parent() != Some(canon_lib.as_path())
        || canon_common.parent() != Some(canon_steamapps.as_path())
        || canon_dir.parent() != Some(canon_common.as_path())
    {
        return Err(format!("refusing {}: canonical path escapes {}", game.install_dir.display(), game.library.display()));
    }

    let src_manifest = src_steamapps.join(format!("appmanifest_{}.acf", game.app_id));
    let (_, acf_name, acf_dir, build_id, acf_state, manifest_bytes) = parse_and_validate_acf(&src_manifest, Some(game.app_id))?;
    if acf_state == InstallState::Downloading {
        return Err("Wait for the download to finish before modifying this game.".into());
    }
    let dir_matches = if cfg!(windows) { acf_dir.eq_ignore_ascii_case(&folder_name) } else { acf_dir == folder_name };
    if !dir_matches {
        return Err(format!("manifest installdir {acf_dir:?} does not match {}", game.install_dir.display()));
    }
    let game_tree = walk_dir(&game.install_dir)?;

    let src_ws = src_steamapps.join("workshop");
    let mut ws_acf = None;
    let mut ws_content = None;
    match fs::symlink_metadata(&src_ws) {
        Ok(m) if crate::is_symlink_or_reparse(&m) || !m.is_dir() => {
            return Err(format!("refusing workshop symlink or non-directory {}", src_ws.display()));
        }
        Ok(_) => {
            let acf_p = src_ws.join(format!("appworkshop_{}.acf", game.app_id));
            match fs::symlink_metadata(&acf_p) {
                Ok(_) => {
                    let _ = ensure_real_file(&acf_p, "workshop manifest")?;
                    let bytes = fs::read(&acf_p).map_err(|e| format!("could not read {}: {e}", acf_p.display()))?;
                    ws_acf = Some((acf_p, bytes));
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(format!("could not inspect {}: {e}", acf_p.display())),
            }
            let content_root = src_ws.join("content");
            match fs::symlink_metadata(&content_root) {
                Ok(cm) if crate::is_symlink_or_reparse(&cm) || !cm.is_dir() => {
                    return Err(format!("refusing workshop content symlink {}", content_root.display()));
                }
                Ok(_) => {
                    let app_ws = content_root.join(game.app_id.to_string());
                    match fs::symlink_metadata(&app_ws) {
                        Ok(_) => {
                            let tree = walk_dir(&app_ws)?;
                            ws_content = Some((app_ws, tree));
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                        Err(e) => return Err(format!("could not inspect {}: {e}", app_ws.display())),
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(format!("could not inspect {}: {e}", content_root.display())),
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("could not inspect {}: {e}", src_ws.display())),
    }

    Ok(ValidatedSource {
        folder_name,
        canon_lib,
        canon_dir,
        src_manifest,
        manifest_bytes,
        build_id,
        game_name: if game.name.is_empty() { acf_name } else { game.name.clone() },
        game_tree,
        ws_acf,
        ws_content,
    })
}

fn copy_walked_tree(
    src_root: &Path,
    dst_root: &Path,
    tree: &WalkedTree,
    progress: &Progress,
) -> Result<(), String> {
    let canon_dst = ensure_real_dir(dst_root, "destination staging folder")?;
    for rel_dir in &tree.dirs {
        if progress.cancel.load(Ordering::Relaxed) {
            return Err("Operation cancelled.".into());
        }
        create_dirs_inside(dst_root, &canon_dst, rel_dir)?;
    }
    make_links(dst_root, &canon_dst, &tree.links)?;
    let mut io_buf = vec![0u8; IO_BUF_BYTES];
    for (rel_file, size, exec, _) in &tree.files {
        let src_file = src_root.join(rel_file);
        let dst_file = resolve_inside_no_symlinks(dst_root, &canon_dst, rel_file)?;
        if let Some(parent) = rel_file.parent()
            && !parent.as_os_str().is_empty()
        {
            create_dirs_inside(dst_root, &canon_dst, parent)?;
        }
        copy_file_verified_with_buf(&src_file, &dst_file, *size, *exec, progress, &mut io_buf)?;
    }
    Ok(())
}

struct DstTargets {
    dst_steamapps: PathBuf,
    canon_dst_common: PathBuf,
    dst_common: PathBuf,
    dst_dir: PathBuf,
    dst_manifest: PathBuf,
    dst_ws_root: Option<PathBuf>,
    dst_ws_content_parent: Option<PathBuf>,
    dst_ws_acf: Option<PathBuf>,
    dst_ws_content: Option<PathBuf>,
}

/// `content`: the folder of `steamapps` for it, `common` or `music`.
fn prepare_dst_targets(
    dst_library: &Path,
    canon_dst_lib: &Path,
    app_id: AppId,
    content: &str,
    folder_name: &str,
    has_ws_acf: bool,
    has_ws_content: bool,
) -> Result<DstTargets, String> {
    let (dst_steamapps, canon_dst_steamapps) = ensure_real_subdir(dst_library, canon_dst_lib, "steamapps", "destination steamapps")?;
    let (dst_common, canon_dst_common) = ensure_real_subdir(&dst_steamapps, &canon_dst_steamapps, content, "destination common")?;
    let dst_dir = dst_common.join(folder_name);
    crate::validate_common_child(&dst_common, &dst_dir)?;
    ensure_not_exists_or_symlink(&dst_dir, "destination game folder")?;
    let dst_manifest = dst_steamapps.join(format!("appmanifest_{app_id}.acf"));
    ensure_not_exists_or_symlink(&dst_manifest, "destination appmanifest")?;

    let (dst_ws_root, dst_ws_content_parent, dst_ws_acf, dst_ws_content) = if has_ws_acf || has_ws_content {
        let (ws_root, canon_ws) = ensure_real_subdir(&dst_steamapps, &canon_dst_steamapps, "workshop", "destination workshop")?;
        let acf_dst = if has_ws_acf {
            let p = ws_root.join(format!("appworkshop_{app_id}.acf"));
            ensure_not_exists_or_symlink(&p, "destination workshop manifest")?;
            Some(p)
        } else {
            None
        };
        let (content_parent, content_dst) = if has_ws_content {
            let (cp, _) = ensure_real_subdir(&ws_root, &canon_ws, "content", "destination workshop content")?;
            let cd = cp.join(app_id.to_string());
            ensure_not_exists_or_symlink(&cd, "destination workshop folder")?;
            (Some(cp), Some(cd))
        } else {
            (None, None)
        };
        (Some(ws_root), content_parent, acf_dst, content_dst)
    } else {
        (None, None, None, None)
    };

    Ok(DstTargets {
        dst_steamapps,
        canon_dst_common,
        dst_common,
        dst_dir,
        dst_manifest,
        dst_ws_root,
        dst_ws_content_parent,
        dst_ws_acf,
        dst_ws_content,
    })
}

struct StagedInstall {
    stage_game: PathBuf,
    stage_ws: Option<PathBuf>,
    stage_ws_acf: Option<PathBuf>,
    stage_manifest: PathBuf,
}

impl StagedInstall {
    fn new(targets: &DstTargets, prefix: &str, app_id: AppId, has_ws_content: bool, has_ws_acf: bool) -> Self {
        let tag = next_temp_tag();
        Self {
            stage_game: targets.dst_common.join(format!(".aurora-{prefix}-{app_id}-{tag}")),
            stage_ws: targets.dst_ws_content_parent.as_ref().filter(|_| has_ws_content).map(|p| p.join(format!(".aurora-{prefix}-ws-{app_id}-{tag}"))),
            stage_ws_acf: targets.dst_ws_root.as_ref().filter(|_| has_ws_acf).map(|p| p.join(format!(".aurora-{prefix}-wsacf-{app_id}-{tag}.tmp"))),
            stage_manifest: targets.dst_steamapps.join(format!(".aurora-{prefix}-acf-{app_id}-{tag}.tmp")),
        }
    }

    fn cleanup(&self) {
        let _ = remove_tree_safe(&self.stage_game);
        if let Some(p) = &self.stage_ws {
            let _ = remove_tree_safe(p);
        }
        if let Some(p) = &self.stage_ws_acf {
            let _ = fs::remove_file(p);
        }
        let _ = fs::remove_file(&self.stage_manifest);
    }

    fn commit(self, targets: &DstTargets) -> Result<(), String> {
        let mut artifacts = vec![(self.stage_game.clone(), targets.dst_dir.clone(), true)];
        if let (Some(stage), Some(dst)) = (&self.stage_ws, &targets.dst_ws_content) {
            artifacts.push((stage.clone(), dst.clone(), true));
        }
        if let (Some(stage), Some(dst)) = (&self.stage_ws_acf, &targets.dst_ws_acf) {
            artifacts.push((stage.clone(), dst.clone(), false));
        }
        // Last, because with it the game is installed there.
        artifacts.push((self.stage_manifest.clone(), targets.dst_manifest.clone(), false));
        let published = publish(&artifacts);
        if published.is_err() {
            self.cleanup();
        }
        published
    }
}

/// Is there anything in this folder? One that can't be looked into counts as full.
fn has_content(dir: &Path) -> bool {
    match fs::symlink_metadata(dir) {
        Ok(m) if m.is_dir() && !crate::is_symlink_or_reparse(&m) => fs::read_dir(dir).map_or(true, |mut entries| entries.next().is_some()),
        Ok(_) => true,
        Err(e) => e.kind() != std::io::ErrorKind::NotFound,
    }
}

/// Where the folder of a game in `steamapps/<kind>` is, and where it goes in
/// another library. `None` without one, and when both libraries use the same:
/// `compatdata` may be a link to a drive that can hold a prefix.
fn beside(game: &InstalledGame, dst_library: &Path, kind: &str) -> Option<(PathBuf, PathBuf)> {
    let [from, to] = [&game.library, dst_library].map(|lib| lib.join("steamapps").join(kind).join(game.app_id.to_string()));
    (has_content(&from) && !same_folder(&from, &to)).then_some((from, to))
}

fn same_folder(a: &Path, b: &Path) -> bool {
    matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

/// The folder that `path` is in.
fn above(path: &Path) -> &Path {
    path.parent().unwrap_or(path)
}

/// Do the saves and settings in the Proton prefix of a game go along when it
/// moves to `dst_library`? False when it has a prefix of its own there: both
/// stay where they are. `None` when there is no prefix to move.
pub fn prefix_moves(game: &InstalledGame, dst_library: &Path) -> Option<bool> {
    beside(game, dst_library, "compatdata").map(|(_, to)| !has_content(&to))
}

/// Where a game has folders in `steamapps` other than in `common`.
const BESIDE: [&str; 3] = ["compatdata", "shadercache", "workshop/content"];

/// The bytes in the [`BESIDE`] folders of a game. It looks at every file, so
/// not for each frame.
pub fn sizes_beside(game: &InstalledGame) -> [u64; 3] {
    BESIDE.map(|kind| walk(&game.library.join("steamapps").join(kind).join(game.app_id.to_string()), false).map_or(0, |tree| tree.total_bytes))
}

/// How many bytes a move to `dst_library` copies, and whether they fit there.
/// What stays on its file system is renamed and needs no room. `beside` comes
/// from [`sizes_beside`].
pub fn room_for_move(game: &InstalledGame, dst_library: &Path, beside_sizes: [u64; 3]) -> (u64, bool) {
    let mut folders = vec![(game.install_dir.clone(), dst_library.join("steamapps/common"), game.size_on_disk)];
    for (kind, size) in BESIDE.iter().zip(beside_sizes) {
        if let Some((from, to)) = beside(game, dst_library, kind).filter(|(_, to)| !has_content(to)) {
            folders.push((from, above(&to).to_path_buf(), size));
        }
    }
    let there = |to: &PathBuf| to.ancestors().find(|p| p.exists()).unwrap_or(to).to_path_buf();
    let copies: Vec<_> = folders.iter().map(|(from, to, size)| (from, there(to), *size)).filter(|(from, to, _)| !same_filesystem(from, to)).map(|(_, to, size)| (to, size)).collect();
    (copies.iter().map(|c| c.1).sum(), missing_space(&copies) == 0)
}

/// How many bytes too few the fullest drive has for these copies: the folder
/// each one goes to, and its size.
fn missing_space(copies: &[(PathBuf, u64)]) -> u64 {
    let missing = |to: &Path| {
        let need: u64 = copies.iter().filter(|(other, _)| same_filesystem(to, other)).map(|c| c.1).sum();
        need.saturating_sub(available_space(to).unwrap_or(u64::MAX))
    };
    copies.iter().map(|(to, _)| missing(to)).max().unwrap_or(0)
}

/// A folder of a game that goes to another library.
struct Part {
    from: PathBuf,
    to: PathBuf,
    tree: WalkedTree,
    /// `from` is only a link to this folder, which stays where it is.
    link: Option<PathBuf>,
    /// Where its copy is put together. `None`: the folder itself is renamed.
    stage: Option<PathBuf>,
}

impl Part {
    fn new(from: PathBuf, to: PathBuf, tree: WalkedTree) -> Self {
        Self { from, to, tree, link: None, stage: None }
    }

    /// Steam may go on with the shaders in the background, and they can be made
    /// again: a change there is no reason to stop.
    fn is_shaders(&self) -> bool {
        above(&self.from).ends_with("shadercache")
    }

    fn unchanged(&self, now: &Path) -> bool {
        self.link.is_some() || self.is_shaders() || walk(now, false).is_ok_and(|tree| tree == self.tree)
    }

}

/// Delete a folder, a file, or a link but not where it leads.
fn remove_folder(path: &Path) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(m) if crate::is_symlink_or_reparse(&m) => crate::unlink_symlink_or_junction(path, &m).map_err(|e| format!("could not remove {}: {e}", path.display())),
        Ok(m) if m.is_file() => fs::remove_file(path).map_err(|e| format!("could not remove {}: {e}", path.display())),
        _ => remove_tree_safe(path),
    }
}

/// The Proton prefix and the shaders of a game, as far as they move with it.
fn sides(game: &InstalledGame, dst_library: &Path) -> Result<Vec<Part>, String> {
    BESIDE[..2]
        .iter()
        .filter_map(|kind| beside(game, dst_library, kind))
        .filter(|(_, to)| !has_content(to))
        .map(|(from, to)| {
            let Ok(target) = fs::read_link(&from) else {
                let tree = walk(&from, false)?;
                return Ok(Part::new(from, to, tree));
            };
            // From another folder a relative one would lead elsewhere.
            let full = if target.is_absolute() { target } else { from.canonicalize().unwrap_or_else(|_| above(&from).join(target)) };
            Ok(Part { link: Some(full), ..Part::new(from, to, WalkedTree::default()) })
        })
        .collect()
}

/// Can a folder be renamed from `from` into `to`? An error when one of them
/// can't be written to, which would come up only after a long copy otherwise.
fn can_rename(from: &Path, to: &Path) -> Result<bool, String> {
    let name = format!(".aurora-move-{}", next_temp_tag());
    let (here, there) = (from.join(&name), to.join(&name));
    fs::create_dir(&here).map_err(|e| not_writable(from, e))?;
    let renamed = fs::rename(&here, &there);
    let removed = fs::remove_dir(if renamed.is_ok() { &there } else { &here });
    match renamed {
        Err(e) if is_cross_device_err(&e) => removed.map(|_| false).map_err(|e| not_writable(from, e)),
        Err(e) => Err(not_writable(to, e)),
        Ok(()) => removed.map(|_| true).map_err(|e| not_writable(to, e)),
    }
}

fn not_writable(dir: &Path, e: std::io::Error) -> String {
    format!("Can't write to {} ({e}). Nothing was moved.", dir.display())
}

/// Wait until the drives of these folders have everything that was written to
/// them, also what still is in memory.
///
/// shortcut: only on Linux, the one system where a game has a Proton prefix with
/// saves; another one needs a call of its own for a whole drive.
fn write_through(folders: &[fs::File]) -> std::io::Result<()> {
    #[cfg(target_os = "linux")]
    for folder in folders {
        use std::os::fd::AsRawFd;
        unsafe extern "C" {
            fn syncfs(fd: std::ffi::c_int) -> std::ffi::c_int;
        }
        // SAFETY: the descriptor belongs to an open file.
        if unsafe { syncfs(folder.as_raw_fd()) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
    }
    let _ = folders;
    Ok(())
}

/// [`write_through`] for the bulk of a move, which can take a minute on a slow
/// drive. The player can cancel meanwhile.
fn write_through_or_cancel(folders: &std::sync::Arc<Vec<fs::File>>, cancel: &AtomicBool) -> Result<(), String> {
    let folders = folders.clone();
    let writing = std::thread::spawn(move || write_through(&folders));
    while !writing.is_finished() {
        if cancel.load(Ordering::Relaxed) {
            return Err("Operation cancelled.".into());
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    writing.join().map_err(|_| "the writer stopped".to_string())?.map_err(|e| format!("disk error: {e}"))
}

/// Undo what a move has put in place: a new thing is deleted, one that was
/// renamed goes back to where it was. `stage`: the name of a copy.
fn take_back(placed: &[(&Path, Option<&Path>)], stage: &str) {
    for (at, from) in placed.iter().rev() {
        let undone = match from {
            Some(from) => fs::rename(at, from).map_err(|e| e.to_string()),
            None if fs::symlink_metadata(at).is_ok_and(|m| m.is_dir()) => journal::withdraw(at, stage),
            None => remove_folder(at),
        };
        if let Err(e) = undone {
            tracing::error!("could not take {} back: {e}", at.display());
        }
    }
}

/// Write a new file in one step. `name`: what it is called until it is complete.
fn write_record(dst: &Path, name: &str, bytes: &[u8]) -> Result<(), String> {
    let tmp = dst.with_file_name(name);
    let written = write_bytes_new_verified(&tmp, bytes).and_then(|_| fs::rename(&tmp, dst).map_err(|e| format!("could not finalize {}: {e}", dst.display())));
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    written
}

#[cfg(test)]
thread_local! {
    /// How many times [`may_stop_here`] lets a move go on.
    static STEPS: std::cell::Cell<u32> = const { std::cell::Cell::new(u32::MAX) };
}

/// Where the tests cut a move off, as a crash or a power cut would.
fn may_stop_here() {
    #[cfg(test)]
    STEPS.with(|steps| {
        let left = steps.get();
        assert!(left > 0, "cut off");
        steps.set(left - 1);
    });
}

/// Move an installed game to `dst_library`, with its manifest, any workshop
/// content, its Proton prefix and its shaders. The last two stay when that
/// library has its own. After an error the game is complete where it was.
/// `in_use` tells whether a process uses files in a folder.
///
/// When Aurora or the computer stops halfway, [`cut_off_moves`] finds it at the
/// next start.
pub fn move_game(game: &InstalledGame, dst_library: &Path, progress: &Progress, in_use: &dyn Fn(&Path) -> bool) -> Result<MoveReport, String> {
    move_with(game, dst_library, progress, in_use, &|_| true)
}

/// [`move_game`]. `may_rename`: whether a folder may be renamed if it can be.
fn move_with(game: &InstalledGame, dst_library: &Path, progress: &Progress, in_use: &dyn Fn(&Path) -> bool, may_rename: &dyn Fn(&Path) -> bool) -> Result<MoveReport, String> {
    let src = validate_game_source(game)?;
    alone_in_folder(game)?;
    ensure_safe_input_path(dst_library, "destination library")?;
    let canon_dst_lib = ensure_real_dir(dst_library, "destination library")?;
    if canon_dst_lib == src.canon_lib {
        return Err("Source and destination library folders are the same.".into());
    }
    if canon_dst_lib.starts_with(&src.canon_dir) || src.canon_dir.starts_with(&canon_dst_lib) {
        return Err("Destination library overlaps with the game folder.".into());
    }
    let prefix_stayed = prefix_moves(game, dst_library) == Some(false);
    let (src_steamapps, dst_steamapps) = (game.library.join("steamapps"), dst_library.join("steamapps"));
    // The prefix comes first. It always has links, so a drive that can't hold
    // them is found out before the whole game is copied.
    let mut parts = sides(game, dst_library)?;
    let [old_prefix, prefix] = [&src_steamapps, &dst_steamapps].map(|apps| apps.join("compatdata").join(game.app_id.to_string()));
    let other_prefix = has_content(&prefix) && !same_folder(&old_prefix, &prefix);
    let (has_ws_acf, has_ws_content) = (src.ws_acf.is_some(), src.ws_content.is_some());
    let content = crate::content_folder(&game.install_dir);
    parts.push(Part::new(game.install_dir.clone(), dst_steamapps.join(content).join(&src.folder_name), src.game_tree));
    if let Some((dir, tree)) = src.ws_content {
        parts.push(Part::new(dir, dst_steamapps.join("workshop/content").join(game.app_id.to_string()), tree));
    }
    check_links(&parts)?;

    let targets = prepare_dst_targets(dst_library, &canon_dst_lib, game.app_id, content, &src.folder_name, has_ws_acf, has_ws_content)?;
    let mut records: Vec<_> = src.ws_acf.zip(targets.dst_ws_acf).map(|((old, bytes), new)| (old, new, bytes)).into_iter().collect();
    records.push((src.src_manifest, targets.dst_manifest, src.manifest_bytes));
    let what = Carry { app_id: game.app_id, from: &game.library, to: dst_library, folder: &src.folder_name, parts, records, prefixes: [prefix_stayed, other_prefix] };
    let done = carry(what, progress, in_use, may_rename)?;
    Ok(MoveReport {
        app_id: game.app_id,
        from_library: game.library.clone(),
        to_library: dst_library.to_path_buf(),
        new_install_dir: targets.dst_dir,
        bytes_moved: done.bytes,
        files_moved: done.files,
        workshop_moved: has_ws_acf || has_ws_content,
        used_rename: done.renamed,
        prefix_stayed,
        other_prefix,
        left_behind: done.left_behind,
    })
}

/// The library that still has the prefix of a game which is in `library` now and
/// has none there. An earlier Aurora moved games without it, and Steam leaves it
/// behind when a game is uninstalled. Of several, the one that was used last.
pub fn prefix_left_in(app_id: AppId, library: &Path, libraries: &[PathBuf]) -> Option<PathBuf> {
    let prefix = |lib: &Path| lib.join("steamapps/compatdata").join(app_id.to_string());
    let left = |lib: &&PathBuf| {
        prefix(lib).join("pfx").is_dir() && !lib.join("steamapps").join(format!("appmanifest_{app_id}.acf")).exists() && !same_folder(&prefix(lib), &prefix(library))
    };
    let used = |lib: &&PathBuf| fs::metadata(prefix(lib).join("pfx/user.reg")).and_then(|m| m.modified()).ok();
    if has_content(&prefix(library)) {
        return None;
    }
    libraries.iter().filter(left).max_by_key(used).cloned()
}

/// Bring the saves and settings over that [`prefix_left_in`] has found in the
/// library `from`. After an error they are complete there.
/// Returns why some of the old files are still there.
pub fn bring_prefix(game: &InstalledGame, from: &Path, progress: &Progress, in_use: &dyn Fn(&Path) -> bool) -> Result<Vec<String>, String> {
    bring_with(game, from, progress, in_use, &|_| true)
}

/// [`bring_prefix`]. `may_rename`: see [`move_with`].
fn bring_with(game: &InstalledGame, from: &Path, progress: &Progress, in_use: &dyn Fn(&Path) -> bool, may_rename: &dyn Fn(&Path) -> bool) -> Result<Vec<String>, String> {
    let there = prefix_left_in(game.app_id, &game.library, &[from.to_path_buf()]);
    let folder = game.install_dir.file_name().and_then(|n| n.to_str()).filter(|_| there.is_some()).ok_or("There are no saves to bring over.")?;
    let old = InstalledGame { library: from.to_path_buf(), ..game.clone() };
    let parts: Vec<_> = sides(&old, &game.library)?.into_iter().filter(|part| !part.is_shaders()).collect();
    check_links(&parts)?;
    let what = Carry { app_id: game.app_id, from, to: &game.library, folder, parts, records: Vec::new(), prefixes: [false; 2] };
    Ok(carry(what, progress, in_use, may_rename)?.left_behind)
}

/// What goes to another library, all of it or nothing.
struct Carry<'a> {
    app_id: AppId,
    from: &'a Path,
    to: &'a Path,
    /// The folder of the game in `common`, or of a soundtrack in `music`.
    folder: &'a str,
    parts: Vec<Part>,
    /// Steam's records: where each is, where it goes and what it says. With the
    /// last one the game is installed there.
    records: Vec<(PathBuf, PathBuf, Vec<u8>)>,
    /// See [`MoveReport::prefix_stayed`] and [`MoveReport::other_prefix`].
    prefixes: [bool; 2],
}

struct Carried {
    bytes: u64,
    files: usize,
    renamed: bool,
    left_behind: Vec<String>,
}

fn carry(what: Carry<'_>, progress: &Progress, in_use: &dyn Fn(&Path) -> bool, may_rename: &dyn Fn(&Path) -> bool) -> Result<Carried, String> {
    let Carry { app_id, from, to, folder, mut parts, records, prefixes } = what;
    let [src_steamapps, dst_steamapps] = [from, to].map(|library| library.join("steamapps"));
    // The old manifest goes last.
    can_rename(&src_steamapps, &dst_steamapps)?;
    let tag = journal::new_tag();
    let stage = journal::stage_name(app_id, &tag);
    // Opened before anything is written: then they know of every failed write.
    let mut drives = vec![dst_steamapps.clone()];
    for part in &mut parts {
        let there = above(&part.to).to_path_buf();
        fs::create_dir_all(&there).map_err(|e| format!("could not create {}: {e}", there.display()))?;
        let renames = can_rename(above(&part.from), &there)? && same_filesystem(&part.from, &there) && may_rename(&part.from);
        if !renames || part.link.is_some() {
            part.stage = Some(there.join(&stage));
            drives.push(there);
        }
    }
    let copied = || parts.iter().filter_map(|p| Some((p, p.stage.as_deref()?)));
    let copies: Vec<_> = copied().map(|(p, _)| (above(&p.to).to_path_buf(), p.tree.total_bytes)).collect();

    let small: u64 = records.iter().map(|(.., bytes)| bytes.len() as u64).sum();
    progress.total_bytes.store(copies.iter().fold(small, |sum, c| sum.saturating_add(c.1)), Ordering::Relaxed);
    progress.done_bytes.store(0, Ordering::Relaxed);
    if progress.cancel.load(Ordering::Relaxed) {
        return Err("Operation cancelled.".into());
    }
    let missing = missing_space(&copies);
    if missing > 0 {
        return Err(format!("Not enough disk space: needs {} MB more", missing.div_ceil(1 << 20)));
    }

    let closed = || -> Result<(), String> {
        if parts.iter().any(|p| !p.is_shaders() && in_use(&p.from)) { Err("Close the game before moving it.".into()) } else { Ok(()) }
    };
    let cleanup = || copied().for_each(|(_, stage)| _ = remove_folder(stage));
    let drives = std::sync::Arc::new(if copies.is_empty() || !cfg!(target_os = "linux") {
        Vec::new()
    } else {
        drives.iter().map(|dir| fs::File::open(dir).map_err(|e| format!("could not open {}: {e}", dir.display()))).collect::<Result<_, _>>()?
    });

    closed()?;
    let journal = Journal::begin(app_id, [from, to], folder, &tag, &parts, prefixes)?;
    may_stop_here();

    // First everything that is copied, each file compared by its SHA-256.
    let ready = (|| -> Result<(), String> {
        if copies.is_empty() {
            return Ok(());
        }
        for (part, stage) in copied() {
            if let Some(target) = &part.link {
                make_link(target, stage).map_err(|e| no_link(&part.from, e))?;
                continue;
            }
            fs::create_dir(stage).map_err(|e| format!("could not create {}: {e}", stage.display()))?;
            copy_walked_tree(&part.from, stage, &part.tree, progress)?;
            may_stop_here();
        }
        write_through_or_cancel(&drives, &progress.cancel)?;
        // A save or an update written since then isn't in the copy.
        if let Some((part, _)) = copied().find(|(part, _)| !part.unchanged(&part.from)) {
            return Err(format!("{} changed while it was copied. Nothing was moved.", part.from.display()));
        }
        if let Some((record, ..)) = records.last().filter(|(record, _, bytes)| fs::read(record).ok().as_ref() != Some(bytes)) {
            return Err(format!("{} changed while it was copied. Nothing was moved.", record.display()));
        }
        if progress.cancel.load(Ordering::Relaxed) {
            return Err("Operation cancelled.".into());
        }
        closed()
    })();
    if let Err(e) = ready {
        cleanup();
        journal.end();
        return Err(e);
    }

    // Then everything goes to its place in one go, or nothing does.
    let mut placed: Vec<(&Path, Option<&Path>)> = Vec::new();
    let moved = (|| -> Result<(), String> {
        for part in &parts {
            let source = part.stage.as_deref().unwrap_or(&part.from);
            let _ = fs::remove_dir(&part.to); // an empty one
            fs::rename(source, &part.to).map_err(|e| format!("could not move {}: {e}", source.display()))?;
            placed.push((&part.to, part.stage.is_none().then_some(&*part.from)));
            may_stop_here();
        }
        let tmp = format!("{stage}.tmp");
        for (_, new, bytes) in &records {
            write_record(new, &tmp, bytes)?;
            placed.push((new, None));
            may_stop_here();
        }
        if let Some((_, new, _)) = records.last() {
            parse_and_validate_acf(new, Some(app_id)).map_err(|e| format!("destination verification failed: {e}"))?;
        }
        // The new names have to be on their drive before the old files go from
        // another one, or a power cut could leave the saves without a name.
        write_through(&drives).map_err(|e| format!("disk error: {e}"))?;
        journal.moved().map_err(|e| not_writable(&src_steamapps, e))?;
        may_stop_here();
        records.last().map_or(Ok(()), |(old, ..)| fs::remove_file(old)).map_err(|e| not_writable(&src_steamapps, e))
    })();
    if let Err(e) = moved {
        take_back(&placed, &stage);
        cleanup();
        journal.end();
        return Err(e);
    }
    may_stop_here();

    // The game is in the new library now, whatever can't be removed here.
    let mut left_behind: Vec<String> = records.iter().rev().skip(1).filter_map(|(old, ..)| remove_folder(old).err()).collect();
    match journal.record_gone() {
        Ok(()) => {
            may_stop_here();
            left_behind.extend(copied().filter_map(|(part, _)| journal::remove_old(&part.from, app_id, &tag, |now| part.unchanged(now)).err()));
        }
        Err(e) => left_behind.push(e),
    }
    journal.end();
    progress.done_bytes.store(progress.total_bytes.load(Ordering::Relaxed), Ordering::Relaxed);

    Ok(Carried {
        bytes: parts.iter().fold(small, |sum, p| sum.saturating_add(p.tree.total_bytes)),
        files: parts.iter().map(|p| p.tree.files.len()).sum(),
        renamed: copies.is_empty(),
        left_behind,
    })
}

fn backup_links(tree: &WalkedTree) -> Result<Vec<BackupLink>, String> {
    let slashes = |text: &str| if cfg!(windows) { text.replace('\\', "/") } else { text.to_owned() };
    tree.links
        .iter()
        .map(|(rel, target)| {
            let target = target.to_str().ok_or_else(|| format!("non-UTF8 link target at {}", rel.display()))?;
            Ok(BackupLink { path: slashes(&rel.to_string_lossy()), target: slashes(target) })
        })
        .collect()
}

/// Back up an installed game (`appmanifest_<id>.acf`, `common/<installdir>`, and `aurora-backup.json`)
/// into `backup_dir`.
pub fn backup_game(game: &InstalledGame, backup_dir: &Path, progress: &Progress) -> Result<BackupReport, String> {
    let src = validate_game_source(game)?;
    ensure_safe_input_path(backup_dir, "backup folder")?;

    match fs::symlink_metadata(backup_dir) {
        Ok(m) if crate::is_symlink_or_reparse(&m) || !m.is_dir() => {
            return Err(format!("refusing backup folder {}: not a real directory", backup_dir.display()));
        }
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let parent = backup_dir.parent().ok_or_else(|| format!("backup folder {} has no parent", backup_dir.display()))?;
            let _ = ensure_real_dir(parent, "backup parent folder")?;
            fs::create_dir(backup_dir).map_err(|e| format!("could not create {}: {e}", backup_dir.display()))?;
        }
        Err(e) => return Err(format!("could not inspect backup folder {}: {e}", backup_dir.display())),
    }

    let canon_backup = ensure_real_dir(backup_dir, "backup folder")?;
    if canon_backup.starts_with(&src.canon_dir) || src.canon_dir.starts_with(&canon_backup) {
        return Err("Backup folder cannot overlap with the game install folder.".into());
    }

    struct Reservation(PathBuf);
    impl Drop for Reservation {
        fn drop(&mut self) {
            let _ = fs::remove_dir(&self.0);
        }
    }
    let lock = backup_dir.join(".aurora-backup.lock");
    fs::create_dir(&lock).map_err(|e| format!("could not reserve backup destination {}: {e}", lock.display()))?;
    let _reservation = Reservation(lock);

    let final_meta = backup_dir.join("aurora-backup.json");
    let acf_name = format!("appmanifest_{}.acf", game.app_id);
    let final_acf = backup_dir.join(&acf_name);
    let final_common = backup_dir.join("common");
    let final_game_dir = final_common.join(&src.folder_name);

    ensure_not_exists_or_symlink(&final_meta, "aurora-backup.json")?;
    ensure_not_exists_or_symlink(&final_acf, "backup appmanifest")?;
    if fs::symlink_metadata(&final_common).is_ok() {
        let _ = ensure_real_dir(&final_common, "backup common")?;
        ensure_not_exists_or_symlink(&final_game_dir, "backup game folder")?;
    }

    let has_ws = src.ws_acf.is_some() || src.ws_content.is_some();
    if has_ws && fs::symlink_metadata(backup_dir.join("workshop")).is_ok() {
        ensure_not_exists_or_symlink(&backup_dir.join("workshop"), "backup workshop folder")?;
    }

    let ws_bytes = src.ws_content.as_ref().map_or(0, |(_, t)| t.total_bytes);
    let acf_bytes = src.manifest_bytes.len() as u64 + src.ws_acf.as_ref().map_or(0, |(_, b)| b.len() as u64);
    let total_bytes = src.game_tree.total_bytes.saturating_add(ws_bytes).saturating_add(acf_bytes);
    if let Some(avail) = available_space(&canon_backup)
        && avail < total_bytes
    {
        return Err(format!("Not enough free space in backup folder (need {total_bytes} bytes, {avail} available)."));
    }

    progress.total_bytes.store(total_bytes.max(1), Ordering::Relaxed);
    progress.done_bytes.store(0, Ordering::Relaxed);

    let stage_root = backup_dir.join(format!(".aurora-backup-{}-{}", game.app_id, next_temp_tag()));
    fs::create_dir(&stage_root).map_err(|e| format!("could not create {}: {e}", stage_root.display()))?;
    let cleanup = || {
        let _ = remove_tree_safe(&stage_root);
    };

    let stage_res = (|| -> Result<BackupManifest, String> {
        let canon_stage = ensure_real_dir(&stage_root, "backup staging")?;
        let (stage_common, canon_stage_common) = ensure_real_subdir(&stage_root, &canon_stage, "common", "staging common")?;
        let (stage_game, canon_stage_game) = ensure_real_subdir(&stage_common, &canon_stage_common, &src.folder_name, "staging game")?;

        let mut dirs = Vec::with_capacity(src.game_tree.dirs.len());
        for rel_dir in &src.game_tree.dirs {
            if progress.cancel.load(Ordering::Relaxed) {
                return Err("Operation cancelled.".into());
            }
            create_dirs_inside(&stage_game, &canon_stage_game, rel_dir)?;
            dirs.push(rel_dir.to_string_lossy().replace('\\', "/"));
        }

        let mut io_buf = vec![0u8; IO_BUF_BYTES];
        let mut files = Vec::with_capacity(src.game_tree.files.len());
        for (rel_file, size, exec, _) in &src.game_tree.files {
            if let Some(p) = rel_file.parent()
                && !p.as_os_str().is_empty()
            {
                create_dirs_inside(&stage_game, &canon_stage_game, p)?;
            }
            let src_file = game.install_dir.join(rel_file);
            let dst_file = resolve_inside_no_symlinks(&stage_game, &canon_stage_game, rel_file)?;
            let sha256 = copy_file_verified_with_buf(&src_file, &dst_file, *size, *exec, progress, &mut io_buf)?;
            files.push(BackupFile {
                path: rel_file.to_string_lossy().replace('\\', "/"),
                size: *size,
                sha256,
                executable: *exec,
            });
        }

        let mut appworkshop = None;
        let mut appworkshop_sha256 = None;
        let mut workshop_dirs = Vec::new();
        let mut workshop_files = Vec::new();
        let links = backup_links(&src.game_tree)?;
        let mut workshop_links = Vec::new();
        if has_ws {
            let (stage_ws, canon_stage_ws) = ensure_real_subdir(&stage_root, &canon_stage, "workshop", "staging workshop")?;
            if let Some((_, ws_acf_bytes)) = &src.ws_acf {
                let ws_acf_name = format!("appworkshop_{}.acf", game.app_id);
                let sha = write_bytes_new_verified(&stage_ws.join(&ws_acf_name), ws_acf_bytes)?;
                progress.done_bytes.fetch_add(ws_acf_bytes.len() as u64, Ordering::Relaxed);
                appworkshop = Some(ws_acf_name);
                appworkshop_sha256 = Some(sha);
            }
            if let Some((src_ws_dir, ws_tree)) = &src.ws_content {
                workshop_links = backup_links(ws_tree)?;
                let (stage_ws_content, canon_ws_content) = ensure_real_subdir(&stage_ws, &canon_stage_ws, "content", "staging workshop content")?;
                let (stage_ws_app, canon_ws_app) = ensure_real_subdir(&stage_ws_content, &canon_ws_content, &game.app_id.to_string(), "staging workshop app")?;
                for rel_dir in &ws_tree.dirs {
                    create_dirs_inside(&stage_ws_app, &canon_ws_app, rel_dir)?;
                    workshop_dirs.push(rel_dir.to_string_lossy().replace('\\', "/"));
                }
                for (rel_file, size, exec, _) in &ws_tree.files {
                    if let Some(p) = rel_file.parent()
                        && !p.as_os_str().is_empty()
                    {
                        create_dirs_inside(&stage_ws_app, &canon_ws_app, p)?;
                    }
                    let src_file = src_ws_dir.join(rel_file);
                    let dst_file = resolve_inside_no_symlinks(&stage_ws_app, &canon_ws_app, rel_file)?;
                    let sha256 = copy_file_verified_with_buf(&src_file, &dst_file, *size, *exec, progress, &mut io_buf)?;
                    workshop_files.push(BackupFile {
                        path: rel_file.to_string_lossy().replace('\\', "/"),
                        size: *size,
                        sha256,
                        executable: *exec,
                    });
                }
            }
        }

        let appmanifest_sha256 = write_bytes_new_verified(&stage_root.join(&acf_name), &src.manifest_bytes)?;
        progress.done_bytes.fetch_add(src.manifest_bytes.len() as u64, Ordering::Relaxed);

        let mut seen_files = HashSet::with_capacity(files.len());
        for path in files.iter().map(|f| &f.path).chain(links.iter().map(|l| &l.path)) {
            let rel = validate_rel_path(path)?;
            if !seen_files.insert(dedup_rel_key(&rel)) {
                return Err(format!("cannot create cross-platform backup: case-colliding file path {path:?}"));
            }
        }
        let mut seen_ws = HashSet::with_capacity(workshop_files.len());
        for path in workshop_files.iter().map(|f| &f.path).chain(workshop_links.iter().map(|l| &l.path)) {
            let rel = validate_rel_path(path)?;
            if !seen_ws.insert(dedup_rel_key(&rel)) {
                return Err(format!("cannot create cross-platform backup: case-colliding workshop path {path:?}"));
            }
        }

        let created_at = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let manifest = BackupManifest {
            // An Aurora that would leave the links out without a word refuses version 2.
            version: if links.is_empty() && workshop_links.is_empty() { 1 } else { 2 },
            app_id: game.app_id,
            name: src.game_name.clone(),
            install_dir: src.folder_name.clone(),
            build_id: src.build_id,
            created_at,
            total_bytes: src.game_tree.total_bytes.saturating_add(ws_bytes),
            appmanifest: acf_name.clone(),
            appmanifest_sha256,
            dirs,
            files,
            appworkshop,
            appworkshop_sha256,
            workshop_dirs,
            workshop_files,
            links,
            workshop_links,
        };
        let json = serde_json::to_vec_pretty(&manifest).map_err(|e| format!("could not serialize backup manifest: {e}"))?;
        if json.len() as u64 > MAX_BACKUP_MANIFEST_BYTES {
            return Err(format!("backup manifest exceeds {} byte limit", MAX_BACKUP_MANIFEST_BYTES));
        }
        write_bytes_new_verified(&stage_root.join("aurora-backup.json"), &json)?;

        if progress.cancel.load(Ordering::Relaxed) {
            return Err("Operation cancelled.".into());
        }
        Ok(manifest)
    })();

    let manifest = match stage_res {
        Ok(m) => m,
        Err(e) => {
            cleanup();
            return Err(e);
        }
    };

    // Move staged artifacts into backup_dir cleanly.
    let (_, canon_backup_common) = match ensure_real_subdir(backup_dir, &canon_backup, "common", "backup common") {
        Ok(x) => x,
        Err(e) => {
            cleanup();
            return Err(e);
        }
    };
    let _ = canon_backup_common;
    let mut artifacts = vec![(stage_root.join("common").join(&src.folder_name), final_game_dir, true)];
    if has_ws {
        artifacts.push((stage_root.join("workshop"), backup_dir.join("workshop"), true));
    }
    artifacts.push((stage_root.join(&acf_name), final_acf, false));
    artifacts.push((stage_root.join("aurora-backup.json"), final_meta.clone(), false));
    let published = publish(&artifacts);
    cleanup();
    published?;

    if total_bytes == 0 {
        progress.done_bytes.store(1, Ordering::Relaxed);
    }

    Ok(BackupReport {
        app_id: game.app_id,
        backup_dir: backup_dir.to_path_buf(),
        manifest_path: final_meta,
        bytes_copied: total_bytes,
        files_copied: manifest.files.len() + manifest.workshop_files.len(),
    })
}

/// Rename staged folders (`true`) and files into place, all or none.
fn publish(artifacts: &[(PathBuf, PathBuf, bool)]) -> Result<(), String> {
    for (index, (source, dest, directory)) in artifacts.iter().enumerate() {
        if *directory {
            let _ = fs::remove_dir(dest); // an empty one
        }
        if let Err(e) = fs::rename(source, dest) {
            for (_, moved, directory) in artifacts[..index].iter().rev() {
                if *directory {
                    let _ = remove_tree_safe(moved);
                } else {
                    let _ = fs::remove_file(moved);
                }
            }
            return Err(format!("could not finalize {}: {e}", dest.display()));
        }
    }
    Ok(())
}

enum BackupLayout {
    Aurora {
        manifest: BackupManifest,
        game_dir: PathBuf,
        acf_path: PathBuf,
        ws_acf_path: Option<PathBuf>,
        ws_content_dir: Option<PathBuf>,
    },
    Standard {
        app_id: AppId,
        name: String,
        install_dir: String,
        build_id: u64,
        acf_bytes: Vec<u8>,
        game_dir: PathBuf,
        ws_acf: Option<(PathBuf, Vec<u8>)>,
        ws_content_dir: Option<PathBuf>,
        estimated_bytes: u64,
    },
}

const MAX_BACKUP_MANIFEST_BYTES: u64 = 16 * 1024 * 1024;

fn dedup_rel_key(rel: &Path) -> String {
    rel.to_string_lossy().replace('\\', "/").to_lowercase()
}

fn listed_links(links: &[BackupLink]) -> Result<Vec<(PathBuf, PathBuf)>, String> {
    // Put together again, a target has the separators of this system.
    links.iter().map(|l| Ok((validate_rel_path(&l.path)?, Path::new(&l.target).components().collect()))).collect()
}

fn read_and_validate_aurora_backup(backup_dir: &Path) -> Result<BackupLayout, String> {
    let meta_path = backup_dir.join("aurora-backup.json");
    let _ = ensure_real_file(&meta_path, "aurora-backup.json")?;
    let file = fs::File::open(&meta_path).map_err(|e| format!("could not read aurora-backup.json: {e}"))?;
    let mut raw_bytes = Vec::new();
    file.take(MAX_BACKUP_MANIFEST_BYTES + 1)
        .read_to_end(&mut raw_bytes)
        .map_err(|e| format!("could not read aurora-backup.json: {e}"))?;
    if raw_bytes.len() as u64 > MAX_BACKUP_MANIFEST_BYTES {
        return Err(format!("aurora-backup.json exceeds {} byte limit", MAX_BACKUP_MANIFEST_BYTES));
    }
    let raw = String::from_utf8(raw_bytes).map_err(|e| format!("invalid UTF-8 in aurora-backup.json: {e}"))?;
    let manifest: BackupManifest = serde_json::from_str(&raw).map_err(|e| format!("invalid aurora-backup.json: {e}"))?;

    if !matches!(manifest.version, 1 | 2) {
        return Err(format!("unsupported backup manifest version {}", manifest.version));
    }
    if manifest.app_id == 0 {
        return Err("invalid app_id in aurora-backup.json".into());
    }
    if !crate::is_valid_folder_name(&manifest.install_dir) {
        return Err(format!("unsafe install_dir {:?} in aurora-backup.json", manifest.install_dir));
    }
    let expected_acf = format!("appmanifest_{}.acf", manifest.app_id);
    if manifest.appmanifest != expected_acf {
        return Err(format!("unsafe appmanifest {:?} in aurora-backup.json", manifest.appmanifest));
    }
    if !is_valid_sha256_hex(&manifest.appmanifest_sha256) {
        return Err("invalid appmanifest_sha256 in aurora-backup.json".into());
    }

    let acf_path = backup_dir.join(&expected_acf);
    let (_, _, acf_installdir, _, _, _) = parse_and_validate_acf(&acf_path, Some(manifest.app_id))?;
    let dir_matches = if cfg!(windows) {
        acf_installdir.eq_ignore_ascii_case(&manifest.install_dir)
    } else {
        acf_installdir == manifest.install_dir
    };
    if !dir_matches {
        return Err("appmanifest installdir does not match aurora-backup.json".into());
    }
    let (_, actual_acf_sha) = sha256_file(&acf_path)?;
    if !actual_acf_sha.eq_ignore_ascii_case(&manifest.appmanifest_sha256) {
        return Err("backup integrity check failed: appmanifest SHA-256 mismatch".into());
    }

    let common_dir = backup_dir.join("common");
    let _ = ensure_real_dir(&common_dir, "backup common")?;
    let game_dir = common_dir.join(&manifest.install_dir);
    crate::validate_common_child(&common_dir, &game_dir)?;
    let canon_common = ensure_real_dir(&common_dir, "backup common")?;
    let canon_game = ensure_real_dir(&game_dir, "backup game folder")?;
    if canon_game.parent() != Some(canon_common.as_path()) {
        return Err("backup game folder escapes common directory".into());
    }

    for d in &manifest.dirs {
        validate_rel_path(d)?;
    }
    let mut seen = HashSet::with_capacity(manifest.files.len());
    for f in &manifest.files {
        let rel = validate_rel_path(&f.path)?;
        if !is_valid_sha256_hex(&f.sha256) {
            return Err(format!("invalid sha256 for {:?} in aurora-backup.json", f.path));
        }
        if !seen.insert(dedup_rel_key(&rel)) {
            return Err(format!("duplicate file entry {:?} in aurora-backup.json", f.path));
        }
    }
    for (rel, _) in listed_links(&manifest.links)? {
        if !seen.insert(dedup_rel_key(&rel)) {
            return Err(format!("duplicate link entry {:?} in aurora-backup.json", rel.display()));
        }
    }

    let mut ws_acf_path = None;
    let mut ws_content_dir = None;
    let ws_listed = !manifest.workshop_files.is_empty() || !manifest.workshop_dirs.is_empty() || !manifest.workshop_links.is_empty();
    if manifest.appworkshop.is_some() || ws_listed {
        let ws_root = backup_dir.join("workshop");
        let _ = ensure_real_dir(&ws_root, "backup workshop")?;
        if let Some(ws_acf_name) = &manifest.appworkshop {
            let expected_ws = format!("appworkshop_{}.acf", manifest.app_id);
            if ws_acf_name != &expected_ws {
                return Err(format!("unsafe appworkshop name {ws_acf_name:?}"));
            }
            let sha_want = manifest.appworkshop_sha256.as_deref().ok_or("missing appworkshop_sha256")?;
            if !is_valid_sha256_hex(sha_want) {
                return Err("invalid appworkshop_sha256".into());
            }
            let p = ws_root.join(ws_acf_name);
            let (_, actual) = sha256_file(&p)?;
            if !actual.eq_ignore_ascii_case(sha_want) {
                return Err("backup integrity check failed: appworkshop SHA-256 mismatch".into());
            }
            ws_acf_path = Some(p);
        }
        for d in &manifest.workshop_dirs {
            validate_rel_path(d)?;
        }
        let mut ws_seen = HashSet::with_capacity(manifest.workshop_files.len());
        for f in &manifest.workshop_files {
            let rel = validate_rel_path(&f.path)?;
            if !is_valid_sha256_hex(&f.sha256) {
                return Err(format!("invalid workshop sha256 for {:?}", f.path));
            }
            if !ws_seen.insert(dedup_rel_key(&rel)) {
                return Err(format!("duplicate workshop file {:?}", f.path));
            }
        }
        for (rel, _) in listed_links(&manifest.workshop_links)? {
            if !ws_seen.insert(dedup_rel_key(&rel)) {
                return Err(format!("duplicate workshop link {:?}", rel.display()));
            }
        }
        if ws_listed {
            let content = ws_root.join("content");
            let _ = ensure_real_dir(&content, "backup workshop content")?;
            let app_ws = content.join(manifest.app_id.to_string());
            let _ = ensure_real_dir(&app_ws, "backup workshop app folder")?;
            ws_content_dir = Some(app_ws);
        }
    }

    Ok(BackupLayout::Aurora { manifest, game_dir, acf_path, ws_acf_path, ws_content_dir })
}

fn find_standard_backup(backup_dir: &Path) -> Result<BackupLayout, String> {
    let mut candidates = Vec::new();
    let mut search_roots = vec![backup_dir.to_path_buf()];
    let steamapps_sub = backup_dir.join("steamapps");
    if let Ok(m) = fs::symlink_metadata(&steamapps_sub) {
        if crate::is_symlink_or_reparse(&m) {
            return Err(format!("refusing symlink at {}", steamapps_sub.display()));
        }
        if m.is_dir() {
            search_roots.push(steamapps_sub);
        }
    }

    for root in search_roots {
        let entries = fs::read_dir(&root).map_err(|e| format!("could not read {}: {e}", root.display()))?;
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            let Some(id_str) = name.strip_prefix("appmanifest_").and_then(|s| s.strip_suffix(".acf")) else {
                continue;
            };
            let Ok(id) = id_str.parse::<AppId>() else { continue };
            let acf_path = entry.path();
            let (parsed_id, game_name, install_dir, build_id, _, acf_bytes) = parse_and_validate_acf(&acf_path, Some(id))?;
            let common_candidate = root.join("common").join(&install_dir);
            let direct_candidate = root.join(&install_dir);
            let game_dir = if fs::symlink_metadata(&common_candidate).is_ok() {
                if let Ok(cm) = fs::symlink_metadata(&root.join("common"))
                    && (crate::is_symlink_or_reparse(&cm) || !cm.is_dir())
                {
                    return Err(format!("refusing symlink common directory in {}", root.display()));
                }
                let _ = ensure_real_dir(&common_candidate, "backup game folder")?;
                common_candidate
            } else if root == backup_dir && fs::symlink_metadata(&direct_candidate).is_ok() {
                let _ = ensure_real_dir(&direct_candidate, "backup game folder")?;
                direct_candidate
            } else {
                continue;
            };

            let ws_root = root.join("workshop");
            let mut ws_acf = None;
            let mut ws_content_dir = None;
            if let Ok(wm) = fs::symlink_metadata(&ws_root)
                && !crate::is_symlink_or_reparse(&wm)
                && wm.is_dir()
            {
                let wp = ws_root.join(format!("appworkshop_{parsed_id}.acf"));
                if fs::symlink_metadata(&wp).is_ok() {
                    let _ = ensure_real_file(&wp, "workshop manifest")?;
                    if let Ok(bytes) = fs::read(&wp) {
                        ws_acf = Some((wp, bytes));
                    }
                }
                let ws_content_root = ws_root.join("content");
                if fs::symlink_metadata(&ws_content_root).is_ok() {
                    let _ = ensure_real_dir(&ws_content_root, "workshop content root")?;
                    let wc = ws_content_root.join(parsed_id.to_string());
                    if fs::symlink_metadata(&wc).is_ok() {
                        let _ = ensure_real_dir(&wc, "workshop content")?;
                        ws_content_dir = Some(wc);
                    }
                }
            }
            let estimated_bytes = vdf::parse(std::str::from_utf8(&acf_bytes).unwrap_or(""))
                .ok()
                .and_then(|d| d.obj("AppState").and_then(|a| a.u64("SizeOnDisk")))
                .unwrap_or(0);
            candidates.push(BackupLayout::Standard {
                app_id: parsed_id,
                name: game_name,
                install_dir,
                build_id,
                acf_bytes,
                game_dir,
                ws_acf,
                ws_content_dir,
                estimated_bytes,
            });
        }
    }

    match candidates.len() {
        0 => {
            if backup_dir.join("sku.sis").exists() {
                Err("Valve compressed .sis backup archives aren't supported; choose an Aurora backup or a folder containing appmanifest_*.acf and game files.".into())
            } else {
                Err("No valid game backup found in this folder (expected aurora-backup.json or appmanifest_*.acf with game files).".into())
            }
        }
        1 => Ok(candidates.into_iter().next().unwrap()),
        _ => Err("Multiple game backups found in this folder; choose a specific game backup folder.".into()),
    }
}

fn inspect_backup_layout(backup_dir: &Path) -> Result<BackupLayout, String> {
    ensure_safe_input_path(backup_dir, "backup folder")?;
    let _ = ensure_real_dir(backup_dir, "backup folder")?;
    if fs::symlink_metadata(backup_dir.join("aurora-backup.json")).is_ok() {
        read_and_validate_aurora_backup(backup_dir)
    } else {
        find_standard_backup(backup_dir)
    }
}

/// Inspect a backup folder quickly for UI confirmation before restoring.
pub fn inspect_backup(backup_dir: &Path) -> Result<BackupInfo, String> {
    match inspect_backup_layout(backup_dir)? {
        BackupLayout::Aurora { manifest, .. } => Ok(BackupInfo {
            app_id: manifest.app_id,
            name: manifest.name,
            install_dir: manifest.install_dir,
            build_id: manifest.build_id,
            total_bytes: manifest.total_bytes,
            is_aurora: true,
            file_count: manifest.files.len(),
        }),
        BackupLayout::Standard { app_id, name, install_dir, build_id, estimated_bytes, .. } => Ok(BackupInfo {
            app_id,
            name,
            install_dir,
            build_id,
            total_bytes: estimated_bytes,
            is_aurora: false,
            file_count: 0,
        }),
    }
}

/// Restore a game backup (Aurora `aurora-backup.json` or standard Steam `.acf` + game files) into `dst_library`.
pub fn restore_game(backup_dir: &Path, dst_library: &Path, progress: &Progress) -> Result<RestoreReport, String> {
    let layout = inspect_backup_layout(backup_dir)?;
    ensure_safe_input_path(dst_library, "destination library")?;
    let canon_backup = ensure_real_dir(backup_dir, "backup folder")?;
    let canon_dst_lib = ensure_real_dir(dst_library, "destination library")?;

    match layout {
        BackupLayout::Aurora { manifest, game_dir, acf_path, ws_acf_path, ws_content_dir } => {
            // Reject any symlinks or unsafe entries inside the backup tree before copying:
            // the links of the game are only written down in the manifest.
            let _ = walk_dir_no_symlinks(&game_dir)?;
            if let Some(ws_dir) = &ws_content_dir {
                let _ = walk_dir_no_symlinks(ws_dir)?;
            }
            let (mut links, mut ws_links) = (listed_links(&manifest.links)?, listed_links(&manifest.workshop_links)?);
            let mut links_left_out = drop_outside_links(&mut links);
            links_left_out.extend(drop_outside_links(&mut ws_links));

            let targets = prepare_dst_targets(
                dst_library,
                &canon_dst_lib,
                manifest.app_id,
                if crate::is_soundtrack(manifest.app_id) == Some(true) { crate::MUSIC } else { "common" },
                &manifest.install_dir,
                ws_acf_path.is_some(),
                ws_content_dir.is_some(),
            )?;
            if targets.canon_dst_common.starts_with(&canon_backup) || canon_backup.starts_with(&targets.canon_dst_common) {
                return Err("Backup folder and destination library common folder cannot overlap.".into());
            }

            let acf_bytes = fs::read(&acf_path).map_err(|e| format!("could not read {}: {e}", acf_path.display()))?;
            let ws_acf_bytes = match &ws_acf_path {
                Some(p) => Some(fs::read(p).map_err(|e| format!("could not read {}: {e}", p.display()))?),
                None => None,
            };
            let total_bytes = manifest
                .files
                .iter()
                .map(|f| f.size)
                .sum::<u64>()
                .saturating_add(manifest.workshop_files.iter().map(|f| f.size).sum::<u64>())
                .saturating_add(acf_bytes.len() as u64)
                .saturating_add(ws_acf_bytes.as_ref().map_or(0, |b| b.len() as u64));
            if let Some(avail) = available_space(&targets.canon_dst_common)
                && avail < total_bytes
            {
                return Err(format!("Not enough free space in destination library (need {total_bytes} bytes, {avail} available)."));
            }

            progress.total_bytes.store(total_bytes.max(1), Ordering::Relaxed);
            progress.done_bytes.store(0, Ordering::Relaxed);

            let staged = StagedInstall::new(&targets, "restore", manifest.app_id, ws_content_dir.is_some(), ws_acf_bytes.is_some());
            let canon_backup_game = ensure_real_dir(&game_dir, "backup game folder")?;
            let stage_res = (|| -> Result<(), String> {
                fs::create_dir(&staged.stage_game).map_err(|e| format!("could not create {}: {e}", staged.stage_game.display()))?;
                let canon_stage = ensure_real_dir(&staged.stage_game, "restore staging")?;
                for d in &manifest.dirs {
                    let rel = validate_rel_path(d)?;
                    create_dirs_inside(&staged.stage_game, &canon_stage, &rel)?;
                }
                make_links(&staged.stage_game, &canon_stage, &links)?;
                let mut io_buf = vec![0u8; IO_BUF_BYTES];
                for f in &manifest.files {
                    let rel = validate_rel_path(&f.path)?;
                    if let Some(p) = rel.parent()
                        && !p.as_os_str().is_empty()
                    {
                        create_dirs_inside(&staged.stage_game, &canon_stage, p)?;
                    }
                    let src_file = resolve_inside_no_symlinks(&game_dir, &canon_backup_game, &rel)?;
                    let dst_file = resolve_inside_no_symlinks(&staged.stage_game, &canon_stage, &rel)?;
                    let got_sha = copy_file_verified_with_buf(&src_file, &dst_file, f.size, f.executable, progress, &mut io_buf)?;
                    if !got_sha.eq_ignore_ascii_case(&f.sha256) {
                        return Err(format!("Backup integrity check failed for {}: SHA-256 mismatch.", f.path));
                    }
                }
                if let (Some(src_ws_dir), Some(sws)) = (&ws_content_dir, &staged.stage_ws) {
                    let canon_ws_src = ensure_real_dir(src_ws_dir, "backup workshop content")?;
                    fs::create_dir(sws).map_err(|e| format!("could not create {}: {e}", sws.display()))?;
                    let canon_sws = ensure_real_dir(sws, "workshop staging")?;
                    for d in &manifest.workshop_dirs {
                        let rel = validate_rel_path(d)?;
                        create_dirs_inside(sws, &canon_sws, &rel)?;
                    }
                    make_links(sws, &canon_sws, &ws_links)?;
                    for f in &manifest.workshop_files {
                        let rel = validate_rel_path(&f.path)?;
                        if let Some(p) = rel.parent()
                            && !p.as_os_str().is_empty()
                        {
                            create_dirs_inside(sws, &canon_sws, p)?;
                        }
                        let src_file = resolve_inside_no_symlinks(src_ws_dir, &canon_ws_src, &rel)?;
                        let dst_file = resolve_inside_no_symlinks(sws, &canon_sws, &rel)?;
                        let got_sha = copy_file_verified_with_buf(&src_file, &dst_file, f.size, f.executable, progress, &mut io_buf)?;
                        if !got_sha.eq_ignore_ascii_case(&f.sha256) {
                            return Err(format!("Backup integrity check failed for workshop {}: SHA-256 mismatch.", f.path));
                        }
                    }
                }
                if let (Some(bytes), Some(sws_acf)) = (&ws_acf_bytes, &staged.stage_ws_acf) {
                    let got = write_bytes_new_verified(sws_acf, bytes)?;
                    if !got.eq_ignore_ascii_case(manifest.appworkshop_sha256.as_deref().unwrap_or("")) {
                        return Err("Backup integrity check failed for appworkshop manifest.".into());
                    }
                    progress.done_bytes.fetch_add(bytes.len() as u64, Ordering::Relaxed);
                }
                let got_acf = write_bytes_new_verified(&staged.stage_manifest, &acf_bytes)?;
                if !got_acf.eq_ignore_ascii_case(&manifest.appmanifest_sha256) {
                    return Err("Backup integrity check failed for appmanifest.".into());
                }
                progress.done_bytes.fetch_add(acf_bytes.len() as u64, Ordering::Relaxed);
                if progress.cancel.load(Ordering::Relaxed) {
                    return Err("Operation cancelled.".into());
                }
                Ok(())
            })();

            if let Err(e) = stage_res {
                staged.cleanup();
                return Err(e);
            }

            staged.commit(&targets)?;
            if total_bytes == 0 {
                progress.done_bytes.store(1, Ordering::Relaxed);
            }

            Ok(RestoreReport {
                app_id: manifest.app_id,
                name: manifest.name,
                library: dst_library.to_path_buf(),
                install_dir: targets.dst_dir,
                bytes_restored: total_bytes,
                files_restored: manifest.files.len() + manifest.workshop_files.len(),
                links_left_out,
                verified_aurora: true,
            })
        }
        BackupLayout::Standard { app_id, name, install_dir, acf_bytes, game_dir, ws_acf, ws_content_dir, .. } => {
            let mut game_tree = walk_dir(&game_dir)?;
            let mut ws_tree = match &ws_content_dir {
                Some(p) => Some((p.clone(), walk_dir(p)?)),
                None => None,
            };
            let mut links_left_out = drop_outside_links(&mut game_tree.links);
            if let Some((_, tree)) = &mut ws_tree {
                links_left_out.extend(drop_outside_links(&mut tree.links));
            }

            let targets = prepare_dst_targets(
                dst_library,
                &canon_dst_lib,
                app_id,
                if crate::is_soundtrack(app_id) == Some(true) { crate::MUSIC } else { "common" },
                &install_dir,
                ws_acf.is_some(),
                ws_tree.is_some(),
            )?;
            if targets.canon_dst_common.starts_with(&canon_backup) || canon_backup.starts_with(&targets.canon_dst_common) {
                return Err("Backup folder and destination library common folder cannot overlap.".into());
            }

            let total_bytes = game_tree
                .total_bytes
                .saturating_add(ws_tree.as_ref().map_or(0, |(_, t)| t.total_bytes))
                .saturating_add(acf_bytes.len() as u64)
                .saturating_add(ws_acf.as_ref().map_or(0, |(_, b)| b.len() as u64));
            if let Some(avail) = available_space(&targets.canon_dst_common)
                && avail < total_bytes
            {
                return Err(format!("Not enough free space in destination library (need {total_bytes} bytes, {avail} available)."));
            }

            progress.total_bytes.store(total_bytes.max(1), Ordering::Relaxed);
            progress.done_bytes.store(0, Ordering::Relaxed);

            let staged = StagedInstall::new(&targets, "restore", app_id, ws_tree.is_some(), ws_acf.is_some());
            let stage_res = (|| -> Result<(), String> {
                fs::create_dir(&staged.stage_game).map_err(|e| format!("could not create {}: {e}", staged.stage_game.display()))?;
                copy_walked_tree(&game_dir, &staged.stage_game, &game_tree, progress)?;
                if let (Some((src_ws_dir, wt)), Some(sws)) = (&ws_tree, &staged.stage_ws) {
                    fs::create_dir(sws).map_err(|e| format!("could not create {}: {e}", sws.display()))?;
                    copy_walked_tree(src_ws_dir, sws, wt, progress)?;
                }
                if let (Some((_, bytes)), Some(sws_acf)) = (&ws_acf, &staged.stage_ws_acf) {
                    write_bytes_new_verified(sws_acf, bytes)?;
                    progress.done_bytes.fetch_add(bytes.len() as u64, Ordering::Relaxed);
                }
                write_bytes_new_verified(&staged.stage_manifest, &acf_bytes)?;
                progress.done_bytes.fetch_add(acf_bytes.len() as u64, Ordering::Relaxed);
                if progress.cancel.load(Ordering::Relaxed) {
                    return Err("Operation cancelled.".into());
                }
                Ok(())
            })();

            if let Err(e) = stage_res {
                staged.cleanup();
                return Err(e);
            }

            staged.commit(&targets)?;
            if total_bytes == 0 {
                progress.done_bytes.store(1, Ordering::Relaxed);
            }

            let files_restored = game_tree.files.len() + ws_tree.as_ref().map_or(0, |(_, t)| t.files.len());
            Ok(RestoreReport {
                app_id,
                name,
                library: dst_library.to_path_buf(),
                install_dir: targets.dst_dir,
                bytes_restored: total_bytes,
                files_restored,
                links_left_out,
                verified_aurora: false,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_manifest() {
        let payload = proto::ContentManifestPayload {
            mappings: vec![
                proto::content_manifest_payload::FileMapping { filename: Some("bin\\game.exe".into()), size: Some(3), sha_content: Some(vec![1; 20]), ..Default::default() },
                proto::content_manifest_payload::FileMapping { filename: Some("bin".into()), flags: Some(64), ..Default::default() },
            ],
        };
        let body = payload.encode_to_vec();
        let mut data = PAYLOAD_MAGIC.to_le_bytes().to_vec();
        data.extend((body.len() as u32).to_le_bytes());
        data.extend(body);
        data.extend(END_MAGIC.to_le_bytes());
        let files = read_manifest(&data).unwrap().unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].path, "bin/game.exe");
    }

    #[test]
    fn refuses_to_uninstall_outside_common() {
        let g = InstalledGame {
            app_id: 1,
            name: "x".into(),
            install_dir: PathBuf::from("C:/Windows"),
            library: PathBuf::from("C:/Games"),
            size_on_disk: 0,
            last_updated: None,
            last_played: None,
            playtime_minutes: None,
            state: model::InstallState::Installed,
            last_update_bytes: None,
        };
        assert!(uninstall(&g).is_err());
    }

    #[test]
    fn refuses_dotdot_traversal_and_unlinks_symlink_without_deleting_target() {
        let lib = std::env::temp_dir().join(format!("sir-uninstall-sec-{}", std::process::id()));
        let _ = fs::remove_dir_all(&lib);
        let apps = lib.join("steamapps");
        let common = apps.join("common");
        let compat = apps.join("compatdata");
        fs::create_dir_all(&common).unwrap();
        fs::create_dir_all(&compat).unwrap();
        let save = compat.join("precious.sav");
        fs::write(&save, b"important save").unwrap();

        for bad_dir in [common.join(".."), common.join("."), common.join("sub").join("..")] {
            let g = InstalledGame {
                app_id: 99,
                name: "Evil".into(),
                install_dir: bad_dir.clone(),
                library: lib.clone(),
                size_on_disk: 0,
                last_updated: None,
                last_played: None,
                playtime_minutes: None,
                state: model::InstallState::Installed,
                last_update_bytes: None,
            };
            assert!(uninstall(&g).is_err(), "accepted {bad_dir:?}");
            assert!(save.exists(), "deleted steamapps/compatdata via {bad_dir:?}!");
            assert!(common.exists(), "deleted steamapps/common via {bad_dir:?}!");
        }

        #[cfg(unix)]
        {
            let outside = std::env::temp_dir().join(format!("sir-uninstall-ext-{}", std::process::id()));
            let _ = fs::remove_dir_all(&outside);
            fs::create_dir_all(&outside).unwrap();
            let victim = outside.join("victim.txt");
            fs::write(&victim, b"do not delete").unwrap();
            let sym_game = common.join("SymGame");
            std::os::unix::fs::symlink(&outside, &sym_game).unwrap();
            fs::write(apps.join("appmanifest_77.acf"), "\"AppState\" {}").unwrap();

            let g = InstalledGame {
                app_id: 77,
                name: "SymGame".into(),
                install_dir: sym_game.clone(),
                library: lib.clone(),
                size_on_disk: 0,
                last_updated: None,
                last_played: None,
                playtime_minutes: None,
                state: model::InstallState::Installed,
                last_update_bytes: None,
            };
            uninstall(&g).unwrap();
            assert!(victim.exists(), "uninstall followed top-level symlink and deleted target!");
            assert!(fs::symlink_metadata(&sym_game).is_err(), "symlink itself should be unlinked");
            assert!(!apps.join("appmanifest_77.acf").exists());
            let _ = fs::remove_dir_all(&outside);
        }

        let _ = fs::remove_dir_all(&lib);
    }

    fn temp_root(tag: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("aurora-manage-{tag}-{}-{}", std::process::id(), next_temp_tag()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        p
    }

    fn make_test_game(lib: &Path, app_id: AppId, folder: &str, name: &str, with_workshop: bool) -> InstalledGame {
        let apps = lib.join("steamapps");
        let common = apps.join("common");
        let dir = common.join(folder);
        fs::create_dir_all(dir.join("bin")).unwrap();
        fs::create_dir_all(dir.join("empty_sub")).unwrap();
        fs::write(dir.join("readme.txt"), b"hello aurora").unwrap();
        fs::write(dir.join("bin").join("run.sh"), b"#!/bin/sh\necho ok\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(dir.join("bin").join("run.sh"), fs::Permissions::from_mode(0o755)).unwrap();
        }
        let acf = format!(
            "\"AppState\"\n{{\n\t\"appid\"\t\t\"{app_id}\"\n\t\"name\"\t\t\"{name}\"\n\t\"installdir\"\t\t\"{folder}\"\n\t\"buildid\"\t\t\"4242\"\n\t\"SizeOnDisk\"\t\t\"30\"\n\t\"StateFlags\"\t\t\"4\"\n}}\n"
        );
        fs::write(apps.join(format!("appmanifest_{app_id}.acf")), acf).unwrap();

        if with_workshop {
            let ws = apps.join("workshop");
            let item_dir = ws.join("content").join(app_id.to_string()).join("9001");
            fs::create_dir_all(&item_dir).unwrap();
            fs::write(item_dir.join("mod.pak"), b"workshop-payload").unwrap();
            let ws_acf = format!(
                "\"AppWorkshop\"\n{{\n\t\"appid\"\t\t\"{app_id}\"\n\t\"WorkshopItemsInstalled\"\n\t{{\n\t\t\"9001\"\n\t\t{{\n\t\t\t\"size\"\t\t\"16\"\n\t\t\t\"timeupdated\"\t\t\"1700000000\"\n\t\t}}\n\t}}\n}}\n"
            );
            fs::write(ws.join(format!("appworkshop_{app_id}.acf")), ws_acf).unwrap();
        }

        InstalledGame {
            app_id,
            name: name.into(),
            install_dir: dir,
            library: lib.to_path_buf(),
            size_on_disk: 30,
            last_updated: None,
            last_played: None,
            playtime_minutes: None,
            state: InstallState::Installed,
            last_update_bytes: None,
        }
    }

    fn modified(path: &Path) -> SystemTime {
        fs::metadata(path).unwrap().modified().unwrap()
    }

    /// Give a file a time long ago, and return that time.
    fn make_old(path: &Path) -> SystemTime {
        let old = UNIX_EPOCH + std::time::Duration::from_secs(1_500_000_000);
        fs::File::options().write(true).open(path).unwrap().set_modified(old).unwrap();
        old
    }

    /// Nobody plays in these tests.
    fn move_game(game: &InstalledGame, to: &Path, progress: &Progress) -> Result<MoveReport, String> {
        super::move_game(game, to, progress, &|_| false)
    }

    /// Renames every folder or copies every folder.
    fn move_game_impl(game: &InstalledGame, to: &Path, progress: &Progress, rename: bool) -> Result<MoveReport, String> {
        move_with(game, to, progress, &|_| false, &|_| rename)
    }

    #[test]
    fn move_game_cross_dir_copy_and_same_fs_rename_with_workshop() {
        let root = temp_root("move");
        let lib1 = root.join("lib1");
        let lib2 = root.join("lib2");
        let lib3 = root.join("lib3");
        fs::create_dir_all(&lib1).unwrap();
        fs::create_dir_all(&lib2).unwrap();
        fs::create_dir_all(&lib3).unwrap();

        let game = make_test_game(&lib1, 620, "Portal 2", "Portal 2", true);
        let old = make_old(&game.install_dir.join("readme.txt"));

        // 1) Cross-filesystem copy+verify path (allow_rename = false).
        let p_copy = Progress::default();
        let rep1 = move_game_impl(&game, &lib2, &p_copy, false).unwrap();
        assert!(!rep1.used_rename);
        assert!(rep1.workshop_moved);
        assert_eq!(rep1.files_moved, 3);
        assert!((p_copy.fraction() - 1.0).abs() < 0.001);
        assert!(!lib1.join("steamapps/appmanifest_620.acf").exists());
        assert!(!lib1.join("steamapps/common/Portal 2").exists());
        assert!(!lib1.join("steamapps/workshop/appworkshop_620.acf").exists());
        assert!(!lib1.join("steamapps/workshop/content/620").exists());

        assert_eq!(fs::read(lib2.join("steamapps/common/Portal 2/readme.txt")).unwrap(), b"hello aurora");
        assert_eq!(modified(&lib2.join("steamapps/common/Portal 2/readme.txt")), old);
        assert!(lib2.join("steamapps/common/Portal 2/empty_sub").is_dir());
        assert_eq!(fs::read(lib2.join("steamapps/workshop/content/620/9001/mod.pak")).unwrap(), b"workshop-payload");
        assert!(lib2.join("steamapps/workshop/appworkshop_620.acf").is_file());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(lib2.join("steamapps/common/Portal 2/bin/run.sh")).unwrap().permissions().mode();
            assert_ne!(mode & 0o111, 0, "executable bit should be preserved");
        }
        let scanned2 = crate::scan_library(&lib2);
        assert_eq!(scanned2.len(), 1);
        assert_eq!(scanned2[0].app_id, 620);
        assert!(crate::scan_library(&lib1).is_empty());

        // 2) Same-filesystem atomic rename path (`move_game`).
        let moved_game = scanned2.into_iter().next().unwrap();
        let p_ren = Progress::default();
        let rep2 = move_game(&moved_game, &lib3, &p_ren).unwrap();
        assert!(rep2.used_rename);
        assert!(rep2.workshop_moved);
        assert!((p_ren.fraction() - 1.0).abs() < 0.001);
        assert!(!lib2.join("steamapps/appmanifest_620.acf").exists());
        assert!(!lib2.join("steamapps/common/Portal 2").exists());
        assert_eq!(fs::read(lib3.join("steamapps/common/Portal 2/bin/run.sh")).unwrap(), b"#!/bin/sh\necho ok\n");
        assert_eq!(fs::read(lib3.join("steamapps/workshop/content/620/9001/mod.pak")).unwrap(), b"workshop-payload");
        assert_eq!(crate::scan_library(&lib3).len(), 1);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn move_game_refuses_downloading_same_lib_existing_dest_and_cancel() {
        let root = temp_root("move-guards");
        let lib1 = root.join("lib1");
        let lib2 = root.join("lib2");
        fs::create_dir_all(&lib1).unwrap();
        fs::create_dir_all(&lib2).unwrap();

        let mut game = make_test_game(&lib1, 440, "TF2", "Team Fortress 2", false);
        game.state = InstallState::Downloading;
        assert!(move_game(&game, &lib2, &Progress::default()).is_err());
        game.state = InstallState::Installed;

        // Same library refused.
        assert!(move_game(&game, &lib1, &Progress::default()).is_err());

        // Existing destination dir refused without deleting destination or source.
        fs::create_dir_all(lib2.join("steamapps/common/TF2")).unwrap();
        fs::write(lib2.join("steamapps/common/TF2/keep.txt"), b"keep").unwrap();
        assert!(move_game(&game, &lib2, &Progress::default()).is_err());
        assert!(lib2.join("steamapps/common/TF2/keep.txt").exists());
        assert!(game.install_dir.join("readme.txt").exists());
        fs::remove_dir_all(lib2.join("steamapps/common/TF2")).unwrap();

        // Cancellation preserves source and cleans staging.
        let p = Progress::default();
        p.cancel.store(true, Ordering::Relaxed);
        assert!(move_game_impl(&game, &lib2, &p, false).is_err());
        assert!(game.install_dir.join("readme.txt").exists());
        assert!(lib1.join("steamapps/appmanifest_440.acf").exists());
        assert!(!lib2.join("steamapps/appmanifest_440.acf").exists());
        let left: Vec<_> = fs::read_dir(lib2.join("steamapps/common")).unwrap().flatten().collect();
        assert!(left.is_empty(), "staging should be cleaned up: {left:?}");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn links_are_judged_by_where_they_point() {
        let (root, rel) = (Path::new("/lib/game"), Path::new("bin/link"));
        for (target, inside) in [("data", true), ("../top", true), ("./a/../b", true), ("..", true), ("../../outside", false), ("../a/../../b", false)] {
            assert_eq!(link_inside(root, rel, Path::new(target)), inside, "{target}");
        }
        #[cfg(unix)]
        for (target, inside) in [("/lib/game/x", true), ("/lib/game/../other", false), ("/lib/game2", false), ("/", false)] {
            assert_eq!(link_inside(root, rel, Path::new(target)), inside, "{target}");
        }

        // From a backup: `up` leads to the top, so `sly` would end above it.
        let mut links: Vec<_> = [("a/b/up", "../.."), ("sly", "a/b/up/../.."), ("dot", "./a"), ("out", "../x"), ("full", "/lib/game/x")].map(|(at, to)| (at.into(), to.into())).into();
        assert_eq!(drop_outside_links(&mut links), ["sly", "out", "full"]);
        assert_eq!(links.len(), 2);
    }

    #[cfg(unix)]
    #[test]
    fn a_game_moves_with_its_links() {
        use std::os::unix::fs::symlink;
        let root = temp_root("links");
        let outside = root.join("outside");
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("mine.txt"), b"mine").unwrap();
        for lib in ["lib1", "lib2", "lib3"] {
            fs::create_dir_all(root.join(lib)).unwrap();
        }
        let game = make_test_game(&root.join("lib1"), 620, "Portal 2", "Portal 2", true);
        symlink("run.sh", game.install_dir.join("bin/start")).unwrap();
        symlink("../readme.txt", game.install_dir.join("bin/up")).unwrap();
        symlink("nowhere", game.install_dir.join("dangling")).unwrap();
        symlink(&outside, game.install_dir.join("mods")).unwrap();
        symlink("9001", root.join("lib1/steamapps/workshop/content/620/latest")).unwrap();

        // Copied, then renamed.
        for (from, to, rename) in [("lib1", "lib2", false), ("lib2", "lib3", true)] {
            let game = crate::scan_library(&root.join(from)).remove(0);
            let report = move_game_impl(&game, &root.join(to), &Progress::default(), rename).unwrap();
            assert_eq!(report.used_rename, rename);
            assert!(!game.install_dir.exists());
            let links = [("bin/start", Path::new("run.sh")), ("bin/up", Path::new("../readme.txt")), ("dangling", Path::new("nowhere")), ("mods", &outside)];
            for (at, target) in links {
                assert_eq!(fs::read_link(report.new_install_dir.join(at)).unwrap(), target, "{at} in {to}");
            }
            assert_eq!(fs::read_link(root.join(to).join("steamapps/workshop/content/620/latest")).unwrap(), Path::new("9001"));
            assert_eq!(fs::read(outside.join("mine.txt")).unwrap(), b"mine", "what a link points at stays where it is");
        }
        fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_link_that_would_break_stops_the_move() {
        use std::os::unix::fs::symlink;
        let root = temp_root("links-break");
        let (lib1, lib2) = (root.join("lib1"), root.join("lib2"));
        fs::create_dir_all(&lib2).unwrap();
        let game = make_test_game(&lib1, 620, "Portal 2", "Portal 2", true);
        symlink(&lib1, root.join("alias")).unwrap();
        let bad = game.install_dir.join("bad");
        let into = [game.install_dir.join("gone"), root.join("alias/steamapps/common/Portal 2/bin"), lib1.join("steamapps/workshop/content/620/9001")];
        for target in into.into_iter().chain(["../Other/x".into(), "../../../..".into()]) {
            symlink(&target, &bad).unwrap();
            for rename in [false, true] {
                let e = move_game_impl(&game, &lib2, &Progress::default(), rename).unwrap_err();
                assert!(e.starts_with(&bad.display().to_string()) && e.contains("would break"), "{e}");
            }
            assert!(game.install_dir.join("readme.txt").exists() && !lib2.join("steamapps").exists(), "nothing has changed");
            fs::remove_file(&bad).unwrap();
        }
        fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_backup_writes_links_down_and_restores_those_that_stay_inside() {
        use std::os::unix::fs::symlink;
        let root = temp_root("links-backup");
        let (lib1, lib2, bkp) = (root.join("lib1"), root.join("lib2"), root.join("backup"));
        fs::create_dir_all(&lib2).unwrap();
        fs::create_dir_all(root.join("outside")).unwrap();
        let game = make_test_game(&lib1, 620, "Portal 2", "Portal 2", true);
        symlink("run.sh", game.install_dir.join("bin/start")).unwrap();
        symlink("bin", game.install_dir.join("c:")).unwrap();
        symlink(root.join("outside"), game.install_dir.join("mods")).unwrap();
        symlink("9001", lib1.join("steamapps/workshop/content/620/latest")).unwrap();

        backup_game(&game, &bkp, &Progress::default()).unwrap();
        assert!(walk_dir(&bkp).unwrap().links.is_empty(), "the drive of a backup may not hold links");
        let read = || serde_json::from_slice::<BackupManifest>(&fs::read(bkp.join("aurora-backup.json")).unwrap()).unwrap();
        let mut manifest = read();
        assert_eq!((manifest.version, manifest.links.len(), manifest.workshop_links.len()), (2, 3, 1));

        let report = restore_game(&bkp, &lib2, &Progress::default()).unwrap();
        assert_eq!(report.links_left_out, ["mods"]);
        assert_eq!(fs::read_link(report.install_dir.join("bin/start")).unwrap(), Path::new("run.sh"));
        assert_eq!(fs::read_link(report.install_dir.join("c:")).unwrap(), Path::new("bin"));
        assert!(fs::symlink_metadata(report.install_dir.join("mods")).is_err());
        assert_eq!(fs::read_link(lib2.join("steamapps/workshop/content/620/latest")).unwrap(), Path::new("9001"));

        // A link in the place of a folder must not lead the files of the backup elsewhere.
        for path in ["bin", "readme.txt", "../x"] {
            manifest = BackupManifest { links: vec![BackupLink { path: path.into(), target: "empty_sub".into() }], ..manifest };
            fs::write(bkp.join("aurora-backup.json"), serde_json::to_vec(&manifest).unwrap()).unwrap();
            let lib3 = root.join("lib3");
            fs::create_dir_all(&lib3).unwrap();
            assert!(restore_game(&bkp, &lib3, &Progress::default()).is_err(), "{path}");
            assert!(!lib3.join("steamapps/common/Portal 2").exists());
        }
        fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(unix)]
    const SAVE: &str = "pfx/drive_c/users/steamuser/save.dat";

    /// A game with the prefix that Proton makes, links included, and shaders.
    /// Returns what is in the prefix.
    #[cfg(unix)]
    fn make_proton_game(lib: &Path, proton: &Path) -> (InstalledGame, WalkedTree) {
        use std::os::unix::fs::symlink;
        let game = make_test_game(lib, 620, "Portal 2", "Portal 2", true);
        let prefix = lib.join("steamapps/compatdata/620");
        fs::create_dir_all(prefix.join("pfx/dosdevices")).unwrap();
        fs::create_dir_all(prefix.join(SAVE).parent().unwrap()).unwrap();
        fs::write(prefix.join("version"), b"9.0-200").unwrap();
        fs::write(prefix.join(SAVE), b"level 7").unwrap();
        make_old(&prefix.join(SAVE));
        symlink("../drive_c", prefix.join("pfx/dosdevices/c:")).unwrap();
        symlink("/", prefix.join("pfx/dosdevices/z:")).unwrap();
        symlink(proton.join("ntdll.dll"), prefix.join("pfx/drive_c/ntdll.dll")).unwrap();
        let shaders = lib.join("steamapps/shadercache/620");
        fs::create_dir_all(&shaders).unwrap();
        fs::write(shaders.join("cache.foz"), b"shaders").unwrap();
        let tree = walk_dir(&prefix).unwrap();
        (game, tree)
    }

    /// The old library has everything, and nothing was left in the new one.
    #[cfg(unix)]
    fn assert_not_moved(game: &InstalledGame, prefix: &WalkedTree, to: &Path) {
        let old = game.library.join("steamapps");
        assert_eq!(&walk_dir(&old.join("compatdata/620")).unwrap(), prefix);
        assert_eq!(fs::read(old.join("compatdata/620").join(SAVE)).unwrap(), b"level 7");
        assert_eq!(fs::read(old.join("shadercache/620/cache.foz")).unwrap(), b"shaders");
        assert!(game.install_dir.join("readme.txt").exists() && old.join("workshop/content/620/9001/mod.pak").exists());
        assert_eq!(crate::scan_library(&game.library).len(), 1);
        assert!(old.join("workshop/appworkshop_620.acf").exists());
        if to.exists() {
            let left = walk_dir(to).unwrap();
            assert!(left.files.is_empty() && left.links.is_empty(), "{left:?}");
            assert!(left.dirs.iter().all(|d| !d.to_string_lossy().contains("aurora") && !d.ends_with("620") && !d.ends_with("Portal 2")), "{left:?}");
        }
    }

    /// Do something once so many bytes are copied.
    #[cfg(unix)]
    fn while_copying(progress: &Progress, bytes: u64, act: impl FnOnce() + Send, copy: impl FnOnce() -> Result<MoveReport, String>) -> Result<MoveReport, String> {
        let ended = AtomicBool::new(false);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                while progress.done_bytes.load(Ordering::Relaxed) < bytes && !ended.load(Ordering::Relaxed) {
                    std::thread::yield_now();
                }
                act();
            });
            let result = copy();
            ended.store(true, Ordering::Relaxed);
            result
        })
    }

    #[cfg(unix)]
    #[test]
    fn the_prefix_moves_with_its_game() {
        let root = temp_root("prefix");
        let proton = root.join("Proton");
        fs::create_dir_all(&proton).unwrap();
        fs::write(proton.join("ntdll.dll"), b"proton").unwrap();
        for lib in ["lib2/steamapps/compatdata/620", "lib3"] {
            fs::create_dir_all(root.join(lib)).unwrap();
        }
        let (_, prefix) = make_proton_game(&root.join("lib1"), &proton);

        // Copied to a library with an empty folder for it, then renamed.
        for (from, to, rename) in [("lib1", "lib2", false), ("lib2", "lib3", true)] {
            let (from, to) = (root.join(from), root.join(to));
            let game = crate::scan_library(&from).remove(0);
            assert_eq!(prefix_moves(&game, &to), Some(true));
            let progress = Progress::default();
            let report = move_game_impl(&game, &to, &progress, rename).unwrap();
            assert_eq!((report.used_rename, report.prefix_stayed, report.other_prefix, report.left_behind, report.files_moved), (rename, false, false, vec![], 6));
            assert!((progress.fraction() - 1.0).abs() < 0.001);
            // Where the game looks for it when it starts.
            let new = crate::compat::compat_data(&report.new_install_dir, 620).unwrap();
            assert_eq!(walk_dir(&new).unwrap(), prefix, "the same files, times and links");
            assert_eq!(fs::read(new.join("pfx/dosdevices/c:/users/steamuser/save.dat")).unwrap(), b"level 7");
            assert_eq!(fs::read(to.join("steamapps/shadercache/620/cache.foz")).unwrap(), b"shaders");
            for gone in ["compatdata/620", "shadercache/620", "common/Portal 2", "appmanifest_620.acf", "workshop/appworkshop_620.acf"] {
                assert!(fs::symlink_metadata(from.join("steamapps").join(gone)).is_err(), "{gone}");
            }
            assert_eq!(fs::read(proton.join("ntdll.dll")).unwrap(), b"proton", "links are not followed when the old prefix goes");
        }
        fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn two_prefixes_stay_where_they_are() {
        for rename in [false, true] {
            let root = temp_root("prefix-both");
            let (lib1, lib2) = (root.join("lib1"), root.join("lib2"));
            let (game, prefix) = make_proton_game(&lib1, &root);
            let own = lib2.join("steamapps/compatdata/620");
            fs::create_dir_all(&own).unwrap();
            fs::write(own.join("version"), b"8.0").unwrap();
            assert_eq!(prefix_moves(&game, &lib2), Some(false));
            assert!(move_game_impl(&game, &lib2, &Progress::default(), rename).unwrap().prefix_stayed);
            assert_eq!(walk_dir(&lib1.join("steamapps/compatdata/620")).unwrap(), prefix);
            assert_eq!(fs::read_dir(&own).unwrap().count(), 1);
            assert_eq!(fs::read(own.join("version")).unwrap(), b"8.0");
            assert!(lib2.join("steamapps/common/Portal 2/readme.txt").exists() && lib2.join("steamapps/shadercache/620/cache.foz").exists());
            fs::remove_dir_all(&root).unwrap();
        }
    }

    /// The way to use a drive that can't hold a prefix: its `compatdata` is a
    /// link to the one of another library.
    #[cfg(unix)]
    #[test]
    fn libraries_can_share_their_prefixes() {
        for rename in [false, true] {
            let root = temp_root("prefix-shared");
            let (lib1, lib2, lib3) = (root.join("lib1"), root.join("lib2"), root.join("lib3"));
            let (game, prefix) = make_proton_game(&lib1, &root);
            for lib in [&lib2, &lib3] {
                fs::create_dir_all(lib.join("steamapps")).unwrap();
            }
            std::os::unix::fs::symlink(lib1.join("steamapps/compatdata"), lib2.join("steamapps/compatdata")).unwrap();
            assert_eq!(prefix_moves(&game, &lib2), None);
            move_game_impl(&game, &lib2, &Progress::default(), rename).unwrap();
            assert_eq!(walk_dir(&lib1.join("steamapps/compatdata/620")).unwrap(), prefix);

            // From there to a library with prefixes of its own.
            let game = crate::scan_library(&lib2).remove(0);
            move_game_impl(&game, &lib3, &Progress::default(), rename).unwrap();
            assert_eq!(walk_dir(&lib3.join("steamapps/compatdata/620")).unwrap(), prefix);
            assert!(!lib1.join("steamapps/compatdata/620").exists() && lib2.join("steamapps/compatdata").is_dir());
            fs::remove_dir_all(&root).unwrap();
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_move_that_stops_leaves_the_old_prefix_complete() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let mode = |path: &Path, mode| fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
        let root = temp_root("prefix-stop");
        let (lib1, lib2) = (root.join("lib1"), root.join("lib2"));
        fs::create_dir_all(&lib2).unwrap();
        let (game, prefix) = make_proton_game(&lib1, &root);
        let old = lib1.join("steamapps/compatdata/620");

        // A link that would break, seen before anything is written.
        let bad = old.join("pfx/bad");
        for target in [Path::new("../../../../common/x"), &old.join("version"), &game.install_dir.join("bin")] {
            for rename in [false, true] {
                symlink(target, &bad).unwrap();
                let e = move_game_impl(&game, &lib2, &Progress::default(), rename).unwrap_err();
                fs::remove_file(&bad).unwrap();
                assert!(e.starts_with(&bad.display().to_string()) && e.contains("would break"), "{e}");
                assert!(!lib2.join("steamapps").exists());
                assert_not_moved(&game, &prefix, &lib2);
            }
        }

        // Copying: a file of the game can't be read, when the prefix is already there.
        let locked = game.install_dir.join("bin/run.sh");
        mode(&locked, 0o000);
        let e = move_game_impl(&game, &lib2, &Progress::default(), false).unwrap_err();
        mode(&locked, 0o755);
        assert!(e.contains("could not open"), "{e}");
        assert_not_moved(&game, &prefix, &lib2);

        // Renaming: the game can't leave its folder, when the prefix is already there.
        mode(&game.install_dir, 0o555);
        let e = move_game_impl(&game, &lib2, &Progress::default(), true).unwrap_err();
        mode(&game.install_dir, 0o755);
        assert!(e.contains("could not move") && e.contains("common/Portal 2"), "{e}");
        assert_not_moved(&game, &prefix, &lib2);

        // Nothing can be removed from the old library, seen before anything is
        // copied: the manifest and the prefix would stay there.
        for folder in [&lib1.join("steamapps"), old.parent().unwrap()] {
            for rename in [false, true] {
                let progress = Progress::default();
                mode(folder, 0o555);
                let e = move_game_impl(&game, &lib2, &progress, rename).unwrap_err();
                mode(folder, 0o755);
                assert!(e.starts_with(&format!("Can't write to {} (", folder.display())), "{e}");
                assert_eq!(progress.done_bytes.load(Ordering::Relaxed), 0);
                assert_not_moved(&game, &prefix, &lib2);
            }
        }

        // The game was started when everything was copied.
        let looks = AtomicU64::new(0);
        let started = |dir: &Path| dir == old && looks.fetch_add(1, Ordering::Relaxed) == 1;
        let e = move_with(&game, &lib2, &Progress::default(), &started, &|_| false).unwrap_err();
        assert_eq!((e.as_str(), looks.into_inner()), ("Close the game before moving it.", 2));
        assert_not_moved(&game, &prefix, &lib2);

        // Copying: cancelled, or a save is written, while the game is on its way.
        fs::write(game.install_dir.join("big.pak"), vec![7u8; 48 << 20]).unwrap();
        let progress = Progress::default();
        let cancel = || progress.cancel.store(true, Ordering::Relaxed);
        let e = while_copying(&progress, prefix.total_bytes + (1 << 20), cancel, || move_game_impl(&game, &lib2, &progress, false)).unwrap_err();
        assert_eq!(e, "Operation cancelled.");
        assert_not_moved(&game, &prefix, &lib2);
        let progress = Progress::default();
        let save = || fs::write(old.join("new save"), b"level 8").unwrap();
        let e = while_copying(&progress, prefix.total_bytes + (1 << 20), save, || move_game_impl(&game, &lib2, &progress, false)).unwrap_err();
        assert!(e.contains("compatdata/620 changed while it was copied"), "{e}");
        assert_eq!(fs::read(old.join("new save")).unwrap(), b"level 8");
        fs::remove_file(old.join("new save")).unwrap();
        assert_not_moved(&game, &prefix, &lib2);

        move_game(&game, &lib2, &Progress::default()).unwrap();
        assert_eq!(walk_dir(&lib2.join("steamapps/compatdata/620")).unwrap(), prefix, "and then it can still be moved");
        fs::remove_dir_all(&root).unwrap();
    }

    /// Runs `act` up to the step with this number. `None`: it was cut off there.
    #[cfg(unix)]
    fn cut_after<R>(steps: u32, act: impl FnOnce() -> R) -> Option<R> {
        STEPS.set(steps);
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(act)).ok();
        STEPS.set(u32::MAX);
        result
    }

    #[cfg(unix)]
    fn settle(libraries: &[PathBuf]) -> Vec<Result<MoveReport, String>> {
        cut_off_moves(libraries).iter().filter_map(|m| m.settle(&|_| false)).collect()
    }

    /// The names in `root` that a move leaves only when it is cut off.
    #[cfg(unix)]
    fn leftovers(root: &Path) -> Vec<PathBuf> {
        let tree = walk(root, false).unwrap();
        tree.dirs.into_iter().chain(tree.files.into_iter().map(|f| f.0)).chain(tree.links.into_iter().map(|l| l.0)).filter(|p| p.to_string_lossy().contains(".aurora")).collect()
    }

    #[cfg(unix)]
    #[test]
    fn a_move_that_was_cut_off_is_finished_or_undone() {
        for rename in [false, true] {
            let (mut finished, mut undone) = (0, 0);
            for steps in 0.. {
                let root = temp_root("cut");
                let libraries = [root.join("lib1"), root.join("lib2")];
                fs::create_dir_all(&libraries[1]).unwrap();
                let (game, prefix) = make_proton_game(&libraries[0], &root);
                if let Some(whole) = cut_after(steps, || move_game_impl(&game, &libraries[1], &Progress::default(), rename)) {
                    assert_eq!((whole.unwrap().left_behind, leftovers(&root)), (vec![], vec![]));
                    fs::remove_dir_all(&root).unwrap();
                    break;
                }
                assert!(!leftovers(&root).is_empty());
                // The next starts are cut off as well, each a step later than the one before.
                let told = (0..).find_map(|again| cut_after(again, || settle(&libraries))).unwrap();
                let there = usize::from(crate::scan_library(&libraries[0]).is_empty());
                let case = format!("rename {rename}, cut after {steps}: now in library {}", there + 1);
                assert_eq!(told.len(), 1, "{case}");
                match &told[0] {
                    Ok(report) => {
                        assert_eq!((there, &report.new_install_dir, &report.left_behind), (1, &libraries[1].join("steamapps/common/Portal 2"), &vec![]), "{case}");
                        finished += 1;
                    }
                    Err(e) => {
                        assert_eq!((there, e.as_str()), (0, format!("Moving Portal 2 was cut off. The game is still in {}.", libraries[0].display()).as_str()), "{case}");
                        undone += 1;
                    }
                }
                let apps = libraries[there].join("steamapps");
                assert_eq!(crate::scan_library(&libraries[there]).len(), 1, "{case}");
                assert_eq!(walk_dir(&apps.join("compatdata/620")).unwrap(), prefix, "{case}");
                for file in ["compatdata/620/pfx/drive_c/users/steamuser/save.dat", "shadercache/620/cache.foz", "common/Portal 2/readme.txt", "workshop/content/620/9001/mod.pak", "workshop/appworkshop_620.acf"] {
                    assert!(apps.join(file).is_file(), "{case}: {file}");
                }
                let other = walk_dir(&libraries[1 - there]).unwrap();
                assert!(other.files.is_empty() && other.links.is_empty() && other.dirs.iter().all(|d| !d.ends_with("620") && !d.ends_with("Portal 2")), "{case}: {other:?}");
                assert_eq!(leftovers(&root), Vec::<PathBuf>::new(), "{case}");
                assert!(settle(&libraries).is_empty(), "{case}");
                fs::remove_dir_all(&root).unwrap();
            }
            assert!(finished > 1 && undone > 1, "{finished} {undone}");
        }
    }

    /// Cuts a move of the game in `lib1` off at the first step after which `is` holds.
    #[cfg(unix)]
    fn cut_when(tag: &str, is: impl Fn(&Path, &Path) -> bool) -> (PathBuf, [PathBuf; 2]) {
        for steps in 0..99 {
            let root = temp_root(tag);
            let libraries = [root.join("lib1"), root.join("lib2")];
            fs::create_dir_all(&libraries[1]).unwrap();
            let (game, _) = make_proton_game(&libraries[0], &root);
            assert!(cut_after(steps, || move_game_impl(&game, &libraries[1], &Progress::default(), false)).is_none());
            if is(&libraries[0].join("steamapps"), &libraries[1].join("steamapps")) {
                return (root, libraries);
            }
            fs::remove_dir_all(&root).unwrap();
        }
        panic!("no such step");
    }

    #[cfg(unix)]
    #[test]
    fn a_cut_off_move_keeps_what_was_played_since() {
        let journal = |apps: &Path| fs::read_dir(apps).unwrap().flatten().find(|e| e.path().extension().is_some_and(|x| x == "json")).map(|e| e.path());
        let marked = |apps: &Path| fs::read_to_string(journal(apps).unwrap()).unwrap().ends_with("moved\n");
        let save = |lib: &Path| lib.join("steamapps/compatdata/620").join(SAVE);

        // Both libraries have a record, and Steam started the game in the old one.
        let (root, libs) = cut_when("cut-played", |old, new| marked(old) && old.join("appmanifest_620.acf").exists() && new.join("appmanifest_620.acf").exists());
        fs::write(save(&libs[0]), b"level 8").unwrap();
        assert!(settle(&libs)[0].is_err());
        assert_eq!((fs::read(save(&libs[0])).unwrap(), save(&libs[1]).exists(), leftovers(&root)), (b"level 8".to_vec(), false, vec![]));
        assert!(crate::scan_library(&libs[1]).is_empty() && crate::scan_library(&libs[0]).len() == 1);
        fs::remove_dir_all(&root).unwrap();

        // It was started in the new one: the move is finished, and that save counts.
        let (root, libs) = cut_when("cut-played-there", |old, _| marked(old));
        fs::write(save(&libs[1]), b"level 9").unwrap();
        assert!(settle(&libs)[0].is_ok());
        assert_eq!((fs::read(save(&libs[1])).unwrap(), save(&libs[0]).exists()), (b"level 9".to_vec(), false));
        fs::remove_dir_all(&root).unwrap();

        // Something still wrote to the old prefix: it stays, and the player is told.
        let (root, libs) = cut_when("cut-late", |old, _| !old.join("appmanifest_620.acf").exists());
        fs::write(save(&libs[0]), b"level 8").unwrap();
        let report = settle(&libs).remove(0).unwrap();
        assert!(report.left_behind.len() == 1 && report.left_behind[0].contains("may hold a newer save"), "{:?}", report.left_behind);
        assert_eq!((fs::read(save(&libs[0])).unwrap(), fs::read(save(&libs[1])).unwrap(), leftovers(&root)), (b"level 8".to_vec(), b"level 7".to_vec(), vec![]));
        fs::remove_dir_all(&root).unwrap();

        // The player gave up on it: uninstalled the game here and installed it there.
        let (root, libs) = cut_when("cut-reinstalled", |_, new| new.join("compatdata").read_dir().is_ok_and(|mut d| d.next().is_some()));
        fs::remove_file(libs[0].join("steamapps/appmanifest_620.acf")).unwrap();
        fs::remove_dir_all(libs[0].join("steamapps/common/Portal 2")).unwrap();
        make_test_game(&libs[1], 620, "Portal 2", "Portal 2", false);
        assert!(settle(&libs).is_empty(), "there is nothing to tell");
        assert!(save(&libs[0]).exists() && libs[1].join("steamapps/common/Portal 2/readme.txt").exists());
        assert_eq!(leftovers(&root), Vec::<PathBuf>::new());
        fs::remove_dir_all(&root).unwrap();
    }

    /// Cut off when the old prefix had gone already: the copy is the only one.
    #[cfg(unix)]
    #[test]
    fn a_cut_off_move_keeps_the_only_copy_of_the_saves() {
        let save = |lib: &Path| lib.join("steamapps/compatdata/620").join(SAVE);
        let empty = |dir: PathBuf| dir.read_dir().unwrap().next().is_none();
        let only_copy = |old: &Path, _: &Path| !old.join("appmanifest_620.acf").exists() && empty(old.join("compatdata")) && !empty(old.join("common"));
        let start_anew = |lib: &Path| {
            fs::create_dir_all(save(lib).parent().unwrap()).unwrap();
            fs::write(save(lib), b"level 1").unwrap();
        };
        let told = |libs: &[PathBuf; 2]| format!("Portal 2 is in {} again since it was moved. Its saves from before are still in {}.", libs[0].display(), libs[1].join("steamapps/compatdata/620").display());

        // The new drive is away at the next start, and the game is installed here again.
        let (root, libs) = cut_when("cut-only-copy", only_copy);
        fs::rename(&libs[1], root.join("away")).unwrap();
        assert!(settle(&libs).is_empty());
        let _ = fs::remove_dir_all(libs[0].join("steamapps/common/Portal 2"));
        make_test_game(&libs[0], 620, "Portal 2", "Portal 2", false);
        start_anew(&libs[0]);
        fs::rename(root.join("away"), &libs[1]).unwrap();
        assert_eq!(settle(&libs).remove(0).unwrap_err(), told(&libs));
        assert_eq!((fs::read(save(&libs[0])).unwrap(), fs::read(save(&libs[1])).unwrap()), (b"level 1".to_vec(), b"level 7".to_vec()));
        assert!(libs[1].join("steamapps/common/Portal 2/readme.txt").exists(), "it is installed there too");
        assert_eq!(leftovers(&root), Vec::<PathBuf>::new());
        fs::remove_dir_all(&root).unwrap();

        // The official client moves it back before Aurora starts, and it may be started or not.
        for started in [false, true] {
            let (root, libs) = cut_when("cut-moved-back", only_copy);
            let [old, new] = [&libs[0], &libs[1]].map(|lib| lib.join("steamapps"));
            let _ = fs::remove_dir_all(old.join("common/Portal 2"));
            for path in ["common/Portal 2", "appmanifest_620.acf"] {
                fs::rename(new.join(path), old.join(path)).unwrap();
            }
            if started {
                start_anew(&libs[0]);
            }
            assert_eq!(settle(&libs).remove(0).unwrap_err(), told(&libs));
            assert_eq!((fs::read(save(&libs[1])).unwrap(), save(&libs[0]).exists(), leftovers(&root)), (b"level 7".to_vec(), started, vec![]));
            assert_eq!(prefix_left_in(620, &libs[0], &libs).is_some(), !started, "the next start asks about them");
            fs::remove_dir_all(&root).unwrap();
        }

        // One step earlier the old prefix is only on its way out: it goes back.
        let aside = |old: &Path, _: &Path| old.join("compatdata").read_dir().unwrap().flatten().any(|e| e.file_name().to_string_lossy().starts_with(".aurora-old"));
        let (root, libs) = cut_when("cut-aside", aside);
        make_test_game(&libs[0], 620, "Portal 2", "Portal 2", false);
        let record = libs[0].join("steamapps/appmanifest_620.acf");
        fs::write(&record, fs::read_to_string(&record).unwrap() + "\n").unwrap();
        assert!(settle(&libs).is_empty(), "both libraries have the saves");
        assert_eq!((fs::read(save(&libs[0])).unwrap(), fs::read(save(&libs[1])).unwrap(), leftovers(&root)), (b"level 7".to_vec(), b"level 7".to_vec(), vec![]));
        fs::remove_dir_all(&root).unwrap();
    }

    /// The last step fails, and undoing the ones before it is cut off.
    #[cfg(unix)]
    #[test]
    fn what_a_failed_move_takes_back_is_not_taken_for_a_game() {
        use std::os::unix::fs::PermissionsExt;
        for steps in 0.. {
            let root = temp_root("cut-back");
            let libs = [root.join("lib1"), root.join("lib2")];
            fs::create_dir_all(&libs[1]).unwrap();
            let (game, prefix) = make_proton_game(&libs[0], &root);
            let there = libs[1].join("steamapps");
            let mode = |mode| fs::set_permissions(&there, fs::Permissions::from_mode(mode)).unwrap();
            // Once everything is copied, no record can be written there any more.
            let looks = AtomicU64::new(0);
            let lock = |dir: &Path| {
                if dir.ends_with("compatdata/620") && looks.fetch_add(1, Ordering::Relaxed) == 1 {
                    mode(0o555);
                }
                false
            };
            let whole = cut_after(steps, || move_with(&game, &libs[1], &Progress::default(), &lock, &|_| false));
            mode(0o755);
            settle(&libs);
            assert_not_moved(&game, &prefix, &libs[1]);
            assert_eq!(leftovers(&root), Vec::<PathBuf>::new(), "cut after {steps}");
            assert!(settle(&libs).is_empty());
            fs::remove_dir_all(&root).unwrap();
            if let Some(whole) = whole {
                assert!(whole.is_err());
                assert!(steps > 20, "{steps}");
                break;
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_cut_off_move_of_a_soundtrack_is_settled_too() {
        for steps in 0.. {
            let root = temp_root("cut-music");
            let libs = [root.join("lib1"), root.join("lib2")];
            fs::create_dir_all(&libs[1]).unwrap();
            fs::create_dir_all(libs[0].join("steamapps/music/Songs")).unwrap();
            fs::write(libs[0].join("steamapps/music/Songs/1.mp3"), b"la").unwrap();
            fs::write(libs[0].join("steamapps/appmanifest_7.acf"), r#""AppState" { "appid" "7" "name" "Songs" "installdir" "Songs" "StateFlags" "4" }"#).unwrap();
            let game = crate::scan_library(&libs[0]).remove(0);
            let whole = cut_after(steps, || move_game_impl(&game, &libs[1], &Progress::default(), false));
            let told = settle(&libs);
            let there: Vec<_> = libs.iter().map(|lib| (lib.join("steamapps/music/Songs/1.mp3").exists(), crate::scan_library(lib).len())).collect();
            let moved = whole.is_some() || told[0].is_ok();
            assert_eq!(there, if moved { [(false, 0), (true, 1)] } else { [(true, 1), (false, 0)] }, "cut after {steps}");
            assert!(told.iter().flatten().all(|report| report.new_install_dir == libs[1].join("steamapps/music/Songs")));
            assert_eq!(leftovers(&root), Vec::<PathBuf>::new());
            fs::remove_dir_all(&root).unwrap();
            if whole.is_some() {
                break;
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_cut_off_move_waits_for_its_drive_and_its_game() {
        let (root, libs) = cut_when("cut-waits", |_, _| true);
        let game = crate::scan_library(&libs[0]).remove(0);
        let found = cut_off_moves(&libs);
        assert_eq!((found.len(), found[0].app_id, &found[0].to), (1, 620, &libs[1]));
        assert!(found[0].settle(&|_| true).is_none(), "the game runs");
        assert!(cut_off_moves(&libs[..1]).is_empty(), "the other drive isn't there");
        fs::rename(&libs[1], root.join("away")).unwrap();
        assert!(found[0].settle(&|_| false).is_none());
        fs::rename(root.join("away"), &libs[1]).unwrap();
        assert_eq!(leftovers(&root).len(), 1);
        assert_eq!(settle(&libs).len(), 1);

        // Another Aurora is at it.
        let part = Part::new(game.install_dir.clone(), libs[1].join("steamapps/common/Portal 2"), WalkedTree::default());
        let running = Journal::begin(620, [&libs[0], &libs[1]], "Portal 2", &journal::new_tag(), &[part], [false; 2]).unwrap();
        // A journal that isn't complete goes, unless it is being written.
        let [writes, cut] = ["7-0", "8-0"].map(|tag| libs[0].join(format!("steamapps/.aurora-move-620-{tag}.json.tmp")));
        let held = fs::File::create(&writes).unwrap();
        held.lock().unwrap();
        fs::write(&cut, "{").unwrap();
        assert!(cut_off_moves(&libs).is_empty());
        assert!(writes.exists() && !cut.exists());
        drop(held);
        assert!(cut_off_moves(&libs).is_empty() && !writes.exists());
        running.end();
        assert_eq!(leftovers(&root), Vec::<PathBuf>::new());

        // Folders of an older Aurora, and a journal that nobody here wrote.
        let apps = libs[0].join("steamapps");
        fs::create_dir_all(apps.join("common/.aurora-move-620-1-0")).unwrap();
        let plan = |folder: &str, tag: &str, kind: &str| format!(r#"{{"app_id":620,"to":{:?},"folder":"{folder}","tag":"{tag}","pieces":[{{"kind":"{kind}","copied":"x"}}],"prefix_stayed":false,"other_prefix":false}}"#, libs[1]);
        for (folder, tag, kind) in [("../..", "5", "common"), ("Portal 2", "5/../..", "common"), ("Portal 2", "5", "../common"), ("Portal 2", "6", "common")] {
            let path = apps.join(".aurora-move-620-5.json");
            fs::write(&path, plan(folder, tag, kind)).unwrap();
            assert!(cut_off_moves(&libs).is_empty(), "{folder} {tag} {kind}");
            fs::remove_file(path).unwrap();
        }
        assert!(apps.join("common/.aurora-move-620-1-0").exists() && crate::scan_library(&libs[0]).len() == 1);
        fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_prefix_that_was_left_behind_is_brought_over() {
        for rename in [false, true] {
            for steps in 0.. {
                let root = temp_root("bring");
                let libraries = ["lib1", "lib2", "lib3"].map(|lib| root.join(lib));
                let [old, new, _] = &libraries;
                let (_, prefix) = make_proton_game(old, &root);
                assert_eq!(prefix_left_in(620, new, &libraries), None, "the game is still there");
                // As an earlier Aurora moved it.
                fs::create_dir_all(new.join("steamapps/common")).unwrap();
                fs::create_dir_all(libraries[2].join("steamapps/compatdata/620/pfx")).unwrap();
                for path in ["common/Portal 2", "appmanifest_620.acf"] {
                    fs::rename(old.join("steamapps").join(path), new.join("steamapps").join(path)).unwrap();
                }
                fs::write(old.join("steamapps/compatdata/620/pfx/user.reg"), b"").unwrap();
                assert_eq!(prefix_left_in(620, new, &libraries).as_ref(), Some(old), "the one that was used");
                let prefix = WalkedTree { files: walk_dir(&old.join("steamapps/compatdata/620")).unwrap().files, ..prefix };
                let game = crate::scan_library(new).remove(0);
                assert!(bring_with(&game, &root, &Progress::default(), &|_| false, &|_| rename).unwrap_err().contains("no saves"));
                assert!(bring_with(&game, old, &Progress::default(), &|_| true, &|_| rename).unwrap_err().contains("Close the game"));

                let whole = cut_after(steps, || bring_with(&game, old, &Progress::default(), &|_| false, &|_| rename));
                let told = settle(&libraries);
                assert!(told.is_empty(), "the game itself is where it was: {told:?}");
                let complete = |lib: &Path| walk_dir(&lib.join("steamapps/compatdata/620")).is_ok_and(|tree| tree == prefix);
                assert!(complete(new) || complete(old), "rename {rename}, cut after {steps}");
                assert_eq!(leftovers(&root), Vec::<PathBuf>::new());
                assert_eq!(crate::scan_library(new).len(), 1);
                if let Some(whole) = whole {
                    assert_eq!(whole, Ok(vec![]));
                    assert!(complete(new) && !old.join("steamapps/compatdata/620").exists());
                    assert!(prefix_left_in(620, new, &libraries).is_none(), "the game has one");
                    fs::remove_dir_all(&root).unwrap();
                    break;
                }
                fs::remove_dir_all(&root).unwrap();
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_save_written_after_the_copy_is_kept() {
        let root = temp_root("prefix-late");
        let (_, prefix) = make_proton_game(&root.join("lib1"), &root);
        let old = root.join("lib1/steamapps/compatdata/620");
        let part = Part::new(old.clone(), root.join("lib2/steamapps/compatdata/620"), prefix.clone());
        let remove_old = || journal::remove_old(&old, 620, "1", |now| part.unchanged(now));
        fs::write(old.join(SAVE), b"level 8").unwrap();
        let e = remove_old().unwrap_err();
        assert!(e.starts_with(&format!("{} changed after it was copied", old.display())), "{e}");
        assert_eq!(fs::read(old.join(SAVE)).unwrap(), b"level 8");
        fs::write(old.join(SAVE), b"level 7").unwrap();
        make_old(&old.join(SAVE));
        remove_old().unwrap();
        assert_eq!(fs::read_dir(old.parent().unwrap()).unwrap().count(), 0);
        fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_prefix_that_is_a_link_moves_as_a_link() {
        use std::os::unix::fs::symlink;
        for (rename, relative) in [(false, false), (true, false), (true, true)] {
            let root = temp_root("prefix-link");
            let (lib1, lib2, own) = (root.join("lib1"), root.join("lib2"), root.join("prefixes/620"));
            fs::create_dir_all(&lib2).unwrap();
            fs::create_dir_all(own.parent().unwrap()).unwrap();
            let (game, prefix) = make_proton_game(&lib1, &root);
            let (old, new) = (lib1.join("steamapps/compatdata/620"), lib2.join("steamapps/compatdata/620"));
            fs::rename(&old, &own).unwrap();
            symlink(if relative { Path::new("../../../prefixes/620") } else { &own }, &old).unwrap();
            assert_eq!(prefix_moves(&game, &lib2), Some(true));
            let report = move_game_impl(&game, &lib2, &Progress::default(), rename).unwrap();
            assert_eq!((report.prefix_stayed, report.left_behind), (false, vec![]));
            assert!(fs::symlink_metadata(&old).is_err());
            assert!(fs::symlink_metadata(&new).unwrap().is_symlink() && new.canonicalize().unwrap() == own.canonicalize().unwrap());
            assert_eq!(walk_dir(&own).unwrap(), prefix);

            // One that leads into the game would lead nowhere.
            let inside = report.new_install_dir.join("prefix");
            fs::create_dir(&inside).unwrap();
            fs::remove_file(&new).unwrap();
            symlink(&inside, &new).unwrap();
            let e = move_game_impl(&crate::scan_library(&lib2).remove(0), &lib1, &Progress::default(), rename).unwrap_err();
            assert!(e.starts_with(&new.display().to_string()) && e.contains("would break"), "{e}");
            fs::remove_dir_all(&root).unwrap();
        }
    }

    /// A file system that takes any name, as those of Linux do.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_prefix_may_hold_any_name() {
        use std::os::unix::ffi::OsStrExt;
        let root = temp_root("prefix-names");
        let (lib1, lib2) = (root.join("lib1"), root.join("lib2"));
        fs::create_dir_all(&lib2).unwrap();
        let (game, _) = make_proton_game(&lib1, &root);
        let names = [&b"a\\b"[..], b"a\nb", b"caf\xe9.sav"].map(std::ffi::OsStr::from_bytes);
        let drive = |lib: &Path| lib.join("steamapps/compatdata/620/pfx/drive_c");
        for name in names {
            fs::write(drive(&lib1).join(name), b"level 7").unwrap();
        }
        assert!(std::process::Command::new("mkfifo").arg(drive(&lib1).join("pipe")).status().unwrap().success());
        let report = move_game_impl(&game, &lib2, &Progress::default(), false).unwrap();
        assert_eq!(report.left_behind, [""; 0]);
        for name in names {
            assert_eq!(fs::read(drive(&lib2).join(name)).unwrap(), b"level 7");
        }
        assert!(!drive(&lib2).join("pipe").exists() && !drive(&lib1).exists());
        fs::remove_dir_all(&root).unwrap();
    }

    /// The prefixes are on another drive than two libraries that share one.
    #[cfg(unix)]
    #[test]
    fn only_what_changes_its_drive_is_copied() {
        use std::os::unix::fs::MetadataExt;
        let root = temp_root("prefix-drive");
        let (lib1, lib2) = (root.join("lib1"), root.join("lib2"));
        fs::create_dir_all(&lib2).unwrap();
        let (game, prefix) = make_proton_game(&lib1, &root);
        let file = |dir: &Path| fs::metadata(dir.join("readme.txt")).unwrap().ino();
        let (old, progress) = (file(&game.install_dir), Progress::default());
        let report = move_with(&game, &lib2, &progress, &|_| false, &|dir| !dir.ends_with("compatdata/620")).unwrap();
        assert_eq!((report.used_rename, file(&report.new_install_dir)), (false, old));
        assert_eq!(walk_dir(&lib2.join("steamapps/compatdata/620")).unwrap(), prefix);
        assert!(!lib1.join("steamapps/compatdata/620").exists() && !game.install_dir.exists());
        let copied = progress.total_bytes.load(Ordering::Relaxed);
        assert!((prefix.total_bytes..prefix.total_bytes + 1000).contains(&copied), "{copied}");
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_move_counts_only_what_it_copies() {
        let root = temp_root("room");
        let (lib1, lib2) = (root.join("lib1"), root.join("lib2"));
        fs::create_dir_all(&lib2).unwrap();
        let mut game = make_test_game(&lib1, 620, "Portal 2", "Portal 2", true);
        game.size_on_disk = u64::MAX;
        assert_eq!(sizes_beside(&game), [0, 0, 16]);
        assert_eq!(room_for_move(&game, &lib2, [1, 2, 3]), (0, true), "a rename takes no room");
        // Together two folders can be too large for a drive that has room for each.
        let half = available_space(&root).unwrap() / 2;
        let copy = |bytes: u64| (root.clone(), bytes);
        assert_eq!(missing_space(&[copy(half / 2), copy(half / 2)]), 0);
        assert!(missing_space(&[copy(half), copy(half), copy(half)]) > 0);
        fs::remove_dir_all(&root).unwrap();
    }

    /// As the official client leaves it when it is closed during an update.
    #[test]
    fn a_game_that_steam_updates_is_not_moved() {
        let root = temp_root("updating");
        let (lib1, lib2) = (root.join("lib1"), root.join("lib2"));
        fs::create_dir_all(&lib2).unwrap();
        let game = make_test_game(&lib1, 620, "Portal 2", "Portal 2", false);
        let part = lib1.join("steamapps/downloading/620");
        fs::create_dir_all(&part).unwrap();
        assert_eq!(move_game(&game, &lib2, &Progress::default()).unwrap_err(), "Wait for the download to finish before modifying this game.");
        fs::remove_dir(&part).unwrap();
        move_game(&game, &lib2, &Progress::default()).unwrap();
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn backup_reservation_and_rollback_preserve_other_artifacts() {
        let root = temp_root("backup-reservation");
        let lib = root.join("lib");
        let game = make_test_game(&lib, 730, "CS2", "CS2", false);
        let dest = root.join("dest");
        fs::create_dir_all(dest.join(".aurora-backup.lock")).unwrap();
        assert!(backup_game(&game, &dest, &Progress::default()).unwrap_err().contains("reserve"));
        assert!(dest.join(".aurora-backup.lock").is_dir());
        fs::write(root.join("source"), b"new").unwrap();
        fs::write(dest.join("other"), b"previous").unwrap();
        let artifacts = [
            (root.join("source"), dest.join("new"), false),
            (root.join("missing"), dest.join("other"), false),
        ];
        assert!(publish(&artifacts).is_err());
        assert!(!dest.join("new").exists());
        assert_eq!(fs::read(dest.join("other")).unwrap(), b"previous");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rejects_dotdot_and_symlinks_in_move_backup_and_restore() {
        let root = temp_root("sec");
        let lib1 = root.join("lib1");
        let lib2 = root.join("lib2");
        let outside = root.join("outside");
        let bkp = root.join("backup");
        fs::create_dir_all(&lib1).unwrap();
        fs::create_dir_all(&lib2).unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("secret.txt"), b"secret").unwrap();

        let game = make_test_game(&lib1, 730, "CS2", "Counter-Strike 2", false);

        // `..` traversal rejected everywhere.
        let mut bad = game.clone();
        bad.install_dir = lib1.join("steamapps/common/..").join("common/CS2");
        assert!(move_game(&bad, &lib2, &Progress::default()).is_err());
        assert!(backup_game(&bad, &bkp, &Progress::default()).is_err());
        assert!(move_game(&game, &lib2.join("..").join("lib2"), &Progress::default()).is_err());
        assert!(backup_game(&game, &bkp.join("..").join("backup"), &Progress::default()).is_err());
        assert!(restore_game(&bkp.join("..").join("backup"), &lib2, &Progress::default()).is_err());
        assert!(restore_game(&bkp, &lib2.join("..").join("lib2"), &Progress::default()).is_err());

        #[cfg(unix)]
        {
            // Clean backup first, then plant a symlink inside the backup and verify restore rejects it.
            backup_game(&game, &bkp, &Progress::default()).unwrap();
            std::os::unix::fs::symlink(outside.join("secret.txt"), bkp.join("common/CS2/planted")).unwrap();
            assert!(restore_game(&bkp, &lib2, &Progress::default()).is_err());
            assert!(!lib2.join("steamapps/common/CS2").exists());

            // Symlinked destination library must be rejected.
            let sym_lib = root.join("sym_lib");
            std::os::unix::fs::symlink(&lib2, &sym_lib).unwrap();
            assert!(move_game(&game, &sym_lib, &Progress::default()).is_err());
            assert!(restore_game(&bkp, &sym_lib, &Progress::default()).is_err());
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn backup_and_restore_aurora_round_trip_and_integrity_checks() {
        let root = temp_root("backup-rt");
        let lib1 = root.join("lib1");
        let lib2 = root.join("lib2");
        let bkp = root.join("backups").join("Hades (1145360)");
        fs::create_dir_all(&lib1).unwrap();
        fs::create_dir_all(&lib2).unwrap();
        fs::create_dir_all(root.join("backups")).unwrap();

        let game = make_test_game(&lib1, 1145360, "Hades", "Hades", true);
        let old = make_old(&game.install_dir.join("readme.txt"));
        let p_bkp = Progress::default();
        let brep = backup_game(&game, &bkp, &p_bkp).unwrap();
        assert_eq!(brep.files_copied, 3);
        assert!((p_bkp.fraction() - 1.0).abs() < 0.001);
        assert!(bkp.join("aurora-backup.json").is_file());
        assert!(bkp.join("appmanifest_1145360.acf").is_file());
        assert!(bkp.join("common/Hades/readme.txt").is_file());

        let info = inspect_backup(&bkp).unwrap();
        assert!(info.is_aurora);
        assert_eq!(info.app_id, 1145360);
        assert_eq!(info.name, "Hades");
        assert_eq!(info.install_dir, "Hades");
        assert_eq!(info.build_id, 4242);
        assert_eq!(info.file_count, 2);
        let json = fs::read_to_string(bkp.join("aurora-backup.json")).unwrap();
        assert!(json.contains("\"version\": 1,") && !json.contains("links"), "without links it is what an older Aurora writes and reads");

        // Corrupt a backed-up file: restore MUST fail SHA-256 check and leave lib2 clean.
        let bad_bkp = root.join("bad_bkp");
        fs::create_dir_all(&bad_bkp).unwrap();
        let p_corrupt = Progress::default();
        backup_game(&game, &bad_bkp, &p_corrupt).unwrap();
        fs::write(bad_bkp.join("common/Hades/readme.txt"), b"TAMPERED!!!!").unwrap();
        let err = restore_game(&bad_bkp, &lib2, &Progress::default()).unwrap_err();
        assert!(err.contains("SHA-256") || err.contains("mismatch") || err.contains("size"), "unexpected err: {err}");
        assert!(!lib2.join("steamapps/common/Hades").exists());
        assert!(!lib2.join("steamapps/appmanifest_1145360.acf").exists());

        // Corrupt appmanifest_1145360.acf without updating aurora-backup.json: MUST fail.
        let bad_acf_bkp = root.join("bad_acf_bkp");
        backup_game(&game, &bad_acf_bkp, &Progress::default()).unwrap();
        let mut acf_text = fs::read_to_string(bad_acf_bkp.join("appmanifest_1145360.acf")).unwrap();
        acf_text.push_str("\n// tampered\n");
        fs::write(bad_acf_bkp.join("appmanifest_1145360.acf"), acf_text).unwrap();
        let err = restore_game(&bad_acf_bkp, &lib2, &Progress::default()).unwrap_err();
        assert!(err.contains("SHA-256") || err.contains("mismatch"), "unexpected err: {err}");

        // Valid round-trip restore into lib2.
        uninstall(&game).unwrap();
        assert!(crate::scan_library(&lib1).is_empty());

        let p_res = Progress::default();
        let rrep = restore_game(&bkp, &lib2, &p_res).unwrap();
        assert!(rrep.verified_aurora);
        assert_eq!(rrep.app_id, 1145360);
        assert_eq!(rrep.files_restored, 3);
        assert!((p_res.fraction() - 1.0).abs() < 0.001);

        assert_eq!(fs::read(lib2.join("steamapps/common/Hades/readme.txt")).unwrap(), b"hello aurora");
        assert_eq!(modified(&lib2.join("steamapps/common/Hades/readme.txt")), old);
        assert!(lib2.join("steamapps/common/Hades/empty_sub").is_dir());
        assert_eq!(fs::read(lib2.join("steamapps/workshop/content/1145360/9001/mod.pak")).unwrap(), b"workshop-payload");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(lib2.join("steamapps/common/Hades/bin/run.sh")).unwrap().permissions().mode();
            assert_ne!(mode & 0o111, 0, "executable bit should be preserved on restore");
        }
        let scanned = crate::scan_library(&lib2);
        assert_eq!(scanned.len(), 1);
        assert_eq!(scanned[0].app_id, 1145360);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn restore_supports_standard_steam_backup_layouts() {
        let root = temp_root("std-bkp");

        // Layout A: <bkp>/appmanifest_<id>.acf + <bkp>/common/<installdir>
        let bkp_a = root.join("layout_a");
        fs::create_dir_all(bkp_a.join("common/GameA")).unwrap();
        fs::write(bkp_a.join("common/GameA/data.bin"), b"payload-a").unwrap();
        fs::write(
            bkp_a.join("appmanifest_101.acf"),
            "\"AppState\" { \"appid\" \"101\" \"name\" \"Game A\" \"installdir\" \"GameA\" \"StateFlags\" \"4\" }",
        )
        .unwrap();
        let lib_a = root.join("lib_a");
        fs::create_dir_all(&lib_a).unwrap();
        let info_a = inspect_backup(&bkp_a).unwrap();
        assert!(!info_a.is_aurora);
        assert_eq!(info_a.app_id, 101);
        let rep_a = restore_game(&bkp_a, &lib_a, &Progress::default()).unwrap();
        assert!(!rep_a.verified_aurora);
        assert_eq!(fs::read(lib_a.join("steamapps/common/GameA/data.bin")).unwrap(), b"payload-a");
        assert_eq!(crate::scan_library(&lib_a).len(), 1);

        // Layout B: <bkp>/steamapps/appmanifest_<id>.acf + <bkp>/steamapps/common/<installdir>
        let bkp_b = root.join("layout_b");
        fs::create_dir_all(bkp_b.join("steamapps/common/GameB")).unwrap();
        fs::write(bkp_b.join("steamapps/common/GameB/data.bin"), b"payload-b").unwrap();
        fs::write(
            bkp_b.join("steamapps/appmanifest_102.acf"),
            "\"AppState\" { \"appid\" \"102\" \"name\" \"Game B\" \"installdir\" \"GameB\" \"StateFlags\" \"4\" }",
        )
        .unwrap();
        let lib_b = root.join("lib_b");
        fs::create_dir_all(&lib_b).unwrap();
        restore_game(&bkp_b, &lib_b, &Progress::default()).unwrap();
        assert_eq!(fs::read(lib_b.join("steamapps/common/GameB/data.bin")).unwrap(), b"payload-b");
        assert_eq!(crate::scan_library(&lib_b)[0].app_id, 102);

        // Layout C: <bkp>/appmanifest_<id>.acf + <bkp>/<installdir>
        let bkp_c = root.join("layout_c");
        fs::create_dir_all(bkp_c.join("GameC")).unwrap();
        fs::write(bkp_c.join("GameC/data.bin"), b"payload-c").unwrap();
        fs::write(
            bkp_c.join("appmanifest_103.acf"),
            "\"AppState\" { \"appid\" \"103\" \"name\" \"Game C\" \"installdir\" \"GameC\" \"StateFlags\" \"4\" }",
        )
        .unwrap();
        let lib_c = root.join("lib_c");
        fs::create_dir_all(&lib_c).unwrap();
        restore_game(&bkp_c, &lib_c, &Progress::default()).unwrap();
        assert_eq!(fs::read(lib_c.join("steamapps/common/GameC/data.bin")).unwrap(), b"payload-c");
        assert_eq!(crate::scan_library(&lib_c)[0].app_id, 103);

        // Tampered aurora-backup.json traversal rejected.
        let bkp_bad_json = root.join("bad_json");
        fs::create_dir_all(bkp_bad_json.join("common/Evil")).unwrap();
        fs::write(bkp_bad_json.join("appmanifest_104.acf"), "\"AppState\" { \"appid\" \"104\" \"installdir\" \"Evil\" }").unwrap();
        fs::write(
            bkp_bad_json.join("aurora-backup.json"),
            r#"{"version":1,"app_id":104,"name":"Evil","install_dir":"../Evil","build_id":1,"created_at":1,"total_bytes":0,"appmanifest":"appmanifest_104.acf","appmanifest_sha256":"0000000000000000000000000000000000000000000000000000000000000000","files":[]}"#,
        )
        .unwrap();
        assert!(inspect_backup(&bkp_bad_json).is_err());

        // Refuses restoring onto an existing installation without clobbering it.
        assert!(restore_game(&bkp_c, &lib_c, &Progress::default()).is_err());
        assert_eq!(fs::read(lib_c.join("steamapps/common/GameC/data.bin")).unwrap(), b"payload-c");

        // A link that leaves a standard Steam backup folder isn't followed or made again.
        #[cfg(unix)]
        {
            let outside = root.join("outside_std");
            fs::create_dir_all(&outside).unwrap();
            fs::write(outside.join("leak.txt"), b"secret").unwrap();
            std::os::unix::fs::symlink(outside.join("leak.txt"), bkp_c.join("GameC/sym")).unwrap();
            std::os::unix::fs::symlink("data.bin", bkp_c.join("GameC/same")).unwrap();
            let lib_c2 = root.join("lib_c2");
            fs::create_dir_all(&lib_c2).unwrap();
            assert_eq!(restore_game(&bkp_c, &lib_c2, &Progress::default()).unwrap().links_left_out, ["sym"]);
            let restored = lib_c2.join("steamapps/common/GameC");
            assert!(fs::symlink_metadata(restored.join("sym")).is_err());
            assert_eq!(fs::read_link(restored.join("same")).unwrap(), Path::new("data.bin"));
        }

        let _ = fs::remove_dir_all(&root);
    }
}

/// A workshop item installed for a game (from `appworkshop_<app>.acf`).
#[derive(Debug, Clone)]
pub struct WorkshopItem {
    pub id: u64,
    pub size: u64,
    /// Unix seconds.
    pub updated: u64,
    pub folder: PathBuf,
}

/// A value parsed from a file, re-read only when the file changes (its size
/// or modification time): pages call these every frame, and a workshop
/// manifest can list thousands of mods.
pub(crate) fn cached_read<T: Clone + Send + 'static>(cache: &'static std::sync::Mutex<Option<std::collections::HashMap<PathBuf, (Option<std::time::SystemTime>, u64, T)>>>, path: &Path, parse: impl FnOnce(Option<String>) -> T) -> T {
    let stamp = fs::metadata(path).ok().map(|m| (m.modified().ok(), m.len()));
    let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
    let map = guard.get_or_insert_with(Default::default);
    if let (Some((modified, len)), Some((m, l, v))) = (stamp, map.get(path)) {
        if *m == modified && *l == len {
            return v.clone();
        }
    }
    let value = parse(fs::read_to_string(path).ok());
    match stamp {
        Some((modified, len)) => {
            map.insert(path.to_path_buf(), (modified, len, value.clone()));
        }
        None => {
            map.remove(path);
        }
    }
    value
}

pub fn workshop_items(game: &InstalledGame) -> Vec<WorkshopItem> {
    workshop_items_in(&game.library, game.app_id)
}

/// The Workshop items of a game that are in this library folder.
pub fn workshop_items_in(library: &Path, app: AppId) -> Vec<WorkshopItem> {
    static CACHE: std::sync::Mutex<Option<std::collections::HashMap<PathBuf, (Option<std::time::SystemTime>, u64, Vec<WorkshopItem>)>>> = std::sync::Mutex::new(None);
    let ws = library.join("steamapps").join("workshop");
    let acf = ws.join(format!("appworkshop_{app}.acf"));
    cached_read(&CACHE, &acf, |text| parse_workshop_items(app, &ws, text))
}

fn parse_workshop_items(app: AppId, ws: &Path, text: Option<String>) -> Vec<WorkshopItem> {
    let Some(text) = text else { return Vec::new() };
    let Ok(doc) = vdf::parse(&text) else { return Vec::new() };
    let content = ws.join("content").join(app.to_string());
    let mut items: Vec<WorkshopItem> = doc
        .path(&["AppWorkshop", "WorkshopItemsInstalled"])
        .map(|o| {
            o.iter()
                .filter_map(|(id, v)| {
                    let o = v.as_obj()?;
                    let id: u64 = id.parse().ok()?;
                    Some(WorkshopItem { id, size: o.u64("size").unwrap_or(0), updated: o.u64("timeupdated").unwrap_or(0), folder: content.join(id.to_string()) })
                })
                .collect()
        })
        .unwrap_or_default();
    items.sort_by_key(|i| std::cmp::Reverse(i.updated));
    items
}

/// Delete a workshop item's downloaded files (Steam re-downloads it unless
/// you also unsubscribe).
pub fn delete_workshop_files(item: &WorkshopItem) -> Result<(), String> {
    // Only ever delete <library>/steamapps/workshop/content/<app>/<item>.
    if !crate::has_only_normal_components(&item.folder) {
        return Err("unexpected workshop folder".into());
    }
    let named_right = item.folder.file_name().is_some_and(|n| n.to_string_lossy() == item.id.to_string());
    let Some(app_dir) = item.folder.parent() else {
        return Err("unexpected workshop folder".into());
    };
    let in_content = app_dir
        .parent()
        .is_some_and(|p| p.file_name().is_some_and(|n| n == "content") && p.parent().is_some_and(|w| w.file_name().is_some_and(|n| n == "workshop")));
    if !named_right || !in_content {
        return Err("unexpected workshop folder".into());
    }
    match fs::symlink_metadata(&item.folder) {
        Ok(m) if crate::is_symlink_or_reparse(&m) => {
            crate::unlink_symlink_or_junction(&item.folder, &m).map_err(|e| e.to_string())?;
        }
        Ok(m) if m.is_dir() => {
            let canon_parent = app_dir.canonicalize().map_err(|e| e.to_string())?;
            let canon_item = item.folder.canonicalize().map_err(|e| e.to_string())?;
            if canon_item == canon_parent || canon_item.parent() != Some(canon_parent.as_path()) {
                return Err("workshop folder escapes content directory".into());
            }
            fs::remove_dir_all(&item.folder).map_err(|e| e.to_string())?;
        }
        Ok(_) => return Err("unexpected workshop folder".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.to_string()),
    }
    Ok(())
}

/// What Steam has fetched of the update that waits for this game, and what it
/// fetches in all. `None` until Steam has worked it out.
pub fn pending_update(game: &InstalledGame) -> Option<(u64, u64)> {
    waiting_update(game).0
}

/// When Steam has planned the update that waits for this game, in seconds since
/// 1970. `None` when it named no time.
pub fn planned_update(game: &InstalledGame) -> Option<u64> {
    waiting_update(game).1
}

type WaitingUpdate = (Option<(u64, u64)>, Option<u64>);

fn waiting_update(game: &InstalledGame) -> WaitingUpdate {
    static CACHE: std::sync::Mutex<Option<std::collections::HashMap<PathBuf, (Option<std::time::SystemTime>, u64, WaitingUpdate)>>> = std::sync::Mutex::new(None);
    if game.state == InstallState::Installed {
        return Default::default(); // the numbers are those of the last update
    }
    cached_read(&CACHE, &manifest_file(game), |text| {
        let Some(doc) = text.and_then(|t| vdf::parse(&t).ok()) else { return Default::default() };
        let Some(app) = doc.obj("AppState") else { return Default::default() };
        let size = app.u64("BytesToDownload").filter(|&b| b > 0).map(|all| (app.u64("BytesDownloaded").unwrap_or(0).min(all), all));
        (size, app.u64("ScheduledAutoUpdate").filter(|&t| t > 0))
    })
}

/// Build id and branch Steam has installed (from the app manifest).
pub fn installed_build(game: &InstalledGame) -> (u64, String) {
    installed_build_manifest(&manifest_file(game))
}

/// Branch Steam has installed for an app given its `install_dir`
/// (`<library>/steamapps/common/<folder>`), defaulting to `"public"`.
pub fn installed_branch_for(app_id: AppId, install_dir: &Path) -> String {
    let Some(steamapps) = install_dir.parent().and_then(Path::parent) else {
        return "public".into();
    };
    installed_build_manifest(&steamapps.join(format!("appmanifest_{app_id}.acf"))).1
}

fn installed_build_manifest(path: &Path) -> (u64, String) {
    static CACHE: std::sync::Mutex<Option<std::collections::HashMap<PathBuf, (Option<std::time::SystemTime>, u64, (u64, String))>>> = std::sync::Mutex::new(None);
    cached_read(&CACHE, path, parse_installed_build)
}

fn parse_installed_build(text: Option<String>) -> (u64, String) {
    let Some(text) = text else { return (0, "public".into()) };
    let Ok(doc) = vdf::parse(&text) else { return (0, "public".into()) };
    let app = doc.obj("AppState");
    let build = app.and_then(|a| a.u64("buildid")).unwrap_or(0);
    let branch = app.and_then(|a| a.path(&["UserConfig"])).and_then(|u| u.str("BetaKey")).filter(|b| !b.is_empty()).unwrap_or("public").to_string();
    (build, branch)
}

#[cfg(test)]
mod waiting_update_tests {
    use super::*;

    #[test]
    fn the_record_of_a_game_tells_the_size_and_the_time_of_its_update() {
        let top = std::env::temp_dir().join(format!("sir-waiting-{}", std::process::id()));
        fs::create_dir_all(top.join("steamapps")).unwrap();
        let read = |id: u32, more: &str| {
            fs::write(top.join(format!("steamapps/appmanifest_{id}.acf")), format!(r#""AppState" {{ "appid" "{id}" "name" "Game {id}" "installdir" "{id}" {more} }}"#)).unwrap();
            let game = crate::scan_library(&top).into_iter().find(|g| g.app_id == id).unwrap();
            (pending_update(&game), planned_update(&game))
        };
        assert_eq!(read(1, r#""StateFlags" "6" "BytesToDownload" "50000" "BytesDownloaded" "0" "ScheduledAutoUpdate" "1800000000""#), (Some((0, 50000)), Some(1_800_000_000)));
        assert_eq!(read(2, r#""StateFlags" "6" "ScheduledAutoUpdate" "0""#), (None, None));
        assert_eq!(read(3, r#""StateFlags" "6""#), (None, None));
        // Steam leaves the time of an old update in the record of a game that is up to date.
        assert_eq!(read(4, r#""StateFlags" "4" "BytesToDownload" "9" "ScheduledAutoUpdate" "1700000000""#), (None, None));
        let _ = fs::remove_dir_all(&top);
    }
}

#[cfg(test)]
mod cached_read_tests {
    use super::*;

    #[test]
    fn rereads_only_when_the_file_changes() {
        static CACHE: std::sync::Mutex<Option<std::collections::HashMap<PathBuf, (Option<std::time::SystemTime>, u64, String)>>> = std::sync::Mutex::new(None);
        let dir = std::env::temp_dir().join(format!("sir-cached-read-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.acf");
        fs::write(&path, "one").unwrap();
        let read = |calls: &mut u32| cached_read(&CACHE, &path, |t| {
            *calls += 1;
            t.unwrap_or_default()
        });
        let mut calls = 0;
        assert_eq!(read(&mut calls), "one");
        assert_eq!(read(&mut calls), "one");
        assert_eq!(calls, 1, "unchanged file: parsed once");
        fs::write(&path, "two!").unwrap();
        assert_eq!(read(&mut calls), "two!");
        assert_eq!(calls, 2);
        fs::remove_file(&path).unwrap();
        assert_eq!(read(&mut calls), "");
        let _ = fs::remove_dir_all(&dir);
    }
}
