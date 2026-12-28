//! Makes a video file of a part of a recording, with the system's `ffmpeg`.
//!
//! Without another size the pictures are copied as they are. A file can only
//! begin with a picture that stands for itself, so what lies between that one
//! and the beginning of the part is in the file too. It is marked as not to be
//! shown, which most players go by.
//!
//! The pieces are given to ffmpeg one by one instead of the manifest: it goes
//! by the manifest's numbers and loses the place when the oldest pieces are gone.

use local::recordings::{Piece, Pieces, Recording, Video};
use std::io::{BufRead, BufReader, ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

/// Pieces of the picture in one call, usually 15 minutes. A longer part is made in
/// several steps. ffmpeg opens all of them at once with those of the sound, and
/// many systems let a program open 1024 files. Windows takes 32767 characters.
const MOST_PIECES: usize = 300;
/// How the files begin that aren't done yet. The number of the program follows.
const HALF: &str = ".aurora-export-";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Codec {
    H264,
    H265,
}

/// What the pictures are made into.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Encode {
    pub size: (u32, u32),
    /// 0 to leave it.
    pub fps: u32,
    pub kbps: u32,
    pub codec: Codec,
}

/// A stretch of one video, in seconds on the clock of its pieces.
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub video: Video,
    pub from: f64,
    pub to: f64,
}

/// The parts of the videos that lie between two times of the whole time line.
pub fn parts(r: &Recording, start: u64, end: u64) -> Vec<Part> {
    let mut out = Vec::new();
    for (n, s) in r.sessions.iter().enumerate() {
        let begin = r.begin(n);
        let time = |at: u64| at.clamp(begin, begin + s.length) - begin + s.skip;
        let (a, b) = (time(start), time(end));
        for v in &s.videos {
            let (from, to) = (a.max(v.from), b.min(v.to));
            if from < to {
                out.push(Part { video: v.clone(), from: v.second(from), to: v.second(to) });
            }
        }
    }
    out
}

/// Whether the parts can follow each other in one file without being encoded anew.
pub fn alike(parts: &[Part]) -> bool {
    parts.windows(2).all(|p| (p[0].video.size, &p[0].video.codec) == (p[1].video.size, &p[1].video.codec))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// ffmpeg isn't installed.
    NoProgram,
    /// There is a file of that name.
    Exists,
    /// A part of the recording is gone.
    Missing,
    /// None of the encoders that ffmpeg has works here.
    NoEncoder(Codec),
    /// Nothing can be written where the file should go.
    Folder,
    DiskFull,
    Cancelled,
    Other(String),
}

/// A file on its way. Dropping it cancels it.
pub struct Export {
    pub to: PathBuf,
    state: Arc<Mutex<(f32, Option<Result<(), Failure>>)>>,
    stop: Arc<Stop>,
}

/// The wish to end, and the ffmpeg that runs now.
#[derive(Default)]
struct Stop {
    asked: AtomicBool,
    child: Mutex<Option<Child>>,
}

impl Stop {
    fn asked(&self) -> bool {
        self.asked.load(Ordering::Relaxed)
    }

    fn ask(&self) {
        self.asked.store(true, Ordering::Relaxed);
        if let Some(child) = &mut *self.child.lock().unwrap() {
            let _ = child.kill();
        }
    }
}

impl Export {
    pub fn start(parts: Vec<Part>, encode: Option<Encode>, to: PathBuf, ctx: &egui::Context) -> Self {
        let state = Arc::new(Mutex::new((0.0, None)));
        let stop = Arc::new(Stop::default());
        let (st, end, egui, file) = (state.clone(), stop.clone(), ctx.clone(), to.clone());
        let run = move || {
            let result = make(&parts, encode, &file, &end, &|k| {
                st.lock().unwrap().0 = k;
                egui.request_repaint();
            });
            if let Err(e) = &result {
                tracing::warn!("export to {}: {e:?}", file.display());
            }
            st.lock().unwrap().1 = Some(result);
            egui.request_repaint();
        };
        if let Err(e) = std::thread::Builder::new().name("recording-export".into()).spawn(run) {
            state.lock().unwrap().1 = Some(Err(Failure::Other(e.to_string())));
        }
        Self { to, state, stop }
    }

    /// From 0 to 1.
    pub fn progress(&self) -> f32 {
        self.state.lock().unwrap().0
    }

    pub fn result(&self) -> Option<Result<(), Failure>> {
        self.state.lock().unwrap().1.clone()
    }

    pub fn cancel(&self) {
        self.stop.ask();
    }
}

impl Drop for Export {
    /// What is half done goes too, also when the whole program ends now. That is
    /// waited for, though not for long.
    fn drop(&mut self) {
        self.cancel();
        for _ in 0..50 {
            if self.result().is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

fn name() -> Option<&'static str> {
    static FOUND: OnceLock<Option<String>> = OnceLock::new();
    #[cfg(not(windows))]
    let find = || crate::ffdec::ffmpeg().map(|f| f.0.clone());
    #[cfg(windows)]
    let find = || {
        let bin = std::env::var("STEAMINRUST_FFMPEG").unwrap_or_else(|_| "ffmpeg".into());
        quiet(&bin).arg("-version").output().ok().map(|_| bin)
    };
    FOUND.get_or_init(find).as_deref()
}

/// A program without a window of its own.
fn quiet(bin: &str) -> Command {
    #[allow(unused_mut)]
    let mut c = Command::new(bin);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    c
}

/// ffmpeg, ready for its inputs. None when it isn't installed.
pub(crate) fn program() -> Option<Command> {
    let mut c = quiet(name()?);
    c.args(["-hide_banner", "-loglevel", "error", "-nostdin"]);
    Some(c)
}

/// Whether files can be made here.
pub fn available() -> bool {
    name().is_some()
}

/// The address under which ffmpeg reads some pieces as one file. The names count
/// from the folder of the recording; `local::recordings` lets no other ones through.
pub(crate) fn concat(pieces: &Pieces, some: &[Piece]) -> Option<String> {
    let name = |p: &Path| p.file_name()?.to_str().map(String::from);
    let mut out = format!("concat:{}", name(&pieces.init)?);
    for p in some {
        out.push('|');
        out.push_str(&name(&p.path)?);
    }
    Some(out)
}

/// The encoders to try, the one that works everywhere first.
fn encoders(codec: Codec) -> Vec<&'static str> {
    static ALL: OnceLock<String> = OnceLock::new();
    let all = ALL.get_or_init(|| program().and_then(|mut p| p.arg("-encoders").output().ok()).map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default());
    let known: &[&str] = match codec {
        Codec::H264 => &["libx264", "h264_nvenc", "h264_amf", "h264_qsv", "h264_mf", "libopenh264"],
        Codec::H265 => &["libx265", "hevc_nvenc", "hevc_amf", "hevc_qsv", "hevc_mf"],
    };
    known.iter().copied().filter(|e| all.split_whitespace().any(|w| w == *e)).collect()
}

/// One call of ffmpeg: some pieces of the picture and the sound to them.
struct Step {
    dir: PathBuf,
    picture: String,
    sound: Option<String>,
    from: f64,
    length: f64,
    fps: u32,
}

/// The steps of a part, with at most so many pieces in one.
fn steps(part: &Part, most: usize) -> Result<Vec<Step>, Failure> {
    let (picture, sound) = part.video.pieces().map_err(|_| Failure::Missing)?;
    let all = picture.between(part.from, part.to);
    if all.is_empty() {
        return Err(Failure::Missing);
    }
    let count = all.chunks(most).len();
    let mut out = Vec::with_capacity(count);
    for (n, some) in all.chunks(most).enumerate() {
        let from = if n == 0 { part.from } else { some[0].start };
        let to = if n + 1 == count { part.to } else { some[some.len() - 1].end };
        let heard = sound.as_ref().and_then(|s| concat(s, Some(s.between(from, to)).filter(|p| !p.is_empty())?));
        out.push(Step { dir: part.video.dir.clone(), picture: concat(&picture, some).ok_or(Failure::Missing)?, sound: heard, from, length: to - from, fps: part.video.fps });
    }
    Ok(out)
}

fn arguments(s: &Step, encode: Option<(Encode, &str)>, to: &Path) -> Vec<String> {
    let mut a: Vec<String> = ["-y", "-progress", "pipe:1", "-nostats"].map(String::from).into();
    for input in std::iter::once(&s.picture).chain(&s.sound) {
        // The times of both are those of the recording, so they stay together.
        a.extend(["-seek_timestamp".into(), "1".into(), "-ss".into(), format!("{:.3}", s.from), "-t".into(), format!("{:.3}", s.length), "-i".into(), input.clone()]);
    }
    a.extend(["-map".into(), "0:v:0".into()]);
    if s.sound.is_some() {
        a.extend(["-map".into(), "1:a:0".into()]);
    }
    a.extend(["-c".into(), "copy".into()]);
    if let Some((e, encoder)) = encode {
        let (w, h) = e.size;
        let mut filter = format!("scale={}:{}:flags=bicubic", w & !1, h & !1);
        if e.fps > 0 && s.fps > e.fps {
            filter += &format!(",fps={}", e.fps);
        }
        a.extend(["-vf".into(), filter, "-c:v".into(), encoder.into(), "-pix_fmt".into(), "yuv420p".into()]);
        a.extend(["-b:v".into(), format!("{}k", e.kbps), "-maxrate".into(), format!("{}k", e.kbps * 5 / 4), "-bufsize".into(), format!("{}k", e.kbps * 2)]);
        if e.codec == Codec::H265 {
            // The name that Apple's players look for.
            a.extend(["-tag:v".into(), "hvc1".into()]);
        }
    }
    a.extend(["-movflags".into(), "+faststart".into(), "-f".into(), "mp4".into(), format!("file:{}", to.display())]);
    a
}

/// Runs ffmpeg and tells how many seconds are done. All that it said is in the failure.
fn run(mut command: Command, stop: &Stop, done: &dyn Fn(f64)) -> Result<(), Failure> {
    // It doesn't outlive an Aurora that crashes or is killed.
    #[cfg(target_os = "linux")]
    // SAFETY: prctl is a system call that touches no memory, so it may stand between fork and exec.
    unsafe {
        use std::os::unix::process::CommandExt;
        command.pre_exec(|| {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
            Ok(())
        });
    }
    let mut child = command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| Failure::Other(e.to_string()))?;
    let (stdout, mut stderr) = (child.stdout.take(), child.stderr.take());
    *stop.child.lock().unwrap() = Some(child);
    if stop.asked() {
        // That was before there was something to end.
        stop.ask();
    }
    let said = std::thread::spawn(move || {
        let mut text = Vec::new();
        if let Some(e) = &mut stderr {
            // All of it is read, or ffmpeg would wait. The beginning is enough to know.
            let _ = e.take(64 << 10).read_to_end(&mut text);
            let _ = std::io::copy(e, &mut std::io::sink());
        }
        String::from_utf8_lossy(&text).into_owned()
    });
    for line in stdout.into_iter().flat_map(|o| BufReader::new(o).lines()).map_while(Result::ok) {
        // Both are millionths of a second; ffmpeg 4 has only the second one.
        if let Some(n) = line.strip_prefix("out_time_us=").or_else(|| line.strip_prefix("out_time_ms=")).and_then(|n| n.parse::<f64>().ok()) {
            done(n / 1e6);
        }
    }
    let child = stop.child.lock().unwrap().take();
    let ended = child.is_some_and(|mut c| c.wait().is_ok_and(|s| s.success()));
    let said = said.join().unwrap_or_default();
    match () {
        _ if stop.asked() => Err(Failure::Cancelled),
        _ if ended => Ok(()),
        _ if said.contains("No space left") => Err(Failure::DiskFull),
        _ => Err(Failure::Other(said)),
    }
}

/// The reason in what ffmpeg said: its last line.
fn reason(said: &str) -> String {
    let last = said.lines().rev().find(|l| !l.trim().is_empty() && l.trim() != "Conversion failed!");
    last.unwrap_or("ffmpeg failed").chars().take(300).collect()
}

/// Whether the next encoder may do better: "Error while opening encoder", "Unknown encoder".
fn is_about_encoder(said: &str) -> bool {
    said.contains("ncoder")
}

/// Removes what an Aurora left here that was killed while it made a file.
fn sweep(folder: &Path) {
    // Where programs can't be looked up, a file has to be a day old.
    let (linux, least) = if cfg!(target_os = "linux") { (true, 600) } else { (false, 86_400) };
    for file in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let Some(pid) = file.file_name().to_str().and_then(|n| n.strip_prefix(HALF)?.split('-').next()?.parse::<u32>().ok()) else { continue };
        // One that was written to just now can belong to an Aurora on another computer.
        let old = file.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|t| t.as_secs() >= least));
        if old && pid != std::process::id() && !(linux && Path::new(&format!("/proc/{pid}")).exists()) {
            let _ = std::fs::remove_file(file.path());
        }
    }
}

/// Files that go away when the work is done or has failed.
struct Scrap(Vec<PathBuf>);

impl Drop for Scrap {
    fn drop(&mut self) {
        for f in &self.0 {
            let _ = std::fs::remove_file(f);
        }
    }
}

fn make(parts: &[Part], encode: Option<Encode>, to: &Path, stop: &Stop, progress: &dyn Fn(f32)) -> Result<(), Failure> {
    if program().is_none() {
        return Err(Failure::NoProgram);
    }
    match std::fs::symlink_metadata(to) {
        Ok(_) => return Err(Failure::Exists),
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        // A name that is too long, before the work and not after it.
        Err(e) => return Err(Failure::Other(e.to_string())),
    }
    let steps: Vec<Step> = parts.iter().map(|p| steps(p, MOST_PIECES)).collect::<Result<Vec<_>, _>>()?.into_iter().flatten().collect();
    if steps.is_empty() {
        return Err(Failure::Missing);
    }
    // Beside the file, so that the last step is only a new name.
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let base = format!("{HALF}{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
    let beside = |more: String| to.with_file_name(format!("{base}{more}"));
    sweep(to.parent().unwrap_or(Path::new("")));
    let mut scrap = Scrap(Vec::new());
    let total: f64 = steps.iter().map(|s| s.length).sum();
    let mut before = 0.0;
    let mut encoders = encode.map(|e| (e, encoders(e.codec)));
    for (n, step) in steps.iter().enumerate() {
        let file = beside(format!("-{n}.mp4"));
        scrap.0.push(file.clone());
        // ffmpeg would say less clearly that it may not write here.
        std::fs::File::create(&file).map_err(|e| if e.kind() == ErrorKind::StorageFull { Failure::DiskFull } else { Failure::Folder })?;
        loop {
            let with = match &encoders {
                None => None,
                Some((e, list)) => Some((*e, *list.first().ok_or(Failure::NoEncoder(e.codec))?)),
            };
            let mut command = program().ok_or(Failure::NoProgram)?;
            command.args(arguments(step, with, &file)).current_dir(&step.dir);
            match run(command, stop, &|s| progress(((before + s.clamp(0.0, step.length)) / total) as f32)) {
                Ok(()) => break,
                // One for a graphics card that isn't there fails at once. The next one may work.
                Err(Failure::Other(e)) if with.is_some() && n == 0 && is_about_encoder(&e) => {
                    tracing::info!("export with {}: {}", with.map_or("", |w| w.1), reason(&e));
                    encoders.iter_mut().for_each(|(_, list)| _ = list.remove(0));
                }
                Err(Failure::Other(e)) => return Err(Failure::Other(reason(&e))),
                Err(e) => return Err(e),
            }
        }
        before += step.length;
    }
    let mut whole = scrap.0[0].clone();
    if steps.len() > 1 {
        let list = beside(".txt".into());
        whole = beside(".mp4".into());
        let text: String = scrap.0.iter().filter_map(|f| Some(format!("file '{}'\n", f.file_name()?.to_str()?))).collect();
        scrap.0.extend([list.clone(), whole.clone()]);
        std::fs::write(&list, text).map_err(|e| Failure::Other(e.to_string()))?;
        let mut command = program().ok_or(Failure::NoProgram)?;
        // The names are hidden ones, which ffmpeg only takes when it is told to.
        command.args(["-y", "-f", "concat", "-safe", "0", "-i"]).arg(format!("file:{}", list.display())).args(["-c", "copy", "-movflags", "+faststart", "-f", "mp4"]).arg(format!("file:{}", whole.display()));
        run(command, stop, &|_| {}).map_err(|e| if let Failure::Other(e) = e { Failure::Other(reason(&e)) } else { e })?;
    }
    put(&whole, to)
}

/// Gives a finished file its name, unless there is one of that name by now.
fn put(from: &Path, to: &Path) -> Result<(), Failure> {
    match std::fs::hard_link(from, to) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == ErrorKind::AlreadyExists => Err(Failure::Exists),
        // A disk without links, like most USB sticks.
        Err(_) if to.exists() => Err(Failure::Exists),
        Err(_) => std::fs::rename(from, to).map_err(|e| Failure::Other(e.to_string())),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A folder with a recording of `seconds` seconds in pieces of 3 s, without
    /// its first `gone` pieces. None without an ffmpeg that can make it.
    pub(crate) fn recording(test: &str, seconds: u32, gone: u32) -> Option<PathBuf> {
        let root = std::env::temp_dir().join(format!("aurora-video-{test}-{}", std::process::id()));
        add(&root, "bg_620_20261227_200000", seconds, gone, "1280x720").then_some(root)
    }

    fn add(root: &Path, id: &str, seconds: u32, gone: u32, size: &str) -> bool {
        let dir = root.join("video").join(id);
        std::fs::create_dir_all(&dir).unwrap();
        let made = program().is_some_and(|mut p| {
            p.args(["-f", "lavfi", "-i", &format!("testsrc2=size={size}:rate=60"), "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000", "-t", &seconds.to_string()])
                .args(["-c:v", "libx264", "-preset", "ultrafast", "-g", "180", "-keyint_min", "180", "-sc_threshold", "0", "-c:a", "aac", "-f", "dash", "-seg_duration", "3", "session.mpd"])
                .current_dir(&dir)
                .status()
                .is_ok_and(|s| s.success())
        });
        if !made {
            eprintln!("no ffmpeg with libx264: skipped");
            let _ = std::fs::remove_dir_all(root);
            return false;
        }
        for n in 1..=gone {
            for stream in 0..2 {
                std::fs::remove_file(dir.join(format!("chunk-stream{stream}-{n:05}.m4s"))).unwrap();
            }
        }
        true
    }

    fn probe(file: &Path) -> String {
        let out = Command::new("ffprobe").args(["-v", "error", "-show_entries", "stream=codec_name,width,height,r_frame_rate,start_time:format=duration", "-of", "default=nk=1:nw=1"]).arg(file).output().unwrap();
        String::from_utf8_lossy(&out.stdout).lines().collect::<Vec<_>>().join(" ")
    }

    /// The number that testsrc2 paints can't be read here, so the first picture
    /// is compared with the one of the recording at that second.
    fn first_picture(file: &str, dir: &Path, more: &[&str]) -> Vec<u8> {
        program().unwrap().args(more).args(["-i", file, "-frames:v", "1", "-vf", "scale=320:180", "-pix_fmt", "gray", "-f", "rawvideo", "pipe:1"]).current_dir(dir).output().unwrap().stdout
    }

    fn distance(a: &[u8], b: &[u8]) -> f64 {
        assert_eq!((a.len(), b.len()), (320 * 180, 320 * 180));
        a.iter().zip(b).map(|(a, b)| f64::from(a.abs_diff(*b))).sum::<f64>() / a.len() as f64
    }

    #[test]
    fn a_part_becomes_a_file() {
        let Some(root) = recording("export", 11, 1) else { return };
        let r = local::recordings::list(&root).remove(0);
        assert_eq!((r.length(), r.recorded()), (11_000, 8000));
        let go = Stop::default();
        let told = Mutex::new(Vec::new());
        let make = |start, end, encode, to: &Path| make(&parts(&r, start, end), encode, to, &go, &|k| told.lock().unwrap().push(k));
        let dir = r.sessions[0].videos[0].dir.clone();
        let picture = |frame: u32| first_picture("concat:init-stream0.m4s|chunk-stream0-00002.m4s", &dir, &["-seek_timestamp", "1", "-ss", &format!("{:.4}", f64::from(frame) / 60.0)]);

        // As it is: from 4 s to 7.5 s, in the middle of two pieces.
        let copy = root.join("a copy, it's: one.mp4");
        make(4000, 7500, None, &copy).unwrap();
        let said = probe(&copy);
        assert!(said.starts_with("h264 1280 720 60/1 0.000000 aac"), "{said}");
        let long: f64 = said.rsplit(' ').next().unwrap().parse().unwrap();
        assert!((3.45..3.7).contains(&long), "{long}");
        let shown = first_picture(copy.to_str().unwrap(), &root, &[]);
        assert!(distance(&shown, &picture(240)) < 1.0, "it shows what was there at 4 s");
        assert!(distance(&shown, &picture(200)) > 1.0, "the measure tells pictures apart");
        assert!(told.lock().unwrap().iter().all(|k| (0.0..=1.0).contains(k)) && !told.lock().unwrap().is_empty());

        // Never over another file, and nothing is left of what failed.
        assert_eq!(make(4000, 7500, None, &copy), Err(Failure::Exists));
        let small = root.join("small.mp4");
        let encode = Encode { size: (853, 480), fps: 30, kbps: 1500, codec: Codec::H264 };
        make(4000, 7500, Some(encode), &small).unwrap();
        assert!(probe(&small).starts_with("h264 852 480 30/1 0.000000 aac"), "{}", probe(&small));
        assert!(distance(&first_picture(small.to_str().unwrap(), &root, &[]), &picture(240)) < 6.0);
        let h265 = root.join("h265.mp4");
        // Not every FFmpeg has an encoder for it. That is said then.
        match make(4000, 5000, Some(Encode { codec: Codec::H265, ..encode }), &h265) {
            Ok(()) => assert!(probe(&h265).starts_with("hevc 852 480 30/1"), "{}", probe(&h265)),
            Err(e) => assert_eq!(e, Failure::NoEncoder(Codec::H265)),
        }
        let _ = std::fs::remove_file(&h265);
        assert_eq!(make(0, 2900, None, &root.join("none.mp4")), Err(Failure::Missing), "these pieces are gone");
        go.ask();
        assert_eq!(make(3000, 11_000, Some(encode), &root.join("none.mp4")), Err(Failure::Cancelled));
        go.asked.store(false, Ordering::Relaxed);
        let left: Vec<_> = std::fs::read_dir(&root).unwrap().flatten().map(|e| e.file_name()).filter(|n| n != "video").collect();
        assert_eq!(left.len(), 2, "{left:?}");

        // What was missing while it ran.
        for n in 2..5 {
            std::fs::remove_file(dir.join(format!("chunk-stream0-{n:05}.m4s"))).unwrap();
        }
        assert_eq!(make(4000, 7500, None, &root.join("none.mp4")), Err(Failure::Missing));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn two_evenings_become_one_file() {
        let Some(root) = recording("evenings", 5, 0) else { return };
        if !add(&root, "bg_620_20261228_200000", 5, 0, "640x360") {
            return;
        }
        let r = local::recordings::list(&root).remove(0);
        let both = parts(&r, 3000, 8000);
        assert_eq!(both.iter().map(|p| (p.from, p.to)).collect::<Vec<_>>(), [(3.0, 5.0), (0.0, 3.0)]);
        assert!(!alike(&both) && alike(&both[..1]));
        let to = root.join("both.mp4");
        make(&both, Some(Encode { size: (640, 360), fps: 60, kbps: 1000, codec: Codec::H264 }), &to, &Stop::default(), &|_| {}).unwrap();
        let said = probe(&to);
        assert!(said.starts_with("h264 640 360"), "{said}");
        let long: f64 = said.rsplit(' ').next().unwrap().parse().unwrap();
        assert!((4.9..5.2).contains(&long), "{long}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_long_part_is_made_in_steps() {
        let Some(root) = recording("steps", 11, 0) else { return };
        let r = local::recordings::list(&root).remove(0);
        // Four pieces, two in a call. The second call begins with a picture that stands for itself.
        let part = &parts(&r, 1000, 10_000)[0];
        let made = steps(part, 2).unwrap();
        assert_eq!(made.iter().map(|s| (s.from, s.length)).collect::<Vec<_>>(), [(1.0, 5.0), (6.0, 4.0)]);
        let _ = std::fs::remove_dir_all(&root);

        // A whole step, with invented pieces: what a program may open, and what Windows takes as a call.
        local::recordings::invented::video(&root.join("video/bg_620_20261227_200000"), 1..701, "avc1.640032");
        let r = local::recordings::list(&root).remove(0);
        let made = steps(&parts(&r, 1000, r.length())[0], MOST_PIECES).unwrap();
        assert_eq!(made.len(), 3);
        for step in &made {
            let files = step.picture.split('|').count() + step.sound.as_ref().unwrap().split('|').count();
            let call: usize = arguments(step, None, Path::new("clip.mp4")).iter().map(|a| a.len() + 3).sum();
            assert!(files < 700 && call < 20_000, "{files} files, {call} characters");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_steps_follow_each_other_in_one_file() {
        // Pieces of a second, small ones, so that one call has not room for them.
        let Some(root) = recording("joined", 1, 0) else { return };
        let dir = root.join("video/bg_620_20261228_200000");
        std::fs::create_dir_all(&dir).unwrap();
        let long = MOST_PIECES as u32 + 20;
        let made = program().unwrap().args(["-f", "lavfi", "-i", "testsrc2=size=320x180:rate=10", "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000", "-t", &long.to_string()])
            .args(["-c:v", "libx264", "-preset", "ultrafast", "-g", "10", "-keyint_min", "10", "-sc_threshold", "0", "-c:a", "aac", "-f", "dash", "-seg_duration", "1", "session.mpd"]).current_dir(&dir).status().unwrap();
        assert!(made.success());
        let r = local::recordings::list(&root).remove(0);
        let video = &r.sessions[1].videos[0];
        assert!(video.picture.pieces.len() > MOST_PIECES);
        let part = Part { video: video.clone(), from: 5.0, to: f64::from(long) };
        let to = root.join("long.mp4");
        make(&[part], None, &to, &Stop::default(), &|_| {}).unwrap();
        let said = probe(&to);
        let length: f64 = said.rsplit(' ').next().unwrap().parse().unwrap();
        assert!((length - f64::from(long - 5)).abs() < 0.2, "{said}");
        // Ten seconds before the end of the file is ten seconds before that of the recording: in the second step.
        let there = first_picture(to.to_str().unwrap(), &root, &["-ss", &(long - 15).to_string()]);
        let last = &video.pieces().unwrap().0.list[long as usize - 10];
        let own = first_picture(&format!("concat:init-stream0.m4s|{}", last.path.file_name().unwrap().to_str().unwrap()), &dir, &[]);
        assert!(distance(&there, &own) < 1.0, "{}", distance(&there, &own));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn what_went_wrong_is_said() {
        let Some(root) = recording("wrong", 3, 0) else { return };
        let r = local::recordings::list(&root).remove(0);
        let encode = Encode { size: (640, 360), fps: 30, kbps: 500, codec: Codec::H264 };
        for encode in [None, Some(encode)] {
            let make = |to: &Path| make(&parts(&r, 0, 2000), encode, to, &Stop::default(), &|_| {});
            #[cfg(target_os = "linux")]
            assert_eq!(make(Path::new("/proc/clip.mp4")), Err(Failure::Folder));
            assert_eq!(make(&root.join("nowhere/clip.mp4")), Err(Failure::Folder));
            let long = make(&root.join(format!("{}.mp4", "\u{7ae0}".repeat(120))));
            assert!(matches!(&long, Err(Failure::Other(e)) if !e.is_empty()), "{long:?}");
        }
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 1, "nothing is left");
        assert!(is_about_encoder("[h264_amf @ 0x5] DLL libamfrt64.so.1 failed to open\n[vost#0:0/h264_amf @ 0x5] Error while opening encoder - maybe incorrect parameters"));
        let files = "[in#0 @ 0x5] Error opening input: Too many open files\nError opening input files: Too many open files\n";
        assert!(!is_about_encoder(files) && !is_about_encoder("[vost#0:0/libx264 @ 0x5] Error submitting a packet to the muxer: Input/output error"));
        assert_eq!(reason(files), "Error opening input files: Too many open files");
        assert_eq!((reason("one\nConversion failed!\n\n"), reason("")), ("one".into(), "ffmpeg failed".into()));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// What isn't done yet in a folder, with its size.
    fn half_done(root: &Path) -> Vec<(PathBuf, u64)> {
        std::fs::read_dir(root).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().starts_with(HALF)).map(|e| (e.path(), e.metadata().unwrap().len())).collect()
    }

    fn start_slowly(root: &Path) -> Export {
        let r = local::recordings::list(root).remove(0);
        // Larger than the recording: that takes far longer than the test looks at it.
        let encode = Encode { size: (3840, 2160), fps: 60, kbps: 60_000, codec: Codec::H264 };
        Export::start(parts(&r, 0, r.length()), Some(encode), root.join("clip.mp4"), &egui::Context::default())
    }

    #[test]
    fn a_dropped_export_leaves_nothing() {
        let Some(root) = recording("dropped", 60, 0) else { return };
        let export = start_slowly(&root);
        while export.progress() == 0.0 {
            assert_eq!(export.result(), None);
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(half_done(&root).len(), 1);
        let since = std::time::Instant::now();
        drop(export);
        assert!(since.elapsed() < Duration::from_secs(3), "{:?}", since.elapsed());
        // A busy computer needs longer than the drop waits.
        while !half_done(&root).is_empty() && since.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!((half_done(&root), root.join("clip.mp4").exists()), (Vec::new(), false));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Run as a program of its own by the next test.
    #[test]
    fn exports_until_it_is_killed() {
        let Some(root) = std::env::var_os("AURORA_TEST_EXPORT") else { return };
        let export = start_slowly(Path::new(&root));
        while export.result().is_none() {
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn ffmpeg_ends_with_an_aurora_that_is_killed() {
        let Some(root) = recording("killed", 60, 0) else { return };
        let mut aurora = Command::new(std::env::current_exe().unwrap()).args(["--exact", "export::tests::exports_until_it_is_killed"]).env("AURORA_TEST_EXPORT", &root).stdout(Stdio::null()).spawn().unwrap();
        while half_done(&root).first().is_none_or(|f| f.1 == 0) {
            assert!(aurora.try_wait().unwrap().is_none(), "it ended by itself");
            std::thread::sleep(Duration::from_millis(50));
        }
        aurora.kill().unwrap();
        aurora.wait().unwrap();
        std::thread::sleep(Duration::from_millis(300));
        let left = half_done(&root);
        std::thread::sleep(Duration::from_secs(1));
        assert_eq!((half_done(&root), left.len()), (left.clone(), 1), "nobody writes to it any more");
        // It stays while it is fresh, and goes with the first export after that.
        sweep(&root);
        assert_eq!(half_done(&root).len(), 1);
        let own = root.join(format!("{HALF}{}-7-0.mp4", std::process::id()));
        std::fs::write(&own, "").unwrap();
        for file in [&left[0].0, &own] {
            std::fs::File::options().write(true).open(file).unwrap().set_modified(std::time::SystemTime::now() - Duration::from_secs(700)).unwrap();
        }
        sweep(&root);
        assert_eq!(half_done(&root), [(own, 0)]);
        let _ = std::fs::remove_dir_all(&root);
    }
}
