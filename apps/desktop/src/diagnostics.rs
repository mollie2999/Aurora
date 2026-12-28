//! What helps to find a fault: this computer, the last lines of the log and the
//! last crash. It is only shown, to be read and copied. Nothing is sent.
//!
//! The recent lines, the note of a crash and the cleaning of a text are adapted
//! from SteamInRust by madonchik123.

use i18n::t;
use std::collections::{BTreeSet, VecDeque};
use std::net::{IpAddr, Ipv4Addr};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use tracing::field::{Field, Visit};
use tracing_subscriber::layer::{Context, Layer};

const MAX_LINES: usize = 200;
/// The note of a crash that nobody was told of yet, and of the last one before it.
const CRASH: &str = "crash.txt";
const OLD_CRASH: &str = "crash.old.txt";

static RECENT: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());
/// Names that belong to a person or this computer, see [`hide`].
static NAMES: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
/// Vendor, renderer and version of OpenGL, known once the window is there.
static GRAPHICS: OnceLock<[String; 3]> = OnceLock::new();

// ---------- log and crashes ----------

/// Keeps the last lines of the log in memory.
pub struct Recent;

#[derive(Default)]
struct Line(String);

impl Visit for Line {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        match field.name() {
            "message" => self.0 = format!("{value:?} {}", self.0),
            name => self.0.push_str(&format!("{name}={value:?} ")),
        }
    }
}

impl<S: tracing::Subscriber> Layer<S> for Recent {
    fn on_event(&self, event: &tracing::Event<'_>, _: Context<'_, S>) {
        let mut line = Line::default();
        event.record(&mut line);
        let meta = event.metadata();
        // A crash can be logged while the lines are read: that one is lost here, not in the file.
        let Ok(mut recent) = RECENT.try_lock() else { return };
        if recent.len() == MAX_LINES {
            recent.pop_front();
        }
        recent.push_back(format!("{:5} {}: {}", meta.level(), meta.target(), line.0.trim_end()));
    }
}

fn recent() -> String {
    let lines = RECENT.try_lock().map(|lines| Vec::from_iter(lines.iter().cloned())).unwrap_or_default();
    scrub(&lines.join("\n"))
}

/// The folder with `aurora.log`, the log of the run before and the note of a crash.
pub fn log_folder() -> PathBuf {
    client::store::config_dir()
}

/// Writes a panic to the log, and for the main thread, which takes Aurora down,
/// also the note of the crash.
///
/// shortcut: a crash in a C library or an end by the system leaves no note;
/// that would need a handler of signals or a second process.
pub fn watch_crashes() {
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current();
        let what = scrub(&format!("{info}"));
        tracing::error!("thread {} {what}", thread.name().unwrap_or("without a name"));
        if thread.name() == Some("main") {
            let note = format!("Aurora {}\n{what}\n\n{}\n", env!("CARGO_PKG_VERSION"), recent());
            let _ = client::store::write_private(&log_folder().join(CRASH), note.as_bytes());
        }
        usual(info);
    }));
}

/// Whether Aurora crashed the last time. The note stays for [`report`].
pub fn crashed_before() -> bool {
    told(&log_folder())
}

fn told(folder: &Path) -> bool {
    std::fs::rename(folder.join(CRASH), folder.join(OLD_CRASH)).is_ok()
}

// ---------- cleaning ----------

/// Names that must not stand in a report: accounts with their numbers, from
/// which anybody can work out the SteamID, and the name of the profile.
pub fn hide(names: impl IntoIterator<Item = String>) {
    // Shorter ones are found in too many places that have nothing to do with them.
    NAMES.lock().unwrap().extend(names.into_iter().filter(|name| name.trim().chars().count() > 2));
}

/// `text` without home folder, names, SteamIDs, tokens, passwords, email and
/// network addresses. It takes out too much where it cannot know: a version
/// such as 1.0.0.8 looks like an address.
pub fn scrub(text: &str) -> String {
    let home = ["HOME", "USERPROFILE"].iter().find_map(|name| std::env::var(name).ok()).unwrap_or_default();
    let mut names = NAMES.lock().map(|names| names.clone()).unwrap_or_default();
    let user = Path::new(&home).file_name().map(|user| user.to_string_lossy().into_owned());
    let users = ["USER", "USERNAME"].iter().filter_map(|name| std::env::var(name).ok()).chain(user);
    names.extend(users.filter(|user| user.len() > 2));
    names.extend(Some(client::machine_name()).filter(|name| name.len() > 2 && !name.eq_ignore_ascii_case("aurora")));
    clean(text, &home, &names)
}

fn clean(text: &str, home: &str, names: &BTreeSet<String>) -> String {
    text.lines().map(|line| clean_line(line, home, names)).collect::<Vec<_>>().join("\n")
}

fn clean_line(line: &str, home: &str, names: &BTreeSet<String>) -> String {
    let mut line = line.to_owned();
    if home.len() > 3 {
        // As it is, with the slashes of a link and as a text in quotes has it.
        for home in [home.to_owned(), home.replace('\\', "/"), home.replace('\\', "\\\\")] {
            line = line.replace(&home, "~");
        }
    }
    line = without_secrets(&line);
    // Folders that are named after the number of an account, whoever it is.
    for folder in ["userdata", "offline"] {
        line = replace_after(&line, folder, &['/', '\\'], |c| !c.is_ascii_digit(), "[account]");
    }
    line = replace_runs(&line, |c| c.is_ascii_alphanumeric() || "-_.+".contains(c), |run, _| is_token(run).then_some("[token]"));
    line = replace_runs(&line, |c| c.is_alphanumeric() || "-_.+@".contains(c), |run, _| run.trim_matches('@').contains('@').then_some("[email]"));
    line = replace_runs(&line, |c| c.is_ascii_digit(), |run, _| (run.len() == 17 && run.starts_with("7656119")).then_some("[steamid]"));
    line = replace_runs(&line, |c| c.is_ascii_alphanumeric() || "_:".contains(c), |run, _| is_old_steam_id(run).then_some("[steamid]"));
    line = replace_runs(&line, |c| c.is_ascii_digit() || c == '.', |run, _| run.parse::<Ipv4Addr>().is_ok().then_some("[address]"));
    line = replace_runs(&line, |c| c.is_ascii_hexdigit() || "-:".contains(c), |run, alone| (alone && is_address(run)).then_some("[address]"));
    for name in names {
        line = replace_word(&line, name.trim());
    }
    line
}

/// Gives each run of characters of `set` to `by`, which may name what stands
/// there instead. It also hears whether the run is alone, without a letter or a
/// digit that touches it. Dots and colons around a run belong to the sentence.
fn replace_runs(text: &str, set: impl Fn(char) -> bool, by: impl Fn(&str, bool) -> Option<&'static str>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find(&set) {
        let end = rest[start..].find(|c| !set(c)).map_or(rest.len(), |n| start + n);
        let run = rest[start..end].trim_matches(['.', ':', '-']);
        let from = start + rest[start..end].find(run).unwrap_or(0);
        let to = from + run.len();
        let touches = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
        let alone = !touches(rest[..from].chars().next_back()) && !touches(rest[to..].chars().next());
        out.push_str(&rest[..from]);
        out.push_str(by(run, alone).filter(|_| !run.is_empty()).unwrap_or(run));
        out.push_str(&rest[to..end]);
        rest = &rest[end..];
    }
    out + rest
}

/// A signed token (JSON Web Token), or a long random text.
fn is_token(run: &str) -> bool {
    let has = |what: fn(&u8) -> bool| run.as_bytes().iter().any(what);
    let hex = run.len() >= 32 && run.bytes().all(|b| b.is_ascii_hexdigit());
    let random = run.len() >= 40 && has(u8::is_ascii_digit) && has(u8::is_ascii_lowercase) && has(u8::is_ascii_uppercase);
    hex || random || run.len() > 20 && run.starts_with("eyJ")
}

/// `U:1:22202` or `STEAM_0:0:11101`.
fn is_old_steam_id(run: &str) -> bool {
    let parts: Vec<_> = run.split(':').collect();
    let number = |part: &&str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    parts.len() == 3 && (parts[0].len() == 1 || parts[0].starts_with("STEAM_")) && !number(&parts[0]) && parts[1..].iter().all(number)
}

/// An IPv6 address, or the address of a network card.
fn is_address(run: &str) -> bool {
    let card = |sign| run.split(sign).count() == 6 && run.split(sign).all(|part| part.len() == 2);
    // `a::b` could be a path in Rust.
    card(':') || card('-') || run.contains(|c: char| c.is_ascii_digit()) && run.parse::<IpAddr>().is_ok()
}

/// `word` wherever it stands alone, in capitals or not.
fn replace_word(text: &str, word: &str) -> String {
    let (low, word) = (text.to_ascii_lowercase(), word.to_ascii_lowercase());
    let mut out = String::with_capacity(text.len());
    let mut from = 0;
    while let Some(start) = low[from..].find(&word).map(|n| from + n).filter(|_| !word.is_empty()) {
        let end = start + word.len();
        let touches = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
        let alone = !touches(text[..start].chars().next_back()) && !touches(text[end..].chars().next());
        out.push_str(&text[from..start]);
        out.push_str(if alone { "[name]" } else { &text[start..end] });
        from = end;
    }
    out + &text[from..]
}

/// Puts `by` in the place of what follows `word` and at least one of `between`,
/// up to the first character that `ends` it, wherever `word` stands.
fn replace_after(text: &str, word: &str, between: &[char], ends: impl Fn(char) -> bool, by: &str) -> String {
    let low = text.to_ascii_lowercase();
    let mut out = String::with_capacity(text.len());
    let mut from = 0;
    while let Some(after) = low[from..].find(word).map(|n| from + n + word.len()) {
        let start = text.len() - text[after..].trim_start_matches(between).len();
        let end = text[start..].find(&ends).map_or(text.len(), |n| start + n);
        out.push_str(&text[from..start]);
        if start > after && end > start {
            out.push_str(by);
            from = end;
        } else {
            from = start;
        }
    }
    out + &text[from..]
}

/// Where `text` ends when its opening quote is the last one of `opening`: at the
/// same quote with as many backslashes before it. One with more belongs to it.
fn quote_end(opening: &str, text: &str) -> usize {
    let slashes = |before: &str| before.len() - before.trim_end_matches('\\').len();
    let at = opening.rfind(['"', '\'']).unwrap_or(0);
    let (quote, level) = (&opening[at..at + 1], slashes(&opening[..at]));
    text.match_indices(quote).find(|(n, _)| slashes(&text[..*n]) == level).map_or(text.len(), |(n, _)| n - level)
}

/// Takes the values out that follow a name such as `password=`, all of them.
fn without_secrets(line: &str) -> String {
    /// Matched at the end of a longer name too: `access_token`, `client_secret`.
    const NAMES: [&str; 17] = [
        "token", "sessionid", "session_id", "steamloginsecure", "password", "passwd", "secret", "apikey", "api_key", "nonce", "ticket", "email", "account", "account_name",
        "accountid", "account_id", "username",
    ];
    /// Everything that follows on the line belongs to these.
    const WHOLE_LINE: [&str; 2] = ["cookie", "authorization"];
    let low = line.to_ascii_lowercase();
    let mut out = String::with_capacity(line.len());
    let mut from = 0;
    let mut at = 0;
    // Each place where a value can begin: after = or :, or after the word "Bearer".
    while let Some(sign) = low[at..].find(['=', ':']).map(|n| at + n) {
        at = sign + 1;
        let name = low[..sign].trim_end_matches([' ', '"', '\'', '\\']);
        let (before, name) = name.split_at(name.trim_end_matches(|c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-').len());
        let whole = WHOLE_LINE.iter().any(|end| name.ends_with(end));
        // A web address has its key as `?key=` or `&key=`.
        let key = name == "key" && before.ends_with(['?', '&']);
        if !whole && !key && !NAMES.iter().any(|end| name.ends_with(end)) {
            continue;
        }
        let start = at + low[at..].len() - low[at..].trim_start_matches([' ', '"', '\'', '\\']).len();
        let quoted = line[at..start].contains(['"', '\'']);
        let end = match quoted {
            _ if whole => line.len(),
            true => start + quote_end(&line[at..start], &line[start..]),
            false => line[start..].find([' ', '\t', ',', ';', '&', ')', '}', ']']).map_or(line.len(), |n| start + n),
        };
        // The note of a crash is cleaned when it is written and again in the report.
        let done = !whole && line[start..].starts_with("[redacted]");
        if start < end && start >= from && !done {
            out.push_str(&line[from..start]);
            out.push_str("[redacted]");
            from = end;
            at = end;
        }
    }
    replace_after(&(out + &line[from..]), "bearer", &[' '], |c| [' ', '"', '\'', ','].contains(&c), "[redacted]")
}

// ---------- this computer ----------

/// Asks the graphics driver for its name while its context is at hand.
pub fn note_graphics(gl: &eframe::glow::Context) {
    use eframe::glow::{self, HasContext};
    // SAFETY: reads three constant texts of the context that is current while the app is made.
    let texts = unsafe { [glow::VENDOR, glow::RENDERER, glow::VERSION].map(|name| gl.get_parameter_string(name)) };
    let _ = GRAPHICS.set(texts);
}

/// This computer, in the words of Steam's own window and without anything that
/// names it or its owner: no names, serial numbers, folders or addresses.
///
/// shortcut: manufacturer, processor, memory and kernel are read on Linux only;
/// Windows and macOS would each need their own calls.
pub fn system_info(screen: Option<egui::Vec2>, libraries: &[PathBuf]) -> String {
    let read = |path: &str| std::fs::read_to_string(path).ok().map(|text| text.trim().to_owned()).filter(|text| !text.is_empty());
    let mut out: Vec<(&str, Vec<String>)> = Vec::new();

    let mut computer = Vec::new();
    computer.extend(read("/sys/class/dmi/id/sys_vendor").map(|name| t!("Manufacturer: {name}", name = name)));
    computer.extend(read("/sys/class/dmi/id/product_name").map(|name| t!("Model: {name}", name = name)));
    // The kinds of chassis in the SMBIOS standard.
    computer.extend(match read("/sys/class/dmi/id/chassis_type").as_deref() {
        Some("3" | "4" | "6" | "7" | "13" | "35") => Some(t!("Form Factor: Desktop").to_owned()),
        Some("8" | "9" | "10" | "14" | "31" | "32") => Some(t!("Form Factor: Laptop").to_owned()),
        _ => None,
    });
    out.push((t!("Computer Information:"), computer));

    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    out.push((t!("Processor Information:"), processor(&read("/proc/cpuinfo").unwrap_or_default(), threads)));

    let name = read("/etc/os-release").and_then(|text| os_name(&text)).unwrap_or_else(|| std::env::consts::OS.to_owned());
    let mut system = vec![t!("{name} ({bits} bit)", name = name, bits = usize::BITS)];
    system.extend(read("/proc/sys/kernel/osrelease").map(|version| t!("Kernel Version: {version}", version = version)));
    let desktop = ["XDG_CURRENT_DESKTOP", "XDG_SESSION_TYPE"].iter().filter_map(|name| std::env::var(name).ok()).filter(|text| !text.is_empty());
    let desktop = desktop.collect::<Vec<_>>().join(", ");
    system.extend(Some(desktop).filter(|text| !text.is_empty()).map(|name| t!("Desktop: {name}", name = name)));
    out.push((t!("Operating System:"), system));

    let build = if cfg!(debug_assertions) { " (debug)" } else { "" };
    let mut aurora = vec![t!("Version: {version}", version = format!("Aurora {}{build}, {}", env!("CARGO_PKG_VERSION"), std::env::consts::ARCH))];
    aurora.push(t!("UI Language: {name}", name = i18n::language().native_name()));
    out.push((t!("Client Information:"), aurora));

    let mut video = Vec::new();
    if let Some([vendor, renderer, version]) = GRAPHICS.get() {
        video = vec![t!("Driver: {name}", name = format!("{vendor}, {renderer}")), t!("OpenGL Version: {version}", version = version)];
    }
    video.extend(screen.map(|size| t!("Primary Display Resolution: {size}", size = format!("{} x {}", size.x.round(), size.y.round()))));
    out.push((t!("Video Card:"), video));

    let memory = read("/proc/meminfo").and_then(|text| memory(&text));
    out.push((t!("Memory:"), memory.map(|bytes| t!("RAM: {size}", size = ui::bytes(bytes))).into_iter().collect()));

    let space = libraries.iter().enumerate().filter_map(|(i, library)| {
        let (free, all) = (local::manage::available_space(library)?, local::manage::total_space(library)?);
        Some(t!("Library folder {n}: {free} free of {all}", n = i + 1, free = ui::bytes(free), all = ui::bytes(all)))
    });
    out.push((t!("Storage:"), space.collect()));

    let text = |(title, lines): (&str, Vec<String>)| format!("{title}\n{}\n", lines.iter().map(|line| format!("    {line}\n")).collect::<String>());
    out.into_iter().filter(|part| !part.1.is_empty()).map(text).collect::<String>().trim_end().to_owned()
}

fn processor(cpuinfo: &str, threads: usize) -> Vec<String> {
    let of = |line: &str, name: &str| line.split_once(':').filter(|(key, _)| key.trim() == name).map(|(_, value)| value.trim().to_owned());
    let first = |name: &str| cpuinfo.lines().find_map(|line| of(line, name));
    let mut out = Vec::new();
    out.extend(first("vendor_id").map(|name| t!("CPU Vendor: {name}", name = name)));
    out.extend(first("model name").map(|name| t!("CPU Brand: {name}", name = name)));
    out.push(t!("{n} logical processors", n = threads));
    // A core is named by its number within its processor.
    let value = |block: &str, name: &str| block.lines().find_map(|line| of(line, name));
    let cores: BTreeSet<_> = cpuinfo.split("\n\n").filter_map(|block| Some((value(block, "physical id")?, value(block, "core id")?))).collect();
    if !cores.is_empty() {
        out.push(t!("{n} physical processors", n = cores.len()));
    }
    out
}

fn os_name(os_release: &str) -> Option<String> {
    let name = os_release.lines().find_map(|line| line.strip_prefix("PRETTY_NAME="))?;
    Some(name.trim_matches(['"', '\'']).to_owned())
}

fn memory(meminfo: &str) -> Option<u64> {
    let line = meminfo.lines().find_map(|line| line.strip_prefix("MemTotal:"))?;
    line.trim().strip_suffix("kB")?.trim().parse::<u64>().ok().map(|kb| kb * 1024)
}

/// `system` from [`system_info`], the last crash and the recent lines of the log.
pub fn report(system: &str) -> String {
    report_from(&log_folder(), system)
}

fn report_from(folder: &Path, system: &str) -> String {
    let note = folder.join(OLD_CRASH);
    let crash = std::fs::read_to_string(&note).unwrap_or_default();
    let when = note.metadata().and_then(|m| m.modified()).ok().and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok()).map(|at| ui::date(at.as_secs()));
    let part = |title: &str, text: String| if text.trim().is_empty() { String::new() } else { format!("\n\n{title}\n{}", text.trim_end()) };
    format!("{system}{}{}", part(&format!("{} {}", t!("Last crash:"), when.unwrap_or_default()), scrub(&crash)), part(t!("Recent lines of the log:"), recent()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cleaned(line: &str) -> String {
        clean(line, "/home/ferris", &["Demo Player".to_owned(), "demo_account".to_owned(), "ferris".to_owned(), "workshop-pc".to_owned()].into())
    }

    #[test]
    fn every_secret_of_a_line_is_taken_out() {
        let line = r#"GET /x?access_token=abc123&key=DEF456&page=2 refresh_token: ghi789, password="two words" secret='x y' done"#;
        assert_eq!(cleaned(line), r#"GET /x?access_token=[redacted]&key=[redacted]&page=2 refresh_token: [redacted], password="[redacted]" secret='[redacted]' done"#);
        assert_eq!(cleaned(r#"{"client_secret":"a b","n":1,"token":"c"}"#), r#"{"client_secret":"[redacted]","n":1,"token":"[redacted]"}"#);
        assert_eq!(cleaned(r#"body={\"password\":\"hunter2\"}"#).contains("hunter2"), false);
        assert_eq!(cleaned("token=Some(\"abc\") left"), "token=[redacted]) left");
        // The rest of these lines is one value.
        assert_eq!(cleaned("Cookie: sessionid=1; steamLoginSecure=2; browserid=3"), "Cookie: [redacted]");
        assert_eq!(cleaned("authorization: Bearer abc def"), "authorization: [redacted]");
        assert_eq!(cleaned("sent Bearer abc to them"), "sent Bearer [redacted] to them");
        assert_eq!(cleaned("Bearer abc, bearer  def and forbearers"), "Bearer [redacted], bearer  [redacted] and forbearers");
        // Cleaned twice is the same as once.
        for line in ["a token=abc [x] password: \"y\"", "Cookie: a=1; b=2", "sent Bearer abc to 10.0.0.1 and 76561198000000001", "/userdata/22202/x password=\"a\\\"b\""] {
            assert_eq!(cleaned(&cleaned(line)), cleaned(line));
        }
        // Words that only look like it stay.
        for line in ["token expired: ask again", "hotkey: F12", "monkey=1", "3 tokens", "keyboard: fr"] {
            assert_eq!(cleaned(line), line);
        }
    }

    #[test]
    fn a_quote_inside_of_a_secret_does_not_end_it() {
        assert_eq!(cleaned(r#"password="a\"b secret tail" left"#), r#"password="[redacted]" left"#);
        assert_eq!(cleaned(r#"password="it's secret" left"#), r#"password="[redacted]" left"#);
        // The same as a text inside of a text.
        assert_eq!(cleaned(r#"body={\"password\":\"a\\\"b tail\",\"n\":1}"#), r#"body={\"password\":\"[redacted]\",\"n\":1}"#);
        // Without an end the rest of the line goes.
        assert_eq!(cleaned(r#"password="a\" b"#), r#"password="[redacted]"#);
    }

    #[test]
    fn tokens_are_found_without_a_name() {
        assert_eq!(cleaned("got eyJhbGciOiJFZERTQSJ9.eyJzdWIiOiI3NiJ9.sig-na_ture, ok"), "got [token], ok");
        assert_eq!(cleaned("0123456789ABCDEF0123456789abcdef 0123456789ABCDEF0123456789abcdef"), "[token] [token]");
        assert_eq!(cleaned("depot 1361211 manifest 8734920174629301823"), "depot 1361211 manifest 8734920174629301823");
    }

    #[test]
    fn people_and_folders_are_taken_out() {
        assert_eq!(cleaned("/home/ferris/.config/x and /home/ferris/y"), "~/.config/x and ~/y");
        assert_eq!(cleaned("/run/media/ferris/games"), "/run/media/[name]/games");
        assert_eq!(cleaned("Demo Player (demo_account) on WORKSHOP-PC"), "[name] ([name]) on [name]");
        assert_eq!(cleaned("demo_accounts ferrisoxide"), "demo_accounts ferrisoxide", "part of another word");
        assert_eq!(cleaned("mail to a.b+c@example.com, now"), "mail to [email], now");
        let windows = clean(r"C:\Users\Ann\x C:/Users/Ann/y C:\\Users\\Ann\\z", r"C:\Users\Ann", &BTreeSet::new());
        assert_eq!(windows, r"~\x ~/y ~\\z");
    }

    #[test]
    fn steam_ids_are_taken_out_in_each_form() {
        assert_eq!(cleaned("76561198000000001 and id76561198000000002."), "[steamid] and id[steamid].");
        assert_eq!(cleaned("[U:1:22202] STEAM_0:0:11101"), "[[steamid]] [steamid]");
        assert_eq!(cleaned("couldn't save /home/ferris/.config/x/offline/22202/library.json: full"), "couldn't save ~/.config/x/offline/[account]/library.json: full");
        assert_eq!(cleaned(r"S:\Steam\userdata\22202\config S:\\Steam\\userdata\\22202"), r"S:\Steam\userdata\[account]\config S:\\Steam\\userdata\\[account]");
        assert_eq!(cleaned("offline 22202 and userdata/anonymous/x"), "offline 22202 and userdata/anonymous/x");
        let own = ["22202".to_owned()].into();
        assert_eq!(clean("friend code 22202 not 122202", "", &own), "friend code [name] not 122202");
        assert_eq!(cleaned("account_id=22202 app 1145360 at 12:30:05"), "account_id=[redacted] app 1145360 at 12:30:05");
    }

    #[test]
    fn network_addresses_are_taken_out() {
        assert_eq!(cleaned("from 192.168.1.20:27015 to 10.0.0.1."), "from [address]:27015 to [address].");
        assert_eq!(cleaned("[2001:db8::7]:443 fe80::1ff:fe23:4567:890a"), "[[address]]:443 [address]");
        assert_eq!(cleaned("card 01:23:45:67:89:ab or 01-23-45-67-89-AB"), "card [address] or [address]");
        assert_eq!(cleaned("std::fmt::Debug add::b 1.2.3 rc8"), "std::fmt::Debug add::b 1.2.3 rc8");
    }

    #[test]
    fn the_computer_is_read_from_the_files_of_linux() {
        let core = |n: u32, id: u32| format!("processor\t: {n}\nvendor_id\t: AuthenticAMD\nmodel name\t: AMD Ryzen 7\nphysical id\t: 0\ncore id\t\t: {id}\n");
        let cpuinfo = [core(0, 0), core(1, 0), core(2, 1), core(3, 1)].join("\n");
        assert_eq!(processor(&cpuinfo, 4), ["CPU Vendor: AuthenticAMD", "CPU Brand: AMD Ryzen 7", "4 logical processors", "2 physical processors"]);
        assert_eq!(processor("", 8), ["8 logical processors"]);
        assert_eq!(os_name("NAME=x\nPRETTY_NAME=\"Arch Linux\"\n").as_deref(), Some("Arch Linux"));
        assert_eq!(memory("MemTotal:       32768 kB\nMemFree: 1 kB"), Some(33_554_432));
    }

    #[test]
    fn a_report_of_this_computer_names_nobody() {
        let text = system_info(Some(egui::vec2(2560.0, 1440.0)), &[std::env::temp_dir()]);
        assert!(text.contains("Primary Display Resolution: 2560 x 1440") && text.contains("Library folder 1: "), "{text}");
        let machine = client::machine_name();
        assert!(machine == "Aurora" || !text.contains(&machine), "{text}");
        assert!(!text.contains(&*std::env::temp_dir().to_string_lossy()), "{text}");
    }

    #[test]
    fn a_crash_is_told_once_and_its_note_stays() {
        let folder = std::env::temp_dir().join(format!("aurora-crash-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        assert!(!told(&folder));
        std::fs::write(folder.join(CRASH), "x").unwrap();
        assert!(told(&folder) && !told(&folder));
        let report = report_from(&folder, "Memory:");
        assert!(report.starts_with("Memory:\n\nLast crash: ") && report.contains(" 20") && report.contains("\nx"), "{report}");
        let _ = std::fs::remove_dir_all(&folder);
    }
}
