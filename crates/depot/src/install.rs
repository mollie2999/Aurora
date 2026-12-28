//! Installing or updating depots into a game folder.
//!
//! - Files that are already correct are skipped.
//! - On updates, chunks that didn't change are copied from the installed file
//!   instead of downloaded (the old manifest says where they are).
//! - Chunks download in parallel; each is verified (SHA-1) before it's written,
//!   those from a cache on the home network too.
//! - A chunk that no server answers for is tried again until the connection is
//!   back (see [`CUT_LIMIT`]). When a download stops, the chunks that have
//!   arrived are still written.
//! - New files are written to `*.sirpart` and renamed when complete, so an
//!   interrupted install never leaves a half-written game file.

use crate::cdn::Cdn;
use crate::manifest::{Chunk, FileEntry, Manifest};
use crate::{Error, Result, chunk, crypto};
use futures_util::StreamExt;
use sha1::{Digest, Sha1};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::Semaphore;

pub struct DepotJob {
    pub depot: u32,
    pub manifest: Manifest,
    pub key: Vec<u8>,
    /// The currently installed version, if any (enables chunk reuse).
    pub old: Option<Manifest>,
}

/// Live progress, shared with the UI.
#[derive(Debug, Default)]
pub struct Progress {
    /// Bytes that must come over the network.
    pub download_total: AtomicU64,
    pub downloaded: AtomicU64,
    /// Bytes that an earlier attempt already got over the network. They are in
    /// neither of the two above, so that they don't count as speed.
    pub fetched_before: AtomicU64,
    /// Bytes that end up on disk (including reused/skipped).
    pub disk_total: AtomicU64,
    pub disk_done: AtomicU64,
    pub files_total: AtomicUsize,
    pub files_done: AtomicUsize,
    pub paused: AtomicBool,
    pub cancel: AtomicBool,
    /// With `cancel`: another download goes first and this one goes on later,
    /// so what has arrived stays on the disk.
    pub set_aside: AtomicBool,
    /// With `set_aside`: the depots of another choice for the same game, which
    /// takes the place of this one. What was added beside them goes.
    pub next: Mutex<Option<HashSet<u32>>>,
    /// Another version may have left files of the same size: read those that
    /// look installed, too.
    pub recheck: AtomicBool,
    /// The same for single files, by their path in lower case and with `/`.
    pub suspects: Mutex<HashSet<String>>,
    /// Somebody waits for this download, such as the start of a game: a network
    /// cut ends it after one round of attempts, and is not waited out.
    pub waited_for: AtomicBool,
    /// The folder is this download's own: what is in it was downloaded before.
    pub fresh: AtomicBool,
    /// The download ended (done, failed or cancelled): progress updates stop.
    pub ended: AtomicBool,
    /// Bytes actually written to disk (not files found already complete),
    /// for an honest disk speed.
    pub written: AtomicU64,
    /// KB/s, 0 = unlimited.
    pub limit_kbps: AtomicU64,
    /// Parallel chunk downloads.
    pub concurrency: AtomicU32,
    pub phase: std::sync::Mutex<Phase>,
    /// Chunks come from a cache server on the home network.
    pub from_cache: AtomicBool,
    /// Things worth telling the user that don't stop the download,
    /// e.g. a part of the game this account doesn't include.
    pub notes: std::sync::Mutex<Vec<String>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Phase {
    #[default]
    Preparing,
    Checking,
    Downloading,
    Finishing,
    Done,
}

impl Progress {
    pub fn set_phase(&self, p: Phase) {
        *self.phase.lock().unwrap() = p;
    }
    pub fn phase(&self) -> Phase {
        *self.phase.lock().unwrap()
    }
    pub fn fraction(&self) -> f32 {
        let t = self.disk_total.load(Ordering::Relaxed).max(1);
        self.disk_done.load(Ordering::Relaxed) as f32 / t as f32
    }
}

#[derive(Debug, Default, Clone)]
pub struct Report {
    pub files: usize,
    pub skipped: usize,
    pub reused_bytes: u64,
    pub downloaded_bytes: u64,
    pub removed: usize,
    /// Symbolic links that couldn't be made; the log says why.
    pub unlinked: usize,
}

/// How long a chunk is tried again while no server answers. A lost connection
/// to Steam is noticed after 60 to 150 seconds and pauses the download, so this
/// has to be longer. The time in a pause doesn't count.
const CUT_LIMIT: Duration = if cfg!(test) { Duration::from_secs(3) } else { Duration::from_secs(180) };

/// One unit of work: produce `chunk` for `file` (download or copy).
struct Work {
    file: usize,
    depot: u32,
    key: Arc<crypto::DepotKey>,
    chunk: Chunk,
    /// Where an identical chunk sits in the currently installed file.
    reuse_from: Option<(PathBuf, u64)>,
}

fn sha1_file_with_buf(path: &Path, buf: &mut [u8]) -> Option<Vec<u8>> {
    let mut f = fs::File::open(path).ok()?;
    let mut h = Sha1::new();
    loop {
        let n = f.read(buf).ok()?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Some(h.finalize().to_vec())
}

fn part_path(p: &Path) -> PathBuf {
    let mut s = p.as_os_str().to_owned();
    s.push(".sirpart");
    PathBuf::from(s)
}

fn is_symlink_or_reparse(meta: &fs::Metadata) -> bool {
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

/// A name that Windows can't store, or reads as something else.
fn is_bad_on_windows(seg: &str) -> bool {
    seg.ends_with(['.', ' ']) || seg.contains(':') || is_windows_reserved(seg)
}

fn is_valid_segment(seg: &str) -> bool {
    if seg.is_empty() || seg == "." || seg == ".." || (cfg!(windows) && is_bad_on_windows(seg)) {
        return false;
    }
    if seg.contains(['/', '\\', '\0']) || seg.chars().any(|c| (c as u32) < 0x20) {
        return false;
    }
    if seg.to_ascii_lowercase().ends_with(".sirpart") {
        return false;
    }
    let mut comps = Path::new(seg).components();
    matches!((comps.next(), comps.next()), (Some(Component::Normal(s)), None) if !s.is_empty())
}

/// Validate a single folder name (e.g. `<library>/steamapps/common/<folder>`).
/// The same names pass where the installed games are read
/// (`local::is_valid_folder_name`).
pub fn validate_folder_name(name: &str) -> Result<String> {
    if !is_valid_segment(name) {
        return Err(Error::Format(format!("unsafe folder name: {name:?}")));
    }
    Ok(name.to_string())
}

/// Validate a relative manifest path (`\` normalized to `/`), allowing only
/// non-empty `Component::Normal` segments without `.sirpart`, and on Windows
/// without the names it reserves.
pub fn validate_rel_path(rel: &str) -> Result<PathBuf> {
    if rel.is_empty() || rel.contains('\0') {
        return Err(Error::Format(format!("unsafe manifest path: {rel:?}")));
    }
    let norm = rel.replace('\\', "/");
    let mut out = PathBuf::new();
    for seg in norm.split('/') {
        if !is_valid_segment(seg) {
            return Err(Error::Format(format!("unsafe manifest path: {rel:?}")));
        }
        out.push(seg);
    }
    if out.as_os_str().is_empty()
        || !out.components().all(|c| matches!(c, Component::Normal(s) if !s.is_empty()))
    {
        return Err(Error::Format(format!("unsafe manifest path: {rel:?}")));
    }
    Ok(out)
}

/// Verify `dir` (if it already exists) is a real directory, not a symlink/reparse point.
pub fn ensure_real_dir(dir: &Path) -> Result<()> {
    match fs::symlink_metadata(dir) {
        Ok(m) if is_symlink_or_reparse(&m) => {
            Err(Error::Format(format!("refusing symlink directory: {}", dir.display())))
        }
        Ok(m) if !m.is_dir() => Err(Error::Format(format!("not a directory: {}", dir.display()))),
        Ok(_) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(Error::Io(e)),
    }
}

fn ensure_not_symlink(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(m) if is_symlink_or_reparse(&m) => {
            Err(Error::Format(format!("refusing symlink target: {}", path.display())))
        }
        Ok(_) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(Error::Io(e)),
    }
}

/// Validate `rel` and check via `symlink_metadata` that `dir` and every
/// existing component inside `dir` along `rel` is free of symlinks/reparse points.
pub fn resolve_inside(dir: &Path, rel: &str) -> Result<PathBuf> {
    let rel_path = validate_rel_path(rel)?;
    ensure_real_dir(dir)?;
    let mut cur = dir.to_path_buf();
    let mut comps = rel_path.components().peekable();
    while let Some(c) = comps.next() {
        cur.push(c);
        let is_last = comps.peek().is_none();
        match fs::symlink_metadata(&cur) {
            Ok(m) => {
                if is_symlink_or_reparse(&m) {
                    return Err(Error::Format(format!("refusing symlink path component in {rel:?}")));
                }
                if !is_last && !m.is_dir() {
                    return Err(Error::Format(format!("non-directory ancestor in {rel:?}")));
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                for rest in comps {
                    cur.push(rest);
                }
                break;
            }
            Err(e) => return Err(Error::Io(e)),
        }
    }
    Ok(cur)
}

/// The place of a link inside `dir`. Only the link itself may be one, not a
/// folder on the way to it.
fn link_path(dir: &Path, rel: &str) -> Result<PathBuf> {
    let rel = validate_rel_path(rel)?;
    match rel.parent().and_then(Path::to_str).filter(|p| !p.is_empty()) {
        Some(parent) => Ok(resolve_inside(dir, parent)?.join(rel.file_name().unwrap_or_default())),
        None => ensure_real_dir(dir).map(|()| dir.join(rel)),
    }
}

/// Delete `rel` if it is a symbolic link.
fn remove_link(dir: &Path, rel: &str) -> bool {
    link_path(dir, rel).is_ok_and(|p| fs::symlink_metadata(&p).is_ok_and(|m| m.file_type().is_symlink()) && fs::remove_file(p).is_ok())
}

/// Delete the file or the link that `f` stands for.
pub fn remove_entry(dir: &Path, f: &FileEntry) -> bool {
    if f.link.is_some() { remove_link(dir, &f.name) } else { resolve_inside(dir, &f.name).is_ok_and(|p| fs::remove_file(p).is_ok()) }
}

/// Whether the file or the link that `f` stands for is there, with the content
/// that it has in its version.
pub fn has_entry(dir: &Path, f: &FileEntry) -> bool {
    if let Some(target) = &f.link {
        return link_path(dir, &f.name).is_ok_and(|p| fs::read_link(p).is_ok_and(|t| t == Path::new(target)));
    }
    let Ok(path) = resolve_inside(dir, &f.name) else { return false };
    let same_size = fs::symlink_metadata(&path).is_ok_and(|m| m.is_file() && m.len() == f.size);
    same_size && f.sha.len() == 20 && sha1_file_with_buf(&path, &mut vec![0; 64 * 1024]).is_some_and(|sha| sha == f.sha)
}

/// Delete the empty folders in `dir`, and `dir` if nothing else was in it.
pub fn remove_empty(dir: &Path) -> std::io::Result<()> {
    for e in fs::read_dir(dir)?.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())) {
        let _ = remove_empty(&e.path());
    }
    fs::remove_dir(dir)
}

/// Make `rel` a symbolic link to `target`, a path from the link's own folder
/// that may start with `..` but not leave `dir`.
#[cfg(unix)]
fn make_link(dir: &Path, rel: &str, target: &str) -> Result<()> {
    let path = link_path(dir, rel)?;
    let up = target.split('/').take_while(|s| *s == "..").count();
    // `..` further on could follow another link out of the folder.
    if up > validate_rel_path(rel)?.components().count() - 1 || !target.split('/').skip(up).all(is_valid_segment) {
        return Err(Error::Format("the target is outside the install folder".into()));
    }
    match fs::symlink_metadata(&path) {
        Ok(m) if m.file_type().is_symlink() && fs::read_link(&path)? == Path::new(target) => return Ok(()),
        // The older version's folder: its files are gone by now.
        Ok(m) if m.is_dir() => remove_empty(&path).map_err(|e| Error::Format(format!("a folder is in its place: {e}")))?,
        Ok(_) => fs::remove_file(&path)?,
        Err(_) => fs::create_dir_all(path.parent().unwrap_or(dir))?,
    }
    Ok(std::os::unix::fs::symlink(target, &path)?)
}

pub async fn install(cdn: Arc<Cdn>, dir: &Path, jobs: Vec<DepotJob>, progress: Arc<Progress>) -> Result<Report> {
    progress.set_phase(Phase::Checking);
    let dir_buf = dir.to_path_buf();
    let progress_plan = progress.clone();

    // Run blocking manifest validation, existing-file SHA-1 checking, and `.sirpart`
    // preallocation on a blocking thread so tokio's async workers stay responsive.
    let (jobs, owner, mut report, files, work) = tokio::task::spawn_blocking(move || -> Result<_> {
        let dir = dir_buf.as_path();
        let mut report = Report::default();
        ensure_real_dir(dir)?;
        for job in &jobs {
            for f in &job.manifest.files {
                validate_rel_path(&f.name)?;
            }
        }
        fs::create_dir_all(dir)?;
        ensure_real_dir(dir)?;

        // A file can be in more than one depot (a language or platform depot
        // replacing a base file). Like Steam, the later depot's copy wins; the
        // earlier one is skipped, so the file is never written (and its
        // temporary file renamed) twice.
        let key_of = |name: &str| name.replace('\\', "/").to_lowercase();
        // A link of the installed version that is a file or a folder now
        // would be in the way.
        let real: HashSet<String> = jobs.iter().flat_map(|j| &j.manifest.files).filter(|f| f.link.is_none()).map(|f| key_of(&f.name)).collect();
        for f in jobs.iter().filter_map(|j| j.old.as_ref()).flat_map(|m| &m.files).filter(|f| f.link.is_some() && real.contains(&key_of(&f.name))) {
            remove_link(dir, &f.name);
        }
        let mut owner: HashMap<String, usize> = HashMap::new();
        for (i, job) in jobs.iter().enumerate() {
            for f in job.manifest.files.iter().filter(|f| !f.directory) {
                owner.insert(key_of(&f.name), i);
            }
        }

        // Plan: which files need work, and where each chunk comes from.
        let mut files: Vec<(PathBuf, String, FileEntry, usize)> = Vec::new();
        let mut work: Vec<Work> = Vec::new();
        // Reuse one 256 KiB buffer across all file checks instead of mmap/munmap per file.
        let mut hash_buf = vec![0u8; 256 * 1024];
        let suspects = std::mem::take(&mut *progress_plan.suspects.lock().unwrap());
        for (job_index, job) in jobs.iter().enumerate() {
            let key = Arc::new(crypto::DepotKey::new(&job.key)?);
            let mut old_files: HashMap<String, &FileEntry> = HashMap::new();
            // Index of every verified chunk in the installed version, for reuse.
            let mut old_chunks: HashMap<&[u8], (PathBuf, u64)> = HashMap::new();
            for f in job.old.iter().flat_map(|m| &m.files).filter(|f| !f.directory && f.link.is_none()) {
                let Ok(old_path) = resolve_inside(dir, &f.name) else { continue };
                let is_reg = fs::symlink_metadata(&old_path)
                    .map(|m| !is_symlink_or_reparse(&m) && m.is_file())
                    .unwrap_or(false);
                if !is_reg {
                    continue;
                }
                old_files.insert(key_of(&f.name), f);
                for c in &f.chunks {
                    if c.sha.len() == 20 {
                        old_chunks.entry(c.sha.as_slice()).or_insert_with(|| (old_path.clone(), c.offset));
                    }
                }
            }
            // Links are made at the end.
            for f in job.manifest.files.iter().filter(|f| f.link.is_none()) {
                let path = resolve_inside(dir, &f.name)?;
                if f.directory {
                    fs::create_dir_all(&path)?;
                    ensure_real_dir(&path)?;
                    continue;
                }
                let fkey = key_of(&f.name);
                if owner.get(&fkey) != Some(&job_index) {
                    continue;
                }
                progress_plan.disk_total.fetch_add(f.size, Ordering::Relaxed);
                report.files += 1;
                // Unchanged since the installed version and the size matches: trust it.
                let same_as_old = !progress_plan.recheck.load(Ordering::Relaxed) && !suspects.contains(&fkey) && old_files.get(&fkey).is_some_and(|o| f.sha.len() == 20 && o.sha == f.sha);
                let size_ok = fs::symlink_metadata(&path)
                    .map(|m| !is_symlink_or_reparse(&m) && m.is_file() && m.len() == f.size)
                    .unwrap_or(false);
                // What didn't come from the installed version came over the network.
                let fetched = |c: &Chunk| if old_chunks.contains_key(c.sha.as_slice()) { 0 } else { c.compressed as u64 };
                if size_ok && (same_as_old || sha1_file_with_buf(&path, &mut hash_buf).is_some_and(|h| f.sha.len() == 20 && h == f.sha)) {
                    // Without the old manifest nobody knows whether an update got this file.
                    if !same_as_old && (job.old.is_some() || progress_plan.fresh.load(Ordering::Relaxed)) {
                        progress_plan.fetched_before.fetch_add(f.chunks.iter().map(fetched).sum(), Ordering::Relaxed);
                    }
                    report.skipped += 1;
                    progress_plan.disk_done.fetch_add(f.size, Ordering::Relaxed);
                    continue;
                }
                let idx = files.len();
                // What an earlier attempt left of this file: the chunks that
                // are there already don't come over the network again.
                let part = part_path(&path);
                let begun = fs::symlink_metadata(&part).is_ok_and(|m| !is_symlink_or_reparse(&m) && m.is_file() && m.len() == f.size);
                let mut left = 0;
                let mut chunks: Vec<&Chunk> = f.chunks.iter().collect();
                chunks.sort_by_key(|c| c.offset);
                for c in chunks {
                    if progress_plan.cancel.load(Ordering::Relaxed) {
                        return Err(Error::Cancelled);
                    }
                    if begun && read_range(&part, c.offset, c.size as usize).is_some_and(|d| chunk::verify(&d, &c.sha)) {
                        progress_plan.disk_done.fetch_add(c.size as u64, Ordering::Relaxed);
                        progress_plan.fetched_before.fetch_add(fetched(c), Ordering::Relaxed);
                        continue;
                    }
                    left += 1;
                    let reuse_from = if c.sha.len() == 20 {
                        old_chunks.get(c.sha.as_slice()).cloned()
                    } else {
                        None
                    };
                    if reuse_from.is_none() {
                        progress_plan.download_total.fetch_add(c.compressed as u64, Ordering::Relaxed);
                    }
                    work.push(Work { file: idx, depot: job.depot, key: key.clone(), chunk: c.clone(), reuse_from });
                }
                files.push((path, f.name.clone(), f.clone(), left));
            }
        }
        progress_plan.files_total.store(files.len(), Ordering::Relaxed);

        // Pre-allocate partial files.
        for (path, rel, f, _) in &files {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
            let checked = resolve_inside(dir, rel)?;
            let part = part_path(&checked);
            ensure_not_symlink(&part)?;
            let file = OpenOptions::new().create(true).write(true).truncate(false).open(&part)?;
            file.set_len(f.size)?;
        }
        // Files that need no chunk (empty, or all of it was there) are complete immediately.
        for (path, rel, _, left) in &files {
            if *left == 0 {
                resolve_inside(dir, rel)?;
                finish_file(path)?;
                progress_plan.files_done.fetch_add(1, Ordering::Relaxed);
            }
        }
        Ok((jobs, owner, report, files, work))
    })
    .await
    .map_err(|e| Error::Format(format!("install plan task failed: {e}")))??;

    let remaining: Arc<Vec<AtomicUsize>> = Arc::new(
        files
            .iter()
            .map(|(_, _, _, left)| AtomicUsize::new(if *left == 0 { usize::MAX } else { *left }))
            .collect(),
    );

    progress.set_phase(Phase::Downloading);
    let files = Arc::new(files);
    // Keep a small bounded pool of open `.sirpart` handles so multi-thousand-chunk
    // files use positional writes (`pwrite`/`seek_write`) instead of open+close per chunk.
    let open_handles: Arc<Mutex<HashMap<usize, Arc<File>>>> = Arc::new(Mutex::new(HashMap::new()));
    let reused = Arc::new(AtomicU64::new(0));
    let started = Instant::now();
    let dir_buf = dir.to_path_buf();
    let concurrency = progress.concurrency.load(Ordering::Relaxed).clamp(1, 64) as usize;
    // Closed once the download fails or stops.
    let ended = Arc::new(Semaphore::new(0));
    let mut chunks = futures_util::stream::iter(work.into_iter().map(|w| {
        let (cdn, files, remaining, open_handles, progress, reused, dir_buf, ended) = (
            cdn.clone(),
            files.clone(),
            remaining.clone(),
            open_handles.clone(),
            progress.clone(),
            reused.clone(),
            dir_buf.clone(),
            ended.clone(),
        );
        async move {
            if ended.is_closed() {
                return Err(Error::Cancelled);
            }
            until_ended(&ended, wait_while_paused(&progress)).await?;
            let reusable = match w.reuse_from.clone() {
                Some((src, off)) => {
                    let size = w.chunk.size as usize;
                    let sha = w.chunk.sha.clone();
                    tokio::task::spawn_blocking(move || read_range(&src, off, size).filter(|d| chunk::verify(d, &sha))).await.ok().flatten()
                }
                None => None,
            };
            let data = match reusable {
                Some(d) => {
                    reused.fetch_add(d.len() as u64, Ordering::Relaxed);
                    d
                }
                None => {
                    if w.reuse_from.is_some() {
                        progress.download_total.fetch_add(w.chunk.compressed as u64, Ordering::Relaxed);
                    }
                    let mut cut: Option<Instant> = None;
                    loop {
                        match download(&cdn, &w, &progress, started, &ended).await {
                            Ok(d) => break d,
                            Err(e) if !unanswered(&e) => return Err(e),
                            // The connection dropped, say: go on once it's back.
                            Err(_) if progress.paused.load(Ordering::Relaxed) => {
                                cut = None;
                                until_ended(&ended, wait_while_paused(&progress)).await?;
                            }
                            Err(e) if progress.waited_for.load(Ordering::Relaxed) => return Err(e),
                            Err(e) if cut.get_or_insert_with(Instant::now).elapsed() >= CUT_LIMIT => return Err(e),
                            Err(_) => {}
                        }
                    }
                }
            };
            let data_len = data.len() as u64;
            let file_idx = w.file;
            let chunk_offset = w.chunk.offset;
            tokio::task::spawn_blocking(move || -> Result<()> {
                // The files of a cancelled download go, those of one that
                // makes room stay.
                if progress.cancel.load(Ordering::Relaxed) && !progress.set_aside.load(Ordering::Relaxed) {
                    return Err(Error::Cancelled);
                }
                let (path, rel, ..) = &files[file_idx];
                let handle = {
                    let existing = open_handles.lock().unwrap().get(&file_idx).cloned();
                    match existing {
                        Some(h) => h,
                        None => {
                            resolve_inside(&dir_buf, rel)?;
                            let part = part_path(path);
                            ensure_not_symlink(&part)?;
                            let f = Arc::new(OpenOptions::new().write(true).open(&part)?);
                            let mut map = open_handles.lock().unwrap();
                            if map.len() >= 32 {
                                map.clear();
                            }
                            map.entry(file_idx).or_insert_with(|| f.clone()).clone()
                        }
                    }
                };
                write_file_at(&handle, chunk_offset, &data)?;
                drop(handle);
                progress.disk_done.fetch_add(data_len, Ordering::Relaxed);
                progress.written.fetch_add(data_len, Ordering::Relaxed);
                if remaining[file_idx].fetch_sub(1, Ordering::AcqRel) == 1 {
                    // Release any cached handle BEFORE rename (mandatory on Windows).
                    open_handles.lock().unwrap().remove(&file_idx);
                    resolve_inside(&dir_buf, rel)?;
                    finish_file(path)?;
                    progress.files_done.fetch_add(1, Ordering::Relaxed);
                }
                Ok(())
            })
            .await
            .map_err(|e| Error::Format(format!("chunk write task failed: {e}")))?
        }
    }))
    .buffer_unordered(concurrency);

    // The first failure ends the download, and so does the player: the chunks
    // still waiting are never started, those that have arrived are written.
    // All of them are waited for, so nothing touches the files afterwards.
    let mut result: Result<()> = Ok(());
    let mut look = tokio::time::interval(Duration::from_millis(200));
    loop {
        let stopped = tokio::select! {
            done = chunks.next() => match done {
                Some(done) => done,
                None => break,
            },
            _ = look.tick(), if result.is_ok() => if progress.cancel.load(Ordering::Relaxed) { Err(Error::Cancelled) } else { Ok(()) },
        };
        if result.is_ok() && stopped.is_err() {
            result = stopped;
            ended.close();
        }
    }
    drop(chunks);
    // A failure that came before the look at `cancel` doesn't count.
    if result.is_err() && progress.cancel.load(Ordering::Relaxed) {
        return Err(Error::Cancelled);
    }
    result?;
    open_handles.lock().unwrap().clear();

    // Remove files the new version no longer has, make its links and apply
    // executable bits on blocking thread.
    progress.set_phase(Phase::Finishing);
    let dir_finish = dir.to_path_buf();
    let (removed, unlinked) = tokio::task::spawn_blocking(move || -> (usize, usize) {
        let dir = dir_finish.as_path();
        let key_of = |name: &str| name.replace('\\', "/").to_lowercase();
        let mut removed = 0usize;
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut unlinked = 0usize;
        for job in &jobs {
            if let Some(old) = &job.old {
                // Another depot may have the file now.
                for f in old.files.iter().filter(|f| !f.directory && !owner.contains_key(&key_of(&f.name))) {
                    removed += usize::from(remove_entry(dir, f));
                }
            }
        }
        #[cfg(unix)]
        for (i, job) in jobs.iter().enumerate() {
            // The copy of a later depot counts here too, a link or a file.
            for f in job.manifest.files.iter().filter(|f| owner.get(&key_of(&f.name)) == Some(&i)) {
                if let Some(Err(e)) = f.link.as_ref().map(|to| make_link(dir, &f.name, to)) {
                    tracing::warn!("couldn't link {} to {:?}: {e}", f.name, f.link);
                    unlinked += 1;
                }
            }
        }
        #[cfg(unix)]
        for job in &jobs {
            for f in job.manifest.files.iter().filter(|f| !f.directory && f.link.is_none()) {
                match resolve_inside(dir, &f.name) {
                    Ok(p) if f.executable || looks_executable(&p) => {
                        if let Err(e) = make_executable(&p) {
                            tracing::warn!("couldn't mark {} executable: {e}", f.name);
                        }
                    }
                    Ok(_) => {}
                    Err(e) => tracing::warn!("couldn't mark {} executable: {e}", f.name),
                }
            }
        }
        (removed, unlinked)
    })
    .await
    .map_err(|e| Error::Format(format!("install finishing task failed: {e}")))?;
    report.removed = removed;
    report.unlinked = unlinked;
    report.reused_bytes = reused.load(Ordering::Relaxed);
    report.downloaded_bytes = progress.downloaded.load(Ordering::Relaxed);
    progress.set_phase(Phase::Done);
    Ok(report)
}

/// Is this an error of the connection? A refusal is an answer, and so is wrong
/// data.
fn unanswered(e: &Error) -> bool {
    matches!(e, Error::Http(e) if e.status().is_none() && !e.is_builder() && !e.is_redirect())
}

/// Wait for `work`, or an error once the download has ended. What is ready at
/// that very moment still counts: a chunk that arrived isn't thrown away.
async fn until_ended<T>(ended: &Semaphore, work: impl Future<Output = T>) -> Result<T> {
    tokio::select! {
        biased;
        done = work => Ok(done),
        _ = ended.acquire() => Err(Error::Cancelled),
    }
}

/// Hold here while the download is paused.
async fn wait_while_paused(progress: &Progress) {
    while progress.paused.load(Ordering::Relaxed) {
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

async fn download(cdn: &Cdn, w: &Work, progress: &Progress, started: Instant, ended: &Semaphore) -> Result<Vec<u8>> {
    let mut last = None;
    // The cache on the home network has one attempt, then the content servers
    // have three.
    let mut cached = until_ended(ended, cdn.cached_chunk(w.depot, &w.chunk.sha)).await?;
    for _ in 0..3 + usize::from(cached.is_some()) {
        let (raw, asked) = match cached.take() {
            Some((raw, asked)) => (raw, Some(asked)),
            None => (until_ended(ended, cdn.chunk(w.depot, &w.chunk.sha)).await??, None),
        };
        let len = raw.len() as u64;
        let key = w.key.clone();
        let sha = w.chunk.sha.clone();
        let decoded = tokio::task::spawn_blocking(move || {
            let mut scratch = Vec::new();
            let data = chunk::decode_with_key(&raw, &key, &mut scratch)?;
            if chunk::verify(&data, &sha) {
                Ok(Some(data))
            } else {
                Ok(None)
            }
        })
        .await
        .map_err(|e| Error::Format(format!("chunk decode task failed: {e}")))?;
        if let Some(asked) = asked {
            cdn.judge_cache(asked, matches!(decoded, Ok(Some(_))));
        }
        match decoded {
            Ok(Some(data)) => {
                progress.from_cache.store(cdn.uses_cache(), Ordering::Relaxed);
                let total = progress.downloaded.fetch_add(len, Ordering::Relaxed) + len;
                // Once the download has ended there is no rate to keep.
                let _ = until_ended(ended, throttle(progress, total, started)).await;
                return Ok(data);
            }
            Ok(None) => last = Some(Error::Format(format!("chunk {} failed verification", chunk::hex(&w.chunk.sha)))),
            Err(e) => last = Some(e),
        }
    }
    Err(last.unwrap_or(Error::NoServers))
}

/// Keep the average rate under the user's limit.
pub async fn throttle(progress: &Progress, total: u64, started: Instant) {
    let limit = progress.limit_kbps.load(Ordering::Relaxed);
    if limit == 0 {
        return;
    }
    let should_take = Duration::from_secs_f64(total as f64 / (limit as f64 * 1024.0));
    let took = started.elapsed();
    if should_take > took {
        tokio::time::sleep(should_take - took).await;
    }
}

fn read_range(path: &Path, offset: u64, len: usize) -> Option<Vec<u8>> {
    let meta = fs::symlink_metadata(path).ok()?;
    if is_symlink_or_reparse(&meta) || !meta.is_file() {
        return None;
    }
    let mut f = fs::File::open(path).ok()?;
    f.seek(SeekFrom::Start(offset)).ok()?;
    let mut buf = vec![0u8; len];
    f.read_exact(&mut buf).ok()?;
    Some(buf)
}

#[cfg(unix)]
fn write_file_at(file: &File, offset: u64, data: &[u8]) -> Result<()> {
    use std::os::unix::fs::FileExt;
    file.write_all_at(data, offset)?;
    Ok(())
}

#[cfg(windows)]
fn write_file_at(file: &File, mut offset: u64, mut data: &[u8]) -> Result<()> {
    use std::os::windows::fs::FileExt;
    while !data.is_empty() {
        let n = file.seek_write(data, offset)?;
        if n == 0 {
            return Err(std::io::Error::from(std::io::ErrorKind::WriteZero).into());
        }
        data = &data[n..];
        offset += n as u64;
    }
    Ok(())
}

/// Detect native executables and scripts by magic bytes so depots uploaded from
/// Windows without `EDepotFileFlag::Executable` (e.g. Celeste) still launch.
#[cfg(unix)]
fn looks_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    if is_symlink_or_reparse(&meta) || !meta.is_file() || meta.len() < 2 {
        return false;
    }
    if meta.permissions().mode() & 0o100 != 0 {
        return false;
    }
    let Ok(mut f) = fs::File::open(path) else {
        return false;
    };
    let mut buf = [0u8; 4];
    let mut n = 0;
    while n < buf.len() {
        match f.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(_) => return false,
        }
    }
    if n >= 2 && &buf[..2] == b"#!" {
        return true;
    }
    if n == 4 && &buf == b"\x7fELF" {
        return true;
    }
    #[cfg(target_os = "macos")]
    if n == 4
        && matches!(
            buf,
            [0xfe, 0xed, 0xfa, 0xce | 0xcf]
                | [0xce | 0xcf, 0xfa, 0xed, 0xfe]
                | [0xca, 0xfe, 0xba, 0xbe]
                | [0xbe, 0xba, 0xfe, 0xca]
        )
    {
        return true;
    }
    false
}

/// Add the x bits wherever the r bits are (like `chmod +x` with a umask).
#[cfg(unix)]
fn make_executable(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let meta = fs::symlink_metadata(path)?;
    if is_symlink_or_reparse(&meta) || !meta.is_file() {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "refusing non-regular file"));
    }
    let mode = meta.permissions().mode();
    let want = mode | ((mode & 0o444) >> 2);
    if want != mode {
        fs::set_permissions(path, fs::Permissions::from_mode(want))?;
    }
    Ok(())
}

fn finish_file(path: &Path) -> Result<()> {
    let part = part_path(path);
    ensure_not_symlink(&part)?;
    ensure_not_symlink(path)?;
    if path.exists() {
        fs::remove_file(path)?;
    }
    fs::rename(&part, path)?;
    Ok(())
}

#[cfg(all(test, unix))]
mod exec_tests {
    use super::*;

    #[test]
    fn marks_programs_executable() {
        use std::os::unix::fs::PermissionsExt;
        let p = std::env::temp_dir().join(format!("sir-exec-{}", std::process::id()));
        std::fs::write(&p, b"x").unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o644)).unwrap();
        super::make_executable(&p).unwrap();
        assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o755);
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn detects_elf_and_shebang_without_flag() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let root = std::env::temp_dir().join(format!("sir-magic-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();

        let elf = root.join("game.bin.x86_64");
        fs::write(&elf, b"\x7fELF\x02\x01\x01\x00").unwrap();
        fs::set_permissions(&elf, fs::Permissions::from_mode(0o644)).unwrap();

        let script = root.join("launch");
        fs::write(&script, b"#!/bin/bash\nexec ./game.bin.x86_64\n").unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o644)).unwrap();

        let data = root.join("readme.txt");
        fs::write(&data, b"not a binary").unwrap();
        fs::set_permissions(&data, fs::Permissions::from_mode(0o644)).unwrap();

        let empty = root.join("empty");
        fs::write(&empty, b"").unwrap();
        fs::set_permissions(&empty, fs::Permissions::from_mode(0o644)).unwrap();

        let link = root.join("link_elf");
        symlink(&elf, &link).unwrap();

        assert!(looks_executable(&elf));
        assert!(looks_executable(&script));
        assert!(!looks_executable(&data));
        assert!(!looks_executable(&empty));
        assert!(!looks_executable(&link));

        // Already-executable files are skipped without re-chmodding.
        make_executable(&elf).unwrap();
        assert!(!looks_executable(&elf));

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn install_marks_unflagged_elf_and_shebang_executable() {
        use std::os::unix::fs::PermissionsExt;
        let root = std::env::temp_dir().join(format!("sir-install-magic-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let dir = root.join("game");
        fs::create_dir_all(&dir).unwrap();

        let elf_bytes = b"\x7fELF\x02\x01\x01\x00";
        let script_bytes = b"#!/bin/sh\necho hi\n";
        let txt_bytes = b"plain text";
        for (name, bytes) in [("Celeste.bin.x86_64", &elf_bytes[..]), ("Celeste", &script_bytes[..]), ("readme.txt", &txt_bytes[..])] {
            let p = dir.join(name);
            fs::write(&p, bytes).unwrap();
            fs::set_permissions(&p, fs::Permissions::from_mode(0o644)).unwrap();
        }

        let entry = |name: &str, bytes: &[u8]| FileEntry {
            name: name.into(),
            size: bytes.len() as u64,
            sha: Sha1::digest(bytes).to_vec(),
            chunks: vec![],
            ..Default::default()
        };
        let m = Manifest {
            depot: 1,
            gid: 1,
            files: vec![
                entry("Celeste.bin.x86_64", elf_bytes),
                entry("Celeste", script_bytes),
                entry("readme.txt", txt_bytes),
            ],
            ..Default::default()
        };
        let job = DepotJob { depot: 1, manifest: m, key: vec![0; 32], old: None };
        install(Arc::new(Cdn::new(vec![])), &dir, vec![job], Arc::new(Progress::default())).await.unwrap();

        assert_eq!(fs::metadata(dir.join("Celeste.bin.x86_64")).unwrap().permissions().mode() & 0o777, 0o755);
        assert_eq!(fs::metadata(dir.join("Celeste")).unwrap().permissions().mode() & 0o777, 0o755);
        assert_eq!(fs::metadata(dir.join("readme.txt")).unwrap().permissions().mode() & 0o777, 0o644);

        let _ = fs::remove_dir_all(&root);
    }
}

#[cfg(test)]
mod security_tests {
    use super::*;

    fn empty_file(name: &str) -> FileEntry {
        FileEntry {
            name: name.into(),
            size: 0,
            sha: Sha1::digest(b"").to_vec(),
            chunks: vec![],
            executable: true,
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn rejects_traversal_reserved_and_sirpart_manifest_names() {
        let root = std::env::temp_dir().join(format!("sir-aur02-trav-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let dir = root.join("game");
        fs::create_dir_all(&dir).unwrap();
        let cdn = Arc::new(Cdn::new(vec![]));

        for bad in [
            "../escaped.txt",
            "sub/../../escaped.txt",
            r"..\escaped.txt",
            "./dot.txt",
            "sub/./dot.txt",
            "/abs_escaped.txt",
            r"\abs_escaped.txt",
            "bad\0name.txt",
            "bad\nname.txt",
            "sub//twice.txt",
            "game.exe.sirpart",
            "GAME.EXE.SIRPART",
        ] {
            let m = Manifest { depot: 1, gid: 1, files: vec![empty_file(bad)], ..Default::default() };
            let job = DepotJob { depot: 1, manifest: m, key: vec![0; 32], old: None };
            let res = install(cdn.clone(), &dir, vec![job], Arc::new(Progress::default())).await;
            assert!(res.is_err(), "expected {bad:?} to be rejected");
        }
        assert!(!root.join("escaped.txt").exists());

        // Only Windows has a problem with these. Elsewhere they are files like
        // any other, inside the folder.
        let names = [r"C:\evil.dll", "C:evil.dll", "CON", "sub/NUL.txt", "com1.bin", "lua/aux.lua", "etc.", "a /b ", "shot 12:30.png"];
        for name in names {
            let m = Manifest { depot: 1, gid: 1, files: vec![empty_file(name)], ..Default::default() };
            let job = DepotJob { depot: 1, manifest: m, key: vec![0; 32], old: None };
            let res = install(cdn.clone(), &dir, vec![job], Arc::new(Progress::default())).await;
            assert_eq!(res.is_ok(), !cfg!(windows), "{name:?}: {res:?}");
            assert_eq!(dir.join(name.replace('\\', "/")).is_file(), !cfg!(windows), "{name:?}");
        }
        // The same goes for a game's own folder.
        assert!(["CON", "etc.", "a:b"].iter().all(|name| validate_folder_name(name).is_err() == cfg!(windows)));
        assert!(["..", ".", "", "a/b", r"a\b"].iter().all(|name| validate_folder_name(name).is_err()));
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn rejects_symlink_escape_and_old_manifest_traversal() {
        use std::os::unix::fs::symlink;
        let root = std::env::temp_dir().join(format!("sir-aur02-sym-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let outside = root.join("outside");
        let dir = root.join("game");
        fs::create_dir_all(&outside).unwrap();
        fs::create_dir_all(&dir).unwrap();
        fs::write(root.join("victim.txt"), b"keep").unwrap();
        fs::write(outside.join("sym_victim.txt"), b"keep").unwrap();
        symlink(&outside, dir.join("sub")).unwrap();

        let cdn = Arc::new(Cdn::new(vec![]));
        let m = Manifest { depot: 1, gid: 2, files: vec![empty_file("sub/pwned.txt")], ..Default::default() };
        let job = DepotJob { depot: 1, manifest: m, key: vec![0; 32], old: None };
        assert!(install(cdn.clone(), &dir, vec![job], Arc::new(Progress::default())).await.is_err());
        assert!(!outside.join("pwned.txt").exists());

        // Old manifest removal must not delete ../victim.txt or traverse symlink dir/sub.
        let new_m = Manifest { depot: 1, gid: 3, files: vec![empty_file("ok.txt")], ..Default::default() };
        let old_m = Manifest {
            depot: 1,
            gid: 1,
            files: vec![empty_file("../victim.txt"), empty_file("sub/sym_victim.txt")],
            ..Default::default()
        };
        let job2 = DepotJob { depot: 1, manifest: new_m, key: vec![0; 32], old: Some(old_m) };
        install(cdn.clone(), &dir, vec![job2], Arc::new(Progress::default())).await.unwrap();
        assert!(root.join("victim.txt").exists());
        assert!(outside.join("sym_victim.txt").exists());

        // Symlinked .sirpart or top-level install dir must also be refused.
        symlink(outside.join("sym_victim.txt"), dir.join("evil.txt.sirpart")).unwrap();
        let m3 = Manifest { depot: 1, gid: 4, files: vec![empty_file("evil.txt")], ..Default::default() };
        assert!(install(cdn.clone(), &dir, vec![DepotJob { depot: 1, manifest: m3, key: vec![0; 32], old: None }], Arc::new(Progress::default())).await.is_err());
        assert_eq!(fs::read(outside.join("sym_victim.txt")).unwrap(), b"keep");

        let sym_game = root.join("sym_game");
        symlink(&outside, &sym_game).unwrap();
        let m4 = Manifest { depot: 1, gid: 5, files: vec![empty_file("ok.txt")], ..Default::default() };
        assert!(install(cdn, &sym_game, vec![DepotJob { depot: 1, manifest: m4, key: vec![0; 32], old: None }], Arc::new(Progress::default())).await.is_err());
        assert!(!outside.join("ok.txt").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn makes_the_links_of_a_depot_and_changes_them_on_an_update() {
        let root = std::env::temp_dir().join(format!("sir-links-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let dir = root.join("tool");
        let link = |name: &str, to: &str| FileEntry { link: Some(to.into()), ..empty_file(name) };
        let manifest = |gid, files| Manifest { depot: 1, gid, files, ..Default::default() };
        let run = async |new: &Manifest, old: Option<&Manifest>| {
            let job = DepotJob { depot: 1, manifest: new.clone(), key: vec![0; 32], old: old.cloned() };
            install(Arc::new(Cdn::new(vec![])), &dir, vec![job], Arc::new(Progress::default())).await
        };
        let to = |name: &str| fs::read_link(dir.join(name)).ok().map(|p| p.to_string_lossy().into_owned());

        let first = manifest(1, vec![
            empty_file("lib/libfoo.so.1.2"),
            link("lib/libfoo.so.1", "libfoo.so.1.2"),
            link("bin/foo", "../lib/libfoo.so.1"),
            link("bin/old", "foo"),
            link("bin/tool", "foo"),
            link("top", "lib"),
        ]);
        run(&first, None).await.unwrap();
        assert_eq!(to("lib/libfoo.so.1").as_deref(), Some("libfoo.so.1.2"));
        assert_eq!(to("bin/foo").as_deref(), Some("../lib/libfoo.so.1"));
        assert!(dir.join("bin/foo").is_file(), "both links lead to the file");
        // The same version again: the links on the disk aren't an error.
        run(&first, Some(&first)).await.unwrap();

        // Another target, one gone, one a file now, and a file that is a link now.
        let second = manifest(2, vec![
            empty_file("lib/libfoo.so.2"),
            link("lib/libfoo.so.1", "libfoo.so.2"),
            link("lib/libfoo.so.1.2", "libfoo.so.2"),
            link("bin/foo", "../lib/libfoo.so.1"),
            empty_file("bin/tool"),
            link("top", "lib"),
        ]);
        run(&second, Some(&first)).await.unwrap();
        assert_eq!(to("lib/libfoo.so.1").as_deref(), Some("libfoo.so.2"));
        assert_eq!(to("lib/libfoo.so.1.2").as_deref(), Some("libfoo.so.2"));
        assert!(fs::symlink_metadata(dir.join("bin/old")).is_err());
        assert!(fs::symlink_metadata(dir.join("bin/tool")).unwrap().is_file());

        // Links that would lead outside are left out, and counted.
        let bad = ["/etc/passwd", "../../outside", "..", "lib/../../../outside", "", "a//b", "./a"];
        let third = manifest(3, bad.iter().enumerate().map(|(i, to)| link(&format!("bad{i}"), to)).collect());
        assert_eq!(run(&third, None).await.unwrap().unlinked, bad.len());
        for i in 0..bad.len() {
            assert!(fs::symlink_metadata(dir.join(format!("bad{i}"))).is_err(), "{:?}", bad[i]);
        }
        // Nor is one made through a folder that is itself a link.
        run(&manifest(4, vec![link("top/evil", "libfoo.so.2")]), None).await.unwrap();
        assert!(fs::symlink_metadata(dir.join("lib/evil")).is_err());
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_folder_of_the_older_version_makes_room_for_a_link() {
        let root = std::env::temp_dir().join(format!("sir-folder-link-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let dir = root.join("tool");
        let manifest = |gid, files| Manifest { depot: 1, gid, files, ..Default::default() };
        let run = async |new: &Manifest, old: Option<&Manifest>| {
            let job = DepotJob { depot: 1, manifest: new.clone(), key: vec![0; 32], old: old.cloned() };
            install(Arc::new(Cdn::new(vec![])), &dir, vec![job], Arc::new(Progress::default())).await.unwrap().unlinked
        };
        let first = manifest(1, vec![empty_file("lib/liba.so"), empty_file("lib64/liba.so"), empty_file("lib64/gst/libb.so")]);
        let second = manifest(2, vec![empty_file("lib/liba.so"), FileEntry { link: Some("lib".into()), ..empty_file("lib64") }]);
        assert_eq!(run(&first, None).await, 0);
        // The player's own file in the old folder stays, and so does the folder.
        fs::write(dir.join("lib64/gst/mine.txt"), b"mine").unwrap();
        assert_eq!(run(&second, Some(&first)).await, 1);
        assert_eq!(fs::read(dir.join("lib64/gst/mine.txt")).unwrap(), b"mine");
        // Without it, installing the version again is enough.
        fs::remove_file(dir.join("lib64/gst/mine.txt")).unwrap();
        assert_eq!(run(&second, Some(&second)).await, 0);
        assert!(fs::symlink_metadata(dir.join("lib64")).unwrap().file_type().is_symlink() && dir.join("lib64/liba.so").is_file());
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn the_later_depot_wins_for_links_too() {
        let root = std::env::temp_dir().join(format!("sir-link-owner-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let link = |to: &str| FileEntry { link: Some(to.into()), ..empty_file("lib/x") };
        for (name, first, second, target) in [("file", link("a"), empty_file("lib/x"), None), ("link", empty_file("lib/x"), link("b"), Some("b")), ("links", link("a"), link("b"), Some("b"))] {
            let dir = root.join(name);
            // The second time finds what the first has installed.
            for again in [false, true] {
                let job = |depot, f: &FileEntry| {
                    let manifest = Manifest { depot, gid: 1, files: vec![f.clone()], ..Default::default() };
                    DepotJob { depot, old: again.then(|| manifest.clone()), manifest, key: vec![0; 32] }
                };
                install(Arc::new(Cdn::new(vec![])), &dir, vec![job(1, &first), job(2, &second)], Arc::new(Progress::default())).await.unwrap();
                assert_eq!(fs::read_link(dir.join("lib/x")).ok().as_deref(), target.map(Path::new), "{name}");
                assert!(fs::symlink_metadata(dir.join("lib/x")).is_ok(), "{name}");
            }
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn a_file_that_an_update_moves_to_another_depot_stays() {
        let root = std::env::temp_dir().join(format!("sir-moved-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let manifest = |depot, gid, names: &[&str]| Manifest { depot, gid, files: names.iter().map(|n| empty_file(n)).collect(), ..Default::default() };
        let old = [manifest(1, 1, &["a.pak", "gone.pak"]), manifest(2, 1, &["b.pak"])];
        // The depot that gets the file comes before the one that had it, and after it.
        for (name, new) in [("after", [manifest(1, 2, &[]), manifest(2, 2, &["a.pak", "b.pak"])]), ("before", [manifest(1, 2, &["b.pak", "a.pak"]), manifest(2, 2, &[])])] {
            let dir = root.join(name);
            let run = async |new: &[Manifest; 2], old: Option<&[Manifest; 2]>| {
                let jobs = (0..2).map(|i| DepotJob { depot: new[i].depot, manifest: new[i].clone(), key: vec![0; 32], old: old.map(|o| o[i].clone()) });
                install(Arc::new(Cdn::new(vec![])), &dir, jobs.collect(), Arc::new(Progress::default())).await.unwrap().removed
            };
            run(&old, None).await;
            assert_eq!(run(&new, Some(&old)).await, 1, "{name}");
            let there: Vec<String> = fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().to_lowercase()).collect();
            assert!(there.contains(&"a.pak".into()) && there.contains(&"b.pak".into()) && !there.contains(&"gone.pak".into()), "{name}: {there:?}");
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn does_not_skip_existing_file_when_manifest_sha_is_empty() {
        let root = std::env::temp_dir().join(format!("sir-aur02-sha-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let dir = root.join("game");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("tampered.bin"), b"abcd").unwrap();

        let f = FileEntry {
            name: "tampered.bin".into(),
            size: 4,
            sha: vec![],
            chunks: vec![Chunk { size: 4, compressed: 4, ..Default::default() }],
            ..Default::default()
        };
        let m = Manifest { depot: 1, gid: 2, files: vec![f], ..Default::default() };
        let job = DepotJob { depot: 1, manifest: m, key: vec![0; 32], old: None };
        let res = install(Arc::new(Cdn::new(vec![])), &dir, vec![job], Arc::new(Progress::default())).await;
        assert!(res.is_err(), "empty SHA must not skip verification");
        let _ = fs::remove_dir_all(&root);
    }

    /// A beta was given up halfway: one of its files has the size of the
    /// installed one, which nothing on the disk tells apart.
    #[tokio::test]
    async fn files_of_another_version_are_found_when_asked_for() {
        let root = std::env::temp_dir().join(format!("sir-recheck-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let dir = root.join("game");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("a.pak"), b"beta").unwrap();
        let chunk = Chunk { sha: Sha1::digest(b"main").to_vec(), offset: 0, size: 4, compressed: 3, crc: None };
        let file = FileEntry { size: 4, sha: Sha1::digest(b"main").to_vec(), chunks: vec![chunk], ..empty_file("a.pak") };
        let manifest = Manifest { depot: 1, gid: 1, files: vec![file], ..Default::default() };
        let to_fetch_with = async |recheck: bool, suspects: &[&str]| {
            let suspects = Mutex::new(suspects.iter().map(|s| s.to_string()).collect());
            let progress = Arc::new(Progress { recheck: AtomicBool::new(recheck), suspects, ..Default::default() });
            let job = DepotJob { depot: 1, manifest: manifest.clone(), key: vec![0; 32], old: Some(manifest.clone()) };
            let _ = install(Arc::new(Cdn::new(vec![])), &dir, vec![job], progress.clone()).await;
            progress.download_total.load(Ordering::Relaxed)
        };
        let to_fetch = async |recheck| to_fetch_with(recheck, &[]).await;
        assert_eq!(to_fetch(false).await, 0, "the size is trusted");
        assert_eq!((to_fetch_with(false, &["b.pak"]).await, to_fetch_with(false, &["a.pak"]).await), (0, 3), "but not of this file");
        let _ = fs::remove_file(dir.join("a.pak.sirpart"));
        assert_eq!(to_fetch(true).await, 3);
        fs::write(dir.join("a.pak"), b"main").unwrap();
        assert_eq!(to_fetch(true).await, 0);
        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn a_file_goes_on_from_the_chunks_that_are_there() {
        let root = std::env::temp_dir().join(format!("sir-parts-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let dir = root.join("game");
        fs::create_dir_all(&dir).unwrap();
        let entry = |name: &str| FileEntry {
            size: 8,
            sha: Sha1::digest(b"aaaabbbb").to_vec(),
            chunks: [(&b"aaaa"[..], 0), (b"bbbb", 4)].map(|(d, offset)| Chunk { sha: Sha1::digest(d).to_vec(), offset, size: 4, compressed: 3, crc: None }).to_vec(),
            ..empty_file(name)
        };
        // No server: only what is on the disk can be used.
        let run_as = async |name: &str, fresh: bool, old: Option<Manifest>| {
            let manifest = Manifest { depot: 1, gid: 2, files: vec![entry(name)], ..Default::default() };
            let progress = Arc::new(Progress { fresh: AtomicBool::new(fresh), ..Default::default() });
            let done = install(Arc::new(Cdn::new(vec![])), &dir, vec![DepotJob { depot: 1, manifest, key: vec![0; 32], old }], progress.clone()).await;
            let of = |n: &AtomicU64| n.load(Ordering::Relaxed);
            (done.is_ok(), of(&progress.download_total), of(&progress.disk_done), of(&progress.fetched_before))
        };
        let run = async |name: &str| run_as(name, true, None).await;
        fs::write(dir.join("whole.pak.sirpart"), b"aaaabbbb").unwrap();
        assert_eq!(run("whole.pak").await, (true, 0, 8, 6));
        assert_eq!(fs::read(dir.join("whole.pak")).unwrap(), b"aaaabbbb");
        fs::write(dir.join("half.pak.sirpart"), b"aaaa\0\0\0\0").unwrap();
        assert_eq!(run("half.pak").await, (false, 3, 4, 3), "one chunk is left to fetch");
        // Left over from a version of another size.
        fs::write(dir.join("other.pak.sirpart"), b"aaaa").unwrap();
        assert_eq!(run("other.pak").await, (false, 6, 0, 0));

        // A file that got to its end counts too, but not one that may have been there all the time.
        assert_eq!(run("whole.pak").await, (true, 0, 8, 6));
        assert_eq!(run_as("whole.pak", false, None).await, (true, 0, 8, 0));
        // Nor what an update had from the installed version.
        let before = FileEntry { sha: Sha1::digest(b"bbbb").to_vec(), size: 4, chunks: vec![Chunk { offset: 0, ..entry("").chunks[1].clone() }], ..empty_file("whole.pak") };
        let old = |file| Some(Manifest { depot: 1, gid: 1, files: vec![file], ..Default::default() });
        assert_eq!(run_as("whole.pak", false, old(before)).await, (true, 0, 8, 3));
        assert_eq!(run_as("whole.pak", false, old(entry("whole.pak"))).await, (true, 0, 8, 0), "it didn't change");
        let _ = fs::remove_dir_all(&root);
    }
}

#[cfg(test)]
mod stop_tests {
    use super::*;
    use crate::cdn::local::{Answer, Local};

    const KEY: [u8; 32] = [5; 32];
    const SIZE: usize = 100_000;

    fn data(i: u8) -> Vec<u8> {
        vec![i + 1; SIZE]
    }

    fn sha(i: u8) -> Vec<u8> {
        Sha1::digest(data(i)).to_vec()
    }

    /// A game of one file on a server of its own.
    struct Game {
        dir: PathBuf,
        server: Local,
        /// More content servers.
        others: Vec<Local>,
        /// The player picked the last of them.
        picked: bool,
        cache: Option<Local>,
        chunks: u8,
    }

    /// A chunk as the servers have it.
    fn packed(i: u8) -> Vec<u8> {
        use std::io::Write;
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        zip.start_file("z", zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored)).unwrap();
        zip.write_all(&data(i)).unwrap();
        crypto::symmetric_encrypt_for_tests(&zip.finish().unwrap().into_inner(), &KEY, [i; 16])
    }

    impl Game {
        fn new(name: &str, chunks: u8) -> Game {
            let dir = std::env::temp_dir().join(format!("sir-stop-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            let server = Local::start();
            for i in 0..chunks {
                server.serve(&sha(i), packed(i));
            }
            Game { dir, server, others: Vec::new(), picked: false, cache: None, chunks }
        }

        fn whole(&self) -> Vec<u8> {
            (0..self.chunks).flat_map(data).collect()
        }

        /// Which chunks are in the unfinished file.
        fn written(&self) -> Vec<bool> {
            let part = fs::read(self.dir.join("game.bin.sirpart")).unwrap();
            (0..self.chunks).map(|i| part[i as usize * SIZE..][..SIZE] == data(i)).collect()
        }

        fn start(&self, progress: &Arc<Progress>) -> tokio::task::JoinHandle<Result<Report>> {
            let chunk = |i: u8| Chunk { sha: sha(i), offset: i as u64 * SIZE as u64, size: SIZE as u32, compressed: SIZE as u32, crc: None };
            let file = FileEntry {
                name: "game.bin".into(),
                size: self.chunks as u64 * SIZE as u64,
                sha: Sha1::digest(self.whole()).to_vec(),
                chunks: (0..self.chunks).map(chunk).collect(),
                ..Default::default()
            };
            let job = DepotJob { depot: 1, manifest: Manifest { files: vec![file], ..Default::default() }, key: KEY.to_vec(), old: None };
            let cache: Vec<_> = self.cache.iter().map(Local::addr).collect();
            let hosts: Vec<&str> = std::iter::once(&self.server).chain(&self.others).map(|s| s.host.as_str()).collect();
            let mut cdn = Cdn::plain(&hosts);
            if self.picked {
                cdn = cdn.prefer(hosts.last().unwrap());
            }
            let (cdn, dir, progress) = (Arc::new(cdn.with_cache(&cache)), self.dir.clone(), progress.clone());
            tokio::spawn(async move { install(cdn, &dir, vec![job], progress).await })
        }
    }

    impl Drop for Game {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    fn progress(limit_kbps: u64) -> Arc<Progress> {
        Arc::new(Progress { concurrency: AtomicU32::new(4), limit_kbps: AtomicU64::new(limit_kbps), ..Default::default() })
    }

    async fn after(ms: u64) {
        tokio::time::sleep(Duration::from_millis(ms)).await;
    }

    #[tokio::test]
    async fn a_cut_is_waited_out() {
        let game = Game::new("cut", 8);
        game.server.set(Answer::Half);
        let task = game.start(&progress(0));
        after(600).await;
        game.server.set(Answer::HangUp);
        // By then every chunk has failed at all five attempts.
        after(4000).await;
        assert!(!task.is_finished());
        game.server.set(Answer::Chunk);
        task.await.unwrap().unwrap();
        assert!(fs::read(game.dir.join("game.bin")).unwrap() == game.whole());
    }

    #[tokio::test]
    async fn a_cut_that_lasts_ends_the_download() {
        let game = Game::new("long-cut", 40);
        game.server.set(Answer::HangUp);
        let begun = Instant::now();
        let result = game.start(&progress(0)).await.unwrap();
        assert!(matches!(result, Err(Error::Http(_))), "{result:?}");
        assert!(begun.elapsed() > CUT_LIMIT);
        // Two or three rounds of five attempts for four chunks. The others are never started.
        assert!(game.server.asked() <= 60, "{}", game.server.asked());
    }

    #[tokio::test]
    async fn a_cut_ends_a_download_that_somebody_waits_for() {
        let game = Game::new("waited-for", 40);
        game.server.set(Answer::HangUp);
        let progress = progress(0);
        progress.waited_for.store(true, Ordering::Relaxed);
        let result = game.start(&progress).await.unwrap();
        assert!(matches!(result, Err(Error::Http(_))), "{result:?}");
        // One round of five attempts for four chunks.
        assert!(game.server.asked() <= 20, "{}", game.server.asked());
    }

    #[tokio::test]
    async fn a_pause_in_a_cut_may_last() {
        let game = Game::new("pause", 8);
        game.server.set(Answer::HangUp);
        let progress = progress(0);
        let task = game.start(&progress);
        // In the second round of attempts, which end 7.5 seconds after the start.
        after(4500).await;
        progress.paused.store(true, Ordering::Relaxed);
        after(4000).await;
        // Nobody is asked in the meantime.
        let asked = game.server.asked();
        after(1000).await;
        assert_eq!(game.server.asked(), asked);
        // The time starts again: one more round may fail.
        progress.paused.store(false, Ordering::Relaxed);
        after(4500).await;
        assert!(!task.is_finished());
        game.server.set(Answer::Chunk);
        task.await.unwrap().unwrap();
        assert!(fs::read(game.dir.join("game.bin")).unwrap() == game.whole());
    }

    #[tokio::test]
    async fn a_refusal_or_wrong_data_ends_it_at_once() {
        let game = Game::new("refusal", 40);
        game.server.set(Answer::Status(403));
        let result = game.start(&progress(0)).await.unwrap();
        assert!(matches!(&result, Err(Error::Http(e)) if e.status().is_some()), "{result:?}");
        assert!(game.server.asked() <= 4, "{}", game.server.asked());

        let game = Game::new("wrong", 40);
        game.server.set(Answer::WrongData);
        let result = game.start(&progress(0)).await.unwrap();
        assert!(matches!(result, Err(Error::Crypto(_) | Error::Format(_))), "{result:?}");
        assert!(game.server.asked() <= 12, "{}", game.server.asked());
    }

    #[tokio::test]
    async fn a_cancel_doesnt_wait_for_the_network() {
        let game = Game::new("cancel", 8);
        game.server.set(Answer::HangUp);
        let progress = progress(0);
        let task = game.start(&progress);
        after(300).await;
        progress.cancel.store(true, Ordering::Relaxed);
        let begun = Instant::now();
        assert!(matches!(task.await.unwrap(), Err(Error::Cancelled)));
        assert!(begun.elapsed() < Duration::from_secs(1));
    }

    #[tokio::test]
    async fn a_cancel_counts_also_when_a_failure_comes_right_after() {
        let game = Game::new("cancel-refusal", 8);
        game.server.set(Answer::LateRefusal);
        let progress = progress(0);
        let task = game.start(&progress);
        while game.server.asked() == 0 {
            after(2).await;
        }
        progress.cancel.store(true, Ordering::Relaxed);
        let result = task.await.unwrap();
        assert!(matches!(result, Err(Error::Cancelled)), "{result:?}");
    }

    #[tokio::test]
    async fn what_has_arrived_stays_when_another_download_goes_first() {
        let game = Game::new("aside", 8);
        // At 1 KB/s the first four chunks are held for minutes once they are here.
        let first = progress(1);
        let task = game.start(&first);
        while first.downloaded.load(Ordering::Relaxed) < 4 * SIZE as u64 {
            after(20).await;
        }
        assert_eq!(first.written.load(Ordering::Relaxed), 0);
        first.set_aside.store(true, Ordering::Relaxed);
        first.cancel.store(true, Ordering::Relaxed);
        let begun = Instant::now();
        assert!(matches!(task.await.unwrap(), Err(Error::Cancelled)));
        assert!(begun.elapsed() < Duration::from_secs(5));
        assert_eq!(game.written(), [true, true, true, true, false, false, false, false]);
        // It goes on from there.
        let second = progress(0);
        game.start(&second).await.unwrap().unwrap();
        assert_eq!(second.fetched_before.load(Ordering::Relaxed), 4 * SIZE as u64);
        assert!((0..8).all(|i| game.server.asked_for(&sha(i)) == 1));
        assert!(fs::read(game.dir.join("game.bin")).unwrap() == game.whole());
    }

    #[tokio::test]
    async fn chunks_come_from_the_cache_at_home() {
        let mut game = Game::new("cache", 8);
        let cache = game.server.twin();
        game.cache = Some(cache.clone());
        let progress = progress(0);
        let report = game.start(&progress).await.unwrap().unwrap();
        assert_eq!((cache.asked(), game.server.asked()), (8, 0));
        assert!(progress.from_cache.load(Ordering::Relaxed));
        assert_eq!(report.downloaded_bytes, (0..8).map(|i| packed(i).len() as u64).sum::<u64>());
        assert!(fs::read(game.dir.join("game.bin")).unwrap() == game.whole());
    }

    #[tokio::test]
    async fn wrong_chunks_of_the_cache_are_fetched_from_a_content_server() {
        // Not a chunk at all, or a good one that belongs elsewhere.
        for (name, shift) in [("cache-junk", None), ("cache-mixed", Some(1))] {
            let mut game = Game::new(name, 40);
            let cache = Local::start();
            for i in 0..40 {
                cache.serve(&sha(i), shift.map_or(b"not this chunk".to_vec(), |s| packed((i + s) % 40)));
            }
            game.cache = Some(cache.clone());
            let progress = progress(0);
            game.start(&progress).await.unwrap().unwrap();
            assert!(fs::read(game.dir.join("game.bin")).unwrap() == game.whole());
            assert!((0..40).all(|i| game.server.asked_for(&sha(i)) == 1));
            // Four failures, and the three requests that were under way then.
            assert!((4..=7).contains(&cache.asked()), "{}", cache.asked());
            assert!(!progress.from_cache.load(Ordering::Relaxed));
        }
    }

    #[tokio::test]
    async fn a_download_goes_on_when_the_cache_goes_away() {
        for (name, end) in [("cache-off", Answer::HangUp), ("cache-hangs", Answer::Silent)] {
            let mut game = Game::new(name, 40);
            let cache = game.server.twin();
            // Neither is faster, so only the failures count.
            cache.set(Answer::Slow);
            game.server.set(Answer::Slow);
            game.cache = Some(cache.clone());
            let progress = progress(0);
            let task = game.start(&progress);
            while cache.asked() < 12 {
                after(5).await;
            }
            assert!(progress.from_cache.load(Ordering::Relaxed));
            cache.set(end);
            let begun = Instant::now();
            task.await.unwrap().unwrap();
            assert!(fs::read(game.dir.join("game.bin")).unwrap() == game.whole());
            assert!(cache.asked() + game.server.asked() > 40 && cache.asked() < 24, "{} and {}", cache.asked(), game.server.asked());
            assert!(!progress.from_cache.load(Ordering::Relaxed));
            // One wait for all that were under way.
            assert!(begun.elapsed() < Duration::from_secs(5), "{:?}", begun.elapsed());
        }
    }

    /// Downloads it with this many connections. How often the cache was asked
    /// and whether it was in use at the end.
    async fn run(game: &Game, connections: u32) -> (usize, bool, Duration) {
        let progress = progress(0);
        progress.concurrency.store(connections, Ordering::Relaxed);
        let begun = Instant::now();
        game.start(&progress).await.unwrap().unwrap();
        assert!(fs::read(game.dir.join("game.bin")).unwrap() == game.whole());
        (game.cache.as_ref().unwrap().asked(), progress.from_cache.load(Ordering::Relaxed), begun.elapsed())
    }

    #[tokio::test]
    async fn a_content_server_without_the_game_doesnt_cost_the_cache() {
        for (name, refusal, picked) in [("lacks", 404, false), ("lacks-picked", 404, true), ("refuses-picked", 403, true)] {
            let mut game = Game::new(name, 200);
            game.others = (0..3).map(|_| game.server.twin()).collect();
            game.server.set(Answer::Slow);
            game.others.iter().for_each(|s| s.set(Answer::Slow));
            game.others[2].set(Answer::Status(refusal));
            game.picked = picked;
            // It has nothing of the game yet.
            let cache = Local::start();
            cache.set(Answer::Miss);
            game.cache = Some(cache);
            let (asked, in_use, _) = run(&game, 16).await;
            let refused = game.others[2].asked();
            assert!(in_use && refused <= 20, "{name}: {refused}");
            // All chunks but the few that compare the content servers with it.
            assert!((195..=200).contains(&(asked - refused)), "{name}: {asked}, {refused}");
        }
    }

    #[tokio::test]
    async fn a_slow_cache_is_left_for_the_content_servers() {
        // The first is slower than a single connection to the content server. The
        // second is faster than that, but not than 16 of them.
        for (name, chunks, cache, server, most) in
            [("slow-cache", 64, Answer::After(1900), Answer::Chunk, 20), ("slower-cache", 240, Answer::After(600), Answer::Slow, 80)]
        {
            let mut game = Game::new(name, chunks);
            game.cache = Some(game.server.twin());
            game.cache.as_ref().unwrap().set(cache);
            game.server.set(server);
            let (asked, in_use, took) = run(&game, 16).await;
            assert!(!in_use && asked <= most, "{name}: {asked} in {took:?}");
        }
    }

    // Windows takes 2 s to say that a port is closed, so a cut is never short there.
    #[cfg(not(windows))]
    #[tokio::test]
    async fn a_cache_is_used_again_after_a_short_cut() {
        let mut game = Game::new("short-cut", 240);
        let cache = game.server.twin();
        game.cache = Some(cache.clone());
        let both = |answer| {
            game.server.set(answer);
            cache.set(answer);
        };
        both(Answer::After(200));
        let cut = async {
            after(700).await;
            both(Answer::HangUp);
            after(500).await;
            both(Answer::After(200));
        };
        let ((_, in_use, _), ()) = tokio::join!(run(&game, 16), cut);
        assert!(in_use);
        assert!(cache.asked() > game.server.asked(), "{} and {}", cache.asked(), game.server.asked());
    }

    #[tokio::test]
    async fn a_silent_cache_holds_a_single_connection_once() {
        let mut game = Game::new("silent-cache", 8);
        let cache = Local::start();
        cache.set(Answer::Silent);
        game.cache = Some(cache);
        let (asked, in_use, took) = run(&game, 1).await;
        // Two seconds of waiting, and sixteen if every chunk asked.
        assert!(asked == 1 && !in_use && took < Duration::from_secs(12), "{asked} in {took:?}");
    }

    #[tokio::test]
    async fn a_failure_keeps_the_chunks_under_way() {
        let mut game = Game::new("under-way", 3);
        // The server doesn't have the fourth, and the others are held by the limit until then.
        game.chunks = 4;
        let result = game.start(&progress(1)).await.unwrap();
        assert!(matches!(result, Err(Error::Http(_))), "{result:?}");
        assert_eq!(game.written(), [true, true, true, false]);
    }
}
