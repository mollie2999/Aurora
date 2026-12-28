//! What Steam recorded of games, where Steam keeps it:
//! `userdata/<account>/gamerecordings`, or the folder chosen in its settings.
//!
//! - `video/<recording>/`: a DASH manifest (`session.mpd`) with the pieces of
//!   the picture and of the sound beside it. Steam deletes the oldest pieces of
//!   a background recording when its space is full.
//! - `timelines/<timeline>.json`: what happened from the start of a game to its
//!   end, in milliseconds.
//! - `clips/<clip>/`: a stretch that somebody kept, with folders `video` and
//!   `timelines` of its own and a `clip.pb` that says what belongs to it.
//!
//! Aurora only reads there, and deletes what the player asks to delete. The
//! clips that Aurora makes have the same form in a folder of its own, because
//! Steam lists only those it made itself.
//!
//! Names that are written in one of these files are never followed out of the
//! folder that the file is in.

use proto::webui::{CGameRecordingClipFile, CGameRecordingFile, CGameRecordingTimelineMetadata, CGameRecordingTimelineMetadataRecording};
use prost::Message;
use serde_json::Value;
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// Larger files than these aren't what they should be.
const MAX_TEXT: u64 = 32 << 20;
const MAX_HEAD: u64 = 4 << 20;
/// A game doesn't last longer, in milliseconds. A time after it is damage, and
/// sums of such times would run over.
const LONGEST: u64 = 7 * 86_400_000;

/// The recordings of a game, or a clip of it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Recording {
    /// The app id of the game, or the longer id of a game that isn't from Steam.
    pub game: u64,
    pub clip: Option<Clip>,
    /// When it was made, in seconds since 1970.
    pub created: u64,
    pub bytes: u64,
    /// The first one is the oldest. They follow each other on one time line.
    pub sessions: Vec<Session>,
    /// Folders that can't be read, and why. They are left alone.
    pub unread: Vec<(PathBuf, Fault)>,
}

/// Why a folder can't be read. The log has more about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    /// The file that says what is in it is missing or makes no sense.
    Description,
    /// The pieces are gone.
    Missing,
    /// The pieces are there, and nothing can be read out of them.
    Damaged,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Clip {
    /// The name of its folder.
    pub id: String,
    pub dir: PathBuf,
    pub name: String,
    /// When the game was played, in seconds since 1970.
    pub played: u64,
    pub thumbnail: Option<PathBuf>,
    /// The computer it was sent from.
    pub device: Option<String>,
}

/// A game from its start to its end, or the stretch of it that a clip has.
/// Its times are milliseconds since the start of the game.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Session {
    pub id: String,
    /// The start of the game, in seconds since 1970.
    pub started: u64,
    /// Where a clip begins.
    pub skip: u64,
    /// What there is from `skip` on.
    pub length: u64,
    pub videos: Vec<Video>,
    pub timeline: Timeline,
    /// The file that the timeline was read from.
    pub file: Option<PathBuf>,
    /// Another video of it can't be read.
    pub torn: bool,
}

/// What was going on, each list in the order of time.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Timeline {
    pub modes: Vec<(u64, Mode)>,
    pub states: Vec<(u64, String)>,
    pub phases: Vec<Phase>,
    pub events: Vec<Event>,
}

/// A round, a match or a level.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Phase {
    pub at: u64,
    pub length: u64,
    /// What the game says about it, like the class that was played.
    pub tags: Vec<Tag>,
    pub attributes: Vec<Attribute>,
}

impl Phase {
    pub fn has(&self, time: u64) -> bool {
        (self.at..=self.at + self.length).contains(&time)
    }
}

/// A word about a round. Those of a group belong together.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Tag {
    pub group: String,
    pub name: String,
    /// As in [`Event`]. It can be empty.
    pub icon: String,
    pub priority: i64,
}

/// A value of a round: "Score" with "12".
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Attribute {
    pub group: String,
    pub value: String,
    pub priority: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Unknown,
    Playing,
    Staging,
    Menus,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub at: u64,
    /// 0 when it is a moment.
    pub length: u64,
    pub kind: Kind,
    /// The name of its picture: "steam_flag", or one that the game brings.
    pub icon: String,
    pub title: String,
    pub text: String,
    pub priority: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    /// With its name in the game.
    Achievement(String),
    /// Something went wrong with the recording.
    Error,
    Event,
    /// With Steam's handle of the picture.
    Screenshot(String),
    /// Set by the player.
    Marker,
}

/// One folder with a manifest.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Video {
    pub id: String,
    pub dir: PathBuf,
    /// What is on the disk, in the times of its session.
    pub from: u64,
    pub to: u64,
    /// Where second 0 of the pieces lies in the session, in milliseconds.
    pub zero: i64,
    /// As the manifest names it: "avc1.640032".
    pub codec: String,
    pub size: (u32, u32),
    pub fps: u32,
    /// Of the picture alone.
    pub kbps: u32,
    pub picture: Stream,
    pub sound: Option<Stream>,
}

/// The files of the picture or of the sound, by their names in the folder.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Stream {
    pub init: String,
    pub pieces: Vec<String>,
    /// Units of time in a second.
    pub scale: u32,
}

/// A piece with its times in seconds, on the clock of the pieces.
#[derive(Debug, Clone, PartialEq)]
pub struct Piece {
    pub path: PathBuf,
    pub start: f64,
    pub end: f64,
}

/// What has to be read before a piece, and the pieces in their order.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Pieces {
    pub init: PathBuf,
    pub list: Vec<Piece>,
}

impl Pieces {
    /// The pieces that hold something between two seconds.
    pub fn between(&self, from: f64, to: f64) -> &[Piece] {
        let first = self.list.iter().position(|p| p.end > from).unwrap_or(self.list.len());
        let last = self.list.iter().rposition(|p| p.start < to).map_or(0, |at| at + 1);
        self.list.get(first..last).unwrap_or_default()
    }
}

impl Recording {
    /// Tells the recordings apart. A game has one that isn't a clip.
    pub fn key(&self) -> String {
        match &self.clip {
            Some(clip) => clip.dir.display().to_string(),
            None => format!("recording:{}", self.game),
        }
    }

    /// The length of the whole time line, in milliseconds.
    pub fn length(&self) -> u64 {
        self.sessions.iter().map(|s| s.length).sum()
    }

    /// How much of it is there to be seen, in milliseconds.
    pub fn recorded(&self) -> u64 {
        self.sessions.iter().flat_map(|s| s.videos.iter().map(|v| v.to.min(s.skip + s.length).saturating_sub(v.from.max(s.skip)))).sum()
    }

    /// The session at a time of the whole time line, where it begins there, and
    /// the time in the session.
    pub fn session_at(&self, at: u64) -> Option<(usize, u64, u64)> {
        let mut begin = 0;
        for (n, s) in self.sessions.iter().enumerate() {
            if at < begin + s.length || n + 1 == self.sessions.len() {
                return Some((n, begin, at - begin + s.skip));
            }
            begin += s.length;
        }
        None
    }

    /// Where a session begins on the whole time line.
    pub fn begin(&self, session: usize) -> u64 {
        self.sessions[..session].iter().map(|s| s.length).sum()
    }

    /// The video at a time of the whole time line, by its session and its place there.
    pub fn video_at(&self, at: u64) -> Option<(usize, usize)> {
        let (n, _, time) = self.session_at(at)?;
        let video = self.sessions[n].videos.iter().rposition(|v| (v.from..=v.to).contains(&time))?;
        Some((n, video))
    }
}

impl Video {
    /// Reads where each piece begins. Pieces that say nothing about it are left out.
    pub fn pieces(&self) -> Result<(Pieces, Option<Pieces>), String> {
        let read = |s: &Stream| {
            let mut list: Vec<Piece> = Vec::with_capacity(s.pieces.len());
            for name in &s.pieces {
                let path = self.dir.join(name);
                let Some((start, _)) = times(&path, false) else { continue };
                let start = start as f64 / f64::from(s.scale);
                if let Some(last) = list.last_mut() {
                    if start <= last.start {
                        continue;
                    }
                    last.end = start;
                }
                list.push(Piece { path, start, end: start });
            }
            if let Some(last) = list.last_mut()
                && let Some((_, end)) = times(&last.path, true)
            {
                last.end = last.end.max(end as f64 / f64::from(s.scale));
            }
            Pieces { init: self.dir.join(&s.init), list }
        };
        let picture = read(&self.picture);
        if picture.list.is_empty() {
            return Err(format!("{}: no pieces", self.dir.display()));
        }
        Ok((picture, self.sound.as_ref().map(read).filter(|p| !p.list.is_empty())))
    }

    /// The second on the clock of the pieces for a time of the session.
    pub fn second(&self, time: u64) -> f64 {
        (time as i64 - self.zero) as f64 / 1000.0
    }

    /// The time of the session for a second on the clock of the pieces.
    pub fn time(&self, second: f64) -> u64 {
        ((second * 1000.0).round() + self.zero as f64).clamp(0.0, LONGEST as f64) as u64
    }

    /// The pieces of the picture that hold something between two seconds: their
    /// bytes, and the seconds from the first one to the end of the last one. Only a
    /// few of them are opened, not all as in [`Video::pieces`].
    pub fn weight(&self, from: f64, to: f64) -> Option<(u64, f64)> {
        let all = &self.picture.pieces;
        let edge = |name: &String, end: bool| times(&self.dir.join(name), end).map(|t| if end { t.1 } else { t.0 } as f64 / f64::from(self.picture.scale));
        let first = all.partition_point(|p| edge(p, false).is_none_or(|t| t <= from)).saturating_sub(1);
        let last = all.partition_point(|p| edge(p, false).is_none_or(|t| t < to));
        let some = all.get(first..last).filter(|s| !s.is_empty())?;
        let long = some.iter().rev().find_map(|p| edge(p, true))? - some.iter().find_map(|p| edge(p, false))?;
        let bytes = some.iter().filter_map(|p| fs::metadata(self.dir.join(p)).ok()).map(|m| m.len()).sum();
        (long > 0.0).then_some((bytes, long))
    }
}

// ---------- where they are ----------

/// The folder with Steam's recordings of an account.
pub fn folder(root: &Path, account: u32) -> PathBuf {
    let user = root.join("userdata").join(account.to_string());
    let own = user.join("gamerecordings");
    let chosen = read_text(&user.join("config").join("localconfig.vdf"))
        .and_then(|text| vdf::parse(&text).map_err(|e| e.to_string()))
        .ok()
        .and_then(|doc| find_key(&doc, "BackgroundRecordPath").map(PathBuf::from));
    let Some(chosen) = chosen.filter(|p| p.is_absolute()) else { return own };
    // What Steam puts under the chosen folder wasn't seen: the one that has recordings is taken.
    let there = |dir: &PathBuf| ["video", "clips", "timelines"].iter().any(|name| dir.join(name).is_dir());
    [chosen.clone(), chosen.join("gamerecordings"), chosen.join(account.to_string()).join("gamerecordings")].into_iter().find(there).unwrap_or(own)
}

fn find_key<'a>(obj: &'a vdf::Obj, key: &str) -> Option<&'a str> {
    obj.iter().find_map(|(name, value)| match value {
        vdf::Value::Str(text) => (name.eq_ignore_ascii_case(key) && !text.is_empty()).then_some(text.as_str()),
        vdf::Value::Obj(inner) => find_key(inner, key),
    })
}

/// The folders in `dir`, without links.
fn folders(dir: &Path) -> Vec<(String, PathBuf)> {
    let entries = fs::read_dir(dir).into_iter().flatten().flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir()));
    let mut out: Vec<_> = entries.filter_map(|e| Some((e.file_name().into_string().ok()?, e.path()))).filter(|(name, _)| !name.starts_with('.')).collect();
    out.sort();
    out
}

fn read_text(path: &Path) -> Result<String, String> {
    read_bytes(path, MAX_TEXT).map(|b| String::from_utf8_lossy(&b).into_owned())
}

fn read_bytes(path: &Path, most: u64) -> Result<Vec<u8>, String> {
    let failed = |e: std::io::Error| format!("{}: {e}", path.display());
    let meta = fs::symlink_metadata(path).map_err(failed)?;
    if !meta.is_file() || meta.len() > most {
        return Err(format!("{}: not a file of the expected size", path.display()));
    }
    fs::read(path).map_err(failed)
}

fn modified(path: &Path) -> u64 {
    fs::metadata(path).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs())
}

fn size_of(dir: &Path) -> u64 {
    let entries = fs::read_dir(dir).into_iter().flatten().flatten();
    entries.map(|e| if e.file_type().is_ok_and(|t| t.is_dir()) { size_of(&e.path()) } else { fs::symlink_metadata(e.path()).map_or(0, |m| m.len()) }).sum()
}

/// The game and the time in a name: "bg_620_20261227_071500".
fn parts(name: &str) -> (u64, Option<u64>) {
    let mut numbers = name.split('_').filter(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
    let game = numbers.next().and_then(|n| n.parse().ok()).unwrap_or(0);
    (game, numbers.next().zip(numbers.next()).and_then(|(day, time)| seconds(day, time)))
}

/// Seconds since 1970 of "20261227" and "071500", as if the clock showed UTC.
fn seconds(day: &str, time: &str) -> Option<u64> {
    if day.len() != 8 || time.len() < 6 {
        return None;
    }
    let part = |text: &str, at: std::ops::Range<usize>| text.get(at)?.parse::<i64>().ok();
    let (y, m, d) = (part(day, 0..4)?, part(day, 4..6)?, part(day, 6..8)?);
    let (h, min, s) = (part(time, 0..2)?, part(time, 2..4)?, part(time, 4..6)?);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) || h > 23 || min > 59 || s > 60 {
        return None;
    }
    // Days from civil, with March as the first month.
    let y = if m <= 2 { y - 1 } else { y };
    let (era, doy) = (y.div_euclid(400), (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1);
    let yoe = y - era * 400;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    u64::try_from(days * 86_400 + h * 3600 + min * 60 + s).ok()
}

/// When something was made: the time of its file, unless the name tells of
/// another day, because the file was copied. The name doesn't say which clock it
/// is about, so it can be some hours off.
fn when(named: Option<u64>, file: u64) -> u64 {
    named.filter(|n| n.abs_diff(file) > 26 * 3600).unwrap_or(file)
}

// ---------- a video ----------

/// The tags of a manifest with their attributes, in their order.
// shortcut: no entities and no namespaces. Recorders write neither.
fn tags(text: &str) -> impl Iterator<Item = (&str, &str)> {
    let mut rest = text;
    std::iter::from_fn(move || {
        loop {
            rest = &rest[rest.find('<')? + 1..];
            if let Some(comment) = rest.strip_prefix("!--") {
                rest = &comment[comment.find("-->")?..];
                continue;
            }
            let tag = &rest[..rest.find('>')?];
            rest = &rest[tag.len()..];
            return Some(tag.split_once(char::is_whitespace).unwrap_or((tag, "")));
        }
    })
}

fn attr<'a>(attrs: &'a str, name: &str) -> Option<&'a str> {
    let mut rest = attrs;
    loop {
        let (key, after) = rest.split_once('=')?;
        let after = after.trim_start();
        let quote = after.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        let (value, next) = after[1..].split_once(quote)?;
        if key.trim() == name {
            return Some(value);
        }
        rest = next;
    }
}

/// "PT1H2M3.5S" in seconds.
fn iso(text: &str) -> Option<f64> {
    let mut rest = text.strip_prefix("PT")?;
    let mut total = 0.0;
    while let Some(at) = rest.find(|c: char| c.is_ascii_alphabetic()) {
        let unit = match &rest[at..=at] {
            "H" => 3600.0,
            "M" => 60.0,
            "S" => 1.0,
            _ => return None,
        };
        total += rest[..at].parse::<f64>().ok()? * unit;
        rest = &rest[at + 1..];
    }
    Some(total)
}

/// "60/1" or "59.94", rounded.
fn rate(text: &str) -> u32 {
    let (a, b) = text.split_once('/').unwrap_or((text, "1"));
    a.parse::<f64>().ok().zip(b.parse::<f64>().ok()).filter(|(_, b)| *b > 0.0).map_or(0, |(a, b)| (a / b).round().clamp(0.0, 1000.0) as u32)
}

/// A name that stays in its folder.
fn plain(name: String) -> Result<String, String> {
    let safe = !name.is_empty() && !name.starts_with('.') && !name.contains(['/', '\\', ':', '|', '\0']);
    if safe { Ok(name) } else { Err(format!("a name leads out of the folder: {name}")) }
}

/// One stream as the manifest describes it.
#[derive(Default)]
struct Described<'a> {
    set: &'a str,
    own: &'a str,
    template: &'a str,
}

impl<'a> Described<'a> {
    fn get(&self, name: &str) -> Option<&'a str> {
        attr(self.own, name).or_else(|| attr(self.set, name))
    }

    fn is(&self, kind: &str) -> bool {
        self.get("contentType").or_else(|| self.get("mimeType")).is_some_and(|k| k.starts_with(kind))
    }

    /// Its files that are in the folder now. Which pieces there should be is not
    /// asked: the oldest ones may be gone.
    fn stream(&self, files: &[String]) -> Result<Stream, Bad> {
        let id = attr(self.own, "id").unwrap_or_default();
        let name = |key: &str| Ok::<_, Bad>(attr(self.template, key).ok_or_else(|| undescribed("the manifest names no files"))?.replace("$RepresentationID$", id));
        let init = plain(name("initialization")?).map_err(undescribed)?;
        let media = name("media")?;
        let numbered = ["$Number", "$Time"].iter().find_map(|v| media.split_once(v)).and_then(|(before, after)| Some((before, after.split_once('$')?.1)));
        let (before, after) = numbered.ok_or_else(|| undescribed("the manifest numbers no pieces"))?;
        plain(format!("{before}0{after}")).map_err(undescribed)?;
        let number = |file: &str| file.strip_prefix(before)?.strip_suffix(after).filter(|n| n.bytes().all(|b| b.is_ascii_digit()))?.parse::<u64>().ok();
        let mut pieces: Vec<(u64, String)> = files.iter().filter_map(|f| Some((number(f)?, f.clone()))).collect();
        pieces.sort();
        if pieces.is_empty() || !files.contains(&init) {
            return Err((Fault::Missing, "its pieces are missing".into()));
        }
        Ok(Stream { init, pieces: pieces.into_iter().map(|p| p.1).collect(), scale: 0 })
    }
}

/// Why a folder can't be read, with the words for the log.
type Bad = (Fault, String);

fn undescribed(text: impl Into<String>) -> Bad {
    (Fault::Description, text.into())
}

/// A folder with a manifest. `zero` is where the recording begins in its session.
fn video(id: &str, dir: &Path, zero: i64) -> Result<Video, Fault> {
    read_video(id, dir, zero).map_err(|(fault, text)| {
        tracing::warn!("{}: {text}", dir.display());
        fault
    })
}

fn read_video(id: &str, dir: &Path, zero: i64) -> Result<Video, Bad> {
    let damaged = |text: &str| (Fault::Damaged, text.to_string());
    let text = read_text(&dir.join("session.mpd")).map_err(undescribed)?;
    let (mut period, mut set, mut shared) = (0.0, "", "");
    let mut all: Vec<Described> = Vec::new();
    let mut open = false;
    for (tag, attrs) in tags(&text) {
        match tag {
            "Period" => period = attr(attrs, "start").and_then(iso).unwrap_or(0.0),
            "AdaptationSet" => (set, shared, open) = (attrs, "", false),
            "Representation" => {
                all.push(Described { set, own: attrs, template: shared });
                open = !attrs.ends_with('/');
            }
            "/Representation" => open = false,
            "SegmentTemplate" => match all.last_mut().filter(|_| open) {
                Some(stream) => stream.template = attrs,
                None => shared = attrs,
            },
            _ => {}
        }
    }
    let files: Vec<String> = fs::read_dir(dir).map_err(|e| undescribed(e.to_string()))?.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_file())).filter_map(|e| e.file_name().into_string().ok()).collect();
    let stream = |of: &Described| {
        let mut stream = of.stream(&files)?;
        stream.scale = scale(&dir.join(&stream.init)).ok_or_else(|| damaged("its beginning can't be read"))?;
        Ok::<_, Bad>(stream)
    };
    let of = all.iter().find(|s| s.is("video")).ok_or_else(|| undescribed("the manifest has no picture"))?;
    let picture = stream(of)?;
    let sound = all.iter().find(|s| s.is("audio")).and_then(|s| stream(s).ok());
    let edge = |name: &String, last: bool| times(&dir.join(name), last).map(|t| if last { t.1 } else { t.0 } as f64 / f64::from(picture.scale));
    let first = picture.pieces.iter().find_map(|p| edge(p, false)).ok_or_else(|| damaged("its pieces can't be read"))?;
    let last = picture.pieces.iter().rev().find_map(|p| edge(p, true)).ok_or_else(|| damaged("its pieces can't be read"))?;
    // Where the clock of the pieces stands when the manifest says 0.
    let units = attr(of.template, "timescale").and_then(|v| v.parse::<f64>().ok()).filter(|v| *v > 0.0).unwrap_or(1.0);
    let offset = attr(of.template, "presentationTimeOffset").and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0) / units;
    let number = |name| of.get(name).and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
    let bytes: u64 = picture.pieces.iter().filter_map(|p| fs::metadata(dir.join(p)).ok()).map(|m| m.len()).sum();
    let mut out = Video {
        id: id.into(),
        dir: dir.into(),
        // Within what a float can tell apart, so that no sum with it runs over.
        zero: (zero as f64 + ((period - offset) * 1000.0).round()).clamp(-9e15, 9e15) as i64,
        codec: of.get("codecs").unwrap_or_default().into(),
        size: (number("width"), number("height")),
        fps: of.get("frameRate").map_or(0, rate),
        kbps: if last > first { (bytes as f64 * 8.0 / 1000.0 / (last - first)) as u32 } else { 0 },
        picture,
        sound,
        ..Default::default()
    };
    (out.from, out.to) = (out.time(first), out.time(last));
    if out.to <= out.from { Err(damaged("it is empty")) } else { Ok(out) }
}

/// The boxes of an MP4 file from here to `end`: name, where the content begins and where it ends.
fn next_box(f: &mut File, end: u64) -> Option<([u8; 4], u64, u64)> {
    let at = f.stream_position().ok()?;
    if at + 8 > end {
        return None;
    }
    let mut head = [0; 8];
    f.read_exact(&mut head).ok()?;
    let mut size = u64::from(u32::from_be_bytes(head[..4].try_into().ok()?));
    if size == 1 {
        let mut long = [0; 8];
        f.read_exact(&mut long).ok()?;
        size = u64::from_be_bytes(long);
    }
    let inside = f.stream_position().ok()?;
    let last = if size == 0 { end } else { at.checked_add(size)? };
    (last >= inside).then_some((head[4..].try_into().ok()?, inside, last.min(end)))
}

fn number(bytes: &[u8], at: usize, wide: bool) -> Option<u64> {
    let len = if wide { 8 } else { 4 };
    Some(bytes.get(at..at + len)?.iter().fold(0, |n, b| n << 8 | u64::from(*b)))
}

/// The content of the first box of this name in `bytes`.
fn inside<'a>(bytes: &'a [u8], name: &[u8; 4]) -> Option<&'a [u8]> {
    let mut rest = bytes;
    while rest.len() >= 8 {
        let size = number(rest, 0, false)? as usize;
        let whole = rest.get(..size).filter(|_| size >= 8)?;
        if &whole[4..8] == name {
            return Some(&whole[8..]);
        }
        rest = &rest[size..];
    }
    None
}

/// Units of time in a second, from the beginning of a stream.
fn scale(init: &Path) -> Option<u32> {
    let bytes = read_bytes(init, MAX_HEAD).ok()?;
    let mut at = &bytes[..];
    for name in [b"moov", b"trak", b"mdia", b"mdhd"] {
        at = inside(at, name)?;
    }
    let wide = *at.first()? == 1;
    number(at, if wide { 20 } else { 12 }, false).and_then(|n| u32::try_from(n).ok()).filter(|n| *n > 0)
}

/// Where a piece begins and where it ends. The end is only worked out when
/// `whole` is asked, because all of the file has to be walked through.
fn times(piece: &Path, whole: bool) -> Option<(u64, u64)> {
    if !fs::symlink_metadata(piece).ok()?.is_file() {
        return None;
    }
    let mut f = File::open(piece).ok()?;
    let end = f.metadata().ok()?.len();
    let mut found: Option<(u64, u64)> = None;
    while let Some((name, from, to)) = next_box(&mut f, end) {
        if &name == b"moof" && to - from <= MAX_HEAD {
            let mut bytes = vec![0; (to - from) as usize];
            f.read_exact(&mut bytes).ok()?;
            if let Some((start, length)) = fragment(&bytes) {
                found = Some((found.map_or(start, |t| t.0), start.saturating_add(length)));
                if !whole {
                    break;
                }
            }
        }
        f.seek(SeekFrom::Start(to)).ok()?;
    }
    found
}

/// Start and length of the samples that a `moof` describes.
fn fragment(moof: &[u8]) -> Option<(u64, u64)> {
    let traf = inside(moof, b"traf")?;
    let tfdt = inside(traf, b"tfdt")?;
    let start = number(tfdt, 4, *tfdt.first()? == 1)?;
    let tfhd = inside(traf, b"tfhd")?;
    let flags = number(tfhd, 0, false)?;
    let mut at = 8 + if flags & 1 != 0 { 8 } else { 0 } + if flags & 2 != 0 { 4 } else { 0 };
    let usual = if flags & 8 != 0 { number(tfhd, at, false)? } else { 0 };
    let trun = inside(traf, b"trun")?;
    let (flags, count) = (number(trun, 0, false)?, number(trun, 4, false)?);
    if flags & 0x100 == 0 {
        return Some((start, usual * count));
    }
    at = 8 + if flags & 1 != 0 { 4 } else { 0 } + if flags & 4 != 0 { 4 } else { 0 };
    let entry = [0x100, 0x200, 0x400, 0x800].iter().filter(|f| flags & **f != 0).count() * 4;
    let all = trun.get(at..)?.chunks_exact(entry).take(count as usize);
    Some((start, all.filter_map(|e| number(e, 0, false)).sum()))
}

// ---------- a timeline ----------

/// Steam writes numbers as texts.
fn count(v: Option<&Value>) -> Option<u64> {
    let v = v?;
    v.as_u64().or_else(|| v.as_str()?.trim().parse().ok()).or_else(|| v.as_f64().filter(|n| *n >= 0.0).map(|n| n as u64))
}

/// A timeline with the time when the game was started and its length, as far as they are there.
fn timeline(text: &str) -> Result<(Timeline, Option<u64>, u64), String> {
    let doc: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let doc = doc.as_object().ok_or("not a timeline")?;
    let entries: Vec<&Value> = match doc.get("entries") {
        Some(Value::Array(list)) => list.iter().collect(),
        // Steam reads them from an object too.
        Some(Value::Object(map)) => map.values().collect(),
        _ => Vec::new(),
    };
    let mut out = Timeline::default();
    for e in entries {
        let Some(at) = count(e.get("time")).filter(|t| *t <= LONGEST) else { continue };
        let text_of = |e: &Value, key: &str| e.get(key).and_then(Value::as_str).unwrap_or_default().to_string();
        let priority_of = |e: &Value| e.get("priority").and_then(|p| p.as_i64().or_else(|| p.as_str()?.parse().ok())).unwrap_or(0);
        let text = |key: &str| text_of(e, key);
        let length = count(e.get("duration")).unwrap_or(0).min(LONGEST);
        let kind = match e.get("type").and_then(Value::as_str).unwrap_or_default() {
            "gamemode" => {
                let mode = match count(e.get("mode")) {
                    Some(1) => Mode::Playing,
                    Some(2) => Mode::Staging,
                    Some(3) => Mode::Menus,
                    _ => Mode::Unknown,
                };
                out.modes.push((at, mode));
                continue;
            }
            "state_description" => {
                out.states.push((at, text("title")));
                continue;
            }
            "phase" => {
                let all = |key: &str| e.get(key).and_then(Value::as_array).into_iter().flatten();
                let mut phase = Phase { at, length, ..Default::default() };
                phase.tags = all("tags").map(|t| Tag { group: text_of(t, "group"), name: text_of(t, "name"), icon: text_of(t, "icon"), priority: priority_of(t) }).collect();
                phase.attributes = all("attributes").map(|a| Attribute { group: text_of(a, "group"), value: text_of(a, "value"), priority: priority_of(a) }).collect();
                out.phases.push(phase);
                continue;
            }
            "achievement" => Kind::Achievement(text("achievement_name")),
            "error" => Kind::Error,
            "event" => Kind::Event,
            "screenshot" => Kind::Screenshot(e.get("handle").map(|h| h.as_str().map_or_else(|| h.to_string(), String::from)).unwrap_or_default()),
            "usermarker" => Kind::Marker,
            // One of a newer Steam.
            _ => continue,
        };
        let priority = priority_of(e);
        out.events.push(Event { at, length, kind, icon: text("icon"), title: text("title"), text: text("description"), priority });
    }
    out.modes.sort_by_key(|m| m.0);
    out.states.sort_by_key(|s| s.0);
    out.phases.sort_by_key(|p| (p.at, p.length));
    out.events.sort_by_key(|e| e.at);
    // As in Steam: the first mode counts from the start when it comes soon after it.
    if let Some(first) = out.modes.first_mut().filter(|m| m.0 < 10_000) {
        first.0 = 0;
    }
    let started = count(doc.get("daterecorded")).filter(|t| *t > 0 && *t <= u64::from(u32::MAX));
    // Milliseconds of the game, or the time of day in seconds: a game doesn't last a week.
    let end = count(doc.get("endtime")).unwrap_or(0);
    let end = match started {
        _ if end < LONGEST => end,
        Some(start) if end <= u64::from(u32::MAX) => (end.saturating_sub(start) * 1000).min(LONGEST),
        _ => 0,
    };
    let last = out.events.iter().map(|e| e.at + e.length).chain(out.modes.iter().map(|m| m.0)).chain(out.states.iter().map(|s| s.0)).chain(out.phases.iter().map(|p| p.at + p.length)).max();
    Ok((out, started, end.max(last.unwrap_or(0)).min(LONGEST)))
}

// ---------- the lists ----------

/// The recordings in Steam's folder or in Aurora's own, the newest first.
pub fn list(dir: &Path) -> Vec<Recording> {
    let mut out: Vec<Recording> = background(dir);
    out.extend(folders(&dir.join("clips")).into_iter().map(|(id, dir)| clip(&id, &dir)));
    out.sort_by_key(|r| std::cmp::Reverse(r.created));
    out
}

/// Which recording belongs to which timeline and where it begins there, as
/// Steam wrote it down. Without this file the names say it, to the second.
// shortcut: nobody has seen what this file holds. The type is the one of
// Steam's definitions that fits its name. What it says about recordings and
// timelines that aren't there does nothing.
fn index(dir: &Path) -> HashMap<String, (String, i64)> {
    let file = read_bytes(&dir.join("gamerecording.pb"), MAX_TEXT).ok().and_then(|b| CGameRecordingFile::decode(&b[..]).ok()).unwrap_or_default();
    let mut out = HashMap::new();
    for t in file.timelines {
        for r in &t.recordings {
            let zero = r.recording_zero_timeline_offset_ms.or(r.start_offset_ms).unwrap_or(0) as i64;
            out.insert(r.recording_id().to_string(), (t.timeline_id().to_string(), zero));
        }
    }
    out
}

/// What was recorded in the background, one entry for each game.
fn background(dir: &Path) -> Vec<Recording> {
    struct Line {
        session: Session,
        game: u64,
        named: Option<u64>,
    }
    let mut lines: Vec<Line> = Vec::new();
    for entry in fs::read_dir(dir.join("timelines")).into_iter().flatten().flatten() {
        let path = entry.path();
        let Some(id) = path.file_stem().and_then(|n| n.to_str()).filter(|_| path.extension().is_some_and(|e| e == "json")) else { continue };
        let (game, named) = parts(id);
        // Without it the recording still plays.
        let (timeline, started, length) = read_text(&path).and_then(|t| timeline(&t)).inspect_err(|e| tracing::warn!("{}: {e}", path.display())).unwrap_or_default();
        let started = started.unwrap_or_else(|| when(named, modified(&path).saturating_sub(length / 1000)));
        lines.push(Line { session: Session { id: id.into(), started, length, timeline, file: Some(path.clone()), ..Default::default() }, game, named });
    }
    lines.sort_by_key(|l| (l.named, l.session.started));
    let index = index(dir);
    let mut unread: HashMap<u64, Vec<(PathBuf, Fault)>> = HashMap::new();
    for (id, path) in folders(&dir.join("video")) {
        let (game, named) = parts(&id);
        let known = index.get(&id).and_then(|(line, zero)| Some((lines.iter().position(|l| l.session.id == *line)?, *zero)));
        // Else the last one that had begun by then.
        let near = || {
            let named = named?;
            let at = lines.iter().rposition(|l| l.game == game && l.session.file.is_some() && l.named.is_some_and(|t| t <= named + 2))?;
            let zero = named.saturating_sub(lines[at].named?) * 1000;
            // A timeline without an end is that of a game that crashed.
            let length = Some(lines[at].session.length).filter(|l| *l > 0).unwrap_or(86_400_000);
            (zero < length).then_some((at, zero as i64))
        };
        let (at, zero) = known.or_else(near).unwrap_or((usize::MAX, 0));
        match video(&id, &path, zero) {
            Err(e) => {
                unread.entry(game).or_default().push((path, e));
                lines.get_mut(at).into_iter().for_each(|l| l.session.torn = true);
            }
            Ok(video) if at == usize::MAX => {
                let started = when(named, modified(&path.join(&video.picture.init)));
                lines.push(Line { session: Session { id, started, videos: vec![video], ..Default::default() }, game, named });
            }
            Ok(video) => lines[at].session.videos.push(video),
        }
    }
    let mut games: HashMap<u64, Recording> = HashMap::new();
    // A game that ran without being recorded has nothing to show.
    for line in lines.into_iter().filter(|l| !l.session.videos.is_empty()) {
        let mut session = line.session;
        session.videos.sort_by_key(|v| v.from);
        session.length = session.videos.iter().map(|v| v.to).max().unwrap_or(0).max(session.length);
        games.entry(line.game).or_default().sessions.push(session);
    }
    for (game, folders) in unread {
        games.entry(game).or_default().unread = folders;
    }
    games.into_iter().map(|(game, mut r)| {
        r.sessions.sort_by_key(|s| s.started);
        r.game = game;
        r.bytes = r.sessions.iter().flat_map(|s| s.videos.iter().map(|v| size_of(&v.dir))).sum();
        let broken = r.unread.iter().map(|u| modified(&u.0)).max();
        r.created = r.sessions.last().map(|s| s.started + s.length / 1000).or(broken).unwrap_or(0);
        r
    }).collect()
}

fn clip(id: &str, dir: &Path) -> Recording {
    let (game, named) = parts(id);
    let file = dir.join("clip.pb");
    let mut out = Recording { game, bytes: size_of(dir), created: when(named, modified(if file.is_file() { &file } else { dir })), ..Default::default() };
    let thumbnail = Some(dir.join("thumbnail.jpg")).filter(|p| fs::symlink_metadata(p).is_ok_and(|m| m.is_file()));
    let mut info = Clip { id: id.into(), dir: dir.into(), thumbnail, ..Default::default() };
    let read = read_bytes(&file, MAX_TEXT).and_then(|b| CGameRecordingClipFile::decode(&b[..]).map_err(|e| e.to_string()));
    match read {
        Err(e) => {
            tracing::warn!("{}: {e}", dir.display());
            out.unread.push((dir.into(), Fault::Description));
        }
        Ok(pb) => {
            out.game = pb.game_id.filter(|g| *g != 0).unwrap_or(game);
            info.name = pb.name().to_string();
            info.played = pb.date_recorded().into();
            info.device = pb.original_device.clone().filter(|d| !d.is_empty());
            let mut lines = pb.timelines.clone();
            lines.sort_by_key(|t| t.date_recorded());
            for (n, line) in lines.iter().enumerate() {
                let skip = if n == 0 { pb.first_timeline_start_offset_ms() } else { 0 };
                let session = clip_session(dir, line, skip, &mut out.unread);
                out.sessions.push(session);
            }
            if out.sessions.iter().all(|s| s.videos.is_empty()) {
                out.sessions.clear();
                if out.unread.is_empty() {
                    out.unread.push((dir.into(), Fault::Missing));
                }
            }
        }
    }
    if info.played == 0 {
        info.played = out.created;
    }
    out.clip = Some(info);
    out
}

fn clip_session(dir: &Path, line: &CGameRecordingTimelineMetadata, skip: u64, unread: &mut Vec<(PathBuf, Fault)>) -> Session {
    let skip = skip.min(LONGEST);
    let mut out = Session { id: line.timeline_id().into(), started: line.date_recorded().into(), skip, length: line.duration_ms().min(LONGEST), ..Default::default() };
    let there = folders(&dir.join("video"));
    for r in &line.recordings {
        let Some((id, path)) = there.iter().find(|(id, _)| id == r.recording_id()) else { continue };
        let zero = r.recording_zero_timeline_offset_ms.unwrap_or(skip) as i64;
        match video(id, path, zero) {
            Ok(video) => out.videos.push(video),
            Err(e) => unread.push((path.clone(), e)),
        }
    }
    out.videos.sort_by_key(|v| v.from);
    if out.length == 0 {
        out.length = out.videos.iter().map(|v| v.to).max().unwrap_or(0).saturating_sub(skip);
    }
    // The name comes out of the file, so it is looked up among what is there.
    let file = fs::read_dir(dir.join("timelines")).into_iter().flatten().flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|e| e == "json") && p.file_stem().and_then(|n| n.to_str()) == Some(line.timeline_id()));
    if let Some(file) = file {
        out.timeline = read_text(&file).and_then(|t| timeline(&t)).inspect_err(|e| tracing::warn!("{}: {e}", file.display())).unwrap_or_default().0;
        out.file = Some(file);
    }
    out
}

// ---------- new clips, and deleting ----------

/// Keeps what lies between two times of the whole time line as a clip in
/// `into`, a folder of Aurora. The pieces are copied as they are, so the first
/// one can begin a little earlier; the clip knows where it starts. Returns its
/// folder.
pub fn save_clip(from: &Recording, start: u64, end: u64, into: &Path, name: &str, now: u64) -> Result<PathBuf, String> {
    let clips = into.join("clips");
    fs::create_dir_all(&clips).map_err(|e| format!("{}: {e}", clips.display()))?;
    let (y, m, d) = date(now);
    let time = now % 86_400;
    let id = format!("clip_{}_{y:04}{m:02}{d:02}_{:02}{:02}{:02}", from.game, time / 3600, time / 60 % 60, time % 60);
    let id = (1..100).map(|n| if n == 1 { id.clone() } else { format!("{id}_{n}") }).find(|id| !clips.join(id).exists()).ok_or("there are too many clips of this second")?;
    let part = clips.join(format!(".{id}.part"));
    let _ = fs::remove_dir_all(&part);
    let made = fill_clip(from, start, end, &part, name).and_then(|()| {
        let to = clips.join(&id);
        fs::rename(&part, &to).map(|()| to).map_err(|e| e.to_string())
    });
    if made.is_err() {
        let _ = fs::remove_dir_all(&part);
    }
    made
}

fn fill_clip(from: &Recording, start: u64, end: u64, to: &Path, name: &str) -> Result<(), String> {
    let failed = |path: &Path, e: std::io::Error| format!("{}: {e}", path.display());
    let copy = |file: &Path, dir: &Path| {
        let name = file.file_name().unwrap_or_default();
        fs::copy(file, dir.join(name)).map(|_| ()).map_err(|e| failed(file, e))
    };
    let mut pb = CGameRecordingClipFile { game_id: Some(from.game), name: Some(name.into()), ..Default::default() };
    for (n, session) in from.sessions.iter().enumerate() {
        // In the times of the session.
        let begin = from.begin(n);
        let a = start.max(begin) - begin + session.skip;
        let b = end.min(begin + session.length).saturating_sub(begin) + session.skip;
        if a >= b {
            continue;
        }
        let mut line = CGameRecordingTimelineMetadata { timeline_id: Some(session.id.clone()), game_id: Some(from.game), date_recorded: Some(session.started as u32), duration_ms: Some(b - a), ..Default::default() };
        for video in session.videos.iter().filter(|v| v.from < b && v.to > a) {
            let dir = to.join("video").join(&video.id);
            fs::create_dir_all(&dir).map_err(|e| failed(&dir, e))?;
            // The manifest still tells the whole recording. Only the names in it count here.
            copy(&video.dir.join("session.mpd"), &dir)?;
            let (picture, sound) = video.pieces()?;
            for stream in std::iter::once(&picture).chain(&sound) {
                copy(&stream.init, &dir)?;
                for piece in stream.between(video.second(a), video.second(b)) {
                    copy(&piece.path, &dir)?;
                }
            }
            line.recordings.push(CGameRecordingTimelineMetadataRecording {
                recording_id: Some(video.id.clone()),
                start_offset_ms: Some(video.from.max(a)),
                duration_ms: Some(video.to.min(b) - video.from.max(a)),
                // The manifest gives its part of `zero` again when the clip is read.
                recording_zero_timeline_offset_ms: Some(u64::try_from(video.zero - manifest_zero(&video.dir)).map_err(|_| "the recording begins before its game")?),
                ..Default::default()
            });
        }
        if line.recordings.is_empty() && pb.timelines.is_empty() {
            continue;
        }
        if let Some(file) = &session.file {
            let dir = to.join("timelines");
            fs::create_dir_all(&dir).map_err(|e| failed(&dir, e))?;
            copy(file, &dir)?;
        }
        if pb.timelines.is_empty() {
            pb.first_timeline_start_offset_ms = Some(a);
            pb.date_recorded = Some((session.started + a / 1000) as u32);
        }
        pb.timelines.push(line);
    }
    if pb.timelines.is_empty() {
        return Err("Nothing was recorded there.".into());
    }
    pb.size_in_bytes = Some(size_of(to));
    let file = to.join("clip.pb");
    fs::write(&file, pb.encode_to_vec()).map_err(|e| failed(&file, e))
}

/// What the manifest alone adds to the beginning of a recording, in milliseconds.
fn manifest_zero(dir: &Path) -> i64 {
    video("", dir, 0).map_or(0, |v| v.zero)
}

/// Year, month and day of a time since 1970.
fn date(unix: u64) -> (i64, u32, u32) {
    let z = (unix / 86_400) as i64 + 719_468;
    let (era, doe) = (z.div_euclid(146_097), z.rem_euclid(146_097));
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m as u32, (doy - (153 * mp + 2) / 5 + 1) as u32)
}

/// Deletes a clip, or all that was recorded of a game in the background. `dir`
/// is the folder it was listed from. What couldn't be read stays, with its timeline.
pub fn delete(recording: &Recording, dir: &Path) -> Result<(), String> {
    let failed = |path: &Path, e: std::io::Error| format!("{}: {e}", path.display());
    let within = |path: &Path, name: &str| path.parent() == Some(&dir.join(name)) && path.file_name().is_some();
    if recording.sessions.is_empty() {
        return Err("What can't be read is left alone.".into());
    }
    if let Some(clip) = &recording.clip {
        if !within(&clip.dir, "clips") || !fs::symlink_metadata(&clip.dir).is_ok_and(|m| m.is_dir()) {
            return Err("The clip isn't in its folder any more.".into());
        }
        return fs::remove_dir_all(&clip.dir).map_err(|e| failed(&clip.dir, e));
    }
    for session in &recording.sessions {
        for video in &session.videos {
            if !within(&video.dir, "video") {
                return Err("The recording isn't in its folder any more.".into());
            }
            match fs::remove_dir_all(&video.dir) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(failed(&video.dir, e)),
                _ => {}
            }
        }
        if let Some(file) = session.file.as_ref().filter(|f| !session.torn && within(f, "timelines")) {
            match fs::remove_file(file) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(failed(file, e)),
                _ => {}
            }
        }
    }
    Ok(())
}

/// Invented recordings for tests, here and in the crates above.
pub mod invented {
    use super::*;

    fn boxed(name: &[u8; 4], content: &[u8]) -> Vec<u8> {
        [&(content.len() as u32 + 8).to_be_bytes()[..], name, content].concat()
    }

    fn words(all: &[u32]) -> Vec<u8> {
        all.iter().flat_map(|n| n.to_be_bytes()).collect()
    }

    /// The beginning of a stream with `scale` units in a second.
    pub fn init(scale: u32) -> Vec<u8> {
        boxed(b"moov", &boxed(b"trak", &boxed(b"mdia", &boxed(b"mdhd", &words(&[0, 0, 0, scale, 0])))))
    }

    /// A piece of `count` samples that begins at `start`, in units of time.
    pub fn piece(start: u32, count: u32, each: u32) -> Vec<u8> {
        let traf = [boxed(b"tfhd", &words(&[8, 1, each])), boxed(b"tfdt", &words(&[0, start])), boxed(b"trun", &words(&[0, count]))].concat();
        [boxed(b"styp", b"msdh"), boxed(b"moof", &boxed(b"traf", &traf)), boxed(b"mdat", &[0; 1000])].concat()
    }

    /// A folder like Steam's: pieces of 3 s with 60 pictures a second, numbered
    /// from `numbers`. Nothing in it can be played.
    pub fn video(dir: &Path, numbers: std::ops::Range<u32>, codec: &str) {
        fs::create_dir_all(dir).unwrap();
        let stream = |id: u32, kind: &str, more: &str| {
            format!(
                "<AdaptationSet id=\"{id}\" contentType=\"{kind}\"><Representation id=\"{id}\" mimeType=\"{kind}/mp4\" {more}>\n<SegmentTemplate timescale=\"60\" duration=\"180\" startNumber=\"1\" initialization=\"init-stream$RepresentationID$.m4s\" media=\"chunk-stream$RepresentationID$-$Number%05d$.m4s\" /></Representation></AdaptationSet>"
            )
        };
        let video = stream(0, "video", &format!("codecs=\"{codec}\" width=\"1920\" height=\"1080\" frameRate=\"60/1\""));
        let audio = stream(1, "audio", "codecs=\"mp4a.40.2\"");
        fs::write(dir.join("session.mpd"), format!("<?xml version=\"1.0\"?>\n<!-- <Period start=\"PT9S\"> -->\n<MPD type=\"static\"><Period id=\"0\" start=\"PT0.0S\">{video}{audio}</Period></MPD>")).unwrap();
        for id in 0..2 {
            fs::write(dir.join(format!("init-stream{id}.m4s")), init(60)).unwrap();
            for n in numbers.clone() {
                fs::write(dir.join(format!("chunk-stream{id}-{n:05}.m4s")), piece((n - 1) * 180, 180, 1)).unwrap();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    /// A folder that goes away with the test.
    struct Root(PathBuf);

    impl Root {
        fn new() -> Self {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let dir = std::env::temp_dir().join(format!("aurora-recordings-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
            fs::create_dir_all(dir.join("timelines")).unwrap();
            Self(dir)
        }

        fn video(&self, id: &str, numbers: std::ops::Range<u32>) -> PathBuf {
            let dir = self.0.join("video").join(id);
            invented::video(&dir, numbers, "avc1.640032");
            dir
        }

        fn timeline(&self, id: &str, text: &str) {
            fs::write(self.0.join("timelines").join(format!("{id}.json")), text).unwrap();
        }
    }

    impl Drop for Root {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    const LINE: &str = r#"{"daterecorded":"1798355700","endtime":"60000","entries":[
        {"id":"4","time":"12000","type":"achievement","achievement_name":"ACH_ONE"},
        {"id":"1","time":"900","type":"gamemode","mode":3},
        {"id":"2","time":"9000","type":"gamemode","mode":"1"},
        {"id":"3","time":"9000","type":"state_description","title":"Chapter 2"},
        {"id":"5","time":"20000","type":"event","icon":"steam_flag","title":"Flag","description":"Taken","priority":"50","duration":"4000"},
        {"id":"6","time":"30000","type":"usermarker","icon":"steam_marker"},
        {"id":"7","time":"10000","type":"phase","duration":"25000","tags":[{"name":"Medic","group":"Class","icon":"steam_heart","priority":"20"}],"attributes":[{"group":"Score","value":"12","priority":5}]},
        {"id":"8","time":"31000","type":"screenshot","handle":"12345678901234567890"},
        {"id":"9","time":"1","type":"from_the_future"},
        {"id":"10","type":"error"}
    ]}"#;

    #[test]
    fn a_session_has_its_videos_and_what_happened() {
        let root = Root::new();
        // The first pieces are gone: Steam's space was full.
        root.video("bg_620_20261227_071510", 3..8);
        root.timeline("timeline_620_20261227_071500", LINE);
        // Another evening, without a timeline.
        root.video("bg_620_20261228_200000", 1..3);
        let all = list(&root.0);
        assert_eq!(all.len(), 1, "one entry for a game");
        let r = &all[0];
        assert_eq!((r.game, r.key(), r.unread.len(), r.sessions.len()), (620, "recording:620".into(), 0, 2));
        let s = r.sessions.iter().find(|s| !s.timeline.events.is_empty()).unwrap();
        let v = &s.videos[0];
        // It began 10 s after the game. Pieces 3 to 7 of 3 s each are there.
        assert_eq!((v.zero, v.from, v.to), (10_000, 16_000, 31_000));
        assert_eq!((v.codec.as_str(), v.size, v.fps), ("avc1.640032", (1920, 1080), 60));
        assert_eq!((s.started, s.length), (1_798_355_700, 60_000));
        assert_eq!(s.timeline.modes, [(0, Mode::Menus), (9000, Mode::Playing)]);
        assert_eq!((s.timeline.states.as_slice(), s.timeline.phases.as_slice()), (&[(9000, "Chapter 2".to_string())][..], &[Phase { at: 10_000, length: 25_000, tags: vec![Tag { group: "Class".into(), name: "Medic".into(), icon: "steam_heart".into(), priority: 20 }], attributes: vec![Attribute { group: "Score".into(), value: "12".into(), priority: 5 }] }][..]));
        let kinds: Vec<_> = s.timeline.events.iter().map(|e| (e.at, e.kind.clone())).collect();
        assert_eq!(kinds, [(12_000, Kind::Achievement("ACH_ONE".into())), (20_000, Kind::Event), (30_000, Kind::Marker), (31_000, Kind::Screenshot("12345678901234567890".into()))]);
        assert_eq!((s.timeline.events[1].length, s.timeline.events[1].priority, s.timeline.events[1].text.as_str()), (4000, 50, "Taken"));
        // Times of the whole line, of the session and of the pieces.
        assert_eq!(r.length(), 66_000);
        assert_eq!(r.recorded(), 15_000 + 6000);
        let begin = r.begin(r.sessions.iter().position(|x| x == s).unwrap());
        assert_eq!(r.session_at(begin + 20_000).map(|x| (x.1, x.2)), Some((begin, 20_000)));
        assert!(r.video_at(begin + 20_000).is_some() && r.video_at(begin + 40_000).is_none());
        assert_eq!((v.second(16_000), v.time(6.0)), (6.0, 16_000));
        let (picture, sound) = v.pieces().unwrap();
        assert_eq!((picture.list.len(), sound.unwrap().list.len()), (5, 5));
        assert_eq!((picture.list[0].start, picture.list[0].end, picture.list[4].end), (6.0, 9.0, 21.0));
        let some: Vec<_> = picture.between(8.0, 12.5).iter().map(|p| p.start).collect();
        assert_eq!(some, [6.0, 9.0, 12.0]);
        assert!(picture.between(50.0, 60.0).is_empty() && picture.between(0.0, 5.0).is_empty());
    }

    #[test]
    fn what_steam_wrote_down_counts_before_the_names() {
        let root = Root::new();
        root.video("bg_620_20261227_071510", 1..3);
        root.timeline("timeline_620_20261227_071500", LINE);
        let rec = |id: &str| CGameRecordingTimelineMetadataRecording { recording_id: Some(id.into()), recording_zero_timeline_offset_ms: Some(10_345), ..Default::default() };
        let line = CGameRecordingTimelineMetadata { timeline_id: Some("timeline_620_20261227_071500".into()), recordings: vec![rec("bg_620_20261227_071510"), rec("../../away")], ..Default::default() };
        fs::write(root.0.join("gamerecording.pb"), CGameRecordingFile { timelines: vec![line], ..Default::default() }.encode_to_vec()).unwrap();
        assert_eq!(list(&root.0)[0].sessions[0].videos[0].from, 10_345);
        // The one that is empty here, or that holds something else.
        for bytes in [&b""[..], b"\xff\xff\xffnot this"] {
            fs::write(root.0.join("gamerecording.pb"), bytes).unwrap();
            assert_eq!(list(&root.0)[0].sessions[0].videos[0].from, 10_000);
        }
    }

    #[test]
    fn what_is_broken_is_named_and_left_alone() {
        let root = Root::new();
        let replace = |dir: &Path, what: &str, by: &str| {
            let text = fs::read_to_string(dir.join("session.mpd")).unwrap();
            fs::write(dir.join("session.mpd"), text.replace(what, by)).unwrap();
        };
        // No manifest, no pieces, names that lead away, pieces that are no video, half a piece.
        fs::create_dir_all(root.0.join("video/bg_10_20261227_071500")).unwrap();
        root.video("bg_20_20261227_071500", 1..1);
        for (game, away) in [(30, "../bg_620_1/init.m4s"), (31, "/etc/passwd"), (32, "..")] {
            replace(&root.video(&format!("bg_{game}_20261227_071500"), 1..3), "init-stream$RepresentationID$.m4s", away);
        }
        replace(&root.video("bg_33_20261227_071500", 1..3), "chunk-stream$RepresentationID$-$Number%05d$.m4s", "../x$Number$.m4s");
        let garbage = root.video("bg_40_20261227_071500", 1..3);
        for n in 1..3 {
            fs::write(garbage.join(format!("chunk-stream0-{n:05}.m4s")), [0xff; 300]).unwrap();
        }
        let half = root.video("bg_50_20261227_071500", 1..4);
        fs::write(half.join("chunk-stream0-00003.m4s"), &invented::piece(360, 180, 1)[..40]).unwrap();
        root.timeline("timeline_50_20261227_071500", "{\"entries\": [");
        let all = list(&root.0);
        let of = |game: u64| all.iter().find(|r| r.game == game).unwrap();
        for (game, why) in [(10, Fault::Description), (20, Fault::Missing), (30, Fault::Description), (31, Fault::Description), (32, Fault::Description), (33, Fault::Description), (40, Fault::Damaged)] {
            assert_eq!((of(game).sessions.len(), of(game).unread.iter().map(|u| u.1).collect::<Vec<_>>()), (0, vec![why]), "{game}");
            assert!(delete(of(game), &root.0).is_err());
            assert!(of(game).unread[0].0.is_dir(), "it stays");
        }
        // What is whole of it plays, also without its timeline.
        assert_eq!((of(50).sessions[0].videos[0].to, of(50).sessions[0].videos[0].pieces().unwrap().0.list.len()), (6000, 2));
        // A video of the same game that can't be read is told beside the others.
        root.video("bg_10_20261227_080000", 1..3);
        let all = list(&root.0);
        let ten = all.iter().find(|r| r.game == 10).unwrap();
        assert_eq!((ten.sessions.len(), ten.unread.len()), (1, 1));
        delete(ten, &root.0).unwrap();
        assert!(!root.0.join("video/bg_10_20261227_080000").exists() && root.0.join("video/bg_10_20261227_071500").exists());
        assert!(list(Path::new("/nowhere/at/all")).is_empty());
    }

    #[test]
    fn a_timeline_stays_with_a_video_that_can_t_be_read() {
        for torn in [true, false] {
            let root = Root::new();
            root.video("bg_1_20261227_071500", 1..4);
            root.timeline("timeline_1_20261227_071500", r#"{"daterecorded":"1798355700","endtime":"200000","entries":[]}"#);
            if torn {
                fs::create_dir_all(root.0.join("video/bg_1_20261227_071600")).unwrap();
            }
            let all = list(&root.0);
            assert_eq!((all[0].sessions[0].torn, all[0].unread.len()), (torn, usize::from(torn)));
            delete(&all[0], &root.0).unwrap();
            assert!(!root.0.join("video/bg_1_20261227_071500").exists());
            assert_eq!(root.0.join("timelines/timeline_1_20261227_071500.json").exists(), torn);
        }
    }

    #[test]
    fn times_that_can_t_be_are_cut() {
        let root = Root::new();
        // A piece near the end of its 64 bits, an event that is as far away, and one that lasts as long.
        let huge = u64::MAX - 5;
        let dir = root.video("bg_1_20261227_071500", 1..3);
        let tfdt = [&(1u32 << 24).to_be_bytes()[..], &huge.to_be_bytes()].concat();
        let piece = invented::piece(0, 180, 1);
        let at = piece.windows(4).position(|w| w == b"tfdt").unwrap();
        // The boxes around it grow by the four bytes that a long number needs more.
        let mut long = [&piece[..at + 4], &tfdt, &piece[at + 12..]].concat();
        for name in [b"moof", b"traf", b"tfdt"] {
            let at = long.windows(4).position(|w| w == name).unwrap() - 4;
            let size = u32::from_be_bytes(long[at..at + 4].try_into().unwrap()) + 4;
            long[at..at + 4].copy_from_slice(&size.to_be_bytes());
        }
        fs::write(dir.join("chunk-stream0-00002.m4s"), long).unwrap();
        root.timeline("timeline_1_20261227_071500", &format!(r#"{{"daterecorded":"1798355700","entries":[{{"time":"{huge}","type":"event"}},{{"time":"5000","duration":"{huge}","type":"phase"}},{{"time":"6000","duration":"{huge}","type":"event"}}]}}"#));
        let r = list(&root.0).remove(0);
        let s = &r.sessions[0];
        assert_eq!((s.videos[0].to, s.length, s.timeline.events.len(), s.timeline.phases[0].length), (LONGEST, LONGEST, 1, LONGEST));
        // The same in a clip.
        let mine = root.0.join("mine");
        let folder = save_clip(&r, 0, 3000, &mine, "", 1_798_360_000).unwrap();
        let mut pb = CGameRecordingClipFile::decode(&fs::read(folder.join("clip.pb")).unwrap()[..]).unwrap();
        (pb.first_timeline_start_offset_ms, pb.timelines[0].duration_ms) = (Some(huge), Some(huge));
        pb.timelines[0].recordings[0].recording_zero_timeline_offset_ms = Some(u64::MAX / 2);
        fs::write(folder.join("clip.pb"), pb.encode_to_vec()).unwrap();
        let clip = list(&mine).remove(0);
        assert!(clip.length() <= LONGEST && clip.sessions.iter().all(|s| s.skip <= LONGEST), "{clip:?}");
    }

    #[test]
    fn a_stretch_has_its_own_weight() {
        let root = Root::new();
        let dir = root.video("bg_1_20261227_071500", 1..11);
        // Pieces 8 to 10 are ten times as large as the others.
        for n in 8..11 {
            let file = dir.join(format!("chunk-stream0-{n:05}.m4s"));
            fs::write(&file, [fs::read(&file).unwrap(), vec![0; 9000]].concat()).unwrap();
        }
        let v = list(&root.0).remove(0).sessions.remove(0).videos.remove(0);
        let one = invented::piece(0, 180, 1).len() as u64;
        assert_eq!(v.weight(0.0, 9.0), Some((3 * one, 9.0)));
        assert_eq!(v.weight(22.0, 25.0), Some((2 * one + 18_000, 6.0)), "both pieces that it touches");
        // One that can't be read is passed over.
        fs::write(dir.join("chunk-stream0-00001.m4s"), "").unwrap();
        assert_eq!(v.weight(0.0, 9.0).unwrap().1, 6.0);
    }

    #[test]
    fn a_clip_keeps_its_part_and_can_be_cut_again() {
        let root = Root::new();
        root.video("bg_620_20261227_071510", 1..8);
        root.timeline("timeline_620_20261227_071500", LINE);
        let from = list(&root.0).remove(0);
        let mine = root.0.join("mine");
        // 20 s to 26 s of the game: 10 s to 16 s of the recording, so its pieces 4 to 6.
        let dir = save_clip(&from, 20_000, 26_000, &mine, "The flag", 1_798_360_000).unwrap();
        assert_eq!(dir.file_name().unwrap(), "clip_620_20261227_082640");
        let files = |dir: &Path| fs::read_dir(dir).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().starts_with("chunk-stream0")).count();
        assert_eq!(files(&dir.join("video/bg_620_20261227_071510")), 3);
        let clip = list(&mine).remove(0);
        let info = clip.clip.as_ref().unwrap();
        assert_eq!((clip.game, info.name.as_str(), info.played, clip.length(), clip.recorded()), (620, "The flag", 1_798_355_720, 6000, 6000));
        let s = &clip.sessions[0];
        assert_eq!((s.skip, s.length, s.started), (20_000, 6000, 1_798_355_700));
        // The pieces begin before the clip, on the same clock as before.
        assert_eq!((s.videos[0].from, s.videos[0].to, s.videos[0].second(20_000)), (19_000, 28_000, 10.0));
        assert_eq!(s.timeline, from.sessions[0].timeline);
        assert_eq!(clip.session_at(1000).map(|x| x.2), Some(21_000));
        // A clip of the clip, in the same second.
        let again = save_clip(&clip, 1000, 2000, &mine, "", 1_798_360_000).unwrap();
        assert_eq!(again.file_name().unwrap(), "clip_620_20261227_082640_2");
        let all = list(&mine);
        let short = all.iter().find(|r| r.clip.as_ref().unwrap().dir == again).unwrap();
        assert_eq!((short.sessions[0].skip, short.length(), short.sessions[0].videos[0].second(21_000)), (21_000, 1000, 11.0));
        assert!(save_clip(&from, 50_000, 55_000, &mine, "", 1_798_360_001).is_err(), "nothing was recorded there");
        assert_eq!(list(&mine).len(), 2, "nothing is left of what failed");
        assert_eq!(fs::read_dir(mine.join("clips")).unwrap().count(), 2);
        // Only what lies in the folder it was listed from is deleted.
        assert!(delete(short, &root.0).is_err());
        delete(short, &mine).unwrap();
        assert!(!again.exists() && dir.exists());
        fs::write(dir.join("clip.pb"), b"\xff\xff").unwrap();
        let broken = list(&mine).remove(0);
        assert_eq!((broken.game, broken.unread.len(), broken.sessions.len()), (620, 1, 0));
    }

    #[test]
    fn a_clip_can_go_over_two_evenings() {
        let root = Root::new();
        root.video("bg_7_20261227_200000", 1..3);
        root.video("bg_7_20261228_200000", 1..3);
        let from = list(&root.0).remove(0);
        assert_eq!((from.sessions.len(), from.length()), (2, 12_000));
        let mine = root.0.join("mine");
        save_clip(&from, 4000, 8000, &mine, "", 1_798_360_000).unwrap();
        let clip = list(&mine).remove(0);
        assert_eq!(clip.sessions.iter().map(|s| (s.skip, s.length)).collect::<Vec<_>>(), [(4000, 2000), (0, 2000)]);
        assert_eq!(clip.video_at(3000), Some((1, 0)));
    }

    #[test]
    fn the_folder_can_be_another() {
        let root = Root::new();
        let config = root.0.join("userdata/7/config");
        fs::create_dir_all(&config).unwrap();
        let usual = root.0.join("userdata/7/gamerecordings");
        assert_eq!(folder(&root.0, 7), usual);
        let other = root.0.join("films");
        let write = |path: &str| fs::write(config.join("localconfig.vdf"), format!("\"UserLocalConfigStore\"\n{{\n\t\"system\"\n\t{{\n\t\t\"BackgroundRecordPath\"\t\t{path:?}\n\t}}\n}}\n")).unwrap();
        write(other.to_str().unwrap());
        assert_eq!(folder(&root.0, 7), usual, "nothing is there");
        fs::create_dir_all(other.join("clips")).unwrap();
        assert_eq!(folder(&root.0, 7), other);
        write("films");
        assert_eq!(folder(&root.0, 7), usual, "not a place on the disk");
    }

    #[test]
    fn names_and_manifests_are_read() {
        assert_eq!(parts("bg_620_20261227_071500"), (620, Some(1_798_355_700)));
        assert_eq!(parts("clip_9223372036854775808_19700102_000001"), (1 << 63, Some(86_401)));
        assert_eq!((parts("fg_620"), parts("holiday"), parts("bg_620_20261399_071500").1), ((620, None), (0, None), None));
        assert_eq!((when(Some(100_000), 107_200), when(Some(100_000), 900_000), when(None, 5)), (107_200, 100_000, 5));
        assert_eq!((iso("PT1H2M3.5S"), iso("PT0.0S"), iso("P1D")), (Some(3723.5), Some(0.0), None));
        assert_eq!((rate("60/1"), rate("60000/1001"), rate("x"), rate("1/0")), (60, 60, 0, 0));
        assert_eq!(attr(r#" id="0" mimeType='video/mp4' "#, "mimeType"), Some("video/mp4"));
        assert_eq!((attr(r#"maxWidth="9""#, "Width"), attr("id=", "id")), (None, None));
        // Another way of writing the same: the names stand before the streams.
        let root = Root::new();
        let dir = root.video("bg_1_20261227_071500", 1..3);
        let text = r#"<MPD><Period><AdaptationSet mimeType="video/mp4"><SegmentTemplate timescale="60" presentationTimeOffset="60" initialization="init-stream0.m4s" media="chunk-stream0-$Number$.m4s"/><Representation id="0" codecs="hvc1.1.6" width="2560" height="1440"/></AdaptationSet></Period></MPD>"#;
        fs::write(dir.join("session.mpd"), text).unwrap();
        let v = video("x", &dir, 5000).unwrap();
        assert_eq!((v.codec.as_str(), v.size, v.zero, v.from, v.to, v.sound), ("hvc1.1.6", (2560, 1440), 4000, 4000, 10_000, None));
    }
}
