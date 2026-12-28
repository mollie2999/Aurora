//! Recordings and clips in the window of the screenshots: their tiles, the
//! player with its time line, cutting, and what a clip can become.
//!
//! The files are Steam's, or Aurora's own for the clips that are made here (see
//! [`client::recordings`]). Steam can write into a time line and Aurora doesn't,
//! so marks are shown and not set.
//! The sizes are those of the files of Steam's client; no picture of it was
//! there to compare with.

use super::*;
use client::recordings::{Request as Ask, Response as Told};
use local::recordings::{Event as Happened, Fault, Phase, Recording, Session as Evening, Video};
use std::cell::Cell;
use std::sync::mpsc;
use std::time::Duration;
use timeline::{HEIGHT, Line, MARGIN};
use video::still::Still;
use video::{Player, Source, Status};

#[path = "recordings_export.rs"]
pub mod export;
#[path = "recordings_timeline.rs"]
mod timeline;

const GOLD: Color32 = hex(0xffd55f);
const GOLD_DIM: Color32 = hex(0xd2b76a);
const GREY: Color32 = hex(0x67707b);
/// The colors of a length in the list by session.
const BLUE_LENGTH: Color32 = s::BLUE;
const GOLD_LENGTH: Color32 = hex(0xe4be52);
/// How long a new cut is, and what lies around a mark that is cut out.
const CUT: u64 = 12_000;
const BEFORE_MARK: u64 = 5000;
const AFTER_MARK: u64 = 3000;
/// The least that is left between the two ends of a cut.
const LEAST_CUT: u64 = 500;
/// The controls and the line with the time under the time line.
const CONTROLS: f32 = 38.0;
const CLOCK: f32 = 18.0;
/// How far an arrow key moves the hand of the time line.
const KEY_STEP: i64 = 5000;
/// The time line with its scroll bar and what is under that.
const LINE: f32 = HEIGHT + 6.0 + 7.0 + 4.0;

/// The kinds of media in the list of the bar.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum Media {
    #[default]
    All,
    Clip,
    Screenshot,
    Recording,
}

impl Media {
    pub const ALL: [Media; 4] = [Media::All, Media::Clip, Media::Screenshot, Media::Recording];

    pub fn name(self) -> &'static str {
        match self {
            Media::All => t!("All Media"),
            Media::Clip => t!("Clips"),
            Media::Screenshot => t!("Screenshots|steam"),
            Media::Recording => t!("Background Recordings"),
        }
    }

    /// Whether the profile can have more of it. Recordings are only on this computer.
    pub(super) fn is_on_profile(self) -> bool {
        matches!(self, Media::All | Media::Screenshot)
    }

    pub(super) fn has(self, item: &Item) -> bool {
        match (self, &item.tape) {
            (Media::All, _) | (Media::Screenshot, None) => true,
            (Media::Clip, Some(t)) => t.r.clip.is_some(),
            (Media::Recording, Some(t)) => t.r.clip.is_none(),
            _ => false,
        }
    }
}

/// What was recorded of a game, or a clip.
#[derive(Clone)]
pub struct Tape {
    pub r: Rc<Recording>,
    /// It lies in Aurora's folder.
    pub own: bool,
    /// In the list by session: the one that this entry stands for.
    pub session: Option<usize>,
}

impl Tape {
    pub fn new(r: Recording, own: bool) -> Self {
        Self { r: Rc::new(r), own, session: None }
    }

    pub fn key(&self) -> String {
        let key = self.r.key();
        self.session.map_or(key.clone(), |n| format!("{key}#{n}"))
    }

    /// Its game when that is one of Steam's.
    fn app(&self) -> Option<AppId> {
        Shot { game: self.r.game, ..Default::default() }.app()
    }

    pub fn created(&self) -> u64 {
        self.session.map_or(self.r.created, |n| self.r.sessions[n].started + self.r.sessions[n].length / 1000)
    }

    /// What leads to it as the second part of the argument of the page: "620/recording".
    pub fn place(&self) -> String {
        self.r.clip.as_ref().map_or_else(|| "recording".into(), |c| c.id.clone())
    }

    /// An entry for each session, for the list by session.
    pub fn by_session(&self) -> Vec<Tape> {
        if self.r.clip.is_some() || self.r.sessions.is_empty() {
            return vec![self.clone()];
        }
        (0..self.r.sessions.len()).map(|n| Tape { session: Some(n), ..self.clone() }).collect()
    }

    /// Where it begins to play: a game with the last time it was played, as in Steam.
    fn begin(&self) -> u64 {
        let last = self.r.sessions.len().saturating_sub(1);
        let n = if self.r.clip.is_some() { 0 } else { self.session.unwrap_or(last) };
        first_of(&self.r, n)
    }

    /// The time whose picture stands for it, and how long a look at it goes on.
    fn highlight(&self) -> (u64, u64) {
        let begin = self.begin();
        if self.r.clip.is_some() {
            return (begin, self.r.length());
        }
        let mark = timeline::neighbor(&self.r, begin, true).filter(|m| self.r.video_at(m.0).is_some());
        mark.map_or((begin, 8000), |m| (m.0.saturating_sub(BEFORE_MARK).max(begin), BEFORE_MARK + AFTER_MARK))
    }

    fn length(&self) -> u64 {
        match self.session {
            Some(n) => self.r.sessions[n].videos.iter().map(|v| v.to - v.from).sum(),
            None if self.r.clip.is_some() => self.r.length(),
            None => self.r.recorded(),
        }
    }
}

/// The time on the whole line at which the first video of a session is there.
fn first_of(r: &Recording, session: usize) -> u64 {
    let Some(s) = r.sessions.get(session) else { return 0 };
    r.begin(session) + s.videos.first().map_or(0, |v| v.from.saturating_sub(s.skip))
}

/// Whether the player can show it. H.265 and AV1 are only copied or encoded anew.
fn playable(v: &Video) -> bool {
    (v.codec.starts_with("avc1") || v.codec.starts_with("avc3")) && v.size.0.max(v.size.1) <= 4096
}

/// The name of a codec for people.
pub fn codec_name(codec: &str) -> &str {
    match codec.split('.').next().unwrap_or_default() {
        "avc1" | "avc3" => "H.264",
        "hvc1" | "hev1" => "H.265 (HEVC)",
        "av01" => "AV1",
        _ => codec,
    }
}

/// How loud recordings are, and whether they are muted. The trailers of the store,
/// which begin without sound, have their own values.
fn sound(egui: &Context) -> (f32, bool) {
    egui.data_mut(|d| d.get_persisted(sound_id())).unwrap_or((1.0, false))
}

fn sound_id() -> Id {
    Id::unique("recording-player-sound")
}

/// Why a folder can't be read.
fn fault_words(fault: Fault) -> &'static str {
    match fault {
        Fault::Description => t!("The file that describes it is missing or damaged."),
        Fault::Missing => t!("Its video files are missing."),
        Fault::Damaged => t!("Its video files are damaged."),
    }
}

/// A recording that is open.
pub struct Film {
    key: String,
    tape: Tape,
    /// The entry of the list that it was made from.
    source: Rc<Recording>,
    /// The achievements in it have their names, or there are none.
    named: bool,
    asked: Option<AppId>,
    /// The time that is shown, on the whole line.
    at: u64,
    /// The session, the video in it and what plays that.
    player: Option<(usize, usize, Player)>,
    playing: bool,
    /// Play stops here, after "Play from Clip Start".
    stop: Option<u64>,
    cut: Option<(u64, u64)>,
    line: Line,
    /// The player looks at the line, so it doesn't move by itself.
    looked: f64,
    tip: Option<Tip>,
    /// A mark that was gone to, and since when.
    told: Option<(Happened, f64)>,
    /// It covers the screen. When the pointer moved last there.
    full: bool,
    moved: f64,
    /// While the hand is dragged: when it was last played from there.
    dragged: Option<f64>,
    /// The pointer is on the sign that tells about the round that is shown.
    asked_round: bool,
    /// The time of a round whose bracket on the line is under the pointer.
    round: Option<u64>,
}

/// The box over the time line.
struct Tip {
    at: u64,
    x: f32,
    /// The mark that it is about.
    mark: Option<Happened>,
    rect: Rect,
}

/// A clip that is looked at in the grid while the pointer rests on it.
pub struct Peek {
    key: String,
    since: f64,
    player: Option<(Player, f64, f64)>,
}

/// What a cut or a clip can become, beside the button that asked.
pub struct ClipSheet {
    pub tape: Tape,
    pub cut: Option<(u64, u64)>,
    pub at: Rect,
}

/// What this file remembers in the state of the window.
#[derive(Default)]
pub struct State {
    pub film: Option<Film>,
    pub peek: Option<Peek>,
    pub sheet: Option<ClipSheet>,
    pub export: Option<export::Window>,
    /// The question before a cut takes the place of its clip.
    replace: Option<(Tape, (u64, u64))>,
    /// The clip of Aurora that goes when the new one is there.
    replaced: Option<Tape>,
    /// Whether the window was told to cover the screen.
    full: bool,
    /// The folder of a new clip, which opens as soon as it is read.
    pub awaited: Option<PathBuf>,
    saving: bool,
    /// Something that went wrong, until it is closed.
    pub trouble: Option<String>,
    /// Something that is said in the middle of the window for a second.
    word: Option<&'static str>,
    /// When the window was drawn last.
    pub seen: Option<std::time::Instant>,
}

impl State {
    /// A window that was closed keeps no decoder running.
    pub fn rest(&mut self) {
        if (self.film.is_some() || self.peek.is_some()) && self.seen.is_none_or(|t| t.elapsed() > Duration::from_secs(2)) {
            (self.film, self.peek) = (None, None);
        }
    }

    /// What goes on when something else is shown: a file that is made, a clip that
    /// is kept, and what went wrong with them.
    pub fn kept(&mut self) -> Self {
        let old = std::mem::take(self);
        State { export: old.export, saving: old.saving, replaced: old.replaced, awaited: old.awaited, trouble: old.trouble, full: old.full, ..Default::default() }
    }

    /// The window covers the screen as long as a recording asks for it. Whatever
    /// takes the place of that recording, the window goes back here.
    pub(super) fn cover(&mut self, egui: &Context) {
        let full = self.film.as_ref().is_some_and(|f| f.full);
        if std::mem::replace(&mut self.full, full) != full {
            egui.send_viewport_cmd(egui::ViewportCommand::Fullscreen(full));
        }
    }
}

impl Film {
    fn new(tape: &Tape) -> Self {
        let mut film = Film {
            key: tape.key(),
            tape: tape.clone(),
            source: tape.r.clone(),
            named: false,
            asked: None,
            at: tape.begin(),
            player: None,
            playing: true,
            stop: None,
            cut: None,
            line: Line::default(),
            looked: f64::NEG_INFINITY,
            tip: None,
            told: None,
            full: false,
            moved: 0.0,
            dragged: None,
            asked_round: false,
            round: None,
        };
        // Where nothing was recorded there is nothing to wait for.
        film.playing = film.tape.r.video_at(film.at).is_some();
        film
    }

    /// Takes over what was read of the same recording later. Steam may have
    /// dropped the beginning of it, and with that a video or a whole session.
    fn renew(&mut self, tape: &Tape) {
        let id = |r: &Recording, n: usize, v: usize| r.sessions.get(n).and_then(|s| Some(s.videos.get(v)?.id.clone()));
        if self.player.as_ref().is_some_and(|(n, v, _)| id(&self.tape.r, *n, *v) != id(&tape.r, *n, *v)) {
            self.player = None;
        }
        (self.tape, self.source, self.named, self.tip) = (tape.clone(), tape.r.clone(), false, None);
        let end = tape.r.length();
        self.at = self.at.min(end.saturating_sub(1));
        self.cut = self.cut.filter(|c| c.1 <= end);
    }

    /// An arrow key would throw a cut away, or lead out of the whole screen.
    pub fn is_busy(&self) -> bool {
        self.full || self.cut.is_some()
    }

    /// There is a player for the time that is shown, or one can be had.
    fn can_play(&self) -> bool {
        video::supported() && self.video().is_some_and(playable) && self.player.as_ref().is_none_or(|p| p.2.status() != Status::Failed)
    }

    /// The round at a time of the whole line, with its evening.
    fn round_at(&self, at: u64) -> Option<(&Evening, &Phase)> {
        let (n, _, time) = self.r().session_at(at)?;
        let evening = &self.r().sessions[n];
        Some((evening, evening.timeline.phases.iter().rev().find(|p| p.has(time))?))
    }

    fn r(&self) -> &Recording {
        &self.tape.r
    }

    fn video(&self) -> Option<&Video> {
        self.r().video_at(self.at).map(|(n, v)| &self.r().sessions[n].videos[v])
    }

    /// Goes to a time. The same video goes on in its player.
    fn go(&mut self, rt: &tokio::runtime::Handle, egui: &Context, at: u64) {
        let r = self.tape.r.clone();
        self.at = at.min(r.length().saturating_sub(1));
        let Some((n, v)) = r.video_at(self.at).filter(|(n, v)| playable(&r.sessions[*n].videos[*v])) else {
            self.player = None;
            return;
        };
        let video = &r.sessions[n].videos[v];
        let second = video.second(self.at - r.begin(n) + r.sessions[n].skip);
        match &mut self.player {
            Some((session, place, p)) if (*session, *place) == (n, v) => p.seek(second),
            _ => {
                let (volume, muted) = sound(egui);
                let mut p = Player::new(rt, egui, Source::Recording(Box::new(video.clone())), video::Options { volume, muted, autoplay: self.playing, ..Default::default() });
                p.seek(second);
                self.player = Some((n, v, p));
            }
        }
        if let Some((_, _, p)) = &mut self.player {
            if self.playing { p.play() } else { p.pause() }
        }
    }

    /// The first moment of the next video, or of the last one before this time.
    fn other(&self, later: bool) -> Option<u64> {
        let r = self.r();
        let here = r.session_at(self.at)?;
        let all = r.sessions.iter().enumerate().flat_map(|(n, s)| s.videos.iter().map(move |v| (n, v.from.max(s.skip), v.to.min(s.skip + s.length))));
        if later {
            all.filter(|(n, from, _)| (*n, *from) > (here.0, here.2)).min().map(|(n, from, _)| r.begin(n) + from - r.sessions[n].skip)
        } else {
            all.filter(|(n, _, to)| (*n, *to) < (here.0, here.2)).max().map(|(n, from, to)| r.begin(n) + to.saturating_sub(500).max(from) - r.sessions[n].skip)
        }
    }

    /// Plays on, and goes over to the next video at the end of one.
    fn step(&mut self, rt: &tokio::runtime::Handle, egui: &Context) {
        if self.player.is_none() && self.video().is_some_and(playable) {
            self.go(rt, egui, self.at);
        }
        let r = self.tape.r.clone();
        let Some((n, v, p)) = &mut self.player else { return };
        p.poll(egui);
        let (s, begin) = (&r.sessions[*n], r.begin(*n));
        let time = s.videos[*v].time(p.position());
        if self.dragged.is_none() {
            self.at = begin + time.clamp(s.skip, s.skip + s.length).saturating_sub(s.skip);
            self.at = self.at.min(r.length().saturating_sub(1));
        }
        if !self.playing || self.dragged.is_some() {
            return;
        }
        if self.stop.is_some_and(|stop| self.at >= stop) {
            self.stop = None;
            self.pause();
        } else if p.status() == Status::Ended || time >= s.skip + s.length {
            match self.other(true) {
                Some(next) => self.go(rt, egui, next),
                None => self.pause(),
            }
        }
    }

    fn pause(&mut self) {
        self.playing = false;
        if let Some((_, _, p)) = &mut self.player {
            p.pause();
        }
    }

    fn toggle(&mut self, rt: &tokio::runtime::Handle, egui: &Context) {
        if self.playing {
            return self.pause();
        }
        self.playing = true;
        let ended = self.player.as_ref().is_some_and(|p| p.2.status() == Status::Ended) || self.at + 50 >= self.r().length();
        match &mut self.player {
            _ if ended => self.go(rt, egui, self.tape.begin()),
            Some((_, _, p)) => p.play(),
            None => self.go(rt, egui, self.at),
        }
    }

    /// Moves by some milliseconds. From a place without a video it goes to the next one.
    fn skip(&mut self, rt: &tokio::runtime::Handle, egui: &Context, by: i64) {
        let to = if self.video().is_none() { self.other(by > 0) } else { None };
        let last = self.r().length().saturating_sub(1000);
        self.go(rt, egui, to.unwrap_or_else(|| self.at.saturating_add_signed(by).min(last)));
        self.center();
    }

    fn center(&mut self) {
        let (r, at) = (self.tape.r.clone(), self.at);
        self.line.center(&r, at);
    }

    /// Sets one end of the cut or both. An end that is missing comes 12 s from the other one.
    fn set_cut(&mut self, from: Option<u64>, to: Option<u64>) {
        let r = self.tape.r.clone();
        let (mut a, mut b) = (from.or(self.cut.map(|c| c.0)), to.or(self.cut.map(|c| c.1)));
        if a.zip(b).is_some_and(|(a, b)| b < a + LEAST_CUT) {
            if from.is_some() { b = None } else { a = None }
        }
        let a = a.unwrap_or_else(|| b.unwrap_or(0).saturating_sub(CUT));
        let b = b.unwrap_or(a + CUT).min(r.length());
        let first = self.cut.is_none();
        self.cut = Some((a.min(b.saturating_sub(LEAST_CUT)), b));
        if first {
            self.line.look_at(&r, a, b);
        }
    }

    /// Cuts out what a mark stands for.
    fn cut_mark(&mut self, at: u64, e: &Happened) {
        let r = self.tape.r.clone();
        let Some((n, begin, _)) = r.session_at(at) else { return };
        let (from, to) = if e.length > 0 { (at, at + e.length) } else { (at.saturating_sub(BEFORE_MARK), at + AFTER_MARK) };
        self.set_cut(Some(from.max(begin)), Some(to.min(begin + r.sessions[n].length)));
    }

    fn uncut(&mut self) {
        let r = self.tape.r.clone();
        (self.cut, self.stop) = (None, None);
        self.line.look_back(&r);
    }
}

/// Gives the achievements their names and pictures. The recording only has the
/// names that the game's program uses, so they are found by the time when they
/// were unlocked.
fn name_achievements(ctx: &Ctx, film: &mut Film) {
    use local::recordings::Kind;
    if film.named {
        return;
    }
    let is = |e: &Happened| matches!(e.kind, Kind::Achievement(_));
    let app = film.tape.app().filter(|_| film.r().sessions.iter().any(|s| s.timeline.events.iter().any(is)));
    let Some(app) = app else {
        film.named = true;
        return;
    };
    match ctx.state.achievement_list.get(&app) {
        None => {
            // Asked for once: the answer comes into the state.
            if film.asked.replace(app) != Some(app) {
                ctx.send(Command::LoadAchievements { app_id: app, language: i18n::language().steam_name().into() });
            }
        }
        Some(Err(_)) => film.named = true,
        Some(Ok(list)) => {
            let mut r = (*film.tape.r).clone();
            for s in &mut r.sessions {
                for e in s.timeline.events.iter_mut().filter(|e| is(e)) {
                    let at = s.started + e.at / 1000;
                    let near = list.iter().filter(|a| a.unlock_time > 0).min_by_key(|a| a.unlock_time.abs_diff(at));
                    if let Some(a) = near.filter(|a| a.unlock_time.abs_diff(at) <= 60) {
                        (e.title, e.text, e.icon) = (a.name.clone(), a.description.clone(), a.icon.clone());
                    }
                }
            }
            film.tape.r = Rc::new(r);
            film.named = true;
        }
    }
}

/// The size of a picture inside `rect`.
fn inside(rect: Rect, size: egui::Vec2) -> Rect {
    let k = (rect.width() / size.x).min(rect.height() / size.y);
    Rect::from_center_size(rect.center(), size * k)
}

const WHOLE: Rect = Rect { min: Pos2::ZERO, max: pos2(1.0, 1.0) };

fn paint_texture(ui: &Ui, rect: Rect, id: egui::TextureId, size: egui::Vec2) {
    ui.painter().image(id, inside(rect, size), WHOLE, Color32::WHITE);
}

/// "2 min 30 s", as Steam has it on a tile.
fn length_words(ms: u64) -> String {
    let (min, sec) = (ms / 60_000, ms / 1000 % 60);
    let sec = t!("{n}sec", n = sec);
    if min > 0 { format!("{}{sec}", t!("{n}min ", n = min)) } else { sec }
}

/// The number under which Steam keeps recordings and pictures of a game that was
/// added to it.
pub fn long_id(app: AppId) -> u64 {
    u64::from(app) << 32 | 0x0200_0000
}

/// A name that can be a file.
pub fn file_name(name: &str) -> String {
    // The same signs as in Steam.
    let safe: String = name.chars().filter(|c| *c != '?').map(|c| if c.is_control() || r#"<>"/.,\:|*"#.contains(c) { '-' } else { c }).collect();
    let safe = safe.trim();
    // Most disks take 255 bytes. " (999).mp4" still has to fit.
    let end = safe.char_indices().nth(120).map_or(safe.len(), |c| c.0).min(safe.floor_char_boundary(240));
    if safe.is_empty() { t!("clip").to_owned() } else { safe[..end].trim_end().to_owned() }
}

// ---------- the grid ----------

impl Screenshots {
    /// What can be played of a game, for its page. None until it is read.
    /// shortcut: they are read when the page opens. Read them again when the game
    /// ends, should a new recording be missed there.
    pub fn tapes_of(&mut self, ctx: &Ctx, game: u64) -> Option<Vec<Tape>> {
        if self.tapes_for.replace(game) != Some(game) {
            self.read_tapes(ctx);
        }
        Some(self.tapes.as_ref()?.iter().filter(|t| t.r.game == game && !t.r.sessions.is_empty()).cloned().collect())
    }

    /// The screenshots of a game that isn't from Steam, for its page.
    pub fn shots_of(&self, game: u64) -> Option<Vec<client::ingame::LocalScreenshot>> {
        let of = |s: &Shot| client::ingame::LocalScreenshot { path: s.path.clone(), thumb: s.thumbnail.clone(), name: s.name.clone(), modified: s.created };
        Some(self.shots.as_ref()?.iter().filter(|s| s.game == game).map(of).collect())
    }

    /// The tile of a recording on the page of its game.
    pub fn paint_tape(&mut self, ui: &Ui, rect: Rect, tape: &Tape) {
        self.stills.get_or_insert_with(|| video::still::Stills::new(ui.ctx()));
        self.tape_tile(ui, rect, tape, false);
    }

    /// A picture of a recording at a time of its whole line.
    fn still(&self, r: &Recording, at: u64) -> Option<Still> {
        let (n, begin, _) = r.session_at(at)?;
        let s = &r.sessions[n];
        let v = r.video_at(at).map(|(n, v)| &r.sessions[n].videos[v]).or(s.videos.first())?;
        Some(self.stills.as_ref()?.get(v, at.saturating_sub(begin) + s.skip))
    }

    fn paint_still(&self, ui: &Ui, rect: Rect, r: &Recording, at: u64) -> bool {
        match self.still(r, at) {
            Some(Still::There(t)) => {
                paint_texture(ui, rect, t.id(), t.size_vec2());
                true
            }
            _ => false,
        }
    }

    /// The picture that stands for a clip.
    pub(super) fn paint_poster(&self, ui: &Ui, rect: Rect, tape: &Tape) {
        ui.painter().rect_filled(rect, SQUARE, Color32::BLACK);
        let own = tape.r.clip.as_ref().and_then(|c| c.thumbnail.as_ref());
        if own.is_none_or(|file| !w::paint_contain(ui, rect, &crate::local_art::picture(file), egui::Align2::CENTER_CENTER)) {
            self.paint_still(ui, rect, &tape.r, tape.highlight().0);
        }
    }

    /// The inside of a tile that is a recording.
    pub(super) fn tape_tile(&self, ui: &Ui, picture: Rect, tape: &Tape, lifted: bool) {
        let p = ui.painter();
        let peek = self.view.tapes.peek.as_ref().filter(|k| lifted && k.key == tape.key()).and_then(|k| k.player.as_ref()?.0.texture());
        let broken = tape.r.sessions.is_empty();
        if broken {
            p.rect_filled(picture, SQUARE, s::MENU);
            let mark = Rect::from_center_size(picture.center() - vec2(0.0, 14.0), egui::Vec2::splat((picture.height() / 3.0).min(60.0)));
            glyphs::paint(ui, mark, glyphs::NO_PICTURE, Color32::WHITE);
            let text = s::cut(p, t!("This recording can't be read"), w::font(14.0), Color32::WHITE, picture.width() - 24.0);
            s::galley(p, pos2(picture.center().x, mark.bottom() + 18.0), Align::Center, text, Color32::WHITE);
        } else if tape.r.clip.is_some() {
            self.paint_poster(ui, picture, tape);
        } else if picture.width() < 200.0 {
            // A small one, on the page of a game, has no room for the plate.
            small_tile(ui, picture, tape.app());
        } else if lifted {
            p.rect_filled(picture, SQUARE, Color32::BLACK);
            self.paint_still(ui, picture, &tape.r, tape.highlight().0);
        } else {
            // The picture of the game over three quarters of the tile, with a plate under it.
            p.rect_filled(picture, SQUARE, s::MENU);
            let wide = picture.width() * 0.75;
            let art = Rect::from_min_size(pos2(picture.center().x - wide / 2.0, picture.top() + picture.width() * 0.04), vec2(wide, picture.width() * 0.35));
            p.rect_filled(art, SQUARE, Color32::BLACK);
            match tape.app() {
                Some(id) => _ = w::paint_cover(ui, art, &model::art::header(id), SQUARE),
                // A game that isn't from Steam has no picture there.
                None => _ = self.paint_still(ui, art, &tape.r, tape.highlight().0),
            }
            let plate = Rect::from_min_size(art.left_bottom(), vec2(wide, 30.0));
            p.rect_filled(plate, ROUND, s::CARD);
            let text = s::cut(p, t!("Background Recording"), w::font(14.0), Color32::WHITE, wide - 8.0);
            s::galley(p, plate.center(), Align::Center, text, Color32::WHITE);
        }
        if let Some((id, size)) = peek {
            p.rect_filled(picture, SQUARE, Color32::BLACK);
            paint_texture(ui, picture, id, size);
        }
        if tape.r.clip.is_some() && lifted {
            w::gradient(p, picture.with_min_y(picture.top() + picture.height() * 0.75), Color32::from_rgba_unmultiplied(0x32, 0x37, 0x3e, 0), Color32::from_rgba_unmultiplied(0x23, 0x22, 0x22, 0xd6), false);
        }
        if broken {
            return;
        }
        let (glyph, color, text) = if tape.r.clip.is_some() { (glyphs::SCISSORS, GOLD, timeline::time(tape.length() + 500)) } else { (glyphs::REC, s::BLUE, length_words(tape.length())) };
        let small = tape.r.clip.is_none() && picture.width() < 200.0;
        if small {
            p.rect_filled(picture.with_min_y(picture.bottom() - 26.0), SQUARE, Color32::from_rgba_unmultiplied(0, 0x56, 0xd6, 0x30));
        }
        let at = pos2(picture.left() + if small { 8.0 } else { 4.0 }, picture.bottom() - 13.0);
        let icon = Rect::from_center_size(at + vec2(10.0, 0.0), egui::Vec2::splat(20.0));
        for (offset, color) in [(vec2(1.0, 1.0), s::DIALOG), (egui::Vec2::ZERO, color)] {
            glyphs::paint(ui, icon.translate(offset), glyph, color);
            s::line(p, at + vec2(26.0, 0.0) + offset, Align::Min, &text, w::font(13.0), color);
        }
        if let Some(device) = tape.r.clip.as_ref().and_then(|c| c.device.as_ref()).filter(|_| tape.created() + 3600 > now()) {
            s::line(p, at + vec2(0.0, -22.0), Align::Min, &format!("{} {device}", t!("New from")), w::font(13.0), s::TEXT);
        }
    }

    /// Plays the recording under the pointer without its sound, once the pointer rests there.
    pub(super) fn look(&mut self, ui: &Ui, lifted: Option<&Item>) {
        let Some(tape) = lifted.and_then(|i| i.tape.as_ref()).filter(|t| !t.r.sessions.is_empty()) else {
            self.view.tapes.peek = None;
            return;
        };
        let now = ui.input(|i| i.time);
        let key = tape.key();
        let peek = match &mut self.view.tapes.peek {
            Some(peek) if peek.key == key => peek,
            other => other.insert(Peek { key, since: now, player: None }),
        };
        let wait = peek.since + 0.35 - now;
        if wait > 0.0 {
            return ui.ctx().request_repaint_after(Duration::from_secs_f64(wait));
        }
        if peek.player.is_none()
            && let Some(rt) = &self.rt
        {
            let (at, long) = tape.highlight();
            let Some((n, v)) = tape.r.video_at(at).filter(|(n, v)| playable(&tape.r.sessions[*n].videos[*v])) else { return };
            let (session, video) = (&tape.r.sessions[n], &tape.r.sessions[n].videos[v]);
            let from = video.second(at - tape.r.begin(n) + session.skip);
            let to = video.second(video.to.min(session.skip + session.length)).min(from + long as f64 / 1000.0);
            let mut p = Player::new(rt, ui.ctx(), Source::Recording(Box::new(video.clone())), video::Options { muted: true, ..Default::default() });
            p.seek(from);
            peek.player = Some((p, from, to));
        }
        if let Some((p, from, to)) = &mut peek.player {
            p.poll(ui.ctx());
            if p.position() >= *to || p.status() == Status::Ended {
                p.seek(*from);
                p.play();
            }
        }
    }

    /// The lines of the card of a recording, under the name of its game.
    pub(super) fn tape_words(tape: &Tape) -> Vec<(String, bool)> {
        let kind = if tape.r.clip.is_some() { t!("Clip|media") } else { t!("Background Recording") };
        let since = tape.r.clip.as_ref().map_or(tape.created(), |c| c.played);
        let mut out = vec![(kind.to_owned(), true), (ago(since), false)];
        if tape.r.bytes > 0 {
            out.push((ui::bytes_short(tape.r.bytes, 2), false));
        }
        if let Some(device) = tape.r.clip.as_ref().and_then(|c| c.device.as_ref()) {
            out.push((format!("{} {device}", t!("From|device")), false));
        }
        if let Some((dir, fault)) = tape.r.unread.first() {
            out.push((format!("{} {}", t!("Can't be read:"), dir.file_name().unwrap_or_default().to_string_lossy()), true));
            out.push((fault_words(*fault).to_owned(), true));
        }
        out
    }

    /// The length under a small picture in the list by session.
    pub(super) fn tape_length(ui: &Ui, at: Pos2, tape: &Tape) {
        let color = if tape.r.clip.is_some() { GOLD_LENGTH } else { BLUE_LENGTH };
        let long = tape.length();
        // An hour is the whole width.
        let wide = (long as f32 / 3_600_000.0).min(1.0) * 144.0;
        ui.painter().rect_filled(Rect::from_min_size(at, vec2(wide, 3.0)), SQUARE, color);
        s::line(ui.painter(), at + vec2(0.0, 13.0), Align::Min, &timeline::time(long), w::font_bold(14.0), color);
    }

    /// What is asked for from outside this list: the filters give way.
    fn open_tape(&mut self, key: String) {
        self.view.media = Media::All;
        self.view.session = None;
        self.view.opened = Some(key);
        self.view.stale();
    }
}

// ---------- the player ----------

impl Screenshots {
    /// Everything under the name of the game for a recording that is open.
    pub(super) fn film(&mut self, ui: &mut Ui, ctx: &mut Ctx, tape: &Tape, all: Rect, quiet: bool) {
        let Some(rt) = self.rt.clone() else { return };
        let egui = ui.ctx().clone();
        let key = tape.key();
        let mut film = match self.view.tapes.film.take().filter(|f| f.key == key) {
            Some(mut film) => {
                // It was read again: there may be more of it now.
                if !Rc::ptr_eq(&film.source, &tape.r) {
                    film.renew(tape);
                }
                film
            }
            None => Film::new(tape),
        };
        name_achievements(ctx, &mut film);
        film.step(&rt, &egui);
        let now = ui.input(|i| i.time);
        if film.full {
            let screen = egui.content_rect();
            egui::Area::new(Id::unique("recording-full")).order(egui::Order::Middle).fixed_pos(screen.min).constrain(false).show(&egui, |ui| {
                ui.set_clip_rect(screen);
                ui.painter().rect_filled(screen, SQUARE, Color32::BLACK);
                if ui.input(|i| i.pointer.velocity() != egui::Vec2::ZERO || i.pointer.any_down()) {
                    film.moved = now;
                }
                self.screen(ui, ctx, &mut film, screen, &rt);
                let high = LINE + CONTROLS + CLOCK + 12.0;
                let foot = screen.with_min_y(screen.bottom() - high);
                let over = ui.input(|i| i.pointer.latest_pos()).is_some_and(|p| foot.contains(p));
                let rest = if over || !film.playing || film.cut.is_some() { f64::INFINITY } else { film.moved + 5.0 - now };
                let k = egui.animate_bool_with_time(ui.scope_id().with("foot"), rest > 0.0, 0.2);
                if rest.is_finite() && rest > 0.0 {
                    egui.request_repaint_after(Duration::from_secs_f64(rest));
                }
                if k > 0.0 {
                    ui.scope(|ui| {
                        ui.set_opacity(k);
                        ui.painter().rect_filled(foot, SQUARE, Color32::from_rgba_unmultiplied(0x1e, 0x1e, 0x1e, 0xcc));
                        self.desk(ui, ctx, &mut film, foot.shrink2(vec2(SIDE, 0.0)), &rt);
                    });
                }
            });
        } else {
            // Steam leaves a little more room under a clip.
            let bottom = all.bottom() - if tape.r.clip.is_some() { 34.0 } else { 26.0 };
            let desk = Rect::from_min_max(pos2(all.left() + SIDE, bottom - LINE - CONTROLS - CLOCK), pos2(all.right() - SIDE, bottom));
            let screen = Rect::from_min_max(pos2(all.left(), all.top() + 52.0), pos2(all.right(), desk.top()));
            ui.painter().rect_filled(screen, SQUARE, Color32::from_black_alpha(0x88));
            self.screen(ui, ctx, &mut film, screen, &rt);
            self.desk(ui, ctx, &mut film, desk, &rt);
        }
        if quiet && self.view.tapes.sheet.is_none() && self.view.tapes.export.is_none() && !egui.egui_wants_keyboard_input() {
            // A button that has the keyboard takes the bar for itself.
            if film.can_play() && egui.memory(|m| m.focused().is_none()) && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Space)) {
                film.toggle(&rt, &egui);
            }
            // Escape undoes one thing after the other before it leads back.
            if (film.cut.is_some() || film.full) && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) {
                if film.cut.is_some() { film.uncut() } else { film.full = false }
            }
        }
        self.view.tapes.film = Some(film);
    }

    /// The picture, and what stands over it.
    fn screen(&mut self, ui: &mut Ui, ctx: &mut Ctx, film: &mut Film, rect: Rect, rt: &tokio::runtime::Handle) {
        let egui = ui.ctx().clone();
        let resp = ui.interact(rect, ui.scope_id().with("screen"), Sense::click());
        let r = film.tape.r.clone();
        let video = r.video_at(film.at).map(|(n, v)| &r.sessions[n].videos[v]);
        let status = film.player.as_ref().map(|p| p.2.status());
        if let Some((id, size)) = film.player.as_ref().and_then(|p| p.2.texture()) {
            let within = film.cut.is_some_and(|(a, b)| (a..=b).contains(&film.at));
            let shown = inside(if within { rect.shrink(2.0) } else { rect }, size);
            ui.painter().image(id, shown, WHOLE, Color32::WHITE);
            if within {
                let c = [shown.left_top(), shown.right_top(), shown.right_bottom(), shown.left_bottom(), shown.left_top()];
                ui.painter().extend(egui::Shape::dashed_line(&c, Stroke::new(2.0, GOLD), 6.0, 4.0));
            }
        } else if video.is_some() {
            // The first piece is on its way, or it can't be played.
            self.paint_still(ui, rect, &r, film.at);
        }
        match (video, status) {
            (None, _) => {
                let y = words(ui, rect, t!("No Recording Available"), t!("Perhaps recording was off, no video frames arrived, or this part has already left the buffer. The <1>FAQ</1> tells you more."));
                self.jumps(ui, film, pos2(rect.center().x, y), rt);
            }
            (Some(v), _) if !playable(v) => {
                let text = t!("It is recorded in {codec}, which Aurora can't play. It can still be cut and exported.", codec = codec_name(&v.codec));
                words(ui, rect, t!("This recording can't be played here"), &text);
            }
            _ if !video::supported() => _ = words(ui, rect, t!("This recording can't be played here"), t!("Recordings need FFmpeg. Install the ffmpeg package, then restart Aurora.")),
            (_, Some(Status::Failed)) => {
                let y = rect.center().y;
                ui.painter().rect_filled(rect, SQUARE, Color32::from_black_alpha(0xee));
                s::line(ui.painter(), pos2(rect.center().x, y), Align::Center, t!("This saved recording could not be played"), w::font(16.0), s::TEXT_DIM);
            }
            (_, Some(Status::Loading | Status::Buffering)) if film.playing => s::busy_ring(ui, rect.center(), 25.0, 4.0),
            _ => {}
        }
        // What the game says about a round, over the upper part of the picture.
        let about = if film.asked_round { Some(film.at) } else { film.round };
        let k = egui.animate_bool_with_time(ui.scope_id().with("round"), about.is_some(), 0.2);
        if let Some((evening, round)) = about.and_then(|at| film.round_at(at)) {
            round_panel(ui, rect, evening, round, k);
        }
        // The mark that was gone to is named for two seconds.
        let now = ui.input(|i| i.time);
        if let Some((e, since)) = film.told.take_if(|t| now - t.1 < 2.0) {
            let k = ((2.0 - (now - since)) / 0.3).clamp(0.0, 1.0) as f32;
            banner(ui, rect, &e, k);
            egui.request_repaint();
            film.told = Some((e, since));
        } else {
            film.told = None;
        }
        if video.is_some() {
            if resp.double_clicked() {
                set_full(ui, film, !film.full);
            }
            // The second click of two undoes what the first one did.
            if resp.clicked() {
                film.toggle(rt, &egui);
            }
            resp.context_menu(|ui| {
                self.here_menu(ui, ctx, film, film.at, true);
            });
        }
    }

    /// The sign beside "Back" while the time that is shown lies in a round. What the
    /// game says about the round shows while the pointer is there.
    pub(super) fn round_sign(&mut self, ui: &Ui, at: Pos2) {
        let Some(film) = self.view.tapes.film.as_mut().filter(|f| f.r().clip.is_none() && !f.full) else { return };
        film.asked_round = film.round_at(film.at).is_some() && {
            let rect = Rect::from_center_size(at, egui::Vec2::splat(18.0));
            let resp = ui.interact(rect, ui.scope_id().with("round-sign"), Sense::focusable_noninteractive());
            resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, t!("About this phase")));
            let asked = resp.hovered() || resp.has_focus();
            glyphs::paint(ui, rect, glyphs::INFO, if asked { s::TEXT } else { s::TEXT_DIM });
            s::focus(ui, &resp, rect, ROUND);
            asked
        };
    }

    /// The ways out of a place where nothing was recorded.
    fn jumps(&mut self, ui: &mut Ui, film: &mut Film, middle: Pos2, rt: &tokio::runtime::Handle) {
        let clip = self.clips_of(film).into_iter().find(|c| (c.0..=c.1).contains(&film.at));
        let tip = |to: Option<u64>, tip| if to.is_some() { tip } else { t!("No content to jump to") };
        let (back, on) = (film.other(false), film.other(true));
        let mut all = vec![(t!("Jump Previous"), tip(back, t!("Jump to previous recorded content")), back, None), (t!("Jump Next"), tip(on, t!("Jump to next recorded content")), on, None)];
        if let Some(clip) = clip {
            all.insert(1, (t!("View clip"), t!("View content in saved clip"), None, Some(clip.2)));
        }
        let wide = |label: &str| ui.painter().layout_no_wrap(label.to_uppercase(), w::font_semibold(13.0), GREY).size().x + 48.0;
        let widths: Vec<f32> = all.iter().map(|a| wide(a.0)).collect();
        let mut x = middle.x - (widths.iter().sum::<f32>() + 12.0 * (all.len() - 1) as f32) / 2.0;
        for ((label, tip, to, clip), wide) in all.into_iter().zip(widths) {
            let rect = Rect::from_min_size(pos2(x, middle.y), vec2(wide, 26.0));
            x = rect.right() + 12.0;
            let there = to.is_some() || clip.is_some();
            let resp = touch(ui, rect, label, there);
            let lit = there && resp.hovered();
            ui.painter().rect_filled(rect, CornerRadius::same(3), Color32::from_rgba_unmultiplied(0x3d, 0x44, 0x50, if lit { 0xcc } else { 0xbb }));
            s::line(ui.painter(), rect.center(), Align::Center, &label.to_uppercase(), w::font_semibold(13.0), if lit { s::TEXT_DIM } else { Color32::from_white_alpha(0x66) });
            s::focus(ui, &resp, rect, CornerRadius::same(3));
            if s::tip_at(resp, tip, egui::RectAlign::BOTTOM).clicked() {
                match (to, clip) {
                    (Some(at), _) => {
                        film.playing = true;
                        film.go(rt, ui.ctx(), at);
                        film.center();
                    }
                    (_, Some(key)) => self.open_tape(key),
                    _ => {}
                }
            }
        }
    }

    /// The clips of a background recording that lie on its line: from, to and what opens them.
    fn clips_of(&self, film: &Film) -> Vec<(u64, u64, String)> {
        let r = film.r();
        if r.clip.is_some() {
            return Vec::new();
        }
        let mut out = Vec::new();
        for tape in self.tapes.iter().flatten().filter(|t| t.r.clip.is_some() && t.r.game == r.game) {
            let Some(first) = tape.r.sessions.first() else { continue };
            if let Some(n) = r.sessions.iter().position(|s| s.id == first.id) {
                let from = r.begin(n) + first.skip.saturating_sub(r.sessions[n].skip);
                out.push((from, (from + first.length).min(r.length()), tape.key()));
            }
        }
        out
    }

    /// The time line, the controls and the clock.
    fn desk(&mut self, ui: &mut Ui, ctx: &mut Ctx, film: &mut Film, rect: Rect, rt: &tokio::runtime::Handle) {
        let line = Rect::from_min_size(rect.min, vec2(rect.width(), HEIGHT));
        self.line(ui, ctx, film, line, rt);
        scroll_bar(ui, film, Rect::from_min_size(pos2(rect.left(), line.bottom() + 6.0), vec2(rect.width(), 7.0)));
        self.controls(ui, film, Rect::from_min_size(pos2(rect.left(), rect.top() + LINE), vec2(rect.width(), CONTROLS)), rt);
        let y = rect.top() + LINE + CONTROLS + CLOCK / 2.0;
        let p = ui.painter();
        if let Some((from, to)) = film.cut {
            let done = if (from..=to).contains(&film.at) { timeline::time(film.at - from) } else { "--:--".into() };
            s::line(p, pos2(rect.center().x, y), Align::Center, &format!("{done} / {}", timeline::time(to - from)), w::font(14.0), GOLD_DIM);
            return;
        }
        let Some((n, _, time)) = film.r().session_at(film.at) else { return };
        let session = &film.r().sessions[n];
        // Counted from the beginning of a clip, and from the start of the game else.
        let mut job = egui::text::LayoutJob::default();
        for (text, color) in [(timeline::time(time - session.skip), s::TEXT_DIM), (" / ".into(), GREY), (timeline::time(session.length), GREY)] {
            job.append(&text, 0.0, egui::TextFormat::simple(w::font(14.0), color));
        }
        let text = p.layout_job(job);
        p.galley(pos2(rect.center().x - text.size().x / 2.0, y - text.size().y / 2.0), text, s::TEXT_DIM);
    }

    fn line(&mut self, ui: &mut Ui, ctx: &mut Ctx, film: &mut Film, rect: Rect, rt: &tokio::runtime::Handle) {
        let egui = ui.ctx().clone();
        let r = film.tape.r.clone();
        let now = ui.input(|i| i.time);
        let first = film.line.width == 0.0;
        film.line.fit(&r, rect.width());
        if first {
            film.line.center(&r, film.at);
        }
        // For the mouse alone. The keyboard has the hand and the marks.
        let ground = ui.interact(rect, ui.scope_id().with("line"), Sense::CLICK);
        let pointer = ui.input(|i| i.pointer.latest_pos());
        let over = ground.contains_pointer();
        if over {
            film.looked = now;
            let (scroll, zoom) = ui.input(|i| (i.smooth_scroll_delta(), i.zoom_delta()));
            let x = pointer.map_or(rect.width() / 2.0, |p| p.x - rect.left());
            if zoom != 1.0 {
                film.line.zoom(&r, zoom, x);
            } else if scroll != egui::Vec2::ZERO {
                let left = film.line.left - scroll.x - scroll.y;
                film.line.scroll_to(&r, left);
            }
        } else if film.playing && now - film.looked > 5.0 {
            film.line.center(&r, film.at);
        }
        let clips = self.clips_of(film);
        let bars: Vec<(u64, u64)> = clips.iter().map(|c| (c.0, c.1)).collect();
        timeline::draw(ui, rect, &r, &film.line, &bars, film.cut);
        let line = film.line.clone();
        let x_of = |at: u64| rect.left() + MARGIN + line.place(&r, at) - line.left;
        let time_at = |x: f32| line.time(&r, line.left + x - rect.left() - MARGIN);
        let p = ui.painter().with_clip_rect(rect);
        // What the box over the line is about, when the pointer is on something.
        let about: Cell<Option<(f32, u64, Option<Happened>)>> = Cell::new(None);
        let seen = rect.x_range().expand(12.0);

        // The round under the pointer has a bracket, and tells about itself when the pointer is there.
        let hovered = pointer.filter(|_| over).map(|at| time_at(at.x));
        let round = hovered.filter(|at| {
            let Some(((s, p), (_, begin, _))) = film.round_at(*at).zip(r.session_at(*at)) else { return false };
            let place = |t: u64| x_of(begin + t.clamp(s.skip, s.skip + s.length) - s.skip);
            timeline::phase(ui, rect, place(p.at), place(p.at + p.length), false);
            true
        });
        film.round = round.filter(|_| r.clip.is_none() && pointer.is_some_and(|p| p.y >= rect.bottom() - timeline::BRACKET));

        for (n, m) in timeline::marks(&r, &line).iter().enumerate() {
            let x = x_of(m.at);
            if !seen.contains(x) {
                continue;
            }
            let id = ui.scope_id().with(("mark", n, m.at));
            let place = Rect::from_center_size(pos2(x, rect.top() + 16.0), egui::Vec2::splat(22.0));
            let resp = ui.interact(place, id, Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
            let title = timeline::words(m.event).0;
            resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{title}, {}", timeline::time(m.at))));
            let k = egui.animate_bool_with_time(id, resp.hovered(), 0.1);
            timeline::mark(ui, rect, x, m.event, m.faded, false, k);
            s::focus(ui, &resp, place, ROUND);
            if resp.hovered() {
                about.set(Some((x, m.at, Some(m.event.clone()))));
            }
            if resp.clicked() {
                let first = r.begin(r.session_at(m.at).map_or(0, |s| s.0));
                film.go(rt, &egui, m.at.saturating_sub(BEFORE_MARK).max(first));
                film.told = Some((m.event.clone(), now));
            }
            resp.context_menu(|ui| self.mark_menu(ui, film, m.at, m.event, &clips));
        }

        // The hand.
        let x = x_of(film.at);
        if seen.contains(x) {
            let grip = Rect::from_min_max(pos2(x - 6.0, rect.top() + 38.0), pos2(x + 6.0, rect.bottom()));
            let resp = ui.interact(grip, ui.scope_id().with("hand"), Sense::click_and_drag()).on_hover_cursor(egui::CursorIcon::PointingHand);
            resp.widget_info(|| WidgetInfo::labeled(Role::Slider, true, timeline::time(film.at)));
            if resp.hovered() || resp.dragged() {
                about.set(Some((x, film.at, None)));
            }
            s::focus(ui, &resp, grip, ROUND);
            if resp.has_focus() {
                // The arrows move the hand and not the keyboard to another control.
                let filter = egui::EventFilter { horizontal_arrows: true, ..Default::default() };
                ui.memory_mut(|m| m.set_focus_lock_filter(resp.id, filter));
                let by = ui.input(|i| i.num_presses(Key::ArrowRight) as i64 - i.num_presses(Key::ArrowLeft) as i64);
                if by != 0 {
                    film.skip(rt, &egui, by * KEY_STEP);
                }
            }
            if let Some(pointer) = resp.interact_pointer_pos().filter(|_| resp.dragged()) {
                film.at = time_at(pointer.x).min(r.length().saturating_sub(1));
                let last = film.dragged.get_or_insert(now);
                // Each new place starts the decoder anew, so not on every frame.
                if now - *last > 0.25 {
                    *last = now;
                    film.go(rt, &egui, film.at);
                }
            } else if film.dragged.take().is_some() {
                film.go(rt, &egui, film.at);
            }
            resp.context_menu(|ui| self.here_menu(ui, ctx, film, film.at, true));
            timeline::hand(&p, rect, x, s::TEXT);
        }

        // The ends of the cut lie over the hand.
        if let Some((from, to)) = film.cut {
            for (left, at) in [(true, from), (false, to)] {
                let place = timeline::handle(&p, rect, x_of(at));
                let label = if left { t!("Start Clip") } else { t!("End Clip") };
                let resp = ui.interact(place, ui.scope_id().with(("cut", left)), Sense::drag()).on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
                resp.widget_info(|| WidgetInfo::labeled(Role::Slider, true, label));
                if resp.hovered() || resp.dragged() {
                    about.set(Some((x_of(at), at, None)));
                }
                if let Some(pointer) = resp.interact_pointer_pos().filter(|_| resp.dragged()) {
                    // At an edge the line goes on under the pointer.
                    let near = rect.width() * 0.08;
                    let pull = (pointer.x - rect.right() + near).max(0.0) + (pointer.x - rect.left() - near).min(0.0);
                    if pull != 0.0 {
                        film.line.scroll_to(&r, line.left + pull * 0.1);
                        egui.request_repaint();
                    }
                    let to_time = time_at(pointer.x);
                    film.cut = Some(if left { (to_time.min(to - LEAST_CUT.min(to)), to) } else { (from, to_time.max(from + LEAST_CUT).min(r.length())) });
                }
            }
        }

        if ground.clicked()
            && let Some(at) = pointer
        {
            let to = time_at(at.x);
            film.go(rt, &egui, to);
        }
        let menu = ui.scope_id().with("line-menu");
        if ground.secondary_clicked()
            && let Some(at) = hovered
        {
            ui.data_mut(|d| d.insert_temp(menu, at));
        }
        ground.context_menu(|ui| {
            let at = ui.data(|d| d.get_temp(menu)).unwrap_or(film.at);
            self.here_menu(ui, ctx, film, at, false);
        });

        // The box over the line stays while the pointer is on its way to it.
        let mut about = about.take();
        if about.is_none()
            && let Some(at) = pointer.filter(|_| over)
        {
            timeline::hand(&p, rect, at.x, hex(0xaadbff).gamma_multiply(0.5));
            about = Some((at.x, time_at(at.x), None));
        }
        let menu_open = egui::Popup::is_any_open(&egui);
        let kept = film.tip.take().filter(|tip| pointer.is_some_and(|p| tip.rect.expand2(vec2(0.0, 2.0)).contains(p)) && !menu_open);
        film.tip = match about {
            _ if menu_open => None,
            Some((x, at, mark)) => Some(Tip { at, x, mark, rect: kept.map_or(Rect::NOTHING, |t| t.rect) }),
            None => kept,
        };
        if let Some(mut tip) = film.tip.take() {
            film.looked = now;
            self.tip(ui, film, &mut tip, rect, &clips);
            film.tip = Some(tip);
        }
    }

    /// The box over the line: the picture of that time, what was going on, and buttons.
    fn tip(&mut self, ui: &Ui, film: &mut Film, tip: &mut Tip, line: Rect, clips: &[(u64, u64, String)]) {
        const WIDE: f32 = 320.0;
        let r = film.tape.r.clone();
        let Some((n, _, time)) = r.session_at(tip.at) else { return };
        let session = &r.sessions[n];
        let video = r.video_at(tip.at).map(|(n, v)| &r.sessions[n].videos[v]);
        let size = video.map(|v| v.size).filter(|s| s.0 > 0).unwrap_or((16, 9));
        let high = (WIDE * size.1 as f32 / size.0 as f32).min(240.0).round();
        // Three things that last are enough.
        let mut lasting: Vec<&Happened> = session.timeline.events.iter().filter(|e| e.length > 0 && (e.at..=e.at + e.length).contains(&time)).collect();
        lasting.sort_by_key(|e| e.priority);
        lasting.truncate(3);
        let state = session.timeline.states.iter().rev().find(|s| s.0 <= time).map(|s| s.1.as_str()).filter(|t| !t.is_empty());
        let whole = high + lasting.len() as f32 * 32.0 + if state.is_some() { 26.0 } else { 0.0 } + 36.0;
        let screen = ui.ctx().content_rect();
        let left = (tip.x - WIDE / 2.0).clamp(screen.left() + 4.0, (screen.right() - WIDE - 4.0).max(screen.left()));
        let rect = Rect::from_min_size(pos2(left, line.top() - whole), vec2(WIDE, whole));
        let mut act: Option<Box<dyn FnOnce(&mut Self, &mut Film)>> = None;
        egui::Area::new(Id::unique("recording-tip")).order(egui::Order::Foreground).fixed_pos(rect.min).constrain(false).show(ui.ctx(), |ui| {
            let (rect, _) = ui.allocate_exact_size(rect.size(), Sense::hover());
            let p = ui.painter().clone();
            p.add(egui::Shadow { offset: [0, 0], blur: 12, spread: 0, color: Color32::from_black_alpha(0x88) }.as_shape(rect, CornerRadius::same(3)));
            p.rect_filled(rect, CornerRadius::same(3), s::CARD);
            let picture = rect.with_max_y(rect.top() + high);
            if video.is_some() {
                p.rect_filled(picture, SQUARE, DARK);
                self.paint_still(ui, picture, &r, tip.at);
            } else {
                p.rect_filled(picture, SQUARE, DARK);
                s::line(&p, picture.center(), Align::Center, t!("No Recording Available"), w::font_bold(14.0), GREY);
            }
            if let Some(e) = &tip.mark {
                let (title, text) = timeline::words(e);
                let words = Rect::from_min_max(pos2(picture.left(), picture.bottom() - if text.is_empty() { 40.0 } else { 58.0 }), picture.max);
                w::gradient(&p, words, Color32::TRANSPARENT, Color32::from_black_alpha(0xee), false);
                let name = s::cut(&p, &title, w::font_bold(14.0), s::TEXT, WIDE - 60.0);
                let y = if text.is_empty() { words.bottom() - 16.0 } else { words.bottom() - 32.0 };
                let x = picture.center().x - (name.size().x + 26.0) / 2.0;
                timeline::paint_sign(ui, Rect::from_center_size(pos2(x + 10.0, y), egui::Vec2::splat(20.0)), e, 1.0);
                s::galley(&p, pos2(x + 26.0, y), Align::Min, name, s::TEXT);
                if !text.is_empty() {
                    let text = s::cut(&p, &text, w::font_medium(14.0), s::TEXT_DIM, WIDE - 16.0);
                    s::galley(&p, pos2(picture.center().x, words.bottom() - 13.0), Align::Center, text, s::TEXT_DIM);
                }
            }
            let mut y = picture.bottom();
            for (i, e) in lasting.iter().enumerate() {
                let row = Rect::from_min_size(pos2(rect.left(), y), vec2(WIDE, 32.0));
                y = row.bottom();
                let resp = ui.interact(row, ui.scope_id().with(("lasting", i)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
                let (title, _) = timeline::words(e);
                resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, &title));
                p.rect_filled(row, SQUARE, if resp.hovered() { hex(0x736746) } else { hex(0x645a3f) });
                let long = timeline::time(e.length);
                let name = s::cut(&p, &title, w::font_bold(14.0), Color32::WHITE, WIDE - 100.0);
                let x = row.center().x - (name.size().x + 28.0 + 40.0) / 2.0;
                timeline::paint_sign(ui, Rect::from_center_size(pos2(x + 12.0, row.center().y), egui::Vec2::splat(20.0)), e, 1.0);
                let end = s::galley(&p, pos2(x + 28.0, row.center().y), Align::Min, name, Color32::WHITE).right();
                s::line(&p, pos2(end + 6.0, row.center().y), Align::Min, &long, w::font_bold(14.0), hex(0xffc82c));
                if resp.clicked() {
                    let (at, e) = (tip.at - (time - e.at).min(tip.at), (*e).clone());
                    act = Some(Box::new(move |_, film| film.cut_mark(at, &e)));
                }
            }
            if let Some(state) = state {
                let row = Rect::from_min_size(pos2(rect.left(), y), vec2(WIDE, 26.0));
                y = row.bottom();
                p.rect_filled(row, SQUARE, s::MENU);
                let text = s::cut(&p, state, w::font_medium(14.0), s::TEXT_DIM, WIDE - 8.0);
                s::galley(&p, row.center(), Align::Center, text, s::TEXT_DIM);
            }
            let middle = y + 17.0;
            let shown = timeline::time(tip.at - r.begin(n));
            s::line(&p, pos2(rect.left() + 16.0, middle), Align::Min, &shown, w::font(14.0), if tip.mark.is_some() { s::TEXT } else { s::TEXT_DIM });
            // The buttons: cut out what the mark is about, see its picture, see the clip.
            let mut buttons: Vec<(Glyph, Color32, &str, Box<dyn FnOnce(&mut Self, &mut Film)>)> = Vec::new();
            if let Some(e) = tip.mark.clone() {
                let at = tip.at;
                if video.is_some() {
                    let e = e.clone();
                    buttons.push((glyphs::SCISSORS, GOLD, t!("Create Clip"), Box::new(move |_, film| film.cut_mark(at, &e))));
                }
                if let Some(key) = self.picture_of(&e) {
                    buttons.push((glyphs::PICTURE, SOFT, t!("View Screenshot"), Box::new(move |me, _| me.open_tape(key))));
                }
            }
            if let Some(clip) = clips.iter().find(|c| (c.0..=c.1).contains(&tip.at)) {
                let key = clip.2.clone();
                buttons.push((glyphs::FILM, GOLD_DIM, t!("View Clip"), Box::new(move |me, _| me.open_tape(key))));
            }
            let mut x = rect.center().x - (buttons.len() as f32 * 30.0 - 6.0) / 2.0;
            for (glyph, color, label, what) in buttons {
                let place = Rect::from_center_size(pos2(x + 12.0, middle), egui::Vec2::splat(24.0));
                x += 30.0;
                let resp = ui.interact(place, ui.scope_id().with(label), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
                resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, label));
                let k = if resp.hovered() { 1.06 } else { 1.0 };
                glyphs::paint(ui, place.shrink(2.0).scale_from_center(k), glyph, color.gamma_multiply(if resp.hovered() { 1.0 } else { 0.5 }));
                if s::tip_at(resp, label, egui::RectAlign::TOP).clicked() {
                    act = Some(what);
                }
            }
        });
        tip.rect = rect;
        if let Some(act) = act {
            act(self, film);
        }
    }

    /// The screenshot that a mark stands for, if it is on this computer or on the profile.
    fn picture_of(&self, e: &Happened) -> Option<String> {
        let local::recordings::Kind::Screenshot(handle) = &e.kind else { return None };
        let handle: u64 = handle.parse().ok().filter(|h| *h != 0)?;
        let shot = self.shots.iter().flatten().find(|s| s.note.handle == Some(handle))?;
        Some(Item { shot: Some(shot.clone()), ..Default::default() }.key())
    }

    /// The menu for a time: `here` when it is the one that is shown.
    fn here_menu(&mut self, ui: &mut Ui, ctx: &mut Ctx, film: &mut Film, at: u64, here: bool) {
        let egui = ui.ctx().clone();
        let labels = match here {
            true => [t!("Take Screenshot at Current Playback"), t!("Start Clip at Current Playback"), t!("End Clip at Current Playback")],
            false => [t!("Take Screenshot"), t!("Start Clip"), t!("End Clip")],
        };
        let there = film.r().video_at(at).is_some();
        if there && film.tape.app().is_some() && row(ui, glyphs::PICTURE, labels[0]) {
            self.take_picture(&egui, film, at);
        }
        for (first, glyph, label) in [(true, glyphs::CUT_START, labels[1]), (false, glyphs::CUT_END, labels[2])] {
            if row(ui, glyph, label) {
                if first { film.set_cut(Some(at), None) } else { film.set_cut(None, Some(at)) }
                if let Some(rt) = self.rt.clone().filter(|_| !here) {
                    film.go(&rt, &egui, at);
                }
            }
        }
        let round = film.round_at(at).and_then(|(s, p)| {
            let begin = film.r().session_at(at)?.1;
            Some((begin + p.at.max(s.skip) - s.skip, begin + (p.at + p.length).min(s.skip + s.length) - s.skip))
        });
        if let Some((from, to)) = round.filter(|r| !here && r.1 > r.0 + LEAST_CUT)
            && row(ui, glyphs::SCISSORS, t!("Save Phase as Clip"))
        {
            self.save_clip(ctx, &film.tape.clone(), (from, to));
        }
        if let Some(clip) = self.clips_of(film).into_iter().find(|c| !here && (c.0..=c.1).contains(&at))
            && row(ui, glyphs::FILM, t!("View Clip"))
        {
            self.open_tape(clip.2);
        }
    }

    fn mark_menu(&mut self, ui: &mut Ui, film: &mut Film, at: u64, e: &Happened, clips: &[(u64, u64, String)]) {
        if film.r().video_at(at).is_some() && row(ui, glyphs::SCISSORS, t!("Create Clip")) {
            film.cut_mark(at, e);
        }
        if let Some(key) = self.picture_of(e)
            && row(ui, glyphs::PICTURE, t!("View Screenshot"))
        {
            self.open_tape(key);
        }
        if let Some(clip) = clips.iter().find(|c| (c.0..=c.1).contains(&at))
            && row(ui, glyphs::FILM, t!("View Clip"))
        {
            self.open_tape(clip.2.clone());
        }
    }

    fn controls(&mut self, ui: &mut Ui, film: &mut Film, rect: Rect, rt: &tokio::runtime::Handle) {
        let egui = ui.ctx().clone();
        let y = rect.center().y;
        let r = film.tape.r.clone();
        // Under 700 points the labels go, and the steps by a picture.
        let narrow = rect.width() <= 700.0;

        // At the right: the two buttons for what is cut, or those for the whole.
        let clip = r.clip.is_some();
        let mut end = rect.right();
        let mut place = |ui: &Ui, label: &str, glyph: bool, size: f32| {
            let text = if narrow && glyph { 0.0 } else { ui.painter().layout_no_wrap(label.to_owned(), w::font(size), Color32::WHITE).size().x.ceil() + if glyph { 6.0 } else { 0.0 } };
            let wide = text + if glyph { 20.0 } else { 0.0 } + if narrow { 24.0 } else { 40.0 };
            let at = Rect::from_min_size(pos2(end - wide, y - 16.0), vec2(wide, 32.0));
            end = at.left() - 10.0;
            at
        };
        if let Some(cut) = film.cut {
            let label = t!("Save / Share");
            let at = place(ui, label, narrow, 14.0);
            let resp = touch(ui, at, label, true);
            ui.painter().rect_filled(at, ROUND, if resp.hovered() && !resp.is_pointer_button_down_on() { GOLD } else { GOLD_DIM });
            if narrow {
                glyphs::paint(ui, Rect::from_center_size(at.center(), egui::Vec2::splat(20.0)), glyphs::SAVE, Color32::BLACK);
            } else {
                s::line(ui.painter(), at.center(), Align::Center, label, w::font_semibold(14.0), Color32::BLACK);
            }
            s::focus(ui, &resp, at, ROUND);
            if resp.clicked() {
                self.view.tapes.sheet = Some(ClipSheet { tape: film.tape.clone(), cut: Some(cut), at });
            }
            let at = place(ui, t!("Cancel"), narrow, 14.0);
            if labeled(ui, at, narrow.then_some(glyphs::CLOSE), t!("Cancel"), narrow, "").clicked() {
                film.uncut();
            }
        } else {
            if clip {
                let label = t!("Share|media");
                let at = place(ui, label, true, 14.0);
                if labeled(ui, at, Some(glyphs::UPLOAD), label, narrow, t!("Share this clip")).clicked() {
                    self.view.tapes.sheet = Some(ClipSheet { tape: film.tape.clone(), cut: None, at });
                }
            }
            let label = t!("Clip|cut");
            let at = place(ui, label, true, 14.0);
            if labeled(ui, at, Some(glyphs::SCISSORS), label, narrow, t!("Start Clip at Current Playback")).clicked() {
                film.set_cut(Some(film.at), None);
            }
            if clip {
                let at = Rect::from_min_size(pos2(end - 40.0, y - 16.0), vec2(40.0, 32.0));
                end = at.left() - 10.0;
                if labeled(ui, at, Some(glyphs::BIN), t!("Delete Clip"), true, t!("Delete this clip")).clicked() {
                    (self.delete, self.view.bin) = (Some(vec![Item { tape: Some(film.tape.clone()), ..Default::default() }]), None);
                }
            }
        }
        if let Some((from, to)) = film.cut {
            end -= 14.0;
            let close = film.line.is_close();
            let zoom = if close { (glyphs::ZOOM_OUT, t!("Zoom Out of Clip")) } else { (glyphs::ZOOM_IN, t!("Zoom In on Clip")) };
            let all = [zoom, (glyphs::CUT_END, t!("End Clip at Current Playback")), (glyphs::CUT_START, t!("Start Clip at Current Playback")), (glyphs::FROM_CUT, t!("Play from Clip Start"))];
            for (n, (glyph, tip)) in all.into_iter().enumerate() {
                let size = if narrow { 22.0 } else { 26.0 };
                let at = Rect::from_center_size(pos2(end - size / 2.0, y), egui::Vec2::splat(size));
                end = at.left() - if narrow { 6.0 } else { 14.0 };
                if knob(ui, at, glyph, tip, true, (GOLD_DIM, GOLD)) {
                    match n {
                        0 if close => film.line.look_back(&r),
                        0 => film.line.look_at(&r, from, to),
                        1 => film.set_cut(None, Some(film.at)),
                        2 => film.set_cut(Some(film.at), None),
                        _ => {
                            film.playing = true;
                            film.go(rt, &egui, from);
                            film.center();
                            film.stop = Some(to);
                        }
                    }
                }
            }
        }

        // In the middle: a picture back, ten seconds back, play, and the same on.
        let last = r.length().saturating_sub(1000);
        let can_play = film.can_play();
        let runs = film.playing && can_play;
        let paused = !runs;
        let (dim, lit) = (Color32::from_white_alpha(0xb3), Color32::from_white_alpha(0xe6));
        let play = if runs { (glyphs::PAUSE, t!("Pause|playback")) } else { (glyphs::PLAY, t!("Play|playback")) };
        let mut all = vec![
            (glyphs::LEFT, t!("Nudge Back"), 20.0, -100, paused && film.at > 0),
            (glyphs::BACK_10, t!("Jump Back"), 24.0, -10_000, film.at > 0),
            (play.0, play.1, 32.0, 0, can_play),
            (glyphs::ON_10, t!("Jump Forward"), 24.0, 10_000, film.at < last),
            (glyphs::RIGHT, t!("Nudge Forward"), 20.0, 100, paused && film.at < last),
        ];
        if narrow {
            all.retain(|a| a.2 != 20.0);
        }
        let wide = all.iter().map(|a| a.2 + 8.0).sum::<f32>();
        let mut x = (rect.center().x - wide / 2.0).min(end - wide).max(rect.left());
        let middle = x;
        for (glyph, tip, size, by, there) in all {
            let at = Rect::from_center_size(pos2(x + 4.0 + size / 2.0, y), egui::Vec2::splat(size));
            x += size + 8.0;
            let id = ui.scope_id().with(("knob", tip));
            let clicked = knob(ui, at, glyph, tip, there, (dim, lit));
            if by == 0 {
                if clicked {
                    film.toggle(rt, &egui);
                }
                continue;
            }
            // Held down, a step comes again every quarter of a second.
            let held = there && ui.interact(at, id.with("held"), Sense::hover()).contains_pointer() && ui.input(|i| i.pointer.primary_down());
            let now = ui.input(|i| i.time);
            let next = ui.data(|d| d.get_temp::<f64>(id));
            if held && next.is_some_and(|t| now >= t) || clicked && next.is_none_or(|t| now < t) {
                film.skip(rt, &egui, by);
            }
            if held {
                if next.is_none_or(|t| now >= t) {
                    ui.data_mut(|d| d.insert_temp(id, now + if next.is_none() { 0.5 } else { 0.25 }));
                }
                egui.request_repaint_after(Duration::from_millis(50));
            } else {
                ui.data_mut(|d| d.remove::<f64>(id));
            }
        }

        // At the left: to the marks, the whole screen, the sound.
        let mut x = rect.left();
        let (back, on) = (timeline::neighbor(&r, film.at, false), timeline::neighbor(&r, film.at, true));
        let marks = [(glyphs::TO_MARK_BACK, t!("Jump to Previous Event"), &back), (glyphs::TO_MARK_ON, t!("Jump to Next Event"), &on)];
        let mut to = None;
        if (back.is_some() || on.is_some()) && x + 130.0 < middle {
            for (glyph, tip, mark) in marks {
                let at = Rect::from_center_size(pos2(x + 9.0, y), egui::Vec2::splat(18.0));
                x += 24.0;
                if knob(ui, at, glyph, tip, mark.is_some(), (Color32::from_white_alpha(0x66), dim)) {
                    to = mark.map(|(at, e)| (at, e.clone()));
                }
            }
            x += 6.0;
        }
        if let Some((at, e)) = to {
            film.go(rt, &egui, at);
            film.center();
            film.told = Some((e, ui.input(|i| i.time)));
        }
        let at = Rect::from_center_size(pos2(x + 10.0, y), egui::Vec2::splat(20.0));
        x += 28.0;
        if knob(ui, at, if film.full { glyphs::FULL_OFF } else { glyphs::FULL }, t!("Full Screen|playback"), true, (dim, lit)) {
            set_full(ui, film, !film.full);
        }
        volume(ui, film, pos2(x + 2.0, y), middle);
    }

    /// Keeps the picture that is shown as a screenshot of the game.
    fn take_picture(&mut self, egui: &Context, film: &Film, at: u64) {
        let r = film.r();
        let Some((n, v)) = r.video_at(at) else { return };
        let (Ok(game), video) = (u32::try_from(r.game), r.sessions[n].videos[v].clone()) else { return };
        let second = video.second(at - r.begin(n) + r.sessions[n].skip);
        let egui = egui.clone();
        let (tx, rx) = mpsc::channel();
        self.taken = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(video::still::whole(&video, second).map(|(w, h, rgb)| (game, (w, h), rgb)));
            egui.request_repaint();
        });
    }
}

/// What stands in the place of the picture. `<1>…</1>` leads to Steam's page about
/// recordings. Returns where the buttons under it begin.
fn words(ui: &mut Ui, rect: Rect, title: &str, text: &str) -> f32 {
    ui.painter().rect_filled(rect, SQUARE, Color32::from_black_alpha(0xee));
    let wide = (rect.width() - 48.0).min(700.0);
    let color = s::TEXT_DIM.gamma_multiply(0.8);
    let (before, rest) = text.split_once("<1>").unwrap_or((text, ""));
    let (link, after) = rest.split_once("</1>").unwrap_or((rest, ""));
    let job = |parts: &[(&str, egui::TextFormat)]| {
        let mut job = egui::text::LayoutJob { wrap: egui::text::TextWrapping::wrap_at_width(wide), halign: Align::Center, ..Default::default() };
        parts.iter().for_each(|(text, format)| job.append(text, 0.0, format.clone()));
        ui.painter().layout_job(job)
    };
    let plain = egui::TextFormat::simple(w::font(16.0), color);
    let lined = egui::TextFormat { underline: Stroke::new(1.0, color), ..plain.clone() };
    let title = job(&[(title, egui::TextFormat::simple(w::font_bold(24.0), GREY))]);
    let text = job(&[(before, plain.clone()), (link, lined), (after, plain)]);
    let top = pos2(rect.center().x, rect.center().y - (title.size().y + text.size().y + 32.0 + 27.0) / 2.0);
    let at = top + vec2(0.0, title.size().y);
    ui.painter().galley(top, title, GREY);
    if !link.is_empty() {
        let resp = ui.interact(text.rect.translate(at.to_vec2()), ui.scope_id().with("faq"), Sense::click());
        resp.widget_info(|| WidgetInfo::labeled(Role::Link, true, link));
        let named = before.chars().count()..before.chars().count() + link.chars().count();
        // A click by the keyboard has no place.
        let over = resp.interact_pointer_pos().or(resp.hover_pos()).is_none_or(|p| named.contains(&text.cursor_from_pos(p - at).index.0));
        if over && resp.clicked() {
            crate::links::open_http("https://help.steampowered.com/faqs/view/23B7-49AD-4A28-9590");
        }
        let resp = if over { resp.on_hover_cursor(egui::CursorIcon::PointingHand) } else { resp };
        s::focus(ui, &resp, resp.rect, ROUND);
    }
    let end = at.y + text.size().y + 32.0;
    ui.painter().galley(at, text, color);
    end
}

/// The name of a mark over the picture.
fn banner(ui: &Ui, rect: Rect, e: &Happened, k: f32) {
    let (title, text) = timeline::words(e);
    let bar = Rect::from_center_size(rect.center(), vec2(rect.width(), 72.0));
    let p = ui.painter();
    p.rect_filled(bar, SQUARE, Color32::from_rgba_unmultiplied(0x0c, 0x0e, 0x0f, 0xaa).gamma_multiply(k));
    let name = s::cut(p, &title, w::font_medium(20.0), SOFT, rect.width() - 120.0);
    let more = s::cut(p, &text, w::font(14.0), s::TEXT_DIM, rect.width() - 120.0);
    let x = rect.center().x - (name.size().x.max(more.size().x) + 44.0) / 2.0;
    timeline::paint_sign(ui, Rect::from_center_size(pos2(x + 18.0, bar.center().y), egui::Vec2::splat(32.0)), e, k);
    let y = if text.is_empty() { bar.center().y } else { bar.center().y - 8.0 };
    s::galley(p, pos2(x + 44.0, y), Align::Min, name, SOFT.gamma_multiply(k));
    if !text.is_empty() {
        s::galley(p, pos2(x + 44.0, y + 20.0), Align::Min, more, s::TEXT_DIM.gamma_multiply(k));
    }
}

/// See [`State::cover`].
fn set_full(ui: &Ui, film: &mut Film, full: bool) {
    (film.full, film.moved) = (full, ui.input(|i| i.time));
}

/// A recording of a game where there is only room for a little.
fn small_tile(ui: &Ui, rect: Rect, app: Option<AppId>) {
    w::gradient(ui.painter(), rect, hex(0x3d4450), hex(0x23262e), true);
    if let Some(soft) = app.and_then(|id| w::blurred_texture(ui, &model::art::header(id), rect.size())) {
        ui.painter().image(soft.id, rect, WHOLE, Color32::WHITE.gamma_multiply(0.4));
    }
    let size = (rect.height() * 64.0 / 126.0).min(64.0);
    glyphs::paint(ui, Rect::from_center_size(rect.center() - vec2(0.0, size * 10.0 / 64.0), egui::Vec2::splat(size)), glyphs::FILM, SOFT);
}

/// When a round was, and what the game says about it: its values, the signs of its
/// tags, and the names of tags without a sign.
fn round_panel(ui: &mut Ui, rect: Rect, evening: &Evening, round: &Phase, k: f32) {
    let panel = rect.with_max_y((rect.top() + 120.0).min(rect.bottom()));
    ui.scope(|ui| {
        ui.set_clip_rect(panel.intersect(ui.clip_rect()));
        ui.set_opacity(k);
        let p = ui.painter();
        p.rect_filled(panel, SQUARE, Color32::from_black_alpha(0xb3));
        let (left, right, y) = (panel.left() + panel.width() * 0.1, panel.right() - panel.width() * 0.1, panel.center().y);
        let time = evening.started + round.at / 1000;
        let of_day = clock(crate::bigpicture::system::local_time(time));
        let line = |x: f32, y: f32, text: &str, font: egui::FontId, color: Color32| s::line(p, pos2(x, y), Align::Min, text, font, color).right();
        let end = match short_date(time) {
            Some(date) => line(left, y - 9.0, &date, w::font_bold(14.0), s::TEXT).max(line(left, y + 9.0, &of_day, w::font(14.0), s::TEXT)),
            None => line(left, y, &of_day, w::font(14.0), s::TEXT),
        };
        // What it has shares the rest of the width.
        let parts = round_parts(round);
        let wide = |part: &RoundPart| match part {
            RoundPart::Signs(signs) => signs.len() as f32 * 26.0 - 2.0,
            RoundPart::Words(text, color) => p.layout_no_wrap(text.clone(), w::font_bold(14.0), *color).size().x,
        };
        let space = ((right - end - parts.iter().map(wide).sum::<f32>()) / parts.len().max(1) as f32).max(12.0);
        let mut x = end + space / 2.0;
        for part in &parts {
            match part {
                RoundPart::Words(text, color) => _ = line(x, y, text, w::font_bold(14.0), *color),
                RoundPart::Signs(signs) => signs.iter().enumerate().for_each(|(n, (glyph, color))| {
                    glyphs::paint(ui, Rect::from_min_size(pos2(x + n as f32 * 26.0, y - 12.0), egui::Vec2::splat(24.0)), *glyph, *color);
                }),
            }
            x += wide(part) + space;
        }
    });
}

enum RoundPart {
    Words(String, Color32),
    Signs(Vec<(Glyph, Color32)>),
}

/// The values of a round and its groups of tags in the order of their priority,
/// then the tags of groups that have no picture.
// shortcut: a picture that the game brings isn't in the files. The plain pin stands for it.
fn round_parts(round: &Phase) -> Vec<RoundPart> {
    let mut groups: BTreeMap<&str, Vec<&local::recordings::Tag>> = BTreeMap::new();
    round.tags.iter().for_each(|t| groups.entry(&t.group).or_default().push(t));
    let mut parts: Vec<(i64, RoundPart)> = round.attributes.iter().map(|a| (a.priority, RoundPart::Words(a.value.clone(), s::TEXT))).collect();
    let mut plain = Vec::new();
    for mut tags in groups.into_values() {
        tags.sort_by_key(|t| std::cmp::Reverse(t.priority));
        if tags.iter().all(|t| t.icon.is_empty()) {
            plain.extend(tags.iter().map(|t| t.name.as_str()));
        } else {
            let sign = |t: &&local::recordings::Tag| timeline::named(&t.icon);
            parts.push((tags[0].priority, RoundPart::Signs(tags.iter().map(sign).map(|(glyph, color)| (glyph.unwrap_or(glyphs::MARK), color)).collect())));
        }
    }
    parts.sort_by_key(|p| std::cmp::Reverse(p.0));
    let mut parts: Vec<RoundPart> = parts.into_iter().map(|p| p.1).collect();
    if !plain.is_empty() {
        parts.push(RoundPart::Words(plain.join(", "), GREY));
    }
    parts
}

/// A line of a menu with a glyph. True when it was clicked.
fn row(ui: &mut Ui, glyph: Glyph, label: &str) -> bool {
    let clicked = share_row(ui, glyph, label, None).clicked();
    if clicked {
        ui.close();
    }
    clicked
}

/// A button without a ground.
fn knob(ui: &Ui, rect: Rect, glyph: Glyph, tip: &str, there: bool, (dim, lit): (Color32, Color32)) -> bool {
    let resp = touch(ui, rect, tip, there);
    let (color, k) = match () {
        _ if !there => (Color32::from_white_alpha(0x1a), 1.0),
        _ if resp.is_pointer_button_down_on() => (Color32::from_white_alpha(0x66), 0.96),
        _ if resp.hovered() => (lit, 1.06),
        _ => (dim, 1.0),
    };
    glyphs::paint(ui, rect.scale_from_center(k), glyph, color);
    s::focus(ui, &resp, rect, ROUND);
    s::tip_at(resp, tip, egui::RectAlign::TOP).clicked() && there
}

/// A button of the desk, with its glyph before its name or alone.
fn labeled(ui: &Ui, rect: Rect, glyph: Option<Glyph>, label: &str, alone: bool, tip: &str) -> Resp {
    let resp = touch(ui, rect, label, true);
    let color = button(ui, rect, &resp, false, true);
    match glyph {
        Some(glyph) if alone => glyphs::paint(ui, Rect::from_center_size(rect.center(), egui::Vec2::splat(20.0)), glyph, color),
        Some(glyph) => {
            glyphs::paint(ui, Rect::from_center_size(pos2(rect.left() + 30.0, rect.center().y), egui::Vec2::splat(20.0)), glyph, color);
            s::line(ui.painter(), pos2(rect.left() + 46.0, rect.center().y), Align::Min, label, w::font(14.0), color);
        }
        None => _ = s::line(ui.painter(), rect.center(), Align::Center, label, w::font(14.0), color),
    }
    if tip.is_empty() { resp } else { s::tip_at(resp, tip, egui::RectAlign::TOP) }
}

/// The loudspeaker. Its slider comes when the pointer is there.
fn volume(ui: &mut Ui, film: &mut Film, at: Pos2, end: f32) {
    let egui = ui.ctx().clone();
    let (mut volume, mut muted) = sound(&egui);
    let place = Rect::from_center_size(at + vec2(10.0, 0.0), egui::Vec2::splat(20.0));
    let glyph = if muted || volume == 0.0 { glyphs::MUTED } else if volume < 0.6 { glyphs::QUIET } else { glyphs::SPEAKER };
    let mut changed = false;
    if knob(ui, place, glyph, t!("Toggle Mute"), true, (Color32::from_white_alpha(0xb3), Color32::from_white_alpha(0xe6))) {
        muted = !muted;
        changed = true;
    }
    let bar = Rect::from_min_max(pos2(place.right() + 8.0, at.y - 10.0), pos2(place.right() + 8.0 + 60.0, at.y + 10.0));
    let id = ui.scope_id().with("volume");
    let near = ui.rect_contains_pointer(Rect::from_min_max(place.min, bar.max)) || egui.is_being_dragged(id);
    if near && bar.right() < end {
        let resp = ui.interact(bar, id, Sense::click_and_drag()).on_hover_cursor(egui::CursorIcon::PointingHand);
        let track = bar.x_range().shrink(6.0);
        if let Some(p) = resp.interact_pointer_pos() {
            volume = egui::remap_clamp(p.x, track, 0.0..=1.0);
            (muted, changed) = (volume == 0.0, true);
        }
        let shown = if muted { 0.0 } else { volume };
        resp.widget_info(|| WidgetInfo::slider(true, f64::from(shown), t!("Volume")));
        let x = egui::lerp(track.min..=track.max, shown);
        let line = Rect::from_center_size(bar.center(), vec2(bar.width(), 4.0));
        ui.painter().rect_filled(line, ROUND, Color32::from_white_alpha(0x22));
        ui.painter().rect_filled(line.with_max_x(x), ROUND, Color32::from_white_alpha(0x88));
        ui.painter().circle_filled(pos2(x, bar.center().y), 6.0, SOFT);
        s::focus(ui, &resp, bar, ROUND);
    }
    if changed {
        egui.data_mut(|d| d.insert_persisted(sound_id(), (volume, muted)));
        if let Some((_, _, p)) = &mut film.player {
            p.set_volume(volume);
            p.set_muted(muted);
        }
    }
}

/// The bar under the line, when not all of it is in sight.
fn scroll_bar(ui: &mut Ui, film: &mut Film, rect: Rect) {
    let r = film.tape.r.clone();
    let whole = film.line.whole(&r);
    if whole <= rect.width() + 1.0 {
        return;
    }
    let p = ui.painter().clone();
    p.rect_filled(rect, CornerRadius::same(4), hex(0x171d25));
    let place = |x: f32| rect.left() + x / whole * rect.width();
    if let Some((from, to)) = film.cut {
        let (a, b) = (film.line.place(&r, from), film.line.place(&r, to));
        p.rect_filled(Rect::from_min_max(pos2(place(a), rect.top()), pos2(place(b).max(place(a) + 2.0), rect.bottom())), SQUARE, GOLD_DIM.gamma_multiply(0.7));
    }
    let x = place(film.line.place(&r, film.at));
    p.add(egui::Shape::convex_polygon(vec![pos2(x - 5.0, rect.top()), pos2(x + 5.0, rect.top()), pos2(x, rect.top() + 6.0)], GREY.gamma_multiply(0.7), Stroke::NONE));
    let wide = (rect.width() * rect.width() / whole).max(7.0);
    let thumb = Rect::from_min_size(pos2(place(film.line.left).min(rect.right() - wide), rect.top() + 1.0), vec2(wide, 5.0));
    let resp = ui.interact(rect, ui.scope_id().with("line-scroll"), Sense::click_and_drag());
    if let Some(at) = resp.interact_pointer_pos() {
        let by = if resp.dragged() { ui.input(|i| i.pointer.delta().x) / rect.width() * whole } else { 0.0 };
        // A click beside the thumb brings that place to the middle.
        let left = if resp.clicked() && !thumb.contains(at) { (at.x - rect.left()) / rect.width() * whole - rect.width() / 2.0 } else { film.line.left + by };
        film.line.scroll_to(&r, left);
        film.looked = ui.input(|i| i.time);
    }
    let lit = resp.hovered() || resp.dragged();
    p.rect_filled(thumb, CornerRadius::same(3), s::TEXT_DIM.gamma_multiply(if lit { 0.75 } else { 0.5 }));
}

// ---------- keeping, sharing and deleting ----------

impl Screenshots {
    /// The name that Steam gives a clip: the game, the time, and what happened.
    pub fn clip_name(&self, state: &client::State, tape: &Tape, from: u64, to: u64) -> String {
        let r = &tape.r;
        let game = self.game_name(state, r.game, None);
        let there = crate::bigpicture::system::local_time(now());
        let (y, m, d) = ui::calendar_date(there);
        let when = format!("{y}-{m:02}-{d:02} {:02}:{:02}:{:02}", there / 3600 % 24, there / 60 % 60, there % 60);
        let mut best: Option<(i64, String)> = None;
        let mut state_words = String::new();
        for (n, s) in r.sessions.iter().enumerate() {
            let begin = r.begin(n);
            let of = |time: u64| (time >= s.skip).then(|| begin + time - s.skip);
            for e in &s.timeline.events {
                let rank = match e.kind {
                    local::recordings::Kind::Event => 50_000 + e.priority,
                    local::recordings::Kind::Marker if !(e.title.is_empty() && e.text.is_empty()) => 100_000 + e.priority,
                    _ => continue,
                };
                if of(e.at).is_some_and(|at| (from..=to).contains(&at)) && best.as_ref().is_none_or(|b| rank > b.0) {
                    best = Some((rank, if e.title.is_empty() { e.text.clone() } else { e.title.clone() }));
                }
            }
            for (_, words) in s.timeline.states.iter().filter(|(at, _)| begin + at.saturating_sub(s.skip) <= to) {
                state_words.clone_from(words);
            }
        }
        let what = best.map(|b| b.1).filter(|t| !t.is_empty()).unwrap_or(state_words);
        [game, when, what].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" - ")
    }

    /// One after the other: a clip that another one is made of must not go meanwhile.
    fn save_clip(&mut self, ctx: &Ctx, tape: &Tape, (from, to): (u64, u64)) -> bool {
        if self.view.tapes.saving {
            return false;
        }
        let name = self.clip_name(ctx.state, tape, from, to);
        self.view.tapes.saving = true;
        ctx.send(Command::Recordings(Ask::Save { from: Box::new((*tape.r).clone()), start: from, end: to, name }));
        true
    }

    /// The menu of "Save / Share" and of the button of a clip.
    pub(super) fn clip_sheet(&mut self, ui: &mut Ui, ctx: &mut Ctx) {
        let Some(sheet) = self.view.tapes.sheet.take() else { return };
        let (mut open, mut done) = (true, false);
        let clip = sheet.tape.r.clip.is_some();
        // A cut of a clip can take its place, when the clip is Aurora's. Steam's stay as they are.
        let mut lines = Vec::new();
        if sheet.cut.is_some() {
            if clip && sheet.tape.own {
                lines.push((0, glyphs::SAVE, t!("Save clip")));
            }
            lines.push((1, glyphs::SAVE, if clip { t!("Save new clip") } else { t!("Save clip") }));
        }
        lines.push((2, glyphs::FILM, t!("Export Video File…")));
        let wide = lines.iter().map(|l| ui.painter().layout_no_wrap(l.2.to_owned(), w::font(13.0), s::TEXT).size().x + 58.0).fold(240.0, f32::max).ceil();
        let popup = egui::Popup::new(ui.scope_id().with("clip-sheet"), ui.ctx().clone(), sheet.at, ui.layer_id());
        let popup = popup.width(wide).open_bool(&mut open).align(egui::RectAlign::TOP_END).gap(2.0).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
        let shadow = egui::Shadow { offset: [0, 0], blur: 12, spread: 0, color: Color32::from_black_alpha(0x77) };
        let mut picked = None;
        popup.frame(s::menu_frame(4).corner_radius(ROUND).shadow(shadow)).show(|ui| {
            ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
            ui.set_width(wide);
            let (head, _) = ui.allocate_exact_size(vec2(wide, 27.0), Sense::hover());
            s::line(ui.painter(), pos2(head.left() + 12.0, head.top() + 14.0), Align::Min, &t!("Save").to_uppercase(), w::font_bold(14.0), hex(0x4297f8));
            for (n, glyph, label) in lines {
                let why = (n == 2 && !video::export::available()).then_some(t!("Exporting needs FFmpeg. Install the ffmpeg package, then restart Aurora."));
                if share_row(ui, glyph, label, why).clicked() {
                    picked = Some(n);
                }
            }
        });
        let all = (0, sheet.tape.r.length());
        match picked {
            Some(0) => self.view.tapes.replace = sheet.cut.map(|cut| (sheet.tape.clone(), cut)),
            Some(1) => _ = self.save_clip(ctx, &sheet.tape, sheet.cut.unwrap_or(all)),
            Some(_) => {
                let (from, to) = sheet.cut.unwrap_or(all);
                let name = self.clip_name(ctx.state, &sheet.tape, from, to);
                let name = sheet.tape.r.clip.as_ref().map(|c| c.name.clone()).filter(|n| !n.is_empty() && sheet.cut.is_none()).unwrap_or(name);
                self.view.tapes.export = export::Window::new(&sheet.tape, (from, to), &file_name(&name), &self.export);
                if self.view.tapes.export.is_none() {
                    self.view.tapes.trouble = Some(t!("This can't be exported: a piece of the recording is gone. It may have been moved or deleted.").to_owned());
                }
                if let Some((_, _, p)) = self.view.tapes.film.as_mut().and_then(|f| { f.playing = false; f.player.as_mut() }) {
                    p.pause();
                }
            }
            None => {}
        }
        done |= picked.is_some();
        if open && !done {
            self.view.tapes.sheet = Some(sheet);
        }
    }

    /// The questions and the troubles of recordings.
    pub(super) fn tape_dialogs(&mut self, ui: &mut Ui, ctx: &mut Ctx) {
        if let Some((tape, cut)) = self.view.tapes.replace.take() {
            let shown = w::modal(ui.ctx(), Id::unique("replace-clip")).show(ui.ctx(), |ui| {
                ui.set_width(s::dialog_width(ui.ctx(), 440.0));
                s::dialog_title(ui, t!("Save clip?"), false);
                s::dialog_text(ui, t!("The new clip will replace the original. Continue?"));
                s::dialog_buttons(ui, &[(t!("Save"), Look::Blue, true), (t!("Cancel"), Look::Grey, true)])
            });
            match shown.inner {
                Some(0) if self.save_clip(ctx, &tape, cut) => self.view.tapes.replaced = Some(tape),
                None if !shown.should_close() => self.view.tapes.replace = Some((tape, cut)),
                _ => {}
            }
        }
        if let Some(rx) = &self.taken
            && let Ok(done) = rx.try_recv()
        {
            self.taken = None;
            match done {
                Some((game, size, rgb)) => ctx.send(Command::Recordings(Ask::Picture { steam_root: ctx.local.steam_root.clone(), game, size, rgb })),
                None => self.view.tapes.trouble = Some(t!("The picture couldn't be read out of the recording.").to_owned()),
            }
        }
        if let Some(word) = self.view.tapes.word.take() {
            self.view.said = Some((ui.max_rect().center(), ui.input(|i| i.time), word.to_owned()));
        }
        self.export_window(ui);
        if let Some(text) = self.view.tapes.trouble.take() {
            let shown = w::modal(ui.ctx(), Id::unique("recording-trouble")).show(ui.ctx(), |ui| {
                ui.set_width(s::dialog_width(ui.ctx(), 440.0));
                s::dialog_title(ui, t!("Error"), true);
                s::dialog_text(ui, &text);
                s::dialog_buttons(ui, &[(t!("OK"), Look::Blue, true)])
            });
            if shown.inner.is_none() && !shown.should_close() {
                self.view.tapes.trouble = Some(text);
            }
        }
        if self.view.tapes.saving {
            s::busy_ring(ui, ui.max_rect().center(), 25.0, 4.0);
        }
    }

    /// What the client answered about recordings.
    pub fn told(&mut self, answer: &Told, ctx: &mut Ctx) {
        match answer {
            Told::List { steam, own } => {
                let tapes = steam.iter().map(|r| (r, false)).chain(own.iter().map(|r| (r, true)));
                self.tapes = Some(tapes.map(|(r, own)| Tape::new(r.clone(), own)).collect());
                // The number of a game that was added to Steam holds the one in the list of those games.
                let added: HashSet<u64> = self.tapes.iter().flatten().filter(|t| t.app().is_none()).map(|t| t.r.game).collect();
                if !added.is_empty() {
                    let names = local::shortcuts::load(&ctx.local.steam_root, Some(model::account_id(ctx.state.steam_id)).filter(|a| *a != 0));
                    self.tape_names = names.iter().map(|s| (long_id(s.app_id), s.display_name())).filter(|n| added.contains(&n.0) && !n.1.is_empty()).collect();
                }
                if let Some(dir) = self.view.tapes.awaited.take()
                    && let Some(tape) = self.tapes.iter().flatten().find(|t| t.r.clip.as_ref().is_some_and(|c| c.dir == dir))
                {
                    self.open_tape(tape.key());
                }
            }
            Told::Saved(result) => {
                self.view.tapes.saving = false;
                let replaced = self.view.tapes.replaced.take();
                match result {
                    Ok(dir) => {
                        self.view.tapes.awaited = Some(dir.clone());
                        if let Some(old) = replaced {
                            self.delete_tape(ctx, &old);
                        }
                        self.read_tapes(ctx);
                    }
                    Err(e) => self.view.tapes.trouble = Some(i18n::tr_dyn(e)),
                }
            }
            Told::Picture(Ok(_)) => {
                self.view.tapes.word = Some(t!("Screenshot saved"));
                self.read(ctx);
            }
            Told::Picture(Err(e)) => self.view.tapes.trouble = Some(i18n::tr_dyn(e)),
            Told::Deleted { key, result } => {
                self.deleting.retain(|k| k.split('#').next() != Some(key));
                match result {
                    Ok(()) => self.tapes.iter_mut().for_each(|all| all.retain(|t| t.r.key() != *key)),
                    Err(e) => {
                        self.view.tapes.trouble = Some(i18n::tr_dyn(e));
                        self.read_tapes(ctx);
                    }
                }
            }
        }
        self.view.stale();
    }

    pub fn read_tapes(&self, ctx: &Ctx) {
        ctx.send(Command::Recordings(Ask::List { steam_root: ctx.local.steam_root.clone() }));
    }

    pub fn delete_tape(&mut self, ctx: &Ctx, tape: &Tape) {
        self.deleting.insert(tape.key());
        ctx.send(Command::Recordings(Ask::Delete { steam_root: ctx.local.steam_root.clone(), recording: Box::new((*tape.r).clone()), own: tape.own }));
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::Bench;
    use super::*;
    use client::Event;
    use egui::{Event as Input, PointerButton};
    use local::recordings::{Attribute, Clip, Kind, Session, Tag, Timeline};

    fn video(id: &str, from: u64, to: u64, codec: &str) -> Video {
        Video { id: id.into(), dir: PathBuf::from("/nowhere").join(id), from, to, codec: codec.into(), size: (1920, 1080), fps: 60, kbps: 12_000, ..Default::default() }
    }

    fn mark(at: u64, length: u64, title: &str) -> Happened {
        Happened { at, length, kind: Kind::Event, icon: "steam_flag".into(), title: title.into(), text: String::new(), priority: 1 }
    }

    /// A round from 10 s to 40 s of its game.
    fn round() -> Phase {
        let tag = |group: &str, name: &str, icon: &str, priority| Tag { group: group.into(), name: name.into(), icon: icon.into(), priority };
        let value = |group: &str, value: &str, priority| Attribute { group: group.into(), value: value.into(), priority };
        let tags = vec![tag("Mode", "Coop", "", 90), tag("Class", "Medic", "steam_heart", 20), tag("Class", "Scout", "steam_bolt", 30), tag("Mode", "Ranked", "", 10)];
        Phase { at: 10_000, length: 30_000, tags, attributes: vec![value("Score", "12", 25), value("Result", "Victory", 50)] }
    }

    /// Portal 2 on two evenings: the second one with a hole, a flag at 20 s and a round of its own.
    fn game() -> Recording {
        let line = Timeline { events: vec![mark(20_000, 0, "The flag"), mark(60_000, 9000, "Laser")], phases: vec![round()], states: vec![(0, "Chapter 2".into())], ..Default::default() };
        let first = Session { id: "one".into(), started: now() - 90_000, length: 30_000, videos: vec![video("a", 0, 30_000, "avc1.640032")], ..Default::default() };
        let second = Session { id: "two".into(), started: now() - 7300, length: 100_000, videos: vec![video("b", 0, 40_000, "avc1.640032"), video("c", 50_000, 100_000, "avc1.640032")], timeline: line, ..Default::default() };
        Recording { game: 620, created: now() - 7200, bytes: 3 << 30, sessions: vec![first, second], ..Default::default() }
    }

    fn clip(id: &str, session: &str, skip: u64, length: u64, codec: &str) -> Recording {
        let s = Session { id: session.into(), started: now() - 7300, skip, length, videos: vec![video(id, skip.saturating_sub(1000), skip + length, codec)], ..Default::default() };
        let info = Clip { id: id.into(), dir: format!("/clips/{id}").into(), name: format!("Clip {id}"), played: now() - 7300, ..Default::default() };
        Recording { game: 620, clip: Some(info), created: now() - 3600, bytes: 40 << 20, sessions: vec![s], ..Default::default() }
    }

    fn bench(steam: Vec<Recording>, own: Vec<Recording>) -> (Bench, tokio::runtime::Runtime) {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let mut bench = Bench::new(vec![super::super::super::tests::shot(620, "a.jpg", now() - 100)]);
        bench.page.rt = Some(rt.handle().clone());
        tell(&mut bench, Told::List { steam, own });
        (bench, rt)
    }

    fn tell(bench: &mut Bench, told: Told) {
        bench.with(|page, ctx| page.on_event(&Event::Recordings(told), ctx));
    }

    fn film(bench: &Bench) -> &Film {
        bench.page.view.tapes.film.as_ref().expect("a recording is open")
    }

    fn button(bench: &mut Bench, name: &str) -> Pos2 {
        let all = bench.buttons();
        all.iter().find(|b| b.0 == name).unwrap_or_else(|| panic!("no {name:?} in {:?}", all.iter().map(|b| &b.0).collect::<Vec<_>>())).1.center()
    }

    /// The place of a time on the line of the recording that is open.
    fn on_line(bench: &Bench, at: u64) -> Pos2 {
        let f = film(bench);
        let bottom = 1107.0 - if f.r().clip.is_some() { 34.0 } else { 26.0 };
        pos2(24.0 + MARGIN + f.line.place(f.r(), at) - f.line.left, bottom - LINE - CONTROLS - CLOCK + 45.0)
    }

    fn drag(bench: &mut Bench, from: Pos2, to: Pos2) {
        let press = |pos, pressed| Input::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
        let half = from + (to - from) * 0.5;
        for events in [vec![Input::PointerMoved(from)], vec![press(from, true)], vec![Input::PointerMoved(half)], vec![Input::PointerMoved(to)], vec![press(to, false)], vec![]] {
            bench.frame(events);
        }
    }

    #[test]
    fn recordings_stand_among_the_pictures_by_their_kind() {
        let broken = Recording { game: 440, unread: vec![("/x/bg_440_1".into(), Fault::Missing)], created: now() - 9000, ..Default::default() };
        let (mut b, _rt) = bench(vec![game(), clip("c1", "two", 20_000, 22_000, "avc1.640032"), broken], vec![]);
        assert!(b.has("RECORDINGS & SCREENSHOTS"));
        // The newest first: a picture, the clip with its length, the game with what is there of it.
        assert!(b.has("0:22") && b.has("2min 0sec") && b.has("Background Recording") && b.has("This recording can't be read"));
        assert!(b.text("0:22").x < b.text("2min 0sec").x);
        // What can't be read doesn't open and isn't deleted.
        let at = b.text("This recording can't be read");
        b.click(at);
        assert!(b.page.view.opened.is_none() && b.page.view.tapes.film.is_none());

        for (kind, seen) in [("Clips", [true, false]), ("Background Recordings", [false, true]), ("Screenshots", [false, false])] {
            let list = b.page.view.media.name();
            let at = b.text(list);
            b.click(at);
            let at = b.text(kind);
            b.click(at);
            assert_eq!([b.has("0:22"), b.has("2min 0sec")], seen, "{kind}");
        }
        assert!(b.page.view.media == Media::Screenshot);

        // The list by session has an entry for each evening.
        b.size.x = 1700.0;
        let at = button(&mut b, "Session View");
        b.click(at);
        let lengths: Vec<_> = ["1:30", "0:30", "0:22"].into_iter().filter(|t| b.has(t)).collect();
        assert_eq!(lengths, ["1:30", "0:30", "0:22"]);
    }

    #[test]
    fn the_desk_has_the_places_of_steam() {
        let (mut b, _rt) = bench(vec![game()], vec![]);
        b.page.view.opened = Some("recording:620".into());
        b.frame(vec![]);
        let shapes = b.frame(vec![]);
        // The last evening is played first.
        assert_eq!(film(&b).at, 30_000);
        let rects: Vec<_> = shapes.iter().filter_map(|s| if let egui::Shape::Rect(r) = &s.shape { Some((r.rect, r.fill)) } else { None }).collect();
        // The line is 68 high, 141 over the lower edge, with the bar from 39 to 51.
        let top = 1107.0 - 26.0 - 141.0;
        let bars: Vec<_> = rects.iter().filter(|r| r.1 == hex(0x0172ac)).map(|r| (r.0.top(), r.0.bottom())).collect();
        assert_eq!(bars, [(top + 48.6, top + 51.0); 3], "three videos, blue where they are");
        let hand = rects.iter().find(|r| r.1 == s::TEXT && r.0.width() == 2.0).unwrap().0;
        assert_eq!((hand.center().x.round(), hand.bottom()), (on_line(&b, 30_000).x.round(), top + 66.6));
        assert!((b.text("0:00 / 1:40").y - (1107.0 - 26.0 - 9.0)).abs() <= 1.0);
        // The button is 32 high at the right edge, its middle on that of the controls.
        let all = b.buttons();
        let cut = all.iter().find(|x| x.0 == "Clip").unwrap().1;
        assert_eq!((cut.right(), cut.height(), cut.center().y), (1014.0 - 24.0, 32.0, 1107.0 - 26.0 - 18.0 - 19.0));
        assert!(!all.iter().any(|x| x.0 == "Delete Clip" || x.0 == "Share"), "these are for clips");
    }

    #[test]
    fn a_part_is_cut_out_and_kept() {
        let (mut b, _rt) = bench(vec![game()], vec![]);
        b.page.view.opened = Some("recording:620".into());
        b.frame(vec![]);
        b.asked.clear();
        // A click on the line goes there; from a place without a video there are ways out.
        let hole = on_line(&b, 75_000);
        b.click(hole);
        assert!(film(&b).at.abs_diff(75_000) < 300 && film(&b).video().is_none());
        assert!(b.has("No Recording Available"));
        assert!(b.has("Perhaps recording was off, no video frames arrived, or this part has already left the buffer. The FAQ tells you more."));
        let at = button(&mut b, "Jump Next");
        b.click(at);
        assert_eq!(film(&b).at, 80_000);

        let at = button(&mut b, "Clip");
        b.click(at);
        assert_eq!(film(&b).cut, Some((80_000, 92_000)), "twelve seconds from here");
        assert!(b.has("0:00 / 0:12"));
        // The ends are dragged.
        let (from, to) = (on_line(&b, 92_000), on_line(&b, 110_000));
        drag(&mut b, from, to);
        assert!(film(&b).cut.is_some_and(|c| c.0 == 80_000 && c.1.abs_diff(110_000) < 400), "{:?}", film(&b).cut);
        let (from, to) = (on_line(&b, 80_000), on_line(&b, 125_000));
        drag(&mut b, from, to);
        let (from, to) = film(&b).cut.unwrap();
        assert_eq!(to - from, LEAST_CUT, "they don't pass each other");
        b.page.view.tapes.film.as_mut().unwrap().cut = Some((85_000, 95_000));

        let at = button(&mut b, "Save / Share");
        b.click(at);
        let at = b.text("Save clip");
        b.click(at);
        let [Ask::Save { from, start, end, name }] = &b.asked[..] else { panic!("{:?}", b.asked) };
        assert_eq!((from.game, *start, *end), (620, 85_000, 95_000));
        assert!(name.ends_with("Laser"), "{name}");
        // The new clip opens as soon as it is read.
        tell(&mut b, Told::Saved(Ok("/clips/new".into())));
        assert!(matches!(b.asked.last(), Some(Ask::List { .. })));
        tell(&mut b, Told::List { steam: vec![game()], own: vec![clip("new", "two", 55_000, 10_000, "avc1.640032")] });
        b.frame(vec![]);
        b.frame(vec![]);
        assert_eq!(film(&b).key, "/clips/new");
        // Escape gives up a cut first and then leads back.
        let at = button(&mut b, "Clip");
        b.click(at);
        assert!(film(&b).cut.is_some());
        let escape = || vec![Input::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }];
        b.frame(escape());
        assert!(film(&b).cut.is_none() && b.page.view.opened.is_some());
        b.frame(escape());
        b.frame(vec![]);
        assert!(b.page.view.opened.is_none() && b.page.view.tapes.film.is_none());
        // What went wrong is said.
        tell(&mut b, Told::Saved(Err("Nothing was recorded there.".into())));
        b.frame(vec![]);
        assert!(b.has("Nothing was recorded there."));
    }

    #[test]
    fn only_clips_of_aurora_are_replaced() {
        for own in [false, true] {
            let one = vec![clip("c1", "two", 20_000, 22_000, "hvc1.1.6")];
            let (mut b, _rt) = if own { bench(vec![], one) } else { bench(one, vec![]) };
            b.page.view.opened = Some("/clips/c1".into());
            b.frame(vec![]);
            // The player has no H.265, and the clip can still be cut.
            assert!(b.has("This recording can't be played here"));
            assert!(b.has("It is recorded in H.265 (HEVC), which Aurora can't play. It can still be cut and exported."));
            b.page.view.tapes.film.as_mut().unwrap().cut = Some((1000, 5000));
            let at = button(&mut b, "Save / Share");
            b.click(at);
            assert_eq!((b.has("Save clip"), b.has("Save new clip"), b.has("Export Video File…")), (own, true, true));
            if !own {
                continue;
            }
            b.asked.clear();
            let at = b.text("Save clip");
            b.click(at);
            assert!(b.asked.is_empty() && b.has("The new clip will replace the original. Continue?"));
            let at = b.text("Save");
            b.click(at);
            assert!(matches!(&b.asked[..], [Ask::Save { start: 1000, end: 5000, .. }]));
            // The old one goes once the new one is there.
            tell(&mut b, Told::Saved(Ok("/clips/c2".into())));
            assert!(matches!(&b.asked[1..], [Ask::Delete { own: true, .. }, Ask::List { .. }]), "{:?}", b.asked);
        }
    }

    #[test]
    fn deleting_asks_first() {
        let (mut b, _rt) = bench(vec![clip("c1", "two", 20_000, 22_000, "avc1.640032")], vec![]);
        b.page.view.opened = Some("/clips/c1".into());
        b.frame(vec![]);
        b.asked.clear();
        let at = button(&mut b, "Delete Clip");
        b.click(at);
        assert!(b.asked.is_empty() && b.has("Delete Clip?") && b.has("Clip c1 will be deleted from this computer and can't be restored."));
        let at = b.text("Delete");
        b.click(at);
        assert!(matches!(&b.asked[..], [Ask::Delete { own: false, .. }]));
        assert!(b.page.view.opened.is_none() && b.page.deleting.contains("/clips/c1"));
        // Steam runs: it stays, and the reason is said.
        tell(&mut b, Told::Deleted { key: "/clips/c1".into(), result: Err(client::recordings::STEAM_RUNS.into()) });
        b.frame(vec![]);
        assert!(b.has("Close Steam first. It keeps a list of its recordings while it runs.") && b.page.deleting.is_empty() && b.has("0:22"));
        b.page.view.tapes.trouble = None;
        tell(&mut b, Told::Deleted { key: "/clips/c1".into(), result: Ok(()) });
        assert!(!b.has("0:22"));
    }

    #[test]
    fn a_link_opens_what_was_recorded_of_a_game() {
        let (mut b, _rt) = bench(vec![game(), clip("clip_620_1", "two", 20_000, 22_000, "avc1.640032")], vec![]);
        b.page.view.media = Media::Screenshot;
        assert!(b.page.as_any().is_some(), "the page of the game finds it");
        b.asked.clear();
        for _ in 0..2 {
            let mut places = Vec::new();
            b.with(|page, ctx| places = page.tapes_of(ctx, 620).unwrap().iter().map(Tape::place).collect());
            assert_eq!(places, ["recording", "clip_620_1"]);
        }
        assert!(matches!(&b.asked[..], [Ask::List { .. }]), "read once for the page: {:?}", b.asked);
        for (place, key) in [("620/recording", "recording:620"), ("620/clip_620_1", "/clips/clip_620_1")] {
            b.page.on_navigate("screenshots", Some(place));
            b.frame(vec![]);
            b.frame(vec![]);
            assert_eq!(film(&b).key, key, "whatever kind is shown in the grid");
        }
        // A game without recordings shows what else there is of it.
        b.page.on_navigate("screenshots", Some("440/recording"));
        b.frame(vec![]);
        assert!(b.page.view.opened.is_none() && b.page.view.tapes.film.is_none());
        // Nothing decodes on for a window that was closed.
        b.page.on_navigate("screenshots", Some("620/recording"));
        b.frame(vec![]);
        b.page.view.tapes.rest();
        assert!(b.page.view.tapes.film.is_some());
        b.page.view.tapes.seen = Some(std::time::Instant::now() - Duration::from_secs(3));
        b.page.view.tapes.rest();
        assert!(b.page.view.tapes.film.is_none());
    }

    #[test]
    fn a_recording_that_became_shorter_goes_on() {
        let (mut b, _rt) = bench(vec![game()], vec![]);
        b.page.view.opened = Some("recording:620".into());
        b.frame(vec![]);
        b.page.view.tapes.film.as_mut().unwrap().cut = Some((100_000, 120_000));
        assert!(film(&b).player.is_some());
        // Steam dropped the first evening.
        let mut less = game();
        less.sessions.remove(0);
        tell(&mut b, Told::List { steam: vec![less], own: vec![] });
        b.frame(vec![]);
        b.frame(vec![]);
        assert_eq!((film(&b).r().sessions.len(), film(&b).cut), (1, None));
        assert!(film(&b).at < 100_000);
    }

    #[test]
    fn a_mark_can_be_cut_out() {
        let mut f = Film::new(&Tape::new(game(), false));
        f.line.fit(&game(), 966.0);
        // The flag at 20 s of the second evening, which begins at 30 s of the line.
        f.cut_mark(50_000, &mark(20_000, 0, ""));
        assert_eq!(f.cut, Some((45_000, 53_000)));
        f.uncut();
        // Near the start of its game, and something that lasts to the end.
        f.cut_mark(31_000, &mark(1000, 0, ""));
        assert_eq!(f.cut, Some((30_000, 34_000)));
        f.cut_mark(120_000, &mark(90_000, 60_000, ""));
        assert_eq!(f.cut, Some((120_000, 130_000)));
        // An end before the beginning takes the beginning along.
        f.set_cut(None, Some(60_000));
        assert_eq!(f.cut, Some((48_000, 60_000)));
        f.set_cut(Some(100_000), None);
        assert_eq!(f.cut, Some((100_000, 112_000)));
        assert_eq!((f.other(true), f.other(false)), (Some(80_000), Some(29_500)), "the next video, and the end of the last one");
    }

    fn press(bench: &mut Bench, key: Key) {
        bench.frame(vec![Input::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }]);
        bench.frame(vec![]);
    }

    /// The first evening three days ago, the second one today, and six pictures of each day.
    fn two_days() -> (Bench, tokio::runtime::Runtime) {
        let mut r = game();
        let ends = |r: &Recording, n: usize| r.sessions[n].started + r.sessions[n].length / 1000;
        r.sessions[0].started = now() - 3 * 86_400;
        // Three pictures after the end of the evening and three before it.
        let shots = (0..12).map(|n| super::super::super::tests::shot(620, &format!("{n}.jpg"), ends(&r, n / 6) + 3 - (n % 6 + n % 6 / 3) as u64)).collect();
        let (mut b, rt) = bench(vec![r], vec![]);
        b.answer(client::screenshots::Response::Local(shots));
        b.size = vec2(1268.0, 1384.0);
        (b, rt)
    }

    #[test]
    fn a_day_has_what_was_recorded_then_and_only_that() {
        for n in 0..2 {
            let (mut b, _rt) = two_days();
            b.page.view.media = Media::Clip;
            let at = button(&mut b, "Session View");
            b.click(at);
            b.frame(vec![]);
            // The newest day is the first row.
            let all: Vec<_> = crate::steam::settings_window::texts(&b.frame(vec![])).into_iter().filter(|t| t.0 == "View All 7").map(|t| t.1.center()).collect();
            assert_eq!(all.len(), 2);
            b.click(all[1 - n]);
            b.frame(vec![]);
            let tapes: Vec<_> = b.page.view.items.iter().filter_map(|i| i.tape.as_ref()?.session).collect();
            assert_eq!((b.page.view.items.len(), tapes, b.page.view.media), (7, vec![n], Media::All));

            // The evening takes no part in a choice: it can't be deleted alone, and the others must stay.
            let at = b.text("Select…");
            b.click(at);
            let items = b.page.view.items.clone();
            assert!(items[3].tape.is_some());
            b.page.click(&items, 3, false, true);
            b.page.click(&items, 0, false, true);
            b.page.click(&items, 6, true, true);
            assert_eq!(b.page.view.chosen.len(), 6);
            let at = b.text("Deselect All");
            b.click(at);
            let at = b.text("Select All");
            b.click(at);
            b.asked.clear();
            let at = button(&mut b, "Delete");
            b.click(at);
            assert!(b.has("These 6 items will be deleted. Continue?"));
            let at = b.text("Delete");
            b.click(at);
            assert!(b.page.deleting.len() == 6 && !b.asked.iter().any(|a| matches!(a, Ask::Delete { .. })), "{:?}", b.asked);
        }
    }

    #[test]
    fn older_clips_show_before_all_of_the_profile_is_read() {
        let mut old = clip("old", "two", 20_000, 22_000, "avc1.640032");
        old.created = now() - 90_000;
        let (mut b, _rt) = bench(vec![Recording { created: now() - 180_000, ..game() }, old], vec![]);
        b.state.apply(&Event::Link(client::Link::Online));
        b.frame(vec![]);
        // Sixty pictures on the profile, all of the last hour. Fifty come with the first page.
        let online = |id: u64| client::screenshots::Online { file: client::hub::FileEntry { id, app_id: 620, created: now() - 60 * id, ..Default::default() }, handle: id, ..Default::default() };
        let page = client::screenshots::Page { total: 60, items: (0..50).map(online).collect(), games: vec![] };
        b.answer(client::screenshots::Response::List { game: None, page: 1, result: Ok(page) });
        b.frame(vec![]);
        for (media, shown) in [(Media::All, 0), (Media::Clip, 1), (Media::Recording, 1)] {
            b.page.view.media = media;
            b.page.view.stale();
            b.frame(vec![]);
            assert_eq!(b.page.view.items.iter().filter(|i| i.tape.is_some()).count(), shown, "{media:?}");
        }
    }

    #[test]
    fn the_arrows_leave_a_cut_and_the_whole_screen_alone() {
        let (mut b, _rt) = bench(vec![game(), clip("c1", "two", 20_000, 22_000, "avc1.640032")], vec![]);
        b.page.view.opened = Some("recording:620".into());
        b.frame(vec![]);
        for (full, cut) in [(true, None), (false, Some((50_000, 60_000))), (true, Some((50_000, 60_000)))] {
            let f = b.page.view.tapes.film.as_mut().unwrap();
            (f.full, f.cut) = (full, cut);
            for key in [Key::ArrowLeft, Key::ArrowRight] {
                press(&mut b, key);
                assert_eq!((film(&b).key.as_str(), film(&b).full, film(&b).cut), ("recording:620", full, cut));
            }
        }
        assert_eq!(std::mem::take(&mut b.covers), [true, false, true]);
        // Another way into the window gives the screen back, whatever is shown then.
        b.page.on_navigate("screenshots", Some("620/c1"));
        b.frame(vec![]);
        b.frame(vec![]);
        assert_eq!((film(&b).key.as_str(), film(&b).full, &b.covers[..]), ("/clips/c1", false, &[false][..]));
        press(&mut b, Key::ArrowRight);
        assert_eq!(film(&b).key, "recording:620", "they turn the pages else");
    }

    #[test]
    fn what_goes_on_isn_t_lost_on_another_way_into_the_window() {
        let (mut b, _rt) = bench(vec![], vec![clip("c1", "two", 20_000, 22_000, "avc1.640032")]);
        b.page.view.opened = Some("/clips/c1".into());
        b.frame(vec![]);
        let tape = film(&b).tape.clone();
        b.page.view.tapes.export = export::Window::new(&tape, (0, 5000), "a", &Default::default());
        b.with(|page, ctx| page.save_clip(ctx, &tape, (1000, 5000)));
        b.page.view.tapes.replaced = Some(tape);
        b.page.view.media = Media::Clip;
        b.asked.clear();
        b.page.on_navigate("screenshots", Some("620"));
        b.frame(vec![]);
        assert!(b.has("Export Clip") && b.page.view.tapes.saving);
        assert_eq!((b.page.view.media, b.page.view.items.len()), (Media::All, 2), "every kind, however it was before");
        tell(&mut b, Told::Saved(Ok("/clips/new".into())));
        assert!(b.asked.iter().any(|a| matches!(a, Ask::Delete { .. })), "the old one goes: {:?}", b.asked);
        // The list of the games in the bar leaves the one of the kinds alone.
        b.page.view.tapes.export = None;
        b.page.view.media = Media::Clip;
        let at = b.text("Unknown App #620");
        b.click(at);
        let at = b.text("Unknown App #620");
        b.click(at);
        b.page.filter_app = None;
        b.page.view.stale();
        let at = b.text("All Games - Most Recent");
        b.click(at);
        let at = b.text("Unknown App #620");
        b.click(at);
        assert_eq!((b.page.filter_app, b.page.view.media), (Some(620), Media::Clip));
    }

    #[test]
    fn recordings_have_a_sound_of_their_own() {
        let (mut b, _rt) = bench(vec![game()], vec![]);
        assert_eq!((sound(&b.egui), video::widget::prefs(&b.egui)), ((1.0, false), (0.7, true)));
        b.page.view.opened = Some("recording:620".into());
        let at = button(&mut b, "Toggle Mute");
        b.click(at);
        assert_eq!((sound(&b.egui), video::widget::prefs(&b.egui)), ((1.0, true), (0.7, true)));
    }

    #[test]
    fn a_game_that_was_added_to_steam_has_its_name() {
        // The list of such games as Steam writes it.
        let root = std::env::temp_dir().join(format!("aurora-tape-names-{}", std::process::id()));
        let config = root.join("userdata/1/config");
        std::fs::create_dir_all(&config).unwrap();
        let id: u32 = 0x8000_0007;
        let text = |key: &str, value: &str| [&[1][..], key.as_bytes(), &[0], value.as_bytes(), &[0]].concat();
        let list = [b"\0shortcuts\0\x000\0\x02appid\0".to_vec(), id.to_le_bytes().to_vec(), text("AppName", "My Game"), text("Exe", "/g/game"), vec![8, 8, 8]].concat();
        std::fs::write(config.join("shortcuts.vdf"), list).unwrap();
        let (mut b, _rt) = bench(vec![], vec![]);
        b.local.steam_root = root.clone();
        let long = long_id(id);
        tell(&mut b, Told::List { steam: vec![Recording { game: long, ..game() }, game()], own: vec![] });
        std::fs::remove_dir_all(&root).unwrap();
        b.page.view.opened = Some(format!("recording:{long}"));
        assert!(b.has("My Game"));
        let tape = film(&b).tape.clone();
        assert!(b.page.clip_name(&b.state, &tape, 30_000, 42_000).starts_with("My Game - "));
        assert_eq!(b.page.game_name(&b.state, 620, None), "Unknown App #620");
        assert_eq!(b.with(|page, ctx| page.tapes_of(ctx, long)).unwrap().len(), 1);
    }

    #[test]
    fn play_shows_where_nothing_plays() {
        for codec in ["avc1.640032", "hvc1.1.6"] {
            let mut r = game();
            r.sessions[1].videos.iter_mut().for_each(|v| v.codec = codec.into());
            let (mut b, _rt) = bench(vec![r], vec![]);
            b.page.view.opened = Some("recording:620".into());
            b.frame(vec![]);
            if codec.starts_with("avc") {
                let hole = on_line(&b, 75_000);
                b.click(hole);
            }
            let all = b.buttons();
            assert!(all.iter().any(|x| x.0 == "Play") && !all.iter().any(|x| x.0 == "Pause"), "{codec}");
            // It is dead, and so is the bar.
            let playing = film(&b).playing;
            let at = button(&mut b, "Play");
            b.click(at);
            press(&mut b, Key::Space);
            assert_eq!(film(&b).playing, playing);
        }
    }

    #[test]
    fn the_keyboard_moves_the_hand() {
        let (mut b, _rt) = bench(vec![game(), clip("c1", "two", 20_000, 22_000, "avc1.640032")], vec![]);
        b.page.view.opened = Some("recording:620".into());
        b.frame(vec![Input::PointerMoved(pos2(500.0, 300.0))]);
        let mut hand = false;
        for _ in 0..40 {
            press(&mut b, Key::Tab);
            let Some(rect) = b.egui.memory(|m| m.focused()).and_then(|id| b.egui.read_response(id)).map(|r| r.rect) else { continue };
            assert_ne!(rect.height(), HEIGHT, "the line itself is for the mouse");
            if rect.width() == 12.0 {
                hand = true;
                break;
            }
        }
        assert!(hand);
        let at = film(&b).at;
        press(&mut b, Key::ArrowRight);
        assert_eq!((film(&b).at, film(&b).key.as_str()), (at + 5000, "recording:620"));
        press(&mut b, Key::ArrowLeft);
        assert_eq!(film(&b).at, at);
    }

    #[test]
    fn a_round_tells_about_itself() {
        let parts = |round: &Phase| round_parts(round).into_iter().map(|p| match p { RoundPart::Words(text, color) => (text, color), RoundPart::Signs(all) => (format!("{} signs", all.len()), all[0].1) }).collect::<Vec<_>>();
        // By their priority; the most important tag of a group counts for it. Tags without a sign come last.
        assert_eq!(parts(&round()), [("Victory".into(), s::TEXT), ("2 signs".into(), SOFT), ("12".into(), s::TEXT), ("Coop, Ranked".into(), GREY)]);
        assert!(round_parts(&Phase::default()).is_empty());

        let (mut b, _rt) = bench(vec![game(), clip("c1", "two", 12_000, 22_000, "avc1.640032")], vec![]);
        b.page.view.opened = Some("recording:620".into());
        b.frame(vec![]);
        assert!(!b.buttons().iter().any(|x| x.0 == "About this phase"), "the game has just started");
        // The bracket at the lower edge of the line, 20 s after the start of the game.
        let over = on_line(&b, 50_000) + vec2(0.0, 18.0);
        b.frame(vec![Input::PointerMoved(over)]);
        assert!(b.has("Victory"));
        b.frame(vec![Input::PointerMoved(over - vec2(0.0, 20.0))]);
        assert!(!b.has("Victory"), "over it are the times");
        b.click(over - vec2(0.0, 20.0));
        let sign = button(&mut b, "About this phase");
        b.frame(vec![Input::PointerMoved(sign)]);
        assert!(b.has("Victory") && b.has("Coop, Ranked"));
        // A clip has none, as in Steam.
        b.page.view.opened = Some("/clips/c1".into());
        b.frame(vec![]);
        assert!(!b.buttons().iter().any(|x| x.0 == "About this phase"));
    }

    #[test]
    fn what_can_t_be_read_says_why_in_a_few_words() {
        let broken = Recording { game: 440, unread: vec![("/home/a/gamerecordings/video/bg_440_1".into(), Fault::Missing)], ..Default::default() };
        let said: Vec<String> = Screenshots::tape_words(&Tape::new(broken, false)).into_iter().map(|w| w.0).collect();
        assert_eq!(said[2..], ["Can't be read: bg_440_1".to_owned(), "Its video files are missing.".to_owned()]);
    }
}
