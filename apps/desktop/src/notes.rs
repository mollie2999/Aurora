//! The player's notes: one text file per game, in `notes/` of Aurora's folder.
//! The page of a game and the overlay write in the same text.

use model::AppId;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub type SharedNotes = Arc<Mutex<Notes>>;

/// A note is written once nothing was typed for this long.
const REST: Duration = Duration::from_secs(1);
/// After a failure, the next try comes later.
const RETRY: Duration = Duration::from_secs(60);

#[derive(Default)]
pub struct Notes {
    /// Without a folder the notes stay in memory (demo mode, tests).
    folder: Option<PathBuf>,
    read: HashMap<AppId, Note>,
}

#[derive(Default)]
struct Note {
    text: String,
    /// When to write it.
    due: Option<Instant>,
    /// Why the file couldn't be read. It is left alone.
    locked: Option<String>,
}

impl Notes {
    pub fn in_folder(folder: PathBuf) -> Self {
        Self { folder: Some(folder), ..Self::default() }
    }

    fn note(&mut self, app: AppId) -> &mut Note {
        let folder = &self.folder;
        self.read.entry(app).or_insert_with(|| {
            let Some(folder) = folder else { return Note::default() };
            match std::fs::read(folder.join(format!("{app}.txt"))) {
                Ok(bytes) => Note { text: String::from_utf8_lossy(&bytes).into_owned(), ..Note::default() },
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Note::default(),
                Err(e) => {
                    tracing::warn!("couldn't read the note for {app}, so it can't be changed: {e}");
                    Note { locked: Some(e.to_string()), ..Note::default() }
                }
            }
        })
    }

    /// The text of a game's note. After a change, call [`changed`](Self::changed).
    pub fn text(&mut self, app: AppId) -> &mut String {
        &mut self.note(app).text
    }

    /// Why the note can't be shown nor changed, for the place where its text would be.
    pub fn locked(&mut self, app: AppId) -> Option<String> {
        self.note(app).locked.as_ref().map(|error| i18n::t!("Aurora can't read this note, so it can't be changed here: {error}", error = error))
    }

    /// The text was edited: it is written soon.
    pub fn changed(&mut self, app: AppId, ctx: &egui::Context) {
        self.note(app).due = Some(Instant::now() + REST);
        ctx.request_repaint_after(REST);
    }

    /// Write what has rested long enough, or everything with `all`.
    pub fn write(&mut self, all: bool) {
        let now = Instant::now();
        for (app, note) in &mut self.read {
            if !note.due.is_some_and(|due| all || due <= now) {
                continue;
            }
            let Some(folder) = self.folder.as_ref().filter(|_| note.locked.is_none()) else {
                note.due = None;
                continue;
            };
            let path = folder.join(format!("{app}.txt"));
            note.due = match client::store::write_private(&path, note.text.as_bytes()) {
                Ok(()) => None,
                Err(e) => {
                    tracing::warn!("couldn't write the note for {app}: {e}");
                    Some(now + RETRY)
                }
            };
        }
    }

    /// A note that the page of the game kept in the library's settings, before
    /// there was one place for both. Returns whether its text is in the file
    /// now. If it is there already, it isn't added a second time.
    pub fn take_in(&mut self, app: AppId, other: &str) -> bool {
        let note = self.note(app);
        let (have, add) = (note.text.trim(), other.trim());
        // In whole lines: "level 1" is not in "level 12".
        let holds = |text: &str, part: &str| part.is_empty() || format!("\n{text}\n").contains(&format!("\n{part}\n"));
        if !holds(have, add) {
            note.text = if holds(add, have) { other.to_owned() } else { format!("{}\n\n{other}", note.text.trim_end()) };
            note.due = Some(Instant::now());
            self.write(false);
        }
        self.folder.is_some() && self.read.get(&app).is_some_and(|n| n.due.is_none() && n.locked.is_none())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("aurora-notes-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_change_is_written_once_the_typing_rests() {
        let dir = folder("rest");
        let mut notes = Notes::in_folder(dir.clone());
        *notes.text(620) = "cake".into();
        notes.changed(620, &egui::Context::default());
        notes.write(false);
        assert!(!dir.join("620.txt").exists(), "a second hasn't passed");
        notes.write(true);
        assert_eq!(std::fs::read_to_string(dir.join("620.txt")).unwrap(), "cake");
        assert_eq!(Notes::in_folder(dir.clone()).text(620), "cake");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn two_notes_of_a_game_are_both_kept_once() {
        let dir = folder("both");
        std::fs::write(dir.join("620.txt"), "from the overlay\n").unwrap();
        for _ in 0..2 {
            // The second time stands for a crash before the settings were saved.
            let mut notes = Notes::in_folder(dir.clone());
            assert!(notes.take_in(620, "from the page"));
            assert_eq!(notes.text(620), "from the overlay\n\nfrom the page");
        }
        let mut notes = Notes::in_folder(dir.clone());
        assert!(notes.take_in(620, "from the overlay"), "a part of it");
        assert!(notes.take_in(440, "only the page"));
        assert_eq!(notes.text(620), "from the overlay\n\nfrom the page");
        assert_eq!(notes.text(440), "only the page");
        // The letters of a short note can be in the other one by chance.
        std::fs::write(dir.join("730.txt"), "level 12: bring fire arrows").unwrap();
        assert!(notes.take_in(730, "level 1"));
        assert_eq!(notes.text(730), "level 12: bring fire arrows\n\nlevel 1");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_note_that_cannot_be_kept_stays_where_it_was() {
        // Without a folder.
        let mut notes = Notes::default();
        assert!(!notes.take_in(620, "page"));
        assert_eq!(notes.text(620), "page");
        // A file that can't be read (here it is a folder) isn't written over.
        let dir = folder("locked");
        std::fs::create_dir(dir.join("620.txt")).unwrap();
        let mut notes = Notes::in_folder(dir.clone());
        assert!(!notes.take_in(620, "page"));
        assert!(notes.locked(620).is_some() && notes.locked(440).is_none());
        notes.changed(620, &egui::Context::default());
        notes.write(true);
        assert!(dir.join("620.txt").is_dir());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
