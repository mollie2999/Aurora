//! The soundtrack that plays: which files its tracks are, their order, and
//! what the player chose for all of them. The pages draw it; the sound itself
//! is in `video::music`.

use model::{Album, AppId};
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap};
use std::hash::{BuildHasher, RandomState};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
#[cfg(not(windows))]
use video::music as sound;

/// Without `ffmpeg` and its sound output there is nothing to play with.
#[cfg(windows)]
mod sound {
    use std::path::{Path, PathBuf};

    #[derive(Debug, Clone, Default, PartialEq)]
    pub struct Tags {
        pub disc: Option<u32>,
        pub number: Option<u32>,
        pub title: String,
        pub seconds: f64,
    }

    pub fn available() -> bool {
        false
    }

    pub fn tags(_: &Path) -> Option<Tags> {
        None
    }

    pub struct Music;

    impl Music {
        pub fn new(_: impl Fn() + Send + 'static) -> Self {
            Self
        }
        pub fn play(&self, _: PathBuf) {}
        pub fn seek(&self, _: f64) {}
        pub fn set_playing(&self, _: bool) {}
        pub fn set_volume(&self, _: f32) {}
        pub fn position(&self) -> f64 {
            0.0
        }
        pub fn take_ended(&self) -> bool {
            false
        }
        pub fn take_error(&self) -> Option<String> {
            None
        }
    }
}

pub use sound::available;
use sound::Tags;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Track {
    pub disc: u32,
    pub number: u32,
    pub name: String,
    pub seconds: f64,
    /// `None`: it is not on the disk.
    pub file: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Repeat {
    #[default]
    Off,
    All,
    One,
}

/// What stays for the next start.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// 0 to 100.
    pub volume: u8,
    pub pause_for_games: bool,
    pub pause_for_calls: bool,
    pub high_quality: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self { volume: 50, pause_for_games: false, pause_for_calls: false, high_quality: false }
    }
}

/// The tracks of an album, once its files were looked at.
type Found = Arc<Mutex<Option<Arc<Vec<Track>>>>>;

#[derive(Default)]
pub struct Player {
    pub settings: Settings,
    /// Where the settings are kept. `None`: they are not.
    file: Option<PathBuf>,
    pub app: Option<AppId>,
    pub tracks: Arc<Vec<Track>>,
    /// The tracks in the order they play in, and which of them does.
    order: Vec<usize>,
    place: usize,
    pub shuffle: bool,
    pub repeat: Repeat,
    pub playing: bool,
    muted: bool,
    sound: Option<sound::Music>,
    albums: HashMap<AppId, (PathBuf, Found)>,
    /// The album that starts with this track once its files are known.
    wanted: Option<(AppId, usize)>,
    /// Why that one did not start.
    error: Option<String>,
    /// Tracks that failed one after the other.
    failed: usize,
    in_call: bool,
    /// The place in the track while there is no sound, for the demo.
    at: f64,
}

/// The one player of the app: the pages, the title bar and the settings show the same.
pub fn player() -> MutexGuard<'static, Player> {
    static PLAYER: LazyLock<Mutex<Player>> = LazyLock::new(Default::default);
    PLAYER.lock().unwrap_or_else(|e| e.into_inner())
}

impl Player {
    /// Read the settings from `file` and keep them there.
    pub fn load(&mut self, file: PathBuf) {
        self.settings = std::fs::read_to_string(&file).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        self.file = Some(file);
        client::download::set_high_quality_audio(self.settings.high_quality);
    }

    pub fn change(&mut self, settings: Settings) {
        if settings == self.settings {
            return;
        }
        self.settings = settings;
        client::download::set_high_quality_audio(self.settings.high_quality);
        self.muted = false;
        self.send_volume();
        if let Some(file) = &self.file
            && let Err(e) = serde_json::to_string_pretty(&self.settings).map_err(|e| e.to_string()).and_then(|t| std::fs::write(file, t).map_err(|e| e.to_string()))
        {
            tracing::warn!("the settings for music were not saved: {e}");
        }
    }

    fn send_volume(&self) {
        if let Some(sound) = &self.sound {
            // The ear hears half as loud at about a tenth of the power.
            let volume = f32::from(self.volume()) / 100.0;
            sound.set_volume(volume * volume);
        }
    }

    /// 0 to 100, 0 while muted.
    pub fn volume(&self) -> u8 {
        if self.muted { 0 } else { self.settings.volume }
    }

    pub fn set_volume(&mut self, volume: u8) {
        self.change(Settings { volume: volume.min(100), ..self.settings.clone() });
    }

    pub fn toggle_mute(&mut self) {
        self.muted = !self.muted && self.settings.volume > 0;
        self.send_volume();
    }

    /// The tracks of an installed album with their files, `None` while a thread
    /// looks at those. It looks again when the album was moved.
    pub fn album(&mut self, app: AppId, dir: &Path, album: Option<&Album>, egui: &egui::Context) -> Option<Arc<Vec<Track>>> {
        if self.albums.get(&app).is_none_or(|a| a.0 != dir) {
            let found = Found::default();
            self.albums.insert(app, (dir.to_owned(), found.clone()));
            let (dir, listed, egui) = (dir.to_owned(), album.map(|a| a.tracks.clone()).unwrap_or_default(), egui.clone());
            std::thread::spawn(move || {
                let tracks = look(&dir, &listed);
                *found.lock().unwrap() = Some(Arc::new(tracks));
                egui.request_repaint();
            });
        }
        self.albums[&app].1.lock().unwrap().clone()
    }

    /// Look as if a track played, without any sound.
    pub fn show(&mut self, app: AppId, tracks: Vec<Track>, index: usize, at: f64) {
        (self.app, self.tracks, self.at, self.playing) = (Some(app), Arc::new(tracks), at, true);
        self.arrange(index);
    }

    /// Forget which files an album has: it was installed, updated, moved or
    /// removed. The music ends with the files it needs.
    pub fn forget(&mut self, app: AppId) {
        self.albums.remove(&app);
        if self.app == Some(app) && self.tracks.iter().filter_map(|t| t.file.as_ref()).any(|f| !f.is_file()) {
            self.stop();
        }
    }

    /// The account signs out: neither its music nor its albums stay.
    pub fn forget_account(&mut self) {
        self.stop();
        self.albums.clear();
    }

    /// Play an album from its `index`th track on.
    pub fn play(&mut self, app: AppId, index: usize, egui: &egui::Context) {
        self.wanted = Some((app, index));
        self.begin(egui);
    }

    fn begin(&mut self, egui: &egui::Context) {
        let Some((app, index)) = self.wanted else { return };
        let Some(tracks) = self.albums.get(&app).and_then(|a| a.1.lock().unwrap().clone()) else { return };
        self.wanted = None;
        if tracks.iter().all(|t| t.file.is_none()) {
            self.error = Some("No music files were found.".into());
            return;
        }
        if self.sound.is_none() {
            let egui = egui.clone();
            self.sound = Some(sound::Music::new(move || egui.request_repaint()));
            self.send_volume();
        }
        (self.app, self.tracks, self.failed) = (Some(app), tracks, 0);
        self.arrange(index.min(self.tracks.len() - 1));
        self.start();
    }

    /// The order of the tracks with `first` as the present one.
    fn arrange(&mut self, first: usize) {
        self.order = (0..self.tracks.len()).collect();
        if self.shuffle {
            let random = RandomState::new();
            self.order.sort_by_key(|i| (*i != first, random.hash_one(i)));
        }
        self.place = self.order.iter().position(|i| *i == first).unwrap_or(0);
    }

    /// The track that plays or is paused, by its place in the album.
    pub fn index(&self) -> Option<usize> {
        self.app.and(self.order.get(self.place).copied())
    }

    pub fn track(&self) -> Option<&Track> {
        self.tracks.get(self.index()?)
    }

    fn start(&mut self) {
        let (Some(track), Some(sound)) = (self.track(), &self.sound) else { return };
        match track.file.clone() {
            Some(file) => {
                sound.play(file);
                self.playing = true;
            }
            None => self.skip(),
        }
    }

    /// The present track can't be played: go on, unless none of them can.
    fn skip(&mut self) {
        self.failed += 1;
        if self.failed < self.tracks.len() && self.step(true) {
            self.start();
        } else {
            self.stop();
        }
    }

    /// To the next track, `false` at the end of the album. `by_itself`: the last one is over.
    fn step(&mut self, by_itself: bool) -> bool {
        if by_itself && self.repeat == Repeat::One && self.failed == 0 {
            return true;
        }
        if self.place + 1 < self.order.len() {
            self.place += 1;
            return true;
        }
        if by_itself && self.repeat == Repeat::Off {
            return false;
        }
        let last = self.index().unwrap_or(0);
        if self.shuffle && self.order.len() > 1 {
            // Another order for the next round, which begins with another track.
            self.arrange(last);
            self.order.rotate_left(1);
        }
        self.place = 0;
        true
    }

    pub fn next(&mut self) {
        self.failed = 0;
        if self.app.is_some() && self.step(false) {
            self.start();
        }
    }

    /// The track before this one, or this one again once it has played for a while.
    pub fn previous(&mut self) {
        if self.app.is_none() {
            return;
        }
        self.failed = 0;
        if self.position() <= 3.0 {
            self.place = self.place.checked_sub(1).unwrap_or(self.order.len().saturating_sub(1));
        }
        self.start();
    }

    pub fn toggle(&mut self) {
        if self.app.is_some() {
            self.set_playing(!self.playing);
        }
    }

    pub fn set_playing(&mut self, on: bool) {
        self.playing = on && self.app.is_some();
        if let Some(sound) = &self.sound {
            sound.set_playing(self.playing);
        }
    }

    /// Nothing is loaded any more.
    pub fn stop(&mut self) {
        // The thread ends with it.
        self.sound = None;
        (self.app, self.playing, self.wanted) = (None, false, None);
    }

    pub fn set_shuffle(&mut self, on: bool) {
        let now = self.index();
        self.shuffle = on;
        if let Some(now) = now {
            self.arrange(now);
        }
    }

    /// Seconds from the beginning of the track.
    pub fn position(&self) -> f64 {
        self.sound.as_ref().map_or(self.at, |s| s.position())
    }

    pub fn seek(&mut self, seconds: f64) {
        if let Some(sound) = &self.sound {
            sound.seek(seconds);
        }
    }

    /// Again and again, also while the window gets no frames. The error of an
    /// album of which no track can be played.
    pub fn tick(&mut self, egui: &egui::Context, in_call: bool) -> Option<String> {
        self.begin(egui);
        let called = std::mem::replace(&mut self.in_call, in_call);
        if in_call && !called && self.settings.pause_for_calls {
            self.set_playing(false);
        }
        if let Some(e) = self.error.take() {
            return Some(e);
        }
        let sound = self.sound.as_ref()?;
        if let Some(e) = sound.take_error() {
            self.skip();
            return self.app.is_none().then_some(e);
        }
        if sound.take_ended() {
            self.failed = 0;
            if self.step(true) {
                self.start();
            } else {
                // The end of the album: the first track waits.
                self.place = 0;
                self.start();
                self.set_playing(false);
            }
        }
        None
    }

    /// A game has started.
    pub fn game_started(&mut self) {
        if self.settings.pause_for_games {
            self.set_playing(false);
        }
    }
}

// ---------- which file is which track ----------

/// Formats that keep every sample, which play when the album has both.
const LOSSLESS: [&str; 5] = ["flac", "wav", "aif", "aiff", "alac"];
const OTHERS: [&str; 7] = ["mp3", "ogg", "oga", "opus", "m4a", "aac", "wma"];

fn extension(file: &Path) -> String {
    file.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

/// The music in a folder and up to four folders below it.
fn files(dir: &Path, depth: u8, all: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else { continue };
        let path = entry.path();
        if kind.is_dir() && depth > 0 {
            files(&path, depth - 1, all);
        } else if kind.is_file() && (LOSSLESS.contains(&extension(&path).as_str()) || OTHERS.contains(&extension(&path).as_str())) {
            all.push(path);
        }
    }
}

/// Disc and number that stand before the name of a file ("03 - Title",
/// "2-05 Title") or in the name of its folder ("CD 2").
fn by_name(file: &Path) -> (Option<u32>, Option<u32>) {
    let stem = file.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    fn number(s: &str) -> Option<(Option<u32>, &str)> {
        let digits = s.bytes().take_while(u8::is_ascii_digit).count();
        let after = s[digits..].chars().next();
        ((1..=3).contains(&digits) && after.is_none_or(|c| !c.is_alphanumeric())).then(|| (s[..digits].parse().ok(), &s[digits..]))
    }
    let folder = file.parent().and_then(Path::file_name).map(|f| f.to_string_lossy().to_lowercase()).unwrap_or_default();
    let folder = ["cd", "disc", "disk"].iter().find_map(|word| folder.split(word).nth(1)?.trim_start_matches([' ', '-', '_']).chars().take_while(char::is_ascii_digit).collect::<String>().parse().ok());
    let Some((first, rest)) = number(&stem) else { return (folder, None) };
    match rest.strip_prefix(['-', '.']).and_then(number) {
        Some((second @ Some(_), _)) => (first, second),
        _ => (folder, first),
    }
}

/// The name of a file without the number before it.
fn plain_name(file: &Path) -> String {
    let stem = file.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let name = stem.trim_start_matches(|c: char| c.is_ascii_digit() || matches!(c, ' ' | '-' | '.' | '_'));
    if name.is_empty() { stem } else { name.to_owned() }
}

fn look(dir: &Path, listed: &[model::Track]) -> Vec<Track> {
    let mut all = Vec::new();
    files(dir, 4, &mut all);
    all.sort();
    // The names are enough for most albums, and reading the tags takes a while.
    let named: Vec<(PathBuf, Tags)> = all.iter().map(|f| { let (disc, number) = by_name(f); (f.clone(), Tags { disc, number, ..Default::default() }) }).collect();
    let tracks = assign(listed, &named);
    if !tracks.is_empty() && tracks.iter().all(|t| t.file.is_some()) {
        return tracks;
    }
    let tagged: Vec<(PathBuf, Tags)> = named
        .into_iter()
        .map(|(file, name)| {
            let mut tags = sound::tags(&file).unwrap_or_default();
            (tags.disc, tags.number) = (tags.disc.or(name.disc), tags.number.or(name.number));
            (file, tags)
        })
        .collect();
    if listed.is_empty() { from_files(&tagged) } else { assign(listed, &tagged) }
}

/// Give each listed track its file: the one with its number, or with its name.
fn assign(listed: &[model::Track], files: &[(PathBuf, Tags)]) -> Vec<Track> {
    type File = (PathBuf, Tags);
    let several = listed.iter().any(|t| t.disc != listed[0].disc);
    let letters = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect::<String>();
    let lossless = |file: &Path| LOSSLESS.contains(&extension(file).as_str());
    let numbered = |track: &model::Track, (_, tags): &File| tags.number == Some(track.number) && (tags.disc == Some(track.disc) || tags.disc.is_none() && !several);
    let called = |track: &model::Track, (file, tags): &File| {
        let name = letters(&track.name);
        !name.is_empty() && (letters(&tags.title) == name || letters(&plain_name(file)) == name)
    };
    // The surest first.
    let ways: [&dyn Fn(&model::Track, &File) -> bool; 3] = [&|t, f| numbered(t, f) && called(t, f), &called, &numbered];
    let find = |track: &model::Track, folder: &[&File], way: usize| {
        let mut found: Vec<_> = folder.iter().filter(|f| ways[way](track, f)).collect();
        found.sort_by_key(|f| !lossless(&f.0));
        // Two files of one format for one number: the numbers mean something else.
        let sure = found.len() < 2 || extension(&found[0].0) != extension(&found[1].0);
        found.first().filter(|_| sure).map(|f| f.0.clone())
    };
    // An album can come in several qualities, each in folders of its own. The
    // lossless ones are looked at first, then those with most of the tracks.
    let mut folders = BTreeMap::<_, Vec<&File>>::new();
    files.iter().for_each(|f| folders.entry(f.0.parent()).or_default().push(f));
    let mut folders: Vec<_> = folders.into_values().collect();
    folders.sort_by_cached_key(|folder| {
        let has = listed.iter().filter(|t| (0..ways.len()).any(|way| find(t, folder, way).is_some())).count();
        (!folder.iter().any(|f| lossless(&f.0)), Reverse(has))
    });
    listed
        .iter()
        .map(|track| {
            let file = (0..ways.len()).find_map(|way| folders.iter().find_map(|folder| find(track, folder, way)));
            Track { disc: track.disc, number: track.number, name: track.name.clone(), seconds: f64::from(track.seconds), file }
        })
        .collect()
}

/// An album of which Steam does not list the tracks: the files themselves, in one format.
fn from_files(files: &[(PathBuf, Tags)]) -> Vec<Track> {
    let one = files.iter().map(|f| extension(&f.0)).min_by_key(|e| !LOSSLESS.contains(&e.as_str()));
    let mut tracks: Vec<Track> = files
        .iter()
        .filter(|f| Some(extension(&f.0)) == one)
        .map(|(file, tags)| Track {
            disc: tags.disc.unwrap_or(1),
            number: tags.number.unwrap_or(0),
            name: if tags.title.is_empty() { plain_name(file) } else { tags.title.clone() },
            seconds: tags.seconds,
            file: Some(file.clone()),
        })
        .collect();
    tracks.sort_by_key(|t| (t.disc, t.number));
    for i in 0..tracks.len() {
        if tracks[i].number == 0 {
            tracks[i].number = i as u32 + 1;
        }
    }
    tracks
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listed(tracks: &[(u32, u32, &str)]) -> Vec<model::Track> {
        tracks.iter().map(|(disc, number, name)| model::Track { disc: *disc, number: *number, name: (*name).into(), seconds: 60 }).collect()
    }

    fn named(files: &[&str]) -> Vec<(PathBuf, Tags)> {
        files.iter().map(|f| { let (disc, number) = by_name(Path::new(f)); (PathBuf::from(f), Tags { disc, number, ..Default::default() }) }).collect()
    }

    #[test]
    fn a_name_tells_disc_and_number() {
        let read = |name: &str| by_name(Path::new(name));
        assert_eq!(read("mp3/03 - Overture.mp3"), (None, Some(3)));
        assert_eq!(read("2-05 Coda.flac"), (Some(2), Some(5)));
        assert_eq!(read("1.07. Coda.flac"), (Some(1), Some(7)));
        assert_eq!(read("CD 2/11.Coda.ogg"), (Some(2), Some(11)));
        assert_eq!(read("Disc 1/Coda.ogg"), (Some(1), None));
        assert_eq!(read("99 Balloons.mp3"), (None, Some(99)));
        assert_eq!(read("1984.mp3"), (None, None));
        assert_eq!(read("8bit Song.mp3"), (None, None));
        assert_eq!(plain_name(Path::new("03 - Overture.mp3")), "Overture");
        assert_eq!(plain_name(Path::new("04.mp3")), "04");
    }

    #[test]
    fn tracks_get_the_lossless_file_with_their_number() {
        let list = listed(&[(1, 1, "Overture"), (1, 2, "Salt & Snow")]);
        let found = |files: &[&str]| assign(&list, &named(files)).into_iter().map(|t| t.file.map(|f| f.display().to_string())).collect::<Vec<_>>();
        let some = |s: &str| Some(s.to_owned());
        assert_eq!(found(&["mp3/01 Overture.mp3", "mp3/02 Salt and Snow.mp3", "flac/01 Overture.flac", "flac/02 Salt and Snow.flac"]), [some("flac/01 Overture.flac"), some("flac/02 Salt and Snow.flac")]);
        // The name wins over a number that starts at another place.
        assert_eq!(found(&["01 Intro.mp3", "02 Overture.mp3", "03 Salt & Snow.mp3"]), [some("02 Overture.mp3"), some("03 Salt & Snow.mp3")]);
        assert_eq!(found(&["01 Overture.mp3"]), [some("01 Overture.mp3"), None]);
    }

    #[test]
    fn an_album_in_two_qualities_plays_from_one_of_them() {
        let list = listed(&[(1, 1, "Overture"), (1, 2, "Salt"), (2, 1, "Coda")]);
        let found = |files: &[&str]| assign(&list, &named(files)).into_iter().map(|t| t.file.map(|f| f.display().to_string())).collect::<Vec<_>>();
        let some = |names: [&str; 3]| names.map(|n| Some(n.to_owned()));
        let two = ["MP3 320/1-01 Overture.mp3", "MP3 320/1-02 Salt.mp3", "MP3 320/2-01 Coda.mp3", "MP3 V0/1-01 Overture.mp3", "MP3 V0/1-02 Salt.mp3", "MP3 V0/2-01 Coda.mp3"];
        assert_eq!(found(&two), some([two[0], two[1], two[2]]));
        // The one that is complete goes first.
        assert_eq!(found(&two[1..]), some([two[3], two[4], two[5]]));
        // A folder for each disc in each quality, and numbers only.
        let discs = ["16 bit/CD1/01.flac", "16 bit/CD1/02.flac", "16 bit/CD2/01.flac", "24 bit/CD1/01.flac", "24 bit/CD1/02.flac", "24 bit/CD2/01.flac"];
        assert_eq!(found(&discs), some([discs[0], discs[1], discs[2]]));
        // Twice the same number in one folder still says nothing.
        assert_eq!(found(&["1-01 a.mp3", "1-01 b.mp3", "1-02 c.mp3"]), [None, Some("1-02 c.mp3".into()), None]);
    }

    #[test]
    fn numbers_of_several_discs_are_told_apart() {
        let list = listed(&[(1, 1, "A"), (2, 1, "B")]);
        let files = assign(&list, &named(&["CD1/01 x.mp3", "CD2/01 y.mp3"]));
        assert_eq!(files.iter().map(|t| t.file.clone().unwrap()).collect::<Vec<_>>(), [PathBuf::from("CD1/01 x.mp3"), PathBuf::from("CD2/01 y.mp3")]);
        // Without a disc nobody knows which one is meant.
        assert!(assign(&list, &named(&["01 x.mp3"])).iter().all(|t| t.file.is_none()));
    }

    #[test]
    fn an_album_without_a_list_is_made_of_its_files() {
        let tag = |number, title: &str| Tags { number, title: title.into(), seconds: 5.0, ..Default::default() };
        let tracks = from_files(&[("b.mp3".into(), tag(Some(2), "Second")), ("a.mp3".into(), tag(Some(1), "")), ("a.flac".into(), tag(Some(1), "First")), ("b.flac".into(), tag(Some(2), ""))]);
        assert_eq!(tracks.iter().map(|t| (t.number, t.name.as_str(), extension(t.file.as_ref().unwrap()))).collect::<Vec<_>>(), [(1, "First", "flac".to_owned()), (2, "b", "flac".to_owned())]);
    }

    fn loaded(count: usize) -> Player {
        let tracks = (0..count).map(|i| Track { number: i as u32 + 1, file: Some("/none".into()), ..Default::default() }).collect::<Vec<_>>();
        let mut player = Player { app: Some(1), tracks: Arc::new(tracks), playing: true, ..Default::default() };
        player.arrange(0);
        player
    }

    #[test]
    fn the_end_of_a_track_leads_on_as_repeat_says() {
        let mut player = loaded(2);
        assert!(player.step(true) && player.index() == Some(1));
        assert!(!player.step(true), "the album is over");
        player.repeat = Repeat::All;
        assert!(player.step(true) && player.index() == Some(0));
        player.repeat = Repeat::One;
        assert!(player.step(true) && player.index() == Some(0));
        // A click on the button goes on all the same, round and round.
        player.next();
        assert_eq!(player.index(), Some(1));
        player.repeat = Repeat::Off;
        player.next();
        assert_eq!(player.index(), Some(0));
        player.previous();
        assert_eq!(player.index(), Some(1));
    }

    #[test]
    fn shuffling_plays_every_track_once_and_keeps_the_present_one() {
        let mut player = loaded(20);
        player.next();
        player.set_shuffle(true);
        assert_eq!((player.index(), player.place), (Some(1), 0));
        let mut heard = vec![player.index().unwrap()];
        while player.step(true) {
            heard.push(player.index().unwrap());
        }
        assert_ne!(heard, (0..20).collect::<Vec<_>>());
        heard.sort_unstable();
        assert_eq!(heard, (0..20).collect::<Vec<_>>());
        let last = player.index();
        player.repeat = Repeat::All;
        assert!(player.step(true) && player.index() != last);
        let now = player.index();
        player.set_shuffle(false);
        assert_eq!((player.index(), player.place), (now, now.unwrap()));
    }

    #[test]
    fn a_game_or_a_call_pauses_only_when_that_was_chosen() {
        let egui = egui::Context::default();
        let mut player = loaded(1);
        player.game_started();
        player.tick(&egui, true);
        assert!(player.playing);
        player.settings = Settings { pause_for_games: true, pause_for_calls: true, ..Default::default() };
        // The call goes on: that is not the moment it began.
        player.tick(&egui, true);
        assert!(player.playing);
        player.tick(&egui, false);
        player.tick(&egui, true);
        assert!(!player.playing);
        player.set_playing(true);
        player.game_started();
        assert!(!player.playing);
    }

    #[test]
    fn an_album_without_files_says_so() {
        let egui = egui::Context::default();
        let dir = std::env::temp_dir().join(format!("aurora-empty-album-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // Also when Steam lists no tracks.
        for album in [Some(Album { tracks: listed(&[(1, 1, "A"), (1, 2, "B")]), ..Default::default() }), None] {
            let mut player = Player::default();
            player.play(7, 0, &egui);
            let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while player.album(7, &dir, album.as_ref(), &egui).is_none() && std::time::Instant::now() < end {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            assert_eq!([player.tick(&egui, false), player.tick(&egui, false)], [Some("No music files were found.".into()), None]);
            assert_eq!((player.app, player.playing), (None, false));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_music_ends_with_its_files_and_with_the_account() {
        let file = std::env::temp_dir().join(format!("aurora-album-moves-{}.mp3", std::process::id()));
        std::fs::write(&file, "").unwrap();
        let mut player = loaded(2);
        player.tracks = Arc::new(vec![Track { file: Some(file.clone()), ..Default::default() }, Track::default()]);
        player.albums.insert(1, Default::default());
        player.forget(1);
        assert!(player.playing && player.albums.is_empty(), "the files were only checked");
        std::fs::remove_file(&file).unwrap();
        player.forget(2);
        assert!(player.playing, "another album");
        player.forget(1);
        assert_eq!((player.playing, player.app), (false, None));

        let mut player = loaded(2);
        player.albums.insert(1, Default::default());
        player.forget_account();
        assert!(!player.playing && player.app.is_none() && player.albums.is_empty());
    }

    #[test]
    fn the_settings_come_back_and_mute_keeps_the_volume() {
        let file = std::env::temp_dir().join(format!("aurora-music-settings-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&file);
        let mut player = Player::default();
        player.load(file.clone());
        player.set_volume(70);
        player.toggle_mute();
        assert_eq!((player.volume(), player.settings.volume), (0, 70));
        player.toggle_mute();
        assert_eq!(player.volume(), 70);
        let mut again = Player::default();
        again.load(file.clone());
        assert_eq!(again.settings, player.settings);
        let _ = std::fs::remove_file(&file);
    }
}
