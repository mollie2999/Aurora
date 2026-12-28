//! Recordings of the demo: two games in the background and a clip of each. The
//! system's ffmpeg makes them once out of pictures of the store, or out of its
//! test picture when these can't be had, in a folder of the cache. Cutting,
//! exporting and deleting work on these files.

use client::Event;
use client::recordings::{Request, Response, answer};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const HOUR: u64 = 3600;

/// A video: its folder, the seconds, the pieces that are gone and the pictures.
type Film = (&'static str, u32, u32, u32, &'static [&'static str]);

const FILMS: [Film; 4] = [
    ("bg_620_20261108_200012", 150, 4, 620, &["ss_f3f6787d74739d3b2ec8a484b5c994b3d31ef325", "ss_6a4f5afdaa98402de9cf0b59fed27bab3256a6f4", "ss_0cdd90fafc160b52d08b303d205f9fd4e83cf164"]),
    ("bg_620_20261108_200330", 40, 0, 620, &["ss_ec35a739b4b33270eb170d9e561c5b016cba50a6"]),
    ("bg_620_20261106_183000", 60, 0, 620, &["ss_3d13161104a04603a0524536770c5f74626db4c0"]),
    ("bg_1145360_20261107_210003", 90, 0, 1_145_360, &["ss_c0fed447426b69981cf1721756acf75369801b31", "ss_8a9f0953e8a014bd3df2789c2835cb787cd3764d", "ss_68300459a8c3daacb2ec687adcdbf4442fcc4f47"]),
];

/// A timeline: its name, how many hours ago the game was started, and what happened.
const LINES: [(&str, u64, &str); 3] = [
    (
        "timeline_620_20261108_200000",
        3,
        r#"{"time":"0","type":"gamemode","mode":3},{"time":"24000","type":"gamemode","mode":1},{"time":"0","type":"state_description","title":"Main menu"},
        {"time":"24000","type":"state_description","title":"Chapter 2: The Cold Boot"},{"time":"118000","type":"state_description","title":"Chapter 3: The Return"},
        {"time":"24000","type":"phase","duration":"94000","tags":[{"group":"Mode","name":"Co-op","icon":"steam_pair_blue","priority":"40"},{"group":"Mode","name":"Timed","icon":"steam_timer","priority":"30"},{"group":"Map","name":"Community map","priority":"10"}],"attributes":[{"group":"Portals","value":"23 portals","priority":"60"}]},
        {"time":"46000","type":"event","icon":"steam_flag","title":"Test chamber 04","description":"Solved in 1:12","priority":"60","duration":"0"},
        {"time":"70000","type":"event","icon":"steam_bolt_yellow","title":"Laser grid","priority":"30","duration":"22000"},{"time":"97000","type":"achievement","achievement_name":"ACH.WAKE_UP"},
        {"time":"121000","type":"usermarker","icon":"steam_marker","title":"The jump"},{"time":"133000","type":"event","icon":"steam_death_red","title":"Fell into the goo","priority":"40","duration":"0"},
        {"time":"215000","type":"event","icon":"steam_star","title":"Lift found","priority":"40","duration":"0"}"#,
    ),
    ("timeline_620_20261106_183000", 52, r#"{"time":"0","type":"gamemode","mode":1},{"time":"20000","type":"event","icon":"steam_flag","title":"Test chamber 03","priority":"60","duration":"0"}"#),
    (
        "timeline_1145360_20261107_210000",
        27,
        r#"{"time":"0","type":"gamemode","mode":1},{"time":"0","type":"state_description","title":"Tartarus"},{"time":"61000","type":"state_description","title":"Asphodel"},
        {"time":"36000","type":"event","icon":"steam_crown_yellow","title":"Megaera defeated","priority":"80","duration":"0"},{"time":"74000","type":"event","icon":"steam_heart_red","title":"Centaur Heart","priority":"20","duration":"0"}"#,
    ),
];

fn folder() -> PathBuf {
    directories::ProjectDirs::from("dev", "SteamInRust", "SteamInRust").map_or_else(std::env::temp_dir, |d| d.cache_dir().to_path_buf()).join("demo-recordings")
}

fn film(dir: &Path, (id, seconds, gone, game, pictures): Film) -> bool {
    let to = dir.join("steam/video").join(id);
    let _ = std::fs::remove_dir_all(&to);
    if std::fs::create_dir_all(&to).is_err() {
        return false;
    }
    let each = seconds / pictures.len() as u32;
    let run = |inputs: Vec<String>, filter: String| {
        Command::new("ffmpeg")
            .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y"])
            .args(inputs)
            .args(["-f", "lavfi", "-i", "anoisesrc=color=brown:amplitude=0.05:sample_rate=48000", "-filter_complex", &filter, "-map", "[v]", "-map", &format!("{}:a", pictures.len()), "-t", &seconds.to_string()])
            .args(["-c:v", "libx264", "-preset", "superfast", "-crf", "24", "-pix_fmt", "yuv420p", "-g", "90", "-keyint_min", "90", "-sc_threshold", "0", "-c:a", "aac", "-b:a", "128k", "-f", "dash", "-seg_duration", "3", "session.mpd"])
            .current_dir(&to)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    };
    let count = pictures.len();
    // A walk over each picture, which is read and scaled once.
    let walk = |n: usize| {
        format!("[{n}:v]scale=1440:810,format=yuv420p,loop=loop=-1:size=1,fps=30,setpts=N/30/TB,crop=1280:720:x='80+80*sin(t/6)':y='45+45*cos(t/7)',trim=duration={each},setsar=1[p{n}];")
    };
    let joined: String = (0..count).map(|n| format!("[p{n}]")).collect();
    let filter = format!("{}{joined}concat=n={count}:v=1:a=0[v]", (0..count).map(walk).collect::<String>());
    let store = |p: &&str| ["-i".to_owned(), format!("https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/{game}/{p}.1920x1080.jpg")];
    let test = |_: &&str| ["-f", "lavfi", "-i", "testsrc2=size=1280x720:rate=30:duration=0.03"].map(String::from);
    let made = run(pictures.iter().flat_map(store).collect(), filter.clone()) || run(pictures.iter().flat_map(test).collect(), filter);
    // Steam's space was full.
    for n in (1..=gone).filter(|_| made) {
        for stream in 0..2 {
            let _ = std::fs::remove_file(to.join(format!("chunk-stream{stream}-{n:05}.m4s")));
        }
    }
    made
}

/// Makes the files when they aren't there, and gives them times that go with today.
fn prepare(now: u64) -> PathBuf {
    let dir = folder();
    let (steam, own) = (dir.join("steam"), dir.join("own"));
    let made = dir.join("made");
    let first = !made.exists();
    if first {
        let _ = std::fs::remove_dir_all(&dir);
        if !FILMS.into_iter().all(|f| film(&dir, f)) {
            let _ = std::fs::remove_dir_all(&dir);
            return dir;
        }
    }
    let lines = steam.join("timelines");
    let _ = std::fs::create_dir_all(&lines);
    for (id, hours, entries) in LINES {
        // One that was deleted in the demo doesn't come back.
        if first || lines.join(format!("{id}.json")).exists() {
            let _ = std::fs::write(lines.join(format!("{id}.json")), format!("{{\"daterecorded\":\"{}\",\"entries\":[{entries}]}}", now - hours * HOUR));
        }
    }
    if first {
        // The clip of Portal 2 is one of Steam's, the other one was made here.
        for (game, from, to, into, name) in [(620, 100_000, 122_000, &steam, "Portal 2 - Laser grid"), (1_145_360, 30_000, 45_000, &own, "Hades - Megaera defeated")] {
            let Some(r) = local::recordings::list(&steam).into_iter().find(|r| r.game == game && r.clip.is_none()) else { continue };
            // Counted in the last session.
            let begin = r.begin(r.sessions.len() - 1);
            if let Err(e) = local::recordings::save_clip(&r, begin + from, begin + to, into, name, now) {
                tracing::warn!("demo: {e}");
            }
        }
        let _ = std::fs::write(&made, "");
    }
    for (into, hours) in [(&steam, 2), (&own, 26)] {
        for clip in std::fs::read_dir(into.join("clips")).into_iter().flatten().flatten() {
            let time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(now - hours * HOUR);
            let _ = std::fs::File::options().write(true).open(clip.path().join("clip.pb")).and_then(|f| f.set_modified(time));
        }
    }
    dir
}

/// Answers like the client does. The first time it takes some seconds.
pub fn reply(request: Request, now: u64) -> Event {
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let dir = match request {
        Request::List { .. } => prepare(now),
        _ => folder(),
    };
    // Any folder will do: the one of Steam isn't looked at.
    let request = match request {
        Request::List { .. } => Request::List { steam_root: dir.clone() },
        other => other,
    };
    // No picture goes into the folder of somebody's Steam.
    if let Request::Picture { .. } = request {
        return Event::Recordings(Response::Picture(Ok(PathBuf::new())));
    }
    let response = answer(request, 0, |_| dir.join("steam"), &dir.join("own"), || true);
    Event::Recordings(response)
}
