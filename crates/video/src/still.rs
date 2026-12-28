//! Small pictures out of recordings, for lists and time lines.
//!
//! One thread makes them with the system's `ffmpeg`, the one that was asked for
//! last before the others. A picture is the first one of its piece: that is the
//! only one that can be had without decoding what stands before it.

use crate::export::{concat, program};
use egui::{ColorImage, Context, TextureHandle, TextureOptions};
use local::recordings::{Piece, Pieces, Video};
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};

const WIDTH: u32 = 480;
/// What waits to be made. Older wishes are dropped: whoever still needs one asks again.
const QUEUE: usize = 24;
/// Pictures that are kept. One takes half a megabyte.
const KEPT: usize = 120;

/// A piece of a video, by the folder of the video and its place there. The
/// place isn't known before the pieces are read, so a time stands for it.
type Key = (PathBuf, u64);

/// Pieces of 3 s are usual. Two times within 2 s can still lie in two of them.
const STEP: u64 = 2000;

struct State {
    wanted: Vec<(Key, Video)>,
    /// None for one that can't be made. The number says when it was last looked at.
    made: HashMap<Key, (Option<TextureHandle>, u64)>,
    looks: u64,
}

struct Shared {
    state: Mutex<State>,
    more: Condvar,
    ctx: Context,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// The pictures that were made. Dropping it ends the thread.
pub struct Stills(Arc<Shared>);

#[derive(Clone)]
pub enum Still {
    Waiting,
    Missing,
    There(TextureHandle),
}

impl Stills {
    pub fn new(ctx: &Context) -> Self {
        let state = State { wanted: Vec::new(), made: HashMap::new(), looks: 0 };
        let shared = Arc::new(Shared { state: Mutex::new(state), more: Condvar::new(), ctx: ctx.clone() });
        let weak = Arc::downgrade(&shared);
        if let Err(e) = std::thread::Builder::new().name("recording-stills".into()).spawn(move || work(weak)) {
            tracing::warn!("pictures of recordings: {e}");
        }
        Self(shared)
    }

    /// The picture for a time of the session that `video` belongs to.
    pub fn get(&self, video: &Video, time: u64) -> Still {
        let key = (video.dir.clone(), time.clamp(video.from, video.to) / STEP);
        let mut st = self.0.lock();
        st.looks += 1;
        let now = st.looks;
        if let Some(made) = st.made.get_mut(&key) {
            made.1 = now;
            return made.0.clone().map_or(Still::Missing, Still::There);
        }
        match st.wanted.iter().position(|w| w.0 == key) {
            // It goes to the end, where the next one is taken.
            Some(at) => {
                let again = st.wanted.remove(at);
                st.wanted.push(again);
            }
            None => st.wanted.push((key, video.clone())),
        }
        let over = st.wanted.len().saturating_sub(QUEUE);
        st.wanted.drain(..over);
        drop(st);
        self.0.more.notify_one();
        Still::Waiting
    }
}

fn work(shared: Weak<Shared>) {
    // Several pictures of a video follow each other.
    let mut last: Option<(PathBuf, Option<Pieces>)> = None;
    let mut done: HashMap<PathBuf, TextureHandle> = HashMap::new();
    loop {
        let Some(sh) = shared.upgrade() else { return };
        let next = {
            let mut st = sh.lock();
            if st.wanted.is_empty() {
                st = sh.more.wait_timeout(st, std::time::Duration::from_millis(500)).map(|r| r.0).unwrap_or_else(|e| e.into_inner().0);
            }
            st.wanted.last().cloned()
        };
        let Some((key, video)) = next else { continue };
        if last.as_ref().is_none_or(|l| l.0 != video.dir) {
            last = Some((video.dir.clone(), video.pieces().ok().map(|p| p.0)));
        }
        let second = video.second(key.1 * STEP);
        let piece = last.as_ref().and_then(|l| l.1.as_ref()).and_then(|p| Some((p, p.list.iter().rev().find(|x| x.start <= second).or(p.list.first())?)));
        let texture = piece.and_then(|(pieces, piece)| {
            if let Some(there) = done.get(&piece.path) {
                return Some(there.clone());
            }
            let image = picture(pieces, piece, video.size)?;
            let texture = sh.ctx.load_texture("recording-still", image, TextureOptions::LINEAR);
            done.insert(piece.path.clone(), texture.clone());
            Some(texture)
        });
        let mut st = sh.lock();
        st.wanted.retain(|w| w.0 != key);
        let now = st.looks;
        st.made.insert(key, (texture, now));
        if st.made.len() > KEPT {
            let mut looks: Vec<u64> = st.made.values().map(|m| m.1).collect();
            looks.sort_unstable();
            let old = looks[KEPT / 4];
            st.made.retain(|_, m| m.1 > old);
            drop(st);
            done.clear();
        }
        sh.ctx.request_repaint();
    }
}

fn picture(pieces: &Pieces, piece: &Piece, (w, h): (u32, u32)) -> Option<ColorImage> {
    if w == 0 || h == 0 {
        return None;
    }
    let (wide, high) = (WIDTH, (WIDTH * h / w).max(2));
    let out = program()?
        .args(["-i", &concat(pieces, std::slice::from_ref(piece))?, "-frames:v", "1", "-vf", &format!("scale={wide}:{high}"), "-pix_fmt", "rgba", "-f", "rawvideo", "pipe:1"])
        .current_dir(pieces.init.parent()?)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    (out.stdout.len() == (wide * high * 4) as usize).then(|| ColorImage::from_rgba_unmultiplied([wide as usize, high as usize], &out.stdout))
}

/// The whole picture at a second, as large as it was recorded: width, height and
/// three bytes for each point. It takes as long as decoding up to three seconds does.
pub fn whole(video: &Video, second: f64) -> Option<(u32, u32, Vec<u8>)> {
    let (pieces, _) = video.pieces().ok()?;
    let (w, h) = video.size;
    let out = program()?
        .args(["-seek_timestamp", "1", "-ss", &format!("{second:.3}"), "-i", &concat(&pieces, pieces.between(second, second + 0.5))?])
        .args(["-frames:v", "1", "-pix_fmt", "rgb24", "-f", "rawvideo", "pipe:1"])
        .current_dir(&video.dir)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    (w > 0 && h > 0 && out.stdout.len() as u64 == u64::from(w) * u64::from(h) * 3).then_some((w, h, out.stdout))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export::tests::recording;

    #[test]
    fn a_time_of_a_recording_has_a_picture() {
        let Some(dir) = recording("still", 8, 2) else { return };
        let video = local::recordings::list(&dir)[0].sessions[0].videos[0].clone();
        assert_eq!(video.from, 6000, "the first two pieces are gone");
        let stills = Stills::new(&Context::default());
        let get = |time: u64| {
            for _ in 0..200 {
                match stills.get(&video, time) {
                    Still::Waiting => std::thread::sleep(std::time::Duration::from_millis(25)),
                    done => return done,
                }
            }
            panic!("no picture after 5 s");
        };
        let Still::There(first) = get(6500) else { panic!("no picture") };
        assert_eq!(first.size(), [480, 270]);
        let (w, h, all) = whole(&video, 7.2).unwrap();
        assert_eq!((w, h, all.len()), (1280, 720, 1280 * 720 * 3));
        assert!(whole(&video, 2.0).is_none() && whole(&video, 90.0).is_none(), "nothing is there");
        let Still::There(same) = get(0) else { panic!("no picture") };
        assert_eq!(first.id(), same.id(), "the first one there is for what is gone");
        let mut gone = video.clone();
        gone.dir = dir.join("video/none");
        assert!(matches!(
            std::iter::repeat_with(|| { std::thread::sleep(std::time::Duration::from_millis(25)); stills.get(&gone, 7000) }).take(200).find(|s| !matches!(s, Still::Waiting)),
            Some(Still::Missing)
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
