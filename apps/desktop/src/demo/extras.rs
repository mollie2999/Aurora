//! Demo data for what only some games have: a product key, a license agreement, several
//! launch entries, the tracks of a soundtrack.

use client::{Command, Event};
use model::{Agreement, CdKey, OwnedApp};

pub const PORTAL_2: model::AppId = 620;
const SOUNDTRACK: model::AppId = 440820;

/// Portal 2 comes with a product key, and one of its DLC has another one.
pub fn traits(apps: &mut [OwnedApp]) {
    // It is there twice when the lab has it installed, and the last one counts.
    for app in apps.iter_mut().filter(|a| a.app_id == SOUNDTRACK) {
        app.parent = Some(413150);
        app.album = Some(album());
    }
    for app in apps.iter_mut().filter(|a| a.app_id == 620 || a.parent == Some(620)).take(2) {
        app.cd_key = Some(CdKey { menu: app.app_id == 620, copy: true, ..Default::default() });
    }
}

/// Invented names. The files of the lab have the same numbers.
fn album() -> model::Album {
    let names = ["First Light", "The Bus Leaves Town", "Parsnips", "Rain on the Greenhouse", "Someone Is Fishing", "The Mines, Floor 1", "The Mines, Floor 40", "Harvest Moon Market", "A Letter from Home", "Snow Until Noon", "Ice Festival", "The Old Mill at Night"];
    let track = |(i, name): (usize, &&str)| model::Track { disc: 1 + (i / 9) as u32, number: (i % 9) as u32 + 1, name: (*name).into(), seconds: 95 + (i as u32 * 47) % 180 };
    model::Album { artist: "Demo Orchestra".into(), tracks: names.iter().enumerate().map(track).collect(), ..Default::default() }
}

/// The player in the middle of a track, without any sound.
pub fn play() {
    let tracks = album().tracks.into_iter().map(|t| crate::music::Track { disc: t.disc, number: t.number, name: t.name, seconds: t.seconds.into(), file: None }).collect();
    crate::music::player().show(SOUNDTRACK, tracks, 3, 42.0);
}

/// Portal 2 can start in more than one way.
pub fn launch_choice(install_dir: std::path::PathBuf, args: client::LaunchArgs) -> Event {
    let entry = |kind: &str, description: &str, arguments: &str| model::LaunchOption { executable: "portal2.exe".into(), arguments: arguments.into(), kind: kind.into(), description: description.into(), ..Default::default() };
    let entries = vec![entry("default", "", ""), entry("option1", "Portal 2 (Vulkan)", "-vulkan"), entry("safemode", "", "-safe")];
    Event::LaunchChoice { app_id: PORTAL_2, install_dir, args, entries }
}

/// An invented product key.
pub fn cd_key(app: model::AppId) -> model::Secret {
    model::Secret(format!("DEMO-{:04}-KEY0-{:04}", app % 10_000, app * 7 % 10_000))
}

/// Stardew Valley asks to accept an invented agreement before it is installed.
pub fn agreement(req: &client::download::InstallRequest, agreed: &[String]) -> Option<Event> {
    let id = format!("{}_eula_0", req.app_id);
    if req.app_id != 413150 || agreed.contains(&id) {
        return None;
    }
    let agreement = Agreement { url: format!("https://store.steampowered.com/eula/{id}"), id, version: 1, countries: Vec::new() };
    Some(Event::AgreementsWait { app_id: req.app_id, agreements: vec![agreement], then: Box::new(Command::Install(req.clone())) })
}

pub fn agreement_text(language: &str) -> client::agreements::Text {
    let mut content = "[b]End user license agreement[/b]\n\nThis agreement exists only in the demo of Aurora. It has the length and the markup of a real one.\n\n".to_owned();
    for i in 1..=24 {
        content += &format!("[b]{i}. Terms[/b]\n\nYou may plant, water and harvest. You may not sell the cat. Whoever leaves the farm for more than a season finds the fences in the state in which the storms left them. See [url=https://example.com/{i}]article {i}[/url].\n\n");
    }
    client::agreements::Text { content, eula_lang: language.into(), rg_languages: ["english", "french", "german", "spanish"].map(String::from).into() }
}
