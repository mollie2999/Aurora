//! The window "Export Clip": as it is, no larger than a size, or with a size,
//! frame rate, bitrate and codec of one's own. The steps are Steam's.

use super::*;
use serde::{Deserialize, Serialize};
use video::export::{Codec, Encode, Export, Failure, Part, alike, parts};

/// The sizes of a file to choose from, in MB.
const SIZES: [u32; 10] = [2, 5, 10, 25, 35, 50, 100, 250, 500, 1024];
/// What fits into a size of file, the best first: kbit/s, size of the picture, pictures a second.
const FITTING: [(u32, u32, u32, u32); 6] = [(30_000, 3840, 2160, 60), (24_000, 3840, 2160, 30), (12_000, 1920, 1080, 60), (8000, 1920, 1080, 30), (5000, 1280, 720, 30), (4000, 1280, 720, 30)];
/// What the sound takes about, in kbit/s. It is copied.
const SOUND: u32 = 160;
const HAIR: Color32 = Color32::from_rgba_premultiplied(0x1a, 0x1a, 0x1a, 0x1a);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    #[default]
    Original,
    FileSize,
    Custom,
}

/// What was chosen last. It is kept, as in Steam.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Choice {
    kind: Kind,
    folder: Option<PathBuf>,
    /// In MB.
    file: u32,
    size: (u32, u32),
    fps: u32,
    /// From Ultra (0) to Low (3).
    quality: usize,
    /// None for the codec of the recording.
    h265: Option<bool>,
}

impl Default for Choice {
    fn default() -> Self {
        Self { kind: Kind::Original, folder: None, file: 25, size: (0, 0), fps: 60, quality: 1, h265: None }
    }
}

/// What a recording is.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Native {
    size: (u32, u32),
    fps: u32,
    kbps: u32,
    h265: bool,
    /// In seconds.
    long: f64,
    /// Its parts can be copied one after the other.
    whole: bool,
    /// What a copy of the pictures takes at most. It has whole pieces of the recording.
    bytes: u64,
}

impl Native {
    /// The bytes of a file, with the sound.
    fn weight(&self, made: Option<Encode>) -> f64 {
        made.map_or(self.bytes as f64, |e| f64::from(e.kbps) * 125.0 * self.long) + f64::from(SOUND) * 125.0 * self.long
    }
}

pub struct Window {
    tape: Tape,
    from: u64,
    parts: Vec<Part>,
    native: Native,
    choice: Choice,
    file: PathBuf,
    running: Option<Export>,
    trouble: Option<String>,
    /// It is there: where it can be found.
    done: bool,
}

impl Window {
    /// None when there is nothing to export.
    pub fn new(tape: &Tape, (from, to): (u64, u64), name: &str, last: &Choice) -> Option<Self> {
        let parts = parts(&tape.r, from, to);
        let first = &parts.first()?.video;
        let long: f64 = parts.iter().map(|p| p.to - p.from).sum();
        // Of these parts alone: a menu that stands still takes a tenth of a fight.
        let usual = |p: &Part| ((f64::from(p.video.kbps) * 125.0 * (p.to - p.from)) as u64, p.to - p.from);
        let (bytes, held) = parts.iter().map(|p| p.video.weight(p.from, p.to).unwrap_or_else(|| usual(p))).fold((0, 0.0), |sum, p| (sum.0 + p.0, sum.1 + p.1));
        let native = Native { size: first.size, fps: first.fps, kbps: (bytes as f64 / 125.0 / held) as u32, h265: !first.codec.starts_with("avc"), long, whole: alike(&parts), bytes };
        let videos = || directories::UserDirs::new().map(|d| d.video_dir().filter(|v| v.is_dir()).unwrap_or(d.home_dir()).to_path_buf());
        let folder = last.folder.clone().filter(|f| f.is_dir()).or_else(videos).unwrap_or_default();
        Some(Self { tape: tape.clone(), from, parts, native, choice: last.clone(), file: free_name(&folder, name), running: None, trouble: None, done: false })
    }
}

/// A clip that is exported as it is, together with others.
pub struct Queued {
    parts: Vec<Part>,
    to: PathBuf,
    egui: Context,
    running: Option<Export>,
}

impl Queued {
    pub fn new(tape: &Tape, folder: &Path, egui: &Context) -> Self {
        let clip = tape.r.clip.as_ref();
        let name = clip.map(|c| if c.name.is_empty() { c.id.as_str() } else { c.name.as_str() }).unwrap_or_default();
        Self { parts: parts(&tape.r, 0, tape.r.length()), to: free_name(folder, &file_name(name)), egui: egui.clone(), running: None }
    }
}

/// A name of a file that isn't there yet.
pub fn free_name(folder: &Path, name: &str) -> PathBuf {
    let numbered = (2..1000).map(|n| folder.join(format!("{name} ({n}).mp4")));
    std::iter::once(folder.join(format!("{name}.mp4"))).chain(numbered).find(|p| !p.exists()).unwrap_or_default()
}

/// The sizes of the picture that a recording can be made smaller to, the smallest first.
fn resolutions((w, h): (u32, u32)) -> Vec<(u32, u32, String)> {
    let ratio = f64::from(w) / f64::from(h.max(1));
    let near = |to: f64| (ratio - to).abs() < 0.01;
    let known: &[(u32, u32, &str)] = match () {
        _ if near(16.0 / 9.0) => &[(1280, 720, "720p"), (1920, 1080, "1080p"), (2560, 1440, "1440p"), (3840, 2160, "4K")],
        _ if near(16.0 / 10.0) => &[(1280, 800, "800p"), (1920, 1200, "1200p"), (2560, 1600, "1600p")],
        _ => {
            let part = |k: f64| ((f64::from(w) * k).round() as u32, (f64::from(h) * k).round() as u32);
            let all = [0.25, 0.5, 0.75, 1.0].into_iter().filter(|k| *k == 1.0 || part(*k).0 >= 640 && part(*k).1 >= 360);
            return all.map(part).map(|(w, h)| (w, h, format!("{w}x{h}"))).collect();
        }
    };
    let mut out: Vec<_> = known.iter().filter(|k| k.0 <= w).map(|k| (k.0, k.1, k.2.to_owned())).collect();
    if out.last().is_none_or(|l| l.0 != w) {
        out.push((w, h, format!("{w}x{h}")));
    }
    out
}

/// One line of the list of bitrates.
#[derive(Clone, Debug, PartialEq)]
struct Rate {
    kbps: u32,
    name: Option<&'static str>,
    native: bool,
    /// More than the recording has is of no use.
    enabled: bool,
}

fn rates(native: &Native, size: (u32, u32), fps: u32) -> Vec<Rate> {
    let pixels = u64::from(size.0) * u64::from(size.1);
    let high = [(1280 * 720, 7500), (1920 * 1080, 12_000), (2560 * 1440, 22_000)].iter().find(|s| pixels <= s.0).map_or(38_000, |s| s.1);
    let high = f64::from(high) * if fps < 40 { 0.75 } else { 1.0 };
    let names = [(t!("Ultra"), 1.25), (t!("High|bitrate"), 1.0), (t!("Medium|bitrate"), 0.75), (t!("Low|bitrate"), 0.5)];
    let mut out: Vec<Rate> = names.into_iter().map(|(name, k)| Rate { kbps: (high * k) as u32, name: Some(name), native: false, enabled: true }).collect();
    if out[0].kbps <= native.kbps {
        if native.size == size {
            out[0] = Rate { kbps: native.kbps, name: None, native: true, enabled: true };
        }
        return out;
    }
    let mut found = false;
    for rate in &mut out {
        if rate.kbps.abs_diff(native.kbps) < 100 {
            (rate.kbps, rate.native, found) = (native.kbps, true, true);
        } else if rate.kbps > native.kbps {
            rate.enabled = false;
        } else if !found {
            *rate = Rate { kbps: native.kbps, name: None, native: true, enabled: true };
            found = true;
        }
    }
    // Steam has nothing to choose then. What the recording has is always possible.
    if out.iter().all(|r| !r.enabled) {
        out[3] = Rate { kbps: native.kbps, name: None, native: true, enabled: true };
    }
    out
}

fn mbps(kbps: u32) -> String {
    t!("{n} Mbps", n = i18n::decimal(f64::from(kbps) / 1000.0, if kbps < 20_000 { 1 } else { 0 }))
}

fn rate_words(rate: &Rate) -> String {
    let text = rate.name.map_or_else(|| mbps(rate.kbps), |name| format!("{name} ({})", mbps(rate.kbps)));
    if rate.native { format!("{text} {}", t!("(Original)")) } else { text }
}

fn file_words(mb: u32) -> String {
    if mb < 1024 { t!("{n} MB", n = mb) } else { t!("{n} GB", n = mb / 1024) }
}

/// The smallest size of a file that the shortest of [`FITTING`] fits into.
fn least_file(native: &Native) -> usize {
    let mb = f64::from(FITTING[5].0) * 1024.0 * native.long / 8.0 / 1_048_576.0;
    SIZES.iter().position(|s| f64::from(*s) >= mb).unwrap_or(SIZES.len() - 1)
}

/// What the pictures become. None to leave them as they are.
fn encode(native: &Native, choice: &Choice) -> Option<Encode> {
    let native_codec = if native.h265 { Codec::H265 } else { Codec::H264 };
    let out = match choice.kind {
        Kind::Original => None,
        Kind::FileSize => {
            let file = choice.file.max(SIZES[least_file(native)]);
            let most = (f64::from(file) * 1_048_576.0 * 8.0 / 1024.0 / native.long) as u32;
            // The sound is in the file too.
            let most = most.saturating_sub(SOUND);
            if native.weight(None) <= f64::from(file) * 1_048_576.0 {
                None
            } else {
                let (kbps, w, h, fps) = FITTING.into_iter().find(|f| f.0 <= most).unwrap_or(FITTING[5]);
                let k = (f64::from(w) / f64::from(native.size.0)).min(f64::from(h) / f64::from(native.size.1)).min(1.0);
                let size = ((f64::from(native.size.0) * k).round() as u32, (f64::from(native.size.1) * k).round() as u32);
                Some(Encode { size, fps, kbps: kbps.min(most).min(native.kbps.max(1000)), codec: Codec::H264 })
            }
        }
        Kind::Custom => {
            let all = resolutions(native.size);
            let (w, h, _) = all.iter().find(|r| (r.0, r.1) == choice.size).or(all.last())?.clone();
            let rates = rates(native, (w, h), choice.fps);
            let rate = rates.get(choice.quality).filter(|r| r.enabled).or(rates.iter().find(|r| r.enabled))?;
            let codec = choice.h265.map_or(native_codec, |h| if h { Codec::H265 } else { Codec::H264 });
            Some(Encode { size: (w, h), fps: choice.fps, kbps: rate.kbps, codec })
        }
    };
    // Parts of several sizes need one for all.
    let one = Encode { size: native.size, fps: native.fps, kbps: native.kbps.max(1000), codec: Codec::H264 };
    if native.whole { out } else { Some(out.unwrap_or(one)) }
}

fn failure_words(e: &Failure, file: &Path) -> String {
    match e {
        Failure::NoProgram => t!("Exporting needs FFmpeg. Install the ffmpeg package, then restart Aurora.").into(),
        Failure::Exists => t!("{file} is already there.", file = file.display()),
        Failure::Missing => t!("This can't be exported: a piece of the recording is gone. It may have been moved or deleted.").into(),
        Failure::NoEncoder(Codec::H265) => t!("FFmpeg can't make H.265 videos here. Try H.264 as the codec.").into(),
        Failure::NoEncoder(Codec::H264) => t!("FFmpeg can't make H.264 videos here. The original can still be exported.").into(),
        Failure::Folder => t!("Aurora can't write to {place}. Choose another folder.", place = file.parent().unwrap_or(file).display()),
        Failure::DiskFull => t!("There is too little free space in {place} for this clip.", place = file.parent().unwrap_or(file).display()),
        Failure::Cancelled => String::new(),
        Failure::Other(why) => format!("{}\n{why}", t!("Failed to export, try again")),
    }
}

/// A line across the window.
fn hair(ui: &mut Ui) {
    let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 25.0), Sense::hover());
    ui.painter().hline(line.x_range(), line.center().y, Stroke::new(1.0, HAIR));
}

/// A slider that stops at each of these names.
fn notches(ui: &mut Ui, value: &mut usize, names: &[String]) {
    let last = names.len() - 1;
    let mut at = *value as f32;
    let track = s::slider(ui, &mut at, 0.0..=last as f32, 1.0, None).rect;
    *value = at.round() as usize;
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
    for (n, name) in names.iter().enumerate() {
        let x = egui::remap(n as f32, 0.0..=last as f32, track.x_range().shrink(12.0));
        ui.painter().rect_filled(Rect::from_center_size(pos2(x, row.top() + 2.0), vec2(2.0, 4.0)), SQUARE, Color32::from_white_alpha(0x26));
        let (x, align) = if n == 0 { (row.left(), Align::Min) } else if n == last { (row.right(), Align::Max) } else { (x, Align::Center) };
        s::line(ui.painter(), pos2(x, row.top() + 14.0), align, name, w::font_bold(12.0), s::TEXT_DIM);
    }
}

/// A name at the left and a list at the right.
fn pick<T: PartialEq + Copy>(ui: &mut Ui, name: &str, value: &mut T, options: &[(T, String, bool)]) {
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), BUTTON), Sense::hover());
    s::line(ui.painter(), row.left_center(), Align::Min, name, w::font(14.0), s::TEXT);
    let shown = options.iter().find(|o| o.0 == *value).map_or("", |o| o.1.as_str());
    let wide = 180.0;
    let at = Rect::from_min_size(pos2(row.right() - wide, row.top()), vec2(wide, BUTTON));
    let resp = touch(ui, at, name, true);
    let color = button(ui, at, &resp, false, true);
    let text = s::cut(ui.painter(), shown, w::font(14.0), color, wide - 40.0);
    s::galley(ui.painter(), pos2(at.left() + 12.0, at.center().y), Align::Min, text, color);
    s::arrow_down(ui.painter(), pos2(at.right() - 19.0, at.center().y), color);
    choices(&resp, |ui| {
        for (option, label, enabled) in options {
            ui.add_enabled_ui(*enabled, |ui| {
                if choice_row(ui, label).clicked() {
                    *value = *option;
                    ui.close();
                }
            });
        }
    });
}

impl Screenshots {
    /// Goes on with the clips that were chosen together, also while the window is closed.
    pub(in crate::builtin::screenshots) fn film_some(&mut self, ctx: &mut Ctx) {
        let Some(film) = self.films.front_mut() else { return };
        let done = match &film.running {
            None => {
                // Two clips of the same name: the first one has its file by now.
                if film.to.exists() {
                    let name = film.to.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                    film.to = free_name(film.to.parent().unwrap_or(Path::new("")), &name);
                }
                film.running = Some(Export::start(film.parts.clone(), None, film.to.clone(), &film.egui));
                return;
            }
            Some(run) => run.result(),
        };
        if let Some(result) = done {
            match result {
                Ok(()) => ctx.toast(format!("{}: {}", t!("File saved"), film.to.file_name().unwrap_or_default().to_string_lossy())),
                Err(e) => ctx.toast(failure_words(&e, &film.to)),
            }
            let egui = film.egui.clone();
            self.films.pop_front();
            egui.request_repaint();
        }
    }

    pub(super) fn export_window(&mut self, ui: &mut Ui) {
        let Some(mut x) = self.view.tapes.export.take() else { return };
        // How it ended.
        if let Some(result) = x.running.as_ref().and_then(Export::result) {
            x.running = None;
            match result {
                Ok(()) => {
                    x.done = true;
                    x.choice.folder = x.file.parent().map(Path::to_path_buf);
                    self.export = x.choice.clone();
                }
                Err(e) => x.trouble = Some(failure_words(&e, &x.file)).filter(|t| !t.is_empty()),
            }
        }
        let busy = x.running.is_some();
        let made = encode(&x.native, &x.choice);
        let mut answer = None;
        let shown = w::modal(ui.ctx(), Id::unique("export-clip")).show(ui.ctx(), |ui| {
            ui.set_width(s::dialog_width(ui.ctx(), 536.0));
            if x.done {
                s::dialog_title(ui, t!("File saved"), false);
                s::dialog_text(ui, &x.file.display().to_string());
                answer = s::dialog_buttons(ui, &[(t!("Show in Folder"), Look::Blue, true), (t!("Close"), Look::Grey, true)]).map(|n| 10 + n);
                return;
            }
            s::dialog_title(ui, t!("Export Clip"), false);
            ui.add_space(12.0);
            // A low window scrolls; the buttons stay in sight.
            let room = (ui.ctx().content_rect().height() - 210.0).max(120.0);
            egui::ScrollArea::vertical().max_height(room).min_scrolled_height(room).auto_shrink([false, true]).show(ui, |ui| {
                ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
                ui.add_enabled_ui(!busy, |ui| self.export_body(ui, &mut x, made));
            });
            if let Some(run) = &x.running {
                ui.add_space(8.0);
                ui.spacing_mut().item_spacing.y = 6.0;
                ui.label(w::text(t!("Exporting…"), 14.0, s::TEXT_DIM));
                let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 6.0), Sense::hover());
                ui.painter().rect_filled(bar, ROUND, s::MENU);
                ui.painter().rect_filled(bar.with_max_x(bar.left() + bar.width() * run.progress().clamp(0.0, 1.0)), ROUND, s::BLUE);
            }
            if let Some(e) = &x.trouble {
                ui.add_space(8.0);
                ui.add(egui::Label::new(w::text(format!("{}\n{e}", t!("Export Recording Failed")), 14.0, hex(0xef806c))).wrap());
            }
            answer = s::dialog_buttons(ui, &[(t!("Export Video"), Look::Blue, !busy), (t!("Cancel"), Look::Grey, true)]);
        });
        match answer {
            Some(0) => {
                x.trouble = None;
                x.running = Some(Export::start(x.parts.clone(), made, x.file.clone(), ui.ctx()));
            }
            Some(1) if busy => x.running.iter().for_each(Export::cancel),
            Some(10) => {
                let _ = x.file.parent().map(open::that_detached);
                return;
            }
            Some(_) => return,
            None if shown.should_close() && !busy => return,
            None => {}
        }
        self.view.tapes.export = Some(x);
    }

    fn export_body(&mut self, ui: &mut Ui, x: &mut Window, made: Option<Encode>) {
        let native = x.native;
        s::segments_on(ui, &mut x.choice.kind, &[(Kind::Original, t!("Original")), (Kind::FileSize, t!("File Size|export")), (Kind::Custom, t!("Custom|export"))], hex(0x171d25));
        ui.add_space(14.0);

        // The picture, and what the file will be.
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 135.0), Sense::hover());
        let picture = Rect::from_min_size(row.min, vec2(240.0, 135.0));
        ui.painter().rect_filled(picture, SQUARE, Color32::BLACK);
        self.paint_still(ui, picture, &x.tape.r, x.from);
        let shown = made.unwrap_or(Encode { size: native.size, fps: native.fps, kbps: native.kbps, codec: if native.h265 { Codec::H265 } else { Codec::H264 } });
        let fps = if shown.fps == 0 { native.fps } else { shown.fps.min(native.fps.max(1)) };
        let mb = native.weight(made) / 1_048_576.0;
        let codec = match (made, native.h265) {
            // What it is, also when it is neither of the two.
            (None, true) => codec_name(&x.parts[0].video.codec).to_owned(),
            (Some(Encode { codec: Codec::H265, .. }), _) => t!("H.265 (HEVC)").to_owned(),
            _ => t!("H.264").to_owned(),
        };
        let columns = [
            [t!("Length").to_uppercase(), timeline::time((native.long * 1000.0) as u64), format!("{}x{}", shown.size.0, shown.size.1), format!("{fps}fps")],
            [t!("Size").to_uppercase(), t!("{n} MB", n = i18n::decimal(mb, 2)), codec, mbps(shown.kbps)],
        ];
        for (n, lines) in columns.iter().enumerate() {
            let at = pos2(picture.right() + 16.0 + n as f32 * 140.0, row.top());
            let p = ui.painter();
            s::line(p, at + vec2(0.0, 8.0), Align::Min, &lines[0], w::font_bold(13.0), GREY);
            s::line(p, at + vec2(0.0, 28.0), Align::Min, &lines[1], w::font_bold(18.0), s::TEXT);
            for (i, text) in lines[2..].iter().enumerate() {
                s::line(p, at + vec2(0.0, 49.0 + i as f32 * 18.0), Align::Min, text, w::font(14.0), s::TEXT_DIM);
            }
        }
        hair(ui);

        // Where it goes.
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::hover());
        let browse = Rect::from_min_size(pos2(row.right() - 36.0, row.top()), egui::Vec2::splat(36.0));
        let wide = browse.left() - 14.0 - row.left();
        let name = x.file.file_name().unwrap_or_default().to_string_lossy();
        let folder = x.file.parent().unwrap_or(Path::new("")).display().to_string();
        let name = s::cut(ui.painter(), &name, w::font_bold(14.0), s::TEXT_DIM, wide);
        s::galley(ui.painter(), pos2(row.left(), row.top() + 9.0), Align::Min, name, s::TEXT_DIM);
        let folder = s::cut(ui.painter(), &folder, w::font(14.0), s::TEXT_DIM, wide);
        s::galley(ui.painter(), pos2(row.left(), row.top() + 27.0), Align::Min, folder, s::TEXT_DIM);
        if glyph_button(ui, browse, glyphs::FOLDER, t!("Browse…|steam"), false, ui.is_enabled()).clicked() {
            let mut dialog = rfd::FileDialog::new().set_title(t!("Export Clip to MP4")).add_filter(t!("MP4 File (*.mp4)"), &["mp4"]);
            if let (Some(folder), Some(name)) = (x.file.parent(), x.file.file_name().and_then(|n| n.to_str())) {
                dialog = dialog.set_directory(folder).set_file_name(name);
            }
            if let Some(to) = dialog.save_file() {
                x.file = if to.extension().is_some() { to } else { to.with_extension("mp4") };
                x.trouble = None;
            }
        }
        hair(ui);

        let head = |ui: &mut Ui, text: &str| {
            s::text(ui, text, 14.0, 18.0, s::TEXT);
            ui.add_space(8.0);
        };
        match x.choice.kind {
            Kind::Original => {
                let note = match native.whole {
                    true => t!("The pictures are copied without encoding them again. Such a file starts at a keyframe, so some players show up to a few seconds before the beginning of the clip."),
                    false => t!("The clip has recordings of different sizes, so its pictures are encoded again."),
                };
                s::text(ui, note, 13.0, 18.0, s::TEXT_DIM);
            }
            Kind::FileSize => {
                head(ui, t!("Max File Size"));
                let least = least_file(&native);
                let mut at = SIZES[least..].iter().position(|s| *s >= x.choice.file).unwrap_or(SIZES.len() - 1 - least);
                if SIZES.len() - least > 1 {
                    notches(ui, &mut at, &SIZES[least..].iter().map(|s| file_words(*s)).collect::<Vec<_>>());
                } else {
                    s::text(ui, &file_words(SIZES[least]), 14.0, 18.0, s::TEXT_DIM);
                }
                x.choice.file = SIZES[least + at];
            }
            Kind::Custom => {
                head(ui, t!("Resolution"));
                let all = resolutions(native.size);
                let mut at = all.iter().position(|r| (r.0, r.1) == x.choice.size).unwrap_or(all.len() - 1);
                if all.len() > 1 {
                    notches(ui, &mut at, &all.iter().map(|r| r.2.clone()).collect::<Vec<_>>());
                } else {
                    s::text(ui, t!("The video can't be made smaller than the recording."), 14.0, 18.0, s::TEXT_DIM);
                }
                x.choice.size = (all[at].0, all[at].1);
                hair(ui);
                pick(ui, t!("Frame Rate"), &mut x.choice.fps, &[(30, "30".into(), true), (60, "60".into(), true)]);
                hair(ui);
                let rates = rates(&native, x.choice.size, x.choice.fps);
                if rates.get(x.choice.quality).is_none_or(|r| !r.enabled) {
                    x.choice.quality = rates.iter().position(|r| r.enabled).unwrap_or(3);
                }
                pick(ui, t!("Bitrate"), &mut x.choice.quality, &rates.iter().enumerate().map(|(n, r)| (n, rate_words(r), r.enabled)).collect::<Vec<_>>());
                hair(ui);
                pick(ui, t!("Codec"), &mut x.choice.h265, &[(None, t!("Default|codec").into(), true), (Some(false), t!("H.264").into(), true), (Some(true), t!("H.265 (HEVC)").into(), true)]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HD: Native = Native { size: (1920, 1080), fps: 60, kbps: 12_000, h265: false, long: 30.0, whole: true, bytes: 45_000_000 };

    #[test]
    fn the_choices_are_steams() {
        let names = |size| resolutions(size).into_iter().map(|r| r.2).collect::<Vec<_>>();
        assert_eq!(names((1920, 1080)), ["720p", "1080p"]);
        assert_eq!(names((3440, 1440)), ["860x360", "1720x720", "2580x1080", "3440x1440"]);
        assert_eq!(names((1366, 768)), ["720p", "1366x768"]);
        assert_eq!(names((640, 480)), ["640x480"]);
        assert_eq!(names((1280, 800)), ["800p"]);
        let of = |native: &Native, size, fps| rates(native, size, fps).into_iter().map(|r| (r.kbps, r.native, r.enabled, r.name.is_some())).collect::<Vec<_>>();
        assert_eq!(of(&HD, (1920, 1080), 60), [(15_000, false, false, true), (12_000, true, true, true), (9000, false, true, true), (6000, false, true, true)]);
        // Between two steps: the recording's own takes the place of the next one.
        assert_eq!(of(&Native { kbps: 10_000, ..HD }, (1920, 1080), 60), [(15_000, false, false, true), (12_000, false, false, true), (10_000, true, true, false), (6000, false, true, true)]);
        assert_eq!(of(&Native { kbps: 40_000, ..HD }, (1920, 1080), 60)[0], (40_000, true, true, false));
        assert_eq!(of(&HD, (1280, 720), 30)[1], (5625, false, true, true));
        // Less than all of them: only its own is left.
        assert_eq!(of(&Native { kbps: 700, ..HD }, (1920, 1080), 60)[3], (700, true, true, false));
        assert_eq!(encode(&Native { kbps: 700, ..HD }, &Choice { kind: Kind::Custom, ..Default::default() }).map(|e| e.kbps), Some(700));
    }

    #[test]
    fn a_choice_becomes_an_encoding() {
        let choice = |kind| Choice { kind, ..Default::default() };
        assert_eq!(encode(&HD, &choice(Kind::Original)), None);
        // 25 MB for 30 s are 6826 kbit/s with the sound.
        assert_eq!(encode(&HD, &choice(Kind::FileSize)), Some(Encode { size: (1280, 720), fps: 30, kbps: 5000, codec: Codec::H264 }));
        assert_eq!(encode(&HD, &Choice { file: 100, ..choice(Kind::FileSize) }), None, "it is smaller than that already");
        // 2 MB can't be had: the smallest is 25.
        assert_eq!(SIZES[least_file(&HD)], 25);
        assert_eq!(encode(&HD, &Choice { file: 2, ..choice(Kind::FileSize) }).unwrap().kbps, 5000);
        // Four megabytes of whole pieces for a second of them: over the limit, though the second alone isn't.
        let second = Native { long: 1.0, bytes: 4 << 20, ..HD };
        assert_eq!((encode(&second, &Choice { file: 2, ..choice(Kind::FileSize) }).map(|e| e.kbps), encode(&second, &Choice { file: 5, ..choice(Kind::FileSize) })), (Some(12_000), None));
        for (file, native) in SIZES.iter().flat_map(|f| [5.0, 30.0, 200.0, 3000.0].map(|long| (*f, Native { long, kbps: 60_000, size: (3440, 1440), bytes: (long * 7_500_000.0) as u64, ..HD }))) {
            let file = file.max(SIZES[least_file(&native)]);
            // Short ones are small enough as they are.
            let Some(made) = encode(&native, &Choice { file, ..choice(Kind::FileSize) }) else { continue };
            let mb = f64::from(made.kbps + SOUND) * 1024.0 * native.long / 8.0 / 1_048_576.0;
            // An hour doesn't fit into a gigabyte: that is the largest one.
            assert!(mb <= f64::from(file) + 0.1 || native.long > 2000.0, "{mb} in {file}");
            assert!(made.size.0 <= 3440 && made.size.1 <= 1440);
        }
        let own = Choice { size: (1280, 720), fps: 30, quality: 2, h265: Some(true), ..choice(Kind::Custom) };
        assert_eq!(encode(&HD, &own), Some(Encode { size: (1280, 720), fps: 30, kbps: 4218, codec: Codec::H265 }));
        assert_eq!(encode(&HD, &Choice { quality: 0, ..choice(Kind::Custom) }).unwrap().kbps, 12_000, "not more than there is");
        let several = Native { whole: false, ..HD };
        assert_eq!(encode(&several, &choice(Kind::Original)).map(|e| (e.size, e.kbps)), Some(((1920, 1080), 12_000)));
        // What was kept by an older version, or by a newer one.
        assert_eq!(serde_json::from_str::<Choice>("{\"kind\":\"Custom\",\"more\":1}").unwrap(), choice(Kind::Custom));
    }

    /// A picture that stands still for 24 s, then six seconds of snow.
    fn still_and_snow(root: &Path) -> bool {
        let dir = root.join("video/bg_620_20261227_200000");
        std::fs::create_dir_all(&dir).unwrap();
        let made = std::process::Command::new("ffmpeg")
            .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-f", "lavfi", "-i", "color=c=gray:size=1280x720:rate=30:duration=24", "-f", "lavfi", "-i", "testsrc2=size=1280x720:rate=30:duration=6,noise=alls=40:allf=t"])
            .args(["-filter_complex", "[0:v]setsar=1[a];[1:v]setsar=1[b];[a][b]concat=n=2:v=1:a=0,format=yuv420p[v]", "-map", "[v]", "-c:v", "libx264", "-preset", "ultrafast", "-b:v", "12000k", "-maxrate", "12000k", "-bufsize", "12000k"])
            .args(["-g", "90", "-keyint_min", "90", "-sc_threshold", "0", "-f", "dash", "-seg_duration", "3", "session.mpd"])
            .current_dir(&dir)
            .status();
        made.is_ok_and(|s| s.success())
    }

    #[test]
    fn a_part_that_moves_keeps_to_the_largest_size() {
        let root = std::env::temp_dir().join(format!("aurora-export-size-{}", std::process::id()));
        if still_and_snow(&root) {
            let tape = Tape::new(local::recordings::list(&root).remove(0), false);
            let last = Choice { kind: Kind::FileSize, file: 5, folder: Some(root.clone()), ..Default::default() };
            let x = Window::new(&tape, (24_000, 30_000), "clip", &last).unwrap();
            assert!(x.native.kbps > 9000 && tape.r.sessions[0].videos[0].kbps < 5000, "{} of its own, {} in the whole", x.native.kbps, tape.r.sessions[0].videos[0].kbps);
            let export = Export::start(x.parts.clone(), encode(&x.native, &x.choice), x.file.clone(), &Context::default());
            while export.result().is_none() {
                std::thread::sleep(Duration::from_millis(20));
            }
            assert_eq!(export.result(), Some(Ok(())));
            let size = std::fs::metadata(&x.file).unwrap().len();
            assert!((1 << 20..=5 << 20).contains(&size), "{size}");
            // The still part is a small file as it is.
            let still = Window::new(&tape, (3000, 12_000), "still", &last).unwrap();
            assert!(still.native.weight(None) < 1_048_576.0 && encode(&still.native, &still.choice).is_none(), "{}", still.native.weight(None));
        } else {
            eprintln!("no ffmpeg with libx264: skipped");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_file_gets_a_name_of_its_own() {
        let dir = std::env::temp_dir().join(format!("aurora-export-names-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(free_name(&dir, "Clip"), dir.join("Clip.mp4"));
        std::fs::write(dir.join("Clip.mp4"), "").unwrap();
        assert_eq!(free_name(&dir, "Clip"), dir.join("Clip (2).mp4"));
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(file_name("A/B: \"C\" 12:30?"), "A-B- -C- 12-30");
        assert_eq!((file_name(" ? "), file_name("../../x"), file_name("Portal 2")), ("clip".into(), "------x".into(), "Portal 2".into()));
        // 255 bytes are what most disks take, with the ending and a number.
        assert_eq!((file_name(&"n".repeat(500)).len(), file_name(&"\u{7ae0}".repeat(500))), (120, "\u{7ae0}".repeat(80)));
    }
}
