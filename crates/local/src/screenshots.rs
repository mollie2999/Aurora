//! The player's screenshots where Steam keeps them:
//! `userdata/<account>/760/remote/<game>/screenshots/<name>.jpg`, small copies
//! in `thumbnails/` beside them, and what is known about each one (caption, who
//! can see it, its ids on Steam) in `userdata/<account>/760/screenshots.vdf`.
//!
//! The list belongs to Steam's own client, which keeps a copy of it while it
//! runs and writes that copy back. Reading is always fine; [`write()`] is only
//! for the time when the client is closed. It replaces the file in one step and
//! keeps every game, entry and field it doesn't know.

use model::AppId;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;
use vdf::{Obj, Value};

/// Who can see an uploaded screenshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Visibility {
    Public,
    Friends,
    #[default]
    Private,
    Unlisted,
}

impl Visibility {
    /// In the order of Steam's lists.
    pub const ALL: [Visibility; 4] = [Visibility::Public, Visibility::Friends, Visibility::Private, Visibility::Unlisted];

    /// Steam's EUCMFilePrivacyState: `Permissions` in `screenshots.vdf` and
    /// the message that publishes a screenshot.
    pub fn ucm(self) -> u32 {
        match self {
            Visibility::Private => 2,
            Visibility::Friends => 4,
            Visibility::Public => 8,
            Visibility::Unlisted => 16,
        }
    }

    /// A number that isn't known counts as private.
    pub fn from_ucm(v: u64) -> Self {
        Self::ALL.into_iter().find(|x| u64::from(x.ucm()) == v).unwrap_or_default()
    }

    /// Steam's EPublishedFileVisibility, which counts from 0 in the order of [`Self::ALL`].
    pub fn from_published(v: u32) -> Self {
        Self::ALL.get(v as usize).copied().unwrap_or_default()
    }
}

/// What the player and Steam say about a screenshot.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Note {
    pub caption: String,
    pub spoiler: bool,
    pub visibility: Visibility,
    /// Its id as a page of the Steam Community, once it is uploaded.
    pub published: Option<u64>,
    /// Steam's handle of the uploaded picture.
    pub handle: Option<u64>,
}

impl Note {
    /// This note, made when the list said `was`, over what the list says `now`.
    /// What changed there since then is newer and stays. An upload that Steam
    /// made itself stays whole.
    pub fn over(&self, was: &Note, now: &Note) -> Note {
        if (now.published, now.handle) != (was.published, was.handle) {
            return now.clone();
        }
        Note {
            caption: if now.caption == was.caption { &self.caption } else { &now.caption }.clone(),
            spoiler: if now.spoiler == was.spoiler { self.spoiler } else { now.spoiler },
            visibility: if now.visibility == was.visibility { self.visibility } else { now.visibility },
            ..self.clone()
        }
    }

    fn of(e: &Obj) -> Note {
        Note {
            caption: e.str("caption").unwrap_or_default().to_string(),
            spoiler: e.u64("spoiler").is_some_and(|v| v != 0),
            visibility: e.u64("Permissions").map(Visibility::from_ucm).unwrap_or_default(),
            published: e.u64("publishedfileid").filter(|v| *v != 0),
            handle: e.u64("hscreenshot").filter(|v| *v != 0 && *v != NO_HANDLE),
        }
    }
}

/// A change for Steam's list. It may have to wait, and Steam goes on writing meanwhile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Change {
    /// A picture that was just taken. It gets an entry if it has none by then.
    New { created: u64, width: u32, height: u32 },
    /// What is new about a picture, and what the list said before (see [`Note::over`]).
    Note { was: Note, note: Note, created: u64, width: u32, height: u32 },
    /// The picture is gone, and its entry goes too.
    Deleted,
}

/// One screenshot on this computer.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Shot {
    /// The app id of its game, or the longer id of a game that isn't from Steam.
    pub game: u64,
    /// The name of a game that isn't from Steam, when Steam wrote it down.
    pub shortcut: Option<String>,
    /// File name, like `20261108142500_1.jpg`.
    pub name: String,
    pub path: PathBuf,
    pub thumbnail: Option<PathBuf>,
    /// Seconds since 1970.
    pub created: u64,
    pub bytes: u64,
    pub note: Note,
}

impl Shot {
    /// Its game when that is one of Steam's. The numbers that Steam and Aurora
    /// make up for other games have the highest bit set, or are longer. The
    /// overlay takes 0 when it doesn't know the game.
    pub fn app(&self) -> Option<AppId> {
        AppId::try_from(self.game).ok().filter(|id| *id != 0 && id >> 31 == 0)
    }

    pub fn uploaded(&self) -> bool {
        self.note.published.is_some() || self.note.handle.is_some()
    }
}

/// Steam's "no handle" value.
const NO_HANDLE: u64 = u64::MAX;

fn base(root: &Path, account: u32) -> PathBuf {
    root.join("userdata").join(account.to_string()).join("760")
}

/// The folder with a folder for each game.
pub fn folder(root: &Path, account: u32) -> PathBuf {
    base(root, account).join("remote")
}

pub fn list_file(root: &Path, account: u32) -> PathBuf {
    base(root, account).join("screenshots.vdf")
}

/// The game and the file name of a picture in [`folder`].
pub fn place(root: &Path, account: u32, path: &Path) -> Option<(u64, String)> {
    let parts: Vec<_> = path.strip_prefix(folder(root, account)).ok()?.iter().map(|p| p.to_str()).collect();
    match parts[..] {
        [Some(game), Some("screenshots"), Some(name)] if is_picture(name) => Some((game.parse().ok()?, name.to_string())),
        _ => None,
    }
}

fn is_picture(name: &str) -> bool {
    let ext = name.rsplit_once('.').map_or("", |(_, ext)| ext);
    ["jpg", "jpeg", "png"].iter().any(|e| ext.eq_ignore_ascii_case(e))
}

fn last_part(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

fn read(path: &Path) -> Result<Obj, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => vdf::parse(&text).map_err(|e| format!("{}: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Obj::default()),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// What Steam's list says, by game and file name.
type Known = HashMap<(u64, String), (Note, u64)>;

fn known(doc: &Obj) -> Known {
    let mut out = HashMap::new();
    for (game, entries) in doc.obj("screenshots").into_iter().flat_map(Obj::iter) {
        let (Ok(game), Some(entries)) = (game.parse::<u64>(), entries.as_obj()) else { continue };
        for e in entries.iter().filter_map(|(_, e)| e.as_obj()) {
            let Some(file) = e.str("filename") else { continue };
            out.insert((game, last_part(file).to_string()), (Note::of(e), e.u64("creation").unwrap_or(0)));
        }
    }
    out
}

/// What Steam's list says about one picture, by [`place`].
pub fn note(root: &Path, account: u32, place: &(u64, String)) -> Note {
    read(&list_file(root, account)).ok().and_then(|doc| known(&doc).remove(place)).map(|k| k.0).unwrap_or_default()
}

/// The pictures in one folder. Links are left out, and what isn't a picture.
fn scan(game: u64, dir: &Path, known: &Known, out: &mut Vec<Shot>) {
    for f in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let Some(name) = f.file_name().to_str().filter(|n| is_picture(n)).map(String::from) else { continue };
        let path = f.path();
        let Some(meta) = std::fs::symlink_metadata(&path).ok().filter(|m| m.is_file()) else { continue };
        let thumbnail = dir.join("thumbnails").join(&name);
        let thumbnail = std::fs::symlink_metadata(&thumbnail).is_ok_and(|m| m.is_file()).then_some(thumbnail);
        let modified = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
        let (note, created) = known.get(&(game, name.clone())).cloned().unwrap_or_default();
        out.push(Shot { game, shortcut: None, name, path, thumbnail, created: if created > 0 { created } else { modified }, bytes: meta.len(), note });
    }
}

/// The folders in `dir` that are named after a game, without links.
fn games(dir: &Path) -> Vec<(u64, PathBuf)> {
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    let folder = |e: &std::fs::DirEntry| e.file_type().is_ok_and(|t| t.is_dir());
    entries.filter(folder).filter_map(|e| Some((e.file_name().to_str()?.parse().ok()?, e.path()))).collect()
}

/// The screenshots of an account in Steam's folders, in no order. A list that
/// can't be read only means that nothing is known about them.
pub fn list(root: &Path, account: u32) -> Vec<Shot> {
    let doc = read(&list_file(root, account)).inspect_err(|e| tracing::warn!("screenshots: {e}")).unwrap_or_default();
    let known = known(&doc);
    let names = doc.path(&["screenshots", "shortcutnames"]);
    let mut out = Vec::new();
    for (game, dir) in games(&folder(root, account)) {
        let first = out.len();
        // Not through a link here either.
        if std::fs::symlink_metadata(dir.join("screenshots")).is_ok_and(|m| m.is_dir()) {
            scan(game, &dir.join("screenshots"), &known, &mut out);
        }
        let shortcut = names.and_then(|n| n.str(&game.to_string())).filter(|n| !n.is_empty());
        out[first..].iter_mut().for_each(|s| s.shortcut = shortcut.map(String::from));
    }
    out
}

/// The screenshots in a folder that isn't Steam's: `<dir>/<game>/<name>.jpg`.
pub fn list_in(dir: &Path) -> Vec<Shot> {
    let mut out = Vec::new();
    for (game, dir) in games(dir) {
        scan(game, &dir, &Known::new(), &mut out);
    }
    out
}

/// Set `key` in an entry, replacing its value or adding it.
fn set(e: &mut Obj, key: &str, value: String) {
    match e.0.iter_mut().find(|(k, _)| k.eq_ignore_ascii_case(key)) {
        Some((_, v)) => *v = Value::Str(value),
        None => e.0.push((key.to_string(), Value::Str(value))),
    }
}

/// The object under `key`, made when it isn't there.
fn child<'a>(parent: &'a mut Obj, key: &str) -> Result<&'a mut Obj, String> {
    let at = parent.0.iter().position(|(k, _)| k.eq_ignore_ascii_case(key)).unwrap_or_else(|| {
        parent.0.push((key.to_string(), Value::Obj(Obj::default())));
        parent.0.len() - 1
    });
    match &mut parent.0[at].1 {
        Value::Obj(o) => Ok(o),
        Value::Str(_) => Err("Steam's list of screenshots has an unexpected layout.".into()),
    }
}

fn change(doc: &mut Obj, game: u64, name: &str, change: &Change) -> Result<(), String> {
    let game = game.to_string();
    let same = |v: &Value| v.as_obj().and_then(|e| e.str("filename")).is_some_and(|f| last_part(f) == name);
    let entries = match change {
        Change::New { .. } | Change::Note { .. } => child(child(doc, "screenshots")?, &game)?,
        Change::Deleted if doc.path(&["screenshots", &game]).is_none() => return Ok(()),
        Change::Deleted => {
            child(child(doc, "screenshots")?, &game)?.0.retain(|(_, v)| !same(v));
            return Ok(());
        }
    };
    let (Change::New { created, width, height } | Change::Note { created, width, height, .. }) = change else { return Ok(()) };
    let there = entries.0.iter().position(|(_, v)| same(v));
    let at = there.unwrap_or_else(|| {
        // Entries are counted: 0, 1, 2.
        let next = entries.0.iter().filter_map(|(k, _)| k.parse::<u64>().ok()).max().map_or(0, |n| n + 1);
        let e = Obj::default()
            .with("type", "1")
            .with("filename", format!("{game}/screenshots/{name}"))
            .with("thumbnail", format!("{game}/screenshots/thumbnails/{name}"))
            .with("vrfilename", "")
            .with("imported", "0")
            .with("width", width.to_string())
            .with("height", height.to_string())
            .with("gameid", game.as_str())
            .with("creation", created.to_string());
        entries.0.push((next.to_string(), Value::Obj(e)));
        entries.0.len() - 1
    });
    let Value::Obj(e) = &mut entries.0[at].1 else { return Ok(()) };
    let note = match (change, there) {
        (Change::Note { was, note, .. }, Some(_)) => note.over(was, &Note::of(e)),
        (Change::Note { note, .. }, None) => note.clone(),
        (_, Some(_)) => return Ok(()),
        (_, None) => Note::default(),
    };
    // A caption is one line in Steam's list.
    set(e, "caption", note.caption.replace(['\r', '\n'], " "));
    set(e, "spoiler", u8::from(note.spoiler).to_string());
    set(e, "Permissions", note.visibility.ucm().to_string());
    set(e, "hscreenshot", note.handle.unwrap_or(NO_HANDLE).to_string());
    set(e, "publishedfileid", note.published.unwrap_or(0).to_string());
    Ok(())
}

/// Bring changes into Steam's list, by game and file name. Steam's client must
/// be closed: it would write its own copy over them. Nothing is written when the
/// list can't be read, or when what would be written doesn't read back the same.
pub fn write(root: &Path, account: u32, changes: &BTreeMap<(u64, String), Change>) -> Result<(), String> {
    let path = list_file(root, account);
    if std::fs::symlink_metadata(&path).is_ok_and(|m| !m.is_file()) {
        return Err(format!("{}: not a plain file", path.display()));
    }
    let mut doc = read(&path)?;
    let before = doc.clone();
    for ((game, name), c) in changes {
        change(&mut doc, *game, name, c)?;
    }
    if doc == before {
        return Ok(());
    }
    let text = vdf::write(&doc);
    if vdf::parse(&text).ok().as_ref() != Some(&doc) {
        return Err(format!("{}: could not be written back unchanged", path.display()));
    }
    let failed = |e: std::io::Error| format!("{}: {e}", path.display());
    std::fs::create_dir_all(base(root, account)).map_err(failed)?;
    crate::steam_settings::write_vdf_atomic(&path, text.as_bytes()).map_err(failed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicU32, Ordering};

    const ME: u32 = 1234;
    const KNOWN: &str = "20240101120000_1.jpg";
    const NEW: &str = "20250101120000_1.jpg";

    /// A made-up Steam folder.
    struct Fake(PathBuf);

    impl Drop for Fake {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// Two games, a name for one that isn't from Steam, and fields nobody here knows.
    const LIST: &str = "\"Screenshots\"\n{\n\t\"shortcutnames\"\n\t{\n\t\t\"15000000000000000000\"\t\t\"My \\\"Game\\\"\"\n\t}\n\t\"440\"\n\t{\n\t\t\"7\"\n\t\t{\n\t\t\t\"type\"\t\t\"1\"\n\t\t\t\"filename\"\t\t\"440/screenshots/20240101120000_1.jpg\"\n\t\t\t\"thumbnail\"\t\t\"440/screenshots/thumbnails/20240101120000_1.jpg\"\n\t\t\t\"width\"\t\t\"1920\"\n\t\t\t\"height\"\t\t\"1080\"\n\t\t\t\"creation\"\t\t\"1704110400\"\n\t\t\t\"caption\"\t\t\"Old caption\"\n\t\t\t\"Permissions\"\t\t\"4\"\n\t\t\t\"hscreenshot\"\t\t\"777\"\n\t\t\t\"publishedfileid\"\t\t\"888\"\n\t\t\t\"somethingnew\"\t\t\"C:\\\\keep me\"\n\t\t}\n\t}\n\t\"570\"\n\t{\n\t\t\"0\"\n\t\t{\n\t\t\t\"filename\"\t\t\"570/screenshots/gone.jpg\"\n\t\t}\n\t}\n}\n\"other\"\n{\n\t\"a\"\t\t\"b\"\n}\n";

    fn fake(list: Option<&str>) -> Fake {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let root = std::env::temp_dir().join(format!("aurora-shots-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        let _ = fs::remove_dir_all(&root);
        let dir = folder(&root, ME).join("440/screenshots");
        fs::create_dir_all(dir.join("thumbnails")).unwrap();
        fs::write(dir.join(KNOWN), b"known").unwrap();
        fs::write(dir.join("thumbnails").join(KNOWN), b"t").unwrap();
        fs::write(dir.join(NEW), b"not in the list").unwrap();
        fs::write(dir.join("notes.txt"), b"not a picture").unwrap();
        if let Some(list) = list {
            fs::write(list_file(&root, ME), list).unwrap();
        }
        Fake(root)
    }

    fn shot(f: &Fake, name: &str) -> Shot {
        list(&f.0, ME).into_iter().find(|s| s.name == name).unwrap()
    }

    fn note(caption: &str) -> Change {
        let note = Note { caption: caption.into(), spoiler: true, visibility: Visibility::Private, published: Some(5), handle: Some(6) };
        let was = Note { caption: "Old caption".into(), visibility: Visibility::Friends, published: Some(888), handle: Some(777), ..Default::default() };
        Change::Note { was, note, created: 1_735_732_800, width: 800, height: 600 }
    }

    fn changes<const N: usize>(list: [(u64, &str, Change); N]) -> BTreeMap<(u64, String), Change> {
        list.into_iter().map(|(game, name, c)| ((game, name.to_string()), c)).collect()
    }

    #[test]
    fn lists_what_steam_knows_and_what_it_does_not() {
        let f = fake(Some(LIST));
        assert_eq!(list(&f.0, ME).len(), 2, "pictures only");
        let k = shot(&f, KNOWN);
        assert_eq!((k.game, k.created, k.bytes, k.uploaded()), (440, 1_704_110_400, 5, true));
        assert_eq!(k.note, Note { caption: "Old caption".into(), spoiler: false, visibility: Visibility::Friends, published: Some(888), handle: Some(777) });
        assert!(k.thumbnail.is_some() && k.shortcut.is_none());
        let new = shot(&f, NEW);
        assert_eq!(new.note, Note::default());
        assert_eq!(new.note.visibility, Visibility::Private);
        assert!(new.created > 0 && !new.uploaded() && new.thumbnail.is_none());
        assert!(list(&f.0, 1).is_empty(), "nothing of another account");
        // A game that isn't from Steam has a long id and its name in the list.
        let dir = folder(&f.0, ME).join("15000000000000000000/screenshots");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("a.png"), b"x").unwrap();
        assert_eq!(shot(&f, "a.png").shortcut.as_deref(), Some("My \"Game\""));
        let app = |game| Shot { game, ..Default::default() }.app();
        assert_eq!((shot(&f, "a.png").app(), k.app(), app(0x8000_0007), app(0)), (None, Some(440), None, None));
    }

    #[cfg(unix)]
    #[test]
    fn follows_no_links() {
        let f = fake(None);
        let elsewhere = f.0.join("elsewhere/screenshots");
        fs::create_dir_all(&elsewhere).unwrap();
        fs::write(elsewhere.join("a.jpg"), b"x").unwrap();
        let (remote, dir) = (folder(&f.0, ME), folder(&f.0, ME).join("440/screenshots"));
        std::os::unix::fs::symlink(elsewhere.join("a.jpg"), dir.join("link.jpg")).unwrap();
        std::os::unix::fs::symlink(f.0.join("elsewhere"), remote.join("570")).unwrap();
        fs::create_dir_all(remote.join("730")).unwrap();
        std::os::unix::fs::symlink(&elsewhere, remote.join("730/screenshots")).unwrap();
        assert_eq!(list(&f.0, ME).len(), 2);
        // Nor does it write through one.
        std::os::unix::fs::symlink(f.0.join("precious"), list_file(&f.0, ME)).unwrap();
        assert!(write(&f.0, ME, &changes([(440, NEW, note("Hi"))])).is_err());
        assert!(!f.0.join("precious").exists());
    }

    #[test]
    fn a_change_touches_nothing_else() {
        let f = fake(Some(LIST));
        // Steam's own form comes out byte for byte.
        assert_eq!(vdf::write(&vdf::parse(LIST).unwrap()), LIST);
        write(&f.0, ME, &changes([(440, KNOWN, note("New \"quoted\"\ncaption\\"))])).unwrap();
        let k = shot(&f, KNOWN);
        assert_eq!((k.note.caption.as_str(), k.note.spoiler, k.note.visibility), ("New \"quoted\" caption\\", true, Visibility::Private));
        assert_eq!((k.note.published, k.note.handle), (Some(5), Some(6)));
        let text = fs::read_to_string(list_file(&f.0, ME)).unwrap();
        let expected = LIST
            .replace("Old caption", "New \\\"quoted\\\" caption\\\\")
            .replace("\"Permissions\"\t\t\"4\"", "\"Permissions\"\t\t\"2\"")
            .replace("\"777\"", "\"6\"")
            .replace("\"888\"", "\"5\"")
            .replace("\"C:\\\\keep me\"\n", "\"C:\\\\keep me\"\n\t\t\t\"spoiler\"\t\t\"1\"\n");
        assert_eq!(text, expected);
        // The same change again writes nothing.
        fs::remove_file(list_file(&f.0, ME)).unwrap();
        fs::write(list_file(&f.0, ME), &expected).unwrap();
        let before = fs::metadata(list_file(&f.0, ME)).unwrap().modified().unwrap();
        write(&f.0, ME, &changes([(440, KNOWN, note("New \"quoted\" caption\\"))])).unwrap();
        assert_eq!(fs::metadata(list_file(&f.0, ME)).unwrap().modified().unwrap(), before);
    }

    #[test]
    fn a_new_picture_gets_an_entry_and_a_deleted_one_loses_it() {
        for start in [Some(LIST), None] {
            let f = fake(start);
            write(&f.0, ME, &changes([(440, NEW, note("Hi"))])).unwrap();
            let n = shot(&f, NEW);
            assert_eq!((n.note.caption.as_str(), n.created), ("Hi", 1_735_732_800));
            let doc = read(&list_file(&f.0, ME)).unwrap();
            let entries = doc.path(&["screenshots", "440"]).unwrap();
            // The next number after the ones that are there.
            let e = entries.obj(if start.is_some() { "8" } else { "0" }).unwrap();
            assert_eq!((e.str("gameid"), e.u64("width"), e.str("thumbnail")), (Some("440"), Some(800), Some("440/screenshots/thumbnails/20250101120000_1.jpg")));
            write(&f.0, ME, &changes([(440, NEW, Change::Deleted), (999, "x.jpg", Change::Deleted)])).unwrap();
            if let Some(start) = start {
                assert_eq!(fs::read_to_string(list_file(&f.0, ME)).unwrap(), start, "as it was");
            }
            assert_eq!(shot(&f, NEW).note, Note::default());
        }
    }

    #[test]
    fn what_steam_wrote_while_a_change_waited_stays() {
        // A picture was entered while Steam ran, and Steam entered it as well.
        let f = fake(Some(LIST));
        let new = Change::New { created: 5, width: 800, height: 600 };
        write(&f.0, ME, &changes([(440, KNOWN, new.clone())])).unwrap();
        assert_eq!(fs::read_to_string(list_file(&f.0, ME)).unwrap(), LIST);
        write(&f.0, ME, &changes([(440, NEW, new)])).unwrap();
        assert_eq!((shot(&f, NEW).created, shot(&f, NEW).note), (5, Note::default()), "one that Steam doesn't know gets its entry");
        // An upload from here. Steam's list has the caption that was given there meanwhile.
        let was = Note { caption: "a".into(), visibility: Visibility::Friends, ..Default::default() };
        let ours = Note { caption: "b".into(), spoiler: true, visibility: Visibility::Public, published: Some(5), handle: Some(6) };
        assert_eq!(ours.over(&was, &was), ours);
        assert_eq!(ours.over(&was, &Note { caption: "c".into(), ..was.clone() }), Note { caption: "c".into(), ..ours.clone() });
        // The same picture was uploaded by Steam: its numbers and all that goes with them.
        let theirs = Note { caption: "a".into(), visibility: Visibility::Unlisted, published: Some(7), handle: Some(8), ..Default::default() };
        assert_eq!(ours.over(&was, &theirs), theirs);
    }

    #[test]
    fn never_replaces_a_list_it_cannot_read() {
        for broken in ["\"Screenshots\" { \"broken", "\"Screenshots\"\t\"text\"", "\"Screenshots\"\n{\n\t\"440\"\t\t\"text\"\n}\n"] {
            let f = fake(Some(broken));
            assert!(write(&f.0, ME, &changes([(440, NEW, note("Hi"))])).is_err());
            assert_eq!(fs::read_to_string(list_file(&f.0, ME)).unwrap(), broken);
            assert_eq!(list(&f.0, ME).len(), 2, "the pictures are shown all the same");
        }
    }

    #[test]
    fn a_picture_is_known_by_its_place() {
        let root = Path::new("/steam");
        let at = |path: &str| place(root, ME, Path::new(path));
        assert_eq!(at("/steam/userdata/1234/760/remote/440/screenshots/a.jpg"), Some((440, "a.jpg".into())));
        for other in ["/steam/userdata/1/760/remote/440/screenshots/a.jpg", "/steam/userdata/1234/760/remote/440/a.jpg", "/steam/userdata/1234/760/remote/440/screenshots/a.txt", "/steam/userdata/1234/760/remote/440/screenshots/thumbnails/a.jpg"] {
            assert_eq!(at(other), None, "{other}");
        }
    }

    #[test]
    fn the_two_numberings_of_visibility_are_kept_apart() {
        for (i, v) in Visibility::ALL.into_iter().enumerate() {
            assert_eq!((Visibility::from_ucm(v.ucm().into()), Visibility::from_published(i as u32)), (v, v));
        }
        assert_eq!((Visibility::Private.ucm(), Visibility::Friends.ucm(), Visibility::from_published(1)), (2, 4, Visibility::Friends));
        assert_eq!((Visibility::from_ucm(0), Visibility::from_published(9)), (Visibility::Private, Visibility::Private), "what isn't known isn't public");
    }
}
