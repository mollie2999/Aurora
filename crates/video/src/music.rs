//! Plays the files of a soundtrack: `ffmpeg` decodes one file to samples and
//! PulseAudio/PipeWire plays them. The files need no index, so a seek starts
//! `ffmpeg` again at the new place.

use crate::ffdec;
use crate::pulse::Output;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

const RATE: u32 = 48_000;
const CHANNELS: u16 = 2;
/// Frames read at once: 21 ms.
const CHUNK: usize = 1024;

pub fn available() -> bool {
    ffdec::available()
}

/// What a file says about itself.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Tags {
    pub disc: Option<u32>,
    pub number: Option<u32>,
    pub title: String,
    pub seconds: f64,
}

/// Read the tags of a file with `ffprobe`, which comes with `ffmpeg`.
pub fn tags(file: &Path) -> Option<Tags> {
    let (bin, _) = ffdec::ffmpeg()?;
    let probe = bin.strip_suffix("ffmpeg").map_or_else(|| "ffprobe".to_owned(), |dir| format!("{dir}ffprobe"));
    let out = Command::new(probe)
        .args(["-v", "error", "-show_entries", "format=duration:format_tags:stream_tags", "-of", "default=noprint_wrappers=1", "-i"])
        .arg(file)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    out.status.success().then(|| read_tags(&String::from_utf8_lossy(&out.stdout)))
}

/// Lines such as `duration=115.2` and `TAG:track=3/12`. Ogg has the tags on the
/// stream, other formats on the file.
fn read_tags(text: &str) -> Tags {
    let mut tags = Tags::default();
    // "3/12" is the third of twelve.
    let number = |v: &str| v.split('/').next().and_then(|n| n.trim().parse().ok()).filter(|n| *n > 0);
    for (key, value) in text.lines().filter_map(|l| l.split_once('=')) {
        match key.trim_start_matches("TAG:").to_ascii_lowercase().as_str() {
            "duration" => tags.seconds = value.parse().unwrap_or(tags.seconds),
            "track" | "tracknumber" => tags.number = number(value).or(tags.number),
            "disc" | "discnumber" => tags.disc = number(value).or(tags.disc),
            "title" if !value.trim().is_empty() => tags.title = value.trim().to_owned(),
            _ => {}
        }
    }
    tags
}

struct State {
    file: Option<PathBuf>,
    from: f64,
    /// Goes up with every file and seek.
    turn: u64,
    playing: bool,
    volume: f32,
    position: f64,
    ended: bool,
    error: Option<String>,
    quit: bool,
}

struct Inner {
    state: Mutex<State>,
    wake: Condvar,
}

/// A player for one file at a time, with a thread of its own.
pub struct Music(Arc<Inner>);

impl Music {
    /// `news` is called when a file ends or can't be played.
    pub fn new(news: impl Fn() + Send + 'static) -> Self {
        let state = State { file: None, from: 0.0, turn: 0, playing: false, volume: 1.0, position: 0.0, ended: false, error: None, quit: false };
        let inner = Arc::new(Inner { state: Mutex::new(state), wake: Condvar::new() });
        let own = inner.clone();
        if let Err(e) = std::thread::Builder::new().name("music".into()).spawn(move || own.run(&news)) {
            inner.lock().error = Some(e.to_string());
        }
        Self(inner)
    }

    pub fn play(&self, file: PathBuf) {
        self.change(|s| {
            (s.file, s.from, s.position, s.ended, s.error, s.playing) = (Some(file), 0.0, 0.0, false, None, true);
            s.turn += 1;
        });
    }

    pub fn seek(&self, seconds: f64) {
        self.change(|s| {
            (s.from, s.position, s.ended) = (seconds.max(0.0), seconds.max(0.0), false);
            s.turn += 1;
        });
    }

    pub fn set_playing(&self, on: bool) {
        self.change(|s| s.playing = on);
    }

    /// 0 to 1.
    pub fn set_volume(&self, volume: f32) {
        self.change(|s| s.volume = volume.clamp(0.0, 1.0));
    }

    /// Seconds from the beginning of the file.
    pub fn position(&self) -> f64 {
        self.0.lock().position
    }

    /// The file came to its end since the last call.
    pub fn take_ended(&self) -> bool {
        std::mem::take(&mut self.0.lock().ended)
    }

    pub fn take_error(&self) -> Option<String> {
        self.0.lock().error.take()
    }

    fn change(&self, f: impl FnOnce(&mut State)) {
        f(&mut self.0.lock());
        self.0.wake.notify_all();
    }
}

impl Drop for Music {
    fn drop(&mut self) {
        self.change(|s| s.quit = true);
    }
}

/// Kills `ffmpeg` when the thread is done with it.
struct Decoder(Child);

impl Drop for Decoder {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn decoder(file: &Path, from: f64) -> Result<Decoder, String> {
    let (bin, _) = ffdec::ffmpeg().ok_or("FFmpeg isn't installed")?;
    let child = Command::new(bin)
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-ss", &format!("{from:.3}"), "-i"])
        .arg(file)
        .args(["-map", "0:a:0", "-ac", &CHANNELS.to_string(), "-ar", &RATE.to_string(), "-f", "f32le", "pipe:1"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    child.map(Decoder).map_err(|e| e.to_string())
}

/// As many whole samples as there are, up to the size of `buffer`. Empty at the end.
fn read_samples(from: &mut impl Read, buffer: &mut [u8]) -> Vec<f32> {
    let mut got = 0;
    while got < buffer.len() {
        match from.read(&mut buffer[got..]) {
            Ok(0) => break,
            Ok(n) => got += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    buffer[..got].chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect()
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn run(&self, news: &impl Fn()) {
        let mut done = 0;
        loop {
            let (file, from, turn) = {
                let mut s = self.lock();
                loop {
                    if s.quit {
                        return;
                    }
                    if let Some(file) = s.file.clone().filter(|_| s.turn != done) {
                        break (file, s.from, s.turn);
                    }
                    s = self.wake.wait(s).unwrap_or_else(|e| e.into_inner());
                }
            };
            done = turn;
            let result = self.sound(&file, from, turn);
            let mut s = self.lock();
            if s.turn == turn && !s.quit {
                match result {
                    Ok(ended) => s.ended = ended,
                    Err(e) => {
                        tracing::warn!("music: {}: {e}", file.display());
                        s.error = Some(e);
                    }
                }
                drop(s);
                news();
            }
        }
    }

    /// Play one file from one place on. `false`: something else is to be played.
    fn sound(&self, file: &Path, from: f64, turn: u64) -> Result<bool, String> {
        let mut decoder = decoder(file, from)?;
        let mut samples = decoder.0.stdout.take().ok_or("FFmpeg gave no sound")?;
        let mut out = Output::named(RATE, CHANNELS, c"Music")?;
        let mut buffer = vec![0; CHUNK * CHANNELS as usize * 4];
        let (mut running, mut heard, mut ended) = (false, false, None::<std::time::Instant>);
        loop {
            {
                let mut s = self.lock();
                if s.quit || s.turn != turn {
                    return Ok(false);
                }
                if !s.playing {
                    if std::mem::take(&mut running) {
                        out.stop()?;
                    }
                    drop(self.wake.wait_timeout(s, Duration::from_millis(500)));
                    continue;
                }
                out.set_volume(s.volume)?;
                s.position = from + out.played()?;
            }
            if !std::mem::replace(&mut running, true) {
                out.start()?;
            }
            if let Some(end) = ended {
                // What was written is heard in a tenth of a second. A server that
                // counts its own delay for ever does not keep the next file waiting.
                if out.queued()? == 0 || end.elapsed() > Duration::from_millis(500) {
                    // A file without a single sample is no music.
                    return if heard { Ok(true) } else { Err("No sound in this file".into()) };
                }
                out.wait(20);
            } else if (out.free()? as usize) < CHUNK {
                out.wait(10);
            } else {
                let chunk = read_samples(&mut samples, &mut buffer);
                ended = (chunk.len() < CHUNK * CHANNELS as usize).then(std::time::Instant::now);
                heard |= !chunk.is_empty();
                out.write(&chunk)?;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_are_read_wherever_a_format_has_them() {
        let mp3 = read_tags("duration=115.200000\nTAG:title=Overture = Reprise\nTAG:track=3/12\nTAG:disc=1/2\n");
        assert_eq!(mp3, Tags { disc: Some(1), number: Some(3), title: "Overture = Reprise".into(), seconds: 115.2 });
        let ogg = read_tags("TAG:TITLE=Coda\nTAG:TRACKNUMBER=07\nTAG:DISCNUMBER=0\nduration=N/A\n");
        assert_eq!(ogg, Tags { disc: None, number: Some(7), title: "Coda".into(), seconds: 0.0 });
    }

    #[test]
    fn a_short_read_is_the_end() {
        let bytes: Vec<u8> = [0.5f32, -0.5, 1.0].iter().flat_map(|f| f.to_le_bytes()).chain([1, 2]).collect();
        let mut from = bytes.as_slice();
        assert_eq!(read_samples(&mut from, &mut [0; 8]), [0.5, -0.5]);
        assert_eq!(read_samples(&mut from, &mut [0; 8]), [1.0]);
        assert!(read_samples(&mut from, &mut [0; 8]).is_empty());
    }

    /// A file with 2 seconds of sound and tags.
    fn tone(name: &str) -> Option<PathBuf> {
        let file = std::env::temp_dir().join(format!("aurora-music-{name}-{}.flac", std::process::id()));
        let made = Command::new(&ffdec::ffmpeg()?.0)
            .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "sine=frequency=440:duration=2:sample_rate=44100"])
            .args(["-metadata", "title=Test Tone", "-metadata", "track=4", "-metadata", "disc=2"])
            .arg(&file)
            .status();
        made.is_ok_and(|s| s.success()).then_some(file)
    }

    #[test]
    fn ffmpeg_makes_samples_of_a_file_from_any_place() {
        if !available() {
            return;
        }
        let Some(file) = tone("samples") else { return };
        if let Some(tags) = tags(&file) {
            assert_eq!((tags.title.as_str(), tags.number, tags.disc), ("Test Tone", Some(4), Some(2)));
            assert!((tags.seconds - 2.0).abs() < 0.1);
        }
        let seconds = |from: f64| {
            let mut decoder = decoder(&file, from).unwrap();
            let mut all = Vec::new();
            decoder.0.stdout.take().unwrap().read_to_end(&mut all).unwrap();
            all.len() as f64 / 4.0 / f64::from(CHANNELS) / f64::from(RATE)
        };
        assert!((seconds(0.0) - 2.0).abs() < 0.1 && (seconds(1.5) - 0.5).abs() < 0.1);
        let _ = std::fs::remove_file(&file);
    }

    /// Needs a sound server, and is heard.
    #[test]
    #[ignore]
    fn a_file_is_played_to_its_end_with_a_pause_and_a_seek() {
        let file = tone("heard").expect("ffmpeg");
        let (tell, told) = std::sync::mpsc::channel();
        let music = Music::new(move || tell.send(()).unwrap());
        let wait = |ms| std::thread::sleep(Duration::from_millis(ms));
        music.set_volume(0.2);
        music.play(file.clone());
        wait(700);
        let at = music.position();
        assert!(at > 0.2 && at < 0.9, "{at}");
        music.set_playing(false);
        wait(300);
        let paused = music.position();
        wait(300);
        assert_eq!(music.position(), paused);
        music.seek(1.5);
        music.set_playing(true);
        told.recv_timeout(Duration::from_secs(3)).unwrap();
        assert!(music.take_ended() && !music.take_ended());
        assert!((music.position() - 2.0).abs() < 0.2, "{}", music.position());
        music.play(std::env::temp_dir());
        told.recv_timeout(Duration::from_secs(3)).unwrap();
        assert!(music.take_error().is_some() && !music.take_ended());
        let _ = std::fs::remove_file(&file);
    }
}
