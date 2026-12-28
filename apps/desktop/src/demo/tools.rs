//! Some of the tools that Steam lists for Linux, with invented builds and
//! sizes, and a game that misses two of them.

use client::Event;
use client::tools::{Item, Missing, Tool};
use model::{AppId, Branch, DepotInfo, OwnedApp};

/// The game that asks for its tools when you press Play.
const PORTAL_2: AppId = 620;
/// App, name, size, the runtime it needs.
const TOOLS: [(AppId, &str, u64, Option<AppId>); 6] = [
    (1493710, "Proton Experimental", 1_540_000_000, Some(4183110)),
    (4628710, "Proton 11.0", 1_470_000_000, Some(4183110)),
    (3658110, "Proton 10.0", 1_400_000_000, Some(1628350)),
    (1245040, "Proton 5.0", 1_040_000_000, None),
    (4183110, "Steam Linux Runtime 4.0", 712_000_000, None),
    (1628350, "Steam Linux Runtime 3.0 (sniper)", 811_000_000, None),
];

pub fn apps() -> Vec<OwnedApp> {
    TOOLS
        .iter()
        .map(|&(app_id, name, size, _)| OwnedApp {
            app_id,
            name: name.into(),
            kind: "tool".into(),
            // The newest ones have their picture only there.
            art: match app_id {
                4628710 => vec!["b4c11ed7d6001bd6e203810d96a39c0ccc3d0e10/header.jpg".into()],
                4183110 => vec!["1bd0b1acbf8a4342452babeec5d49be4aa086d30/header.jpg".into()],
                _ => Vec::new(),
            },
            depots: vec![DepotInfo { id: app_id + 1, manifests: vec![("public".into(), 1, size)], ..Default::default() }],
            branches: vec![Branch { name: "public".into(), build_id: 2, ..Default::default() }],
            ..Default::default()
        })
        .collect()
}

pub fn list() -> Event {
    let proton = |name: &str| name.starts_with("Proton");
    Event::SteamTools(
        TOOLS
            .iter()
            .map(|&(app_id, name, _, runtime)| Tool { app_id, name: name.into(), display: name.into(), proton: proton(name), legacy: app_id == 1245040, runtime, ..Default::default() })
            .collect(),
    )
}

/// The answer to Play. Without the tools there is a second question: the only
/// copy in the family is `lender`'s, who plays. The third one is about saves in
/// another library.
pub fn play(app_id: AppId, install_dir: std::path::PathBuf, args: client::LaunchArgs, lender: model::SteamId) -> Option<Event> {
    if app_id != PORTAL_2 || args.without_saves {
        return None;
    }
    if args.copies_anyway {
        return Some(Event::SavesElsewhere { app_id, install_dir, args, from: "/mnt/games/SteamLibrary".into() });
    }
    if args.without_tools {
        return Some(Event::SharedCopyInUse { app_id, install_dir, args, playing: vec![lender] });
    }
    let items = [TOOLS[1], TOOLS[4]].map(|(app_id, name, size, _)| Item { app_id, name: name.into(), size, depots: Vec::new() }).to_vec();
    Some(Event::ToolsMissing { app_id, install_dir, args, skip_cloud: false, missing: Missing { items, optional: true, coming: false } })
}
