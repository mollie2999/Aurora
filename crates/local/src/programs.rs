//! The programs of this computer that a player can add to the library: on
//! Linux those of the desktop's own menu. Empty elsewhere, where a program is
//! picked as a file.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Program {
    pub name: String,
    /// The file that starts.
    pub exe: PathBuf,
    /// Its arguments, each in quotes.
    pub args: String,
    /// The command as its entry has it, to show.
    pub command: String,
    pub icon: Option<PathBuf>,
}

/// The programs with their names in `language` ("fr") where they have one.
pub fn all(language: &str) -> Vec<Program> {
    if !cfg!(target_os = "linux") {
        return Vec::new();
    }
    let var = |name: &str, or: &str| std::env::var(name).ok().filter(|v| !v.is_empty()).unwrap_or_else(|| or.into());
    let home = var("HOME", "/");
    let dirs: Vec<PathBuf> = std::iter::once(PathBuf::from(var("XDG_DATA_HOME", &format!("{home}/.local/share"))))
        .chain(var("XDG_DATA_DIRS", "/usr/local/share:/usr/share").split(':').map(PathBuf::from))
        .collect();
    let path: Vec<PathBuf> = var("PATH", "/usr/bin").split(':').map(PathBuf::from).collect();
    in_dirs(&dirs, &path, language, &var("XDG_CURRENT_DESKTOP", ""))
}

fn in_dirs(dirs: &[PathBuf], path: &[PathBuf], language: &str, desktop: &str) -> Vec<Program> {
    // An entry of the first folder stands for those of the same name behind it.
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for dir in dirs {
        let mut folders = vec![dir.join("applications")];
        while let Some(folder) = folders.pop() {
            for entry in fs::read_dir(&folder).into_iter().flatten().flatten() {
                let file = entry.path();
                if file.is_dir() {
                    folders.push(file);
                } else if file.extension().is_some_and(|e| e == "desktop")
                    && seen.insert(file.strip_prefix(dir).unwrap_or(&file).to_path_buf())
                    && let Some(program) = fs::read_to_string(&file).ok().and_then(|text| parse(&text, dirs, path, language, desktop))
                {
                    out.push(program);
                }
            }
        }
    }
    out
}

/// A desktop entry. `None`: hidden, for another desktop than this one, not a
/// program, or its program is not there.
fn parse(text: &str, dirs: &[PathBuf], path: &[PathBuf], language: &str, desktop: &str) -> Option<Program> {
    let lines = text.lines().skip_while(|l| l.trim() != "[Desktop Entry]").skip(1).take_while(|l| !l.starts_with('['));
    let keys: Vec<(&str, &str)> = lines.filter_map(|l| l.split_once('=')).map(|(k, v)| (k.trim(), v.trim())).collect();
    let get = |key: &str| keys.iter().find(|k| k.0 == key).map(|k| k.1);
    if get("Type") != Some("Application") || ["NoDisplay", "Hidden"].iter().any(|k| get(k) == Some("true")) {
        return None;
    }
    let names = |key: &str| get(key).map(|list| list.split(';').any(|name| !name.is_empty() && desktop.split(':').any(|d| d == name)));
    if names("OnlyShowIn") == Some(false) || names("NotShowIn") == Some(true) {
        return None;
    }
    let mut words = split(&get("Exec")?.replace("\\\\", "\\")).into_iter();
    let program = words.next()?;
    // What the desktop would fill in: files, links, the icon, the name.
    let args: Vec<String> = words.filter(|w| !(w.len() == 2 && w.starts_with('%') && w != "%%")).map(|w| w.replace("%%", "%")).collect();
    let args = args.iter().map(|a| quoted(a)).collect::<Vec<_>>().join(" ");
    let exe = if program.contains('/') { Some(PathBuf::from(&program)) } else { path.iter().map(|d| d.join(&program)).find(|p| p.is_file()) }.filter(|p| p.is_file())?;
    Some(Program {
        name: get(&format!("Name[{language}]")).or_else(|| get("Name")).filter(|n| !n.is_empty())?.to_owned(),
        command: if args.is_empty() { program } else { format!("{program} {args}") },
        icon: get("Icon").and_then(|name| icon(name, dirs)),
        exe,
        args,
    })
}

/// A word in quotes. Aurora and a shell read it alike: where double quotes
/// would mean something more, it stands in single ones.
fn quoted(word: &str) -> String {
    if word.contains(['"', '\\', '$', '`']) { format!("'{}'", word.replace('\'', "'\"'\"'")) } else { format!("\"{word}\"") }
}

/// The words of a command: apart by spaces, except inside of double quotes.
fn split(command: &str) -> Vec<String> {
    let (mut words, mut word, mut quoted) = (Vec::new(), None::<String>, false);
    let mut chars = command.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                quoted = !quoted;
                word.get_or_insert_default();
            }
            '\\' if quoted => word.get_or_insert_default().extend(chars.next()),
            ' ' | '\t' if !quoted => words.extend(word.take()),
            _ => word.get_or_insert_default().push(c),
        }
    }
    words.extend(word);
    words
}

/// The picture of a program: a file, or a name in the icons every theme falls back to.
// shortcut: icons that only a theme has are not found; read index.theme when they are missed.
fn icon(name: &str, dirs: &[PathBuf]) -> Option<PathBuf> {
    if name.starts_with('/') {
        return Some(PathBuf::from(name)).filter(|p| p.is_file());
    }
    const SIZES: [&str; 7] = ["64x64", "48x48", "128x128", "256x256", "512x512", "32x32", "scalable"];
    dirs.iter().find_map(|dir| {
        let themed = SIZES.iter().map(|size| dir.join("icons/hicolor").join(size).join("apps"));
        let folders = themed.chain([dir.join("pixmaps")]);
        folders.flat_map(|folder| ["png", "svg"].map(|end| folder.join(format!("{name}.{end}")))).find(|p| p.is_file())
    })
}

/// Whether `exe` is the program of this entry.
pub fn is(program: &Program, exe: &str) -> bool {
    Path::new(exe.trim().trim_matches('"')) == program.exe
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn the_menu_of_the_desktop_gives_names_commands_and_pictures() {
        let top = std::env::temp_dir().join(format!("sir-programs-{}", std::process::id()));
        let _ = fs::remove_dir_all(&top);
        let (own, system, bin) = (top.join("own"), top.join("system"), top.join("bin"));
        let write = |path: PathBuf, text: &str| {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        };
        write(bin.join("shot"), "");
        write(bin.join("tool"), "");
        write(system.join("icons/hicolor/48x48/apps/shot.png"), "");
        let entry = |more: &str| format!("# a remark\n[Desktop Entry]\nType=Application\n{more}\n[Desktop Action x]\nName=Not this\nExec=no\n");
        write(system.join("applications/shot.desktop"), &entry("Name=Screenshot\nName[fr]=Capture d'écran\nIcon=shot\nExec=shot --interactive \"a \\\\\"b\\\\\"\" %U"));
        write(system.join("applications/kde/tool.desktop"), &entry(&format!("Name=Tool\nExec={}", bin.join("tool").display())));
        write(system.join("applications/hidden.desktop"), &entry("Name=Hidden\nNoDisplay=true\nExec=tool"));
        write(system.join("applications/panel.desktop"), &entry("Name=Panel\nOnlyShowIn=X-Cinnamon;\nExec=tool"));
        write(system.join("applications/not-here.desktop"), &entry("Name=Not here\nNotShowIn=KDE;sway;\nExec=tool"));
        write(system.join("applications/gone.desktop"), &entry("Name=Gone\nExec=not-installed"));
        write(system.join("applications/mine.desktop"), &entry("Name=Of the system\nExec=tool"));
        write(own.join("applications/mine.desktop"), &entry("Name=Mine\nExec=tool %f"));

        let mut found = in_dirs(&[own, system.clone()], &[bin.clone()], "fr", "sway:wlroots");
        found.sort_by(|a, b| a.name.cmp(&b.name));
        assert_eq!(found.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Capture d'écran", "Mine", "Tool"]);
        assert_eq!(found[0].command, r#"shot "--interactive" 'a "b"'"#);
        assert_eq!([r"C:\x", "it's", r#"it's "b""#].map(quoted), [r"'C:\x'", r#""it's""#, r#"'it'"'"'s "b"'"#]);
        assert_eq!((&found[0].exe, &found[0].icon), (&bin.join("shot"), &Some(system.join("icons/hicolor/48x48/apps/shot.png"))));
        assert_eq!((found[1].command.as_str(), found[1].args.as_str()), ("tool", ""));
        assert!(is(&found[2], &format!("\"{}\"", bin.join("tool").display())));
        let _ = fs::remove_dir_all(&top);
    }
}
