//! Controller layouts of the demo: what the community and the developer offer for a game.

use client::{BindingChoice, BindingOption, BindingOrigin, BuiltInTemplate, Command, CommunityLayout, CommunityPage, Event, TemplateChoice};

pub fn answer(command: &Command) -> Option<Event> {
    match command {
        Command::InspectInputConfig { key, install_dir } => {
            let mut report = client::inspect_input_config_local(std::path::Path::new(""), key.account, key.app_id, install_dir);
            report.available.push(BindingOption {
                choice: BindingChoice::Workshop(1),
                origin: BindingOrigin::Official(1),
                controller_type: "controller_ps5".into(),
                label: "Official Workshop #1".into(),
                path: None,
                workshop_id: Some(1),
            });
            Some(Event::InputConfigInspected { key: *key, report })
        }
        Command::QueryControllerLayouts { key, .. } => {
            let layout = |id, author, title: &str, description: &str, kind: &str, votes_up, sessions| CommunityLayout {
                id,
                author: super::BASE + author,
                title: title.into(),
                description: description.into(),
                controller_type: kind.into(),
                votes_up,
                votes_down: 3,
                sessions,
            };
            let items = vec![
                layout(11, 100, "Gyro aiming", "The right stick turns the camera, the gyroscope does the fine work while the left trigger is half down.", "controller_ps5", 1204, 18_340),
                layout(12, 101, "Keyboard and mouse on the Deck", "Everything on the back buttons, menus on the left trackpad.", "controller_neptune", 640, 9_020),
                layout(13, 102, "One hand", "", "controller_xboxone", 87, 1_113),
            ];
            Some(Event::ControllerLayouts { key: *key, result: Ok(CommunityPage { items, next: None }) })
        }
        Command::DownloadControllerLayout { key, .. } => {
            let choice = BindingChoice::Template(TemplateChoice::BuiltIn(BuiltInTemplate::Precision));
            Some(Event::ControllerLayoutDownloaded { key: *key, result: Ok(choice) })
        }
        _ => None,
    }
}
