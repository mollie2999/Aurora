//! `--demo`: fills the UI with sample data (plus your real installed games)
//! without signing in. Handy for UI work and for testing extensions.

use client::Event;
use model::{
    ChatGroup, ChatGroupMember, ChatMessage, ChatRoomChannel, GroupInviteInfo, GroupInviteLink, GroupInviteRef, GroupMessage,
    GroupServerMessage, MessageReaction, OwnedApp, Persona, PersonaState, Relationship, steam_id_to_account,
};

mod account;
mod parental;
mod chat;
mod cloud;
mod extras;
mod friends;
mod game_page;
pub mod groups;
mod layouts;
mod roles;
mod profile_page;
mod recordings;
mod remote;
mod screenshots;
mod tools;
mod voice;

/// `--demo --music`: the player as it looks in the middle of a track.
pub use extras::play as play_music;

const BASE: u64 = 76561197960265728;
const ME: u64 = BASE + 1;
/// A background of the Points Shop that moves: its picture and its video.
const OLYMPUS: [&str; 2] = ["items/1145350/98a219db01a598ed5cc6af3c216f13065956df9b.jpg", "items/1145350/cf4a93452a40de8660e751f1cdb1dd83c5d5eccd.mp4"];

pub fn events(local: &local::LocalState) -> Vec<Event> {
    let me = ME;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let app = |id, name: &str| OwnedApp { app_id: id, name: name.into(), kind: "game".into(), launch: vec![], icon: None, parent: None, ..Default::default() };
    let mut apps: Vec<OwnedApp> = local.games.iter().map(|g| app(g.app_id, &g.name)).collect();
    for (id, name) in [(440, "Team Fortress 2"), (570, "Dota 2"), (620, "Portal 2"), (730, "Counter-Strike 2"), (1145360, "Hades"), (413150, "Stardew Valley"), (292030, "The Witcher 3: Wild Hunt"), (1203220, "永劫无间 NARAKA"), (1938090, "コール オブ デューティ")] {
        if !apps.iter().any(|a| a.app_id == id) {
            apps.push(app(id, name));
        }
    }
    for (id, days_ago) in [(440, 5), (570, 35), (620, 100), (730, 220), (1145360, 500), (413150, 550), (292030, 900), (1203220, 20)] {
        if let Some(app) = apps.iter_mut().find(|a| a.app_id == id) {
            app.acquired_at = Some(now.saturating_sub(days_ago * 86_400));
        }
    }
    // What the filters of the library look at, and something of each type.
    for (id, name, kind) in [(431960, "Wallpaper Engine", "application"), (440820, "Stardew Valley Soundtrack", "music"), (243750, "Source SDK Base 2013 Multiplayer", "tool")] {
        apps.push(OwnedApp { kind: kind.into(), ..app(id, name) });
    }
    let traits: [(_, &[u32], &[u32], &[u32]); 7] = [
        (440, &[1, 22, 23, 28, 29, 30], &[1, 37], &[113, 1663, 19, 3859]),
        (570, &[1, 9, 27, 29, 30], &[1, 2, 37], &[113, 1718, 3859, 9]),
        (620, &[2, 9, 38, 39, 22, 23, 28, 29, 30, 44, 62, 65], &[1, 25], &[1664, 3839, 1685, 19]),
        (730, &[1, 22, 29, 30], &[1, 37], &[1663, 1774, 3859, 19]),
        (1145360, &[2, 22, 23, 28, 60, 62, 64, 65, 78], &[1, 23, 3], &[42804, 3959, 19, 492, 122]),
        (413150, &[2, 1, 9, 22, 23, 28, 29, 44, 62, 79], &[23, 3, 28], &[87918, 492, 122, 599, 597]),
        (292030, &[2, 22, 23, 28, 29, 62, 65], &[3], &[1695, 122, 4166, 21]),
    ];
    for (id, categories, genres, tags) in traits {
        if let Some(app) = apps.iter_mut().find(|a| a.app_id == id) {
            (app.categories, app.genres, app.tags) = (categories.into(), genres.into(), tags.into());
            app.languages = ["english", "french", "spanish", "russian", "schinese"].map(String::from).into();
            app.steam_os = if id == 730 { 1 } else { 2 };
        }
    }
    // Windows and Linux builds, so the install dialog offers the choice
    // (`--page=library --arg=install:413150`).
    if let Some(a) = apps.iter_mut().find(|a| a.app_id == 413150) {
        let depot = |id, os: &str, size| model::DepotInfo { id, os: os.into(), manifests: vec![("public".into(), 1, size)], ..Default::default() };
        a.depots = vec![depot(413151, "windows", 640_000_000), depot(413153, "linux", 655_000_000)];
    }
    // Versions and content of its own for DLC, for the Properties (`--page=library --arg=props:620`).
    if let Some(a) = apps.iter_mut().find(|a| a.app_id == 620) {
        let version = |name: &str, description: &str, days_ago: u64| model::Branch { name: name.into(), description: description.into(), build_id: 1, updated: now - days_ago * 86_400, password: false };
        a.branches = vec![
            version("public", "", 51),
            version("beta", "What comes next, with the newest changes. Saves made with it may not load in the public version.", 3),
            version("legacy", "Before the rework of the menus", 720),
            model::Branch { password: true, ..version("internal", "Testers only", 1) },
        ];
        let depot = |id, language: &str, dlc_app, size| model::DepotInfo { id, language: language.into(), dlc_app, manifests: vec![("public".into(), 1, size)], ..Default::default() };
        a.depots = vec![depot(621, "", None, 11 << 30), depot(622, "french", None, 640 << 20), depot(623, "german", None, 655 << 20), depot(624, "", Some(6202), 267_900_000)];
    }
    // Free to play: these can be taken off the account again.
    for a in apps.iter_mut().filter(|a| [440, 570, 730].contains(&a.app_id)) {
        a.removal = model::Removal::Free;
    }
    let dlc: Vec<_> = apps.iter().flat_map(|a| game_page::owned_dlc(a, now)).collect();
    apps.extend(dlc);
    apps.extend(tools::apps());
    extras::traits(&mut apps);

    let friends = [
        ("Ferris", PersonaState::Online, Some(620)),
        ("Nova", PersonaState::Online, Some(570)),
        ("Pixel", PersonaState::Away, None),
        ("Quartz", PersonaState::Online, None),
        ("Juniper", PersonaState::Offline, None),
        ("Marlow", PersonaState::Offline, None),
    ];
    let others = friends::others(now);
    let personas: Vec<Persona> = std::iter::once(Persona { steam_id: me, name: "You".into(), state: PersonaState::Online, ..Default::default() })
        .chain(friends.iter().enumerate().map(|(i, (name, state, game))| Persona {
            steam_id: BASE + 100 + i as u64,
            name: (*name).into(),
            state: *state,
            game_app_id: *game,
            last_logoff: Some(1_700_000_000),
            // Nova is on a game server: shows "Join game" and "View server info".
            server: (i == 1).then(|| "127.0.0.1:27015".to_string()),
            rich_status: (i == 1).then(|| "Ranked · Dire 21 – 17 Radiant".to_string()),
            nickname: (i == 2).then(|| "Pix".to_string()),
            ..Default::default()
        }))
        .chain(others.iter().map(|(p, _)| p.clone()))
        .collect();

    let ferris = BASE + 100;
    let chat = [
        (ferris, "did you finish the last chamber?", 3 * 86_400),
        (me, "almost. The laser one got me", 3 * 86_400 - 70),
        (ferris, "take the cube back to the start, it needs both", 3 * 86_400 - 40),
        (me, "oh! thanks", 86_400 + 900),
        (ferris, "hey, portal 2 co-op tonight?", 600),
        (me, "sure, after dinner", 540),
        (ferris, "nice. I'll send an invite around 8", 500),
    ];
    // The page of an installed game shows how its saves are (`--page=library --arg=620`).
    for a in apps.iter_mut().filter(|a| a.app_id == 620 || a.app_id == cloud::WITCHER_3) {
        a.cloud = Some(model::CloudConfig { quota: 100_000_000, max_files: 100, ..Default::default() });
    }
    let mut events = vec![
        Event::LoggedIn { steam_id: me, account: "demo".into() },
        Event::AccountInfo { persona_name: "You".into(), country: "US".into() },
        Event::Level(27),
        Event::Apps(apps),
        tools::list(),
        Event::PrivateApps(Some(vec![570])),
        // Invented choices for the kinds of notifications that Steam names.
        Event::NotifyPrefs(Some(model::NotifyPrefs(vec![(6, 11), (5, 11), (3, 1), (4, 1), (2, 11), (9, 11), (11, 3), (12, 11), (28, 1), (8, 3), (16, 11), (17, 11), (15, 11), (18, 11)]))),
        // For "Play Next": those that are in the library show.
        Event::PlayNext(Ok(vec![1091500, 1203220, 413150, 367520, 730, 646570, 588650, 440])),
        Event::Friends((0..friends.len()).map(|i| (BASE + 100 + i as u64, Relationship::Friend)).chain(others.iter().map(|(p, r)| (p.steam_id, *r))).collect()),
        Event::Personas(personas),
        friends::categories(),
    ];
    let mut history: Vec<ChatMessage> = chat
        .iter()
        .map(|(from, text, ago)| ChatMessage::new(ferris, *from, text, (now - ago, 0)))
        .collect();
    history.push(ChatMessage {
        group_invite: Some(GroupInviteRef::Link { code: "DEMO99".into() }),
        ..ChatMessage::new(ferris, ferris, "hop into our weekend squad group:", (now - 420, 0))
    });
    events.push(Event::History { friend: ferris, messages: history });
    events.extend([self::chat::history(now), self::chat::links(now)]);
    events.extend(self::chat::invitations(now));
    let summary = "Collector of indie gems and long co-op nights.\n\nCurrently: replaying Hades on the hardest heat, slowly finishing Stardew Valley's community center, and trying every Portal 2 workshop map my friends send me.\n\nAdd me if you want to play co-op, trade cards or just chat about games. I'm usually online in the evenings.";
    events.push(Event::Profile(model::ProfileInfo {
        steam_id: me,
        background: Some(model::art::community_item(OLYMPUS[0])),
        background_video: Some(model::art::community_item(OLYMPUS[1])),
        real_name: "Demo Player".into(),
        summary: summary.into(),
        location: "Seattle, Washington, United States".into(),
        member_since: Some(now - 9 * 31_536_000),
        background_full: true,
        mini_background: Some(model::art::hero(1145360)),
        theme: "Midnight".into(),
        ..Default::default()
    }));
    events.push(Event::Wallet { balance: 1234, currency: 1, pending: 250 });
    events.push(Event::Message(ChatMessage::new(BASE + 101, BASE + 101, "gg! one more?", (now - 30, 0))));
    events.push(Event::CloudReport { report: model::CloudReport { app_id: 620, up_to_date: 4, cloud_files: 4, finished: now - 3600, ..Default::default() }, held_launch: None });
    events.extend(group_chats(me, now));
    events.extend(inventory(me, now));
    events.extend(profile_page::events(now));
    events.extend(crate::builtin::hub::demo::events());
    events.extend(groups::events(now));
    events.extend(crate::builtin::community_home::demo_events());
    events
}

fn group_chats(me: u64, now: u64) -> Vec<Event> {
    let ferris = BASE + 100;
    let nova = BASE + 101;
    let pixel = BASE + 102;
    let quartz = BASE + 103;
    let juniper = BASE + 104;

    let gid1 = 900_001;
    let gid2 = 900_002;
    let my_acc = steam_id_to_account(me);
    let members = vec![
        ChatGroupMember { steam_id: me, account_id: my_acc, rank: 50, state: 2, time_kick_expire: 0, role_ids: vec![1] },
        ChatGroupMember { steam_id: ferris, account_id: steam_id_to_account(ferris), rank: 40, state: 2, time_kick_expire: 0, role_ids: vec![2, 1] },
        ChatGroupMember { steam_id: nova, account_id: steam_id_to_account(nova), rank: 30, state: 2, time_kick_expire: 0, role_ids: vec![3, 1] },
        ChatGroupMember { steam_id: pixel, account_id: steam_id_to_account(pixel), rank: 20, state: 2, time_kick_expire: 0, role_ids: vec![4, 1] },
        ChatGroupMember { steam_id: quartz, account_id: steam_id_to_account(quartz), rank: 20, state: 2, time_kick_expire: 0, role_ids: vec![1] },
        ChatGroupMember { steam_id: juniper, account_id: steam_id_to_account(juniper), rank: 20, state: 2, time_kick_expire: 0, role_ids: vec![1] },
    ];
    let mut squad = ChatGroup {
        id: gid1,
        name: "Aurora Co-op Squad".into(),
        tagline: "Weekend co-op nights & speedruns".into(),
        avatar_url: Some(model::art::hero(620)),
        owner_id: me,
        default_chat_id: 1,
        rooms: vec![
            ChatRoomChannel {
                id: 1,
                name: "General".into(),
                sort_order: 1,
                time_last_message: (now - 90) as u32,
                time_last_ack: (now - 90) as u32,
                ..Default::default()
            },
            ChatRoomChannel {
                id: 2,
                name: "LFG & Invites".into(),
                sort_order: 2,
                time_last_message: (now - 45) as u32,
                time_last_ack: (now - 300) as u32,
                unread: 1,
                ..Default::default()
            },
            ChatRoomChannel {
                id: 3,
                name: "Lobby Voice".into(),
                voice_allowed: true,
                members_in_voice: vec![steam_id_to_account(ferris), steam_id_to_account(quartz), steam_id_to_account(nova)],
                sort_order: 3,
                ..Default::default()
            },
        ],
        members,
        top_members: vec![me, ferris, nova, pixel, quartz],
        active_member_count: 6,
        active_voice_member_count: 3,
        my_rank: 50,
        my_role_ids: vec![1],
        time_joined: (now - 86_400) as u32,
        full_loaded: true,
        ..Default::default()
    };
    roles::roles(&mut squad);

    let party = ChatGroup {
        id: gid2,
        default_chat_id: 1,
        rooms: vec![ChatRoomChannel {
            id: 1,
            name: "Chat".into(),
            sort_order: 1,
            time_last_message: (now - 240) as u32,
            time_last_ack: (now - 240) as u32,
            ..Default::default()
        }],
        members: vec![
            ChatGroupMember { steam_id: me, account_id: my_acc, rank: 50, state: 2, ..Default::default() },
            ChatGroupMember { steam_id: ferris, account_id: steam_id_to_account(ferris), rank: 20, state: 2, ..Default::default() },
            ChatGroupMember { steam_id: nova, account_id: steam_id_to_account(nova), rank: 20, state: 2, ..Default::default() },
        ],
        top_members: vec![ferris, nova],
        active_member_count: 3,
        my_rank: 50,
        full_loaded: true,
        ..Default::default()
    };

    vec![
        Event::ChatGroups(vec![squad, party]),
        Event::GroupHistory {
            group_id: gid1,
            chat_id: 1,
            prepend: false,
            more: false,
            messages: vec![
                GroupMessage {
                    group_id: gid1,
                    chat_id: 1,
                    from: quartz,
                    text: String::new(),
                    time: now - 900,
                    ordinal: 1,
                    invite: None,
                    group_invite: None,
                    deleted: false,
                    server_msg: Some(GroupServerMessage { kind: 4, string_param: String::new(), account_id_param: steam_id_to_account(quartz) }),
                    reactions: vec![],
                    mentioned_me: false,
                    media: vec![],
                    ..Default::default()
                },
                GroupMessage {
                    group_id: gid1,
                    chat_id: 1,
                    from: ferris,
                    text: "Ready for Portal 2 custom chambers tonight? @You bring snacks!".into(),
                    time: now - 320,
                    ordinal: 1,
                    invite: None,
                    group_invite: None,
                    deleted: false,
                    server_msg: None,
                    reactions: vec![
                        MessageReaction { reaction_type: 1, reaction: ":steamthumbsup:".into(), count: 3, reacted: true },
                        MessageReaction { reaction_type: 1, reaction: ":steamhappy:".into(), count: 2, reacted: false },
                    ],
                    mentioned_me: true,
                    media: vec![],
                    ..Default::default()
                },
                GroupMessage {
                    group_id: gid1,
                    chat_id: 1,
                    from: me,
                    text: "On my way once shaders finish compiling!".into(),
                    time: now - 90,
                    ordinal: 1,
                    invite: None,
                    group_invite: None,
                    deleted: false,
                    server_msg: None,
                    reactions: vec![MessageReaction { reaction_type: 1, reaction: ":steamthumbsup:".into(), count: 1, reacted: false }],
                    mentioned_me: false,
                    media: vec![],
                    ..Default::default()
                },
            ],
        },
        Event::GroupHistory {
            group_id: gid1,
            chat_id: 2,
            prepend: false,
            more: false,
            messages: vec![GroupMessage {
                group_id: gid1,
                chat_id: 2,
                from: nova,
                text: "Need 1 more for ranked queue — lobby open!".into(),
                time: now - 45,
                ordinal: 1,
                invite: None,
                group_invite: None,
                deleted: false,
                server_msg: None,
                reactions: vec![],
                mentioned_me: false,
                media: vec![],
                ..Default::default()
            }],
        },
        Event::GroupInviteLinks {
            group_id: gid1,
            result: Ok(vec![GroupInviteLink {
                code: "AURO99".into(),
                creator: me,
                expires: (now + 86_400) as u32,
                chat_id: 1,
            }]),
        },
        Event::GroupInviteResolved {
            key: "link:DEMO99".into(),
            result: Ok(GroupInviteInfo {
                key: "link:DEMO99".into(),
                group_id: 900_999,
                chat_id: 1,
                name: "Weekend Indie Club".into(),
                avatar_url: Some(model::art::hero(1145360)),
                member_count: 14,
                banned: false,
                kick_expires: 0,
                expires: 0,
                already_member: false,
            }),
        },
    ]
}

/// Sample inventory, market and support data (public Dota 2 items).
fn inventory(me: u64, now: u64) -> Vec<Event> {
    use model::{InventoryApp, InventoryItem, MarketPrice, MyListing, MyListings, SupportMessage, SupportTicket};
    const ITEMS: &[(&str, &str, &str, &str, u64, &str, &str)] = &[
        ("Arms of Desolation", "Immortal arms", "Immortal", "Arms", 1138, "Shadow Fiend", "i0CoZ81Ui0m-9KwlBY1L_18myuGuq1wfhWSaZgMttydbPaERSR0Wqmu7LAocGIyi3kajH-Xcws6uIkSR7FN78Mj1-FT0fhn0jZmv_DBW_M2qbbdibvHHDTLJlLZ3s7NvFyjqzE1z5znVm9uucHiWO1coCMF1RbRZsRW6l9H5d7S1tUgGsHE"),
        ("Hydrakan Latch", "Immortal Latch", "Immortal", "Weapon", 289, "Dragon Knight", "i0CoZ81Ui0m-9KwlBY1L_18myuGuq1wfhWSaZgMttydbPaERSR0Wqmu7LAocGIyi3kajH-XYwtiqenOO4UR0_4b61VXmVR750Zvl7ioU5-uqeq9sLs-fD3OTydF7v-VsQ2fll0wi6mrdnNipJC6ebg4nDZYkEeQKtBPsl9W1YuK2sQLc2NhAmCX2kGoXufdXeDr7"),
        ("The Strings of Suradan", "Immortal Wearable", "Immortal", "Weapon", 563, "Dark Willow", "i0CoZ81Ui0m-9KwlBY1L_18myuGuq1wfhWSaZgMttydbPaERSR0Wqmu7LAocGIyi3kajH_7bzM62PHWcql56-4PLuAm1EyL4k5vv7zZa4825baV9L_7cBmifxdEk4LM7cCC-mBI1pzyJpZj8IDvIMBhzDsciFuZY5ES-xoXhMenqtVTfiItEyy6viS4b6Cpv4roEBaF086GBkUifZmzryOWo"),
        ("Frosty the Sew-Man", "Immortal Bundle", "Immortal", "Bundle", 2627, "Pudge", "i0CoZ81Ui0m-9KwlBY1L_18myuGuq1wfhWSaZgMttydbPaERSR0Wqmu7LAocGIm52k-5XvHr0MmzMH6Z9hlz5ojn_lDxVA6jzsSzwjZU9uK7bKNobvPGCmSWxe0h5bI_Fny1lkUm42XVnIqgdX3CaAEnXpV4F7UOuhS7k9z5d7S1xv_hlhM"),
        ("Lumpo and Rupertus", "Legendary Bundle", "Legendary", "Bundle", 2729, "Ogre Magi", "i0CoZ81Ui0m-9KwlBY1L_18myuGuq1wfhWSaZgMttydbPaERSR0Wqmu7LAocGJGzyF-5RPPZ_NmtOm-o4Ftl4J66s1jiF0iizMLi_nsPt_esafA4c_PLCDbHw-sutbY9TH7gw08k622GysHpLyzhnw2XIg"),
        ("Jingle Fist Bundle", "Immortal Bundle", "Immortal", "Bundle", 2664, "Monkey King", "i0CoZ81Ui0m-9KwlBY1L_18myuGuq1wfhWSaZgMttydbPaERSR0Wqmu7LAocGIm52k-5XvHr0MmzMH6Z9hlz5ojn_lDxVA6jzsSzwjZO_PngP_w9dPWSDT7HxO8itrg-GS_lkUR_6jmDmdn7I3-UPQR1XJJzQu9YsQ74zIMcHg3psw"),
        ("Crownfall Treasure I", "Mythical Treasure chest", "Mythical", "Treasure Chest", 175, "", "i0CoZ81Ui0m-9KwlBY1L_18myuGuq1wfhWSaZgMttydbPaERSR0Wqmu7LAocGJG51EejH_XGzN2vM3qb6Wlm95Xx71jySiLljJPh7jdJ6rz7O6FsePbCCzKRwrpz6edvFi23wk0i6zvTzd76dXrEZgUpCZR0QOILrFDmxRCfiKj7"),
        ("Dead Reckoning Chest", "Rare Treasure chest", "Rare", "Treasure Chest", 30, "", "i0CoZ81Ui0m-9KwlBY1L_18myuGuq1wfhWSaZgMttydbPaERSR0Wqmu7LAocGJG51EejH-LGxsuyIGmS2llzy4Px613YUxjylZnu9CxcoaX8PadodKSQXT6UmLsi4uM5TXjlkR9ytm3Xmdz6di_CPAIjW5t5TO4U8k7vczduM-k"),
        ("Frostivus 2023 Treasure Chest", "Rare Treasure chest", "Rare", "Treasure Chest", 19, "", "i0CoZ81Ui0m-9KwlBY1L_18myuGuq1wfhWSaZgMttydbPaERSR0Wqmu7LAocGJG51EejH_DGzNm1PG2C9ml2_ILn_hfjEU2oncXjq3JZv6P4afZudKXAVjDIl-gm5uJrSnDhzU5z4mmBztmsbzvJOaPTTigK"),
        ("Hallowed Chest of the Diretide", "Rare Treasure chest", "Rare", "Treasure Chest", 9, "", "i0CoZ81Ui0m-9KwlBY1L_18myuGuq1wfhWSaZgMttydbPaERSR0Wqmu7LAocGJG51EejH-LGxsuyIGmS2lV98ZTg1V3uUxjll5Llr3Jk7OCvfKEjJvTDXzKSkL915bA8HC2ylk535WTcn9irJ3qWP1B0CZR5FuII50W7ksqnab2Wq9Ge1A"),
    ];
    let rarity_color = |r: &str| match r {
        "Immortal" => "E4AE39",
        "Legendary" => "D32CE6",
        "Mythical" => "8847FF",
        _ => "4B69FF",
    };
    let mut items = Vec::new();
    let mut prices = Vec::new();
    for (i, (name, kind, rarity, slot, cents, hero, icon)) in ITEMS.iter().enumerate() {
        let mut tags = vec![("Rarity".to_string(), rarity.to_string(), Some(rarity_color(rarity).to_string())), ("Type".to_string(), slot.to_string(), None)];
        if !hero.is_empty() {
            tags.push(("Hero".to_string(), hero.to_string(), None));
        }
        let copies = if slot.contains("Chest") { 3 } else { 1 };
        for c in 0..copies {
            items.push(InventoryItem {
                asset_id: 9000 + (i * 10 + c) as u64,
                class_id: 100 + i as u64,
                amount: 1,
                name: name.to_string(),
                kind: kind.to_string(),
                name_color: Some("D2D2D2".into()),
                icon: icon.to_string(),
                tradable: i != 2,
                marketable: i != 2,
                market_hash_name: name.to_string(),
                description: vec![("Used By: ".to_string() + if hero.is_empty() { "All heroes" } else { hero }, None)],
                tags: tags.clone(),
                context_id: 2,
                owner_notes: if i == 2 { vec!["Tradable/Marketable After Nov 14, 2026 (8:00:00) GMT".into()] } else { vec![] },
                trade_hold_days: 7,
                market_hold_days: 7,
                market_fee: Some(0.1),
                ..Default::default()
            });
        }
        // A wavy 60-day price history around the current price.
        let history = (0..60u64)
            .map(|d| {
                let f = 1.0 + 0.18 * ((d as f64) / 6.0).sin() + 0.002 * d as f64;
                (now - (60 - d) * 86_400, *cents as f64 / 100.0 * f, 5 + (d % 9) as u32)
            })
            .collect();
        prices.push(Event::MarketPrice {
            app_id: 570,
            hash_name: name.to_string(),
            result: Ok(MarketPrice {
                lowest: Some(model::format_money(*cents as i64, 1)),
                median: Some(model::format_money((*cents as f64 * 0.97) as i64, 1)),
                volume: Some(40 + i as u64 * 7),
                lowest_sell: Some(*cents),
                highest_buy: Some((*cents as f64 * 0.86) as u64),
                sell_count: Some(380 + i as u64 * 51),
                buy_count: Some(1200 + i as u64 * 97),
                fee_rules: None,
                currency: 1,
                sell_ladder: (0..5).map(|k| (cents + k * 2, 3 + k * 4)).collect(),
                buy_ladder: (0..5).map(|k| (((*cents as f64 * 0.86) as u64).saturating_sub(k * 2).max(1), 10 + k * 7)).collect(),
                history,
            }),
        });
    }
    let mut out = vec![
        Event::InventoryApps {
            steam_id: me,
            result: Ok(vec![
                InventoryApp { app_id: 570, name: "Dota 2".into(), icon: None, contexts: vec![(2, "Backpack".into(), items.len() as u32)] },
                InventoryApp { app_id: 753, name: "Steam".into(), icon: None, contexts: vec![(6, "Community".into(), 0)] },
            ]),
        },
        Event::Inventory(model::Inventory { steam_id: me, app_id: 570, context_id: 2, total: items.len() as u32, items, error: None }),
        Event::Inventory(model::Inventory { steam_id: me, app_id: 753, context_id: 6, ..Default::default() }),
        Event::MyListings(Ok(MyListings {
            listings: vec![
                MyListing { listing_id: 1, app_id: 570, name: "Hydrakan Latch".into(), game: "Dota 2".into(), icon: ITEMS[1].6.into(), name_color: Some("D2D2D2".into()), buyer_pays: 299, you_receive: 260, currency: 1, amount: 1, created: now - 7200, status: model::ListingStatus::Active, market_hash_name: "Hydrakan Latch".into() },
                MyListing { listing_id: 2, app_id: 570, name: "Dead Reckoning Chest".into(), game: "Dota 2".into(), icon: ITEMS[7].6.into(), name_color: Some("D2D2D2".into()), buyer_pays: 32, you_receive: 28, currency: 1, amount: 1, created: now - 600, status: model::ListingStatus::NeedsConfirmation, market_hash_name: "Dead Reckoning Chest".into() },
            ],
            buy_orders: vec![],
        })),
        Event::SupportTickets(Ok(vec![
            SupportTicket { id: "HT-DEMO-0001".into(), title: "Refund Request - Accidentally purchased twice".into(), area: "Dota 2".into(), icon: None, status: "Closed".into(), open: false, updated: "Oct 7".into(), url: "https://help.steampowered.com/en/wizard/HelpRequests".into() },
            SupportTicket { id: "HT-DEMO-0002".into(), title: "My game won't start after the update".into(), area: "Portal 2".into(), icon: None, status: "Waiting for you".into(), open: true, updated: "Nov 2".into(), url: "https://help.steampowered.com/en/wizard/HelpRequests".into() },
        ])),
        Event::SupportTicket {
            id: "HT-DEMO-0002".into(),
            result: Ok(vec![
                SupportMessage { from_steam: false, header: "Message from you on Nov 1 @ 9:12pm".into(), html: "Since the last update the game closes right after the logo.".into() },
                SupportMessage { from_steam: true, header: "Message from Steam Support on Nov 2 @ 10:03am".into(), html: "<b>Thanks for reaching out.</b><br>Please verify the game's files, then tell us if it still happens.<ul><li>Library → Portal 2 → Manage → Verify game files</li></ul>".into() },
            ]),
        },
        // A download in progress, to show install states in the library.
        Event::Download(model::DownloadStatus {
            app_id: 1145360,
            phase: model::DownloadPhase::Downloading,
            downloaded: 6_100_000_000,
            download_total: 13_400_000_000,
            disk_done: 6_100_000_000,
            disk_total: 13_400_000_000,
            speed: 3_200_000,
            install_dir: Some(std::path::PathBuf::from(r"C:\Games\SteamLibrary\steamapps\common\Hades")),
            ..Default::default()
        }),
        Event::PlayerGames {
            steam_id: me,
            result: Ok(vec![model::PlayerGame { app_id: 1145360, name: "Hades".into(), playtime_minutes: 2_710, playtime_2weeks: 185, last_played: Some(now - 3600), icon: None }]),
        },
        Event::Achievements { steam_id: me, app_id: 1145360, result: Ok(game_page::achievements(1145360, now)) },
        Event::Notifications(model::Notifications {
            items: vec![
                model::Notification { id: 1, kind: 4, time: now - 900, read: false, app_id: Some(753), source_app: Some(570), ..Default::default() },
                model::Notification { id: 2, kind: 8, time: now - 3600 * 5, read: false, app_id: Some(1145360), ..Default::default() },
                model::Notification { id: 3, kind: 11, time: now - 86_400, read: true, ticket: Some("HTDEMO0002".into()), ..Default::default() },
                model::Notification { id: 4, kind: 5, time: now - 86_400 * 3, read: true, from: Some(76561197960265728 + 103), ..Default::default() },
                model::Notification { id: 6, kind: 2, time: now - 600, read: false, app_id: Some(413150), from: Some(76561197960265728 + 100), ..Default::default() },
                model::Notification { id: 5, kind: 3, time: now - 86_400 * 6, read: true, from: Some(me), ..Default::default() },
                model::Notification { id: 7, kind: 28, time: now - 86_400 * 8, read: true, app_id: Some(1145360), ..Default::default() },
            ],
            unread: 3,
            pending_gifts: 1,
            pending_friends: 0,
            confirmations: 1,
        }),
    ];
    out.extend(prices);
    // Human Fall Flat's Workshop tag groups, for the Workshop filters.
    let cat = |name: &str, single: bool, tags: &[&str]| model::WorkshopTagCategory { name: name.into(), single, tags: tags.iter().map(|t| (t.to_string(), t.to_string())).collect() };
    out.push(Event::WorkshopTags {
        app_id: 477160,
        result: Ok(vec![
            cat("", false, &["Human's Finest", "Levels", "Lobbies", "Model", "Aug's Selection", "Monthly Throwback", "New Selection"]),
            cat("Theme", false, &["Mansion", "Train", "Carry", "Mountain", "Demolition", "Castle", "Water", "Power Plant", "Aztec", "Dark", "Steam", "Ice", "Christmas", "Model - Animal", "Model - Anime / Manga", "Model - Cartoon / TV", "Model - Christmas", "Model - Comic Book", "Model - Film", "Model - Horror", "Model - Human", "Model - Sci-fi", "Model - Sport", "Model - Video Game", "Model - Other"]),
            cat("Type", true, &["Puzzle", "Platforming", "Story", "Misc", "Sandbox", "Hide and Seek"]),
            cat("Level Type", true, &["Multiplayer", "Singleplayer", "Speedrun"]),
            cat("Recommended Players", true, &["1 Player", "2 Players", "3 Players", "4 Players", "5 Players", "6 Players", "7 Players", "8 Players"]),
            cat("Difficulty", true, &["Beginner", "Intermediate", "Expert"]),
            cat("Language", true, &["English", "Spanish", "French", "German", "Russian", "Italian", "Chinese", "Japanese", "Korean", "Polish", "Portuguese", "Vietnamese"]),
        ]),
    });
    out.push(Event::Subscriptions { app_id: 620, result: Ok(portal_subscriptions(now)) });
    // Your badges, reviews and groups (`--page=profile --arg=<id>/reviews`).
    let me = 76561197960265729;
    out.push(Event::ProfileEdit(Ok(demo_profile_edit())));
    out.push(Event::Locations { country: None, state: None, result: Ok(demo_locations(None, None)) });
    out.push(Event::Locations { country: Some("US".into()), state: None, result: Ok(demo_locations(Some("US"), None)) });
    out.push(Event::Locations { country: Some("US".into()), state: Some("WA".into()), result: Ok(demo_locations(Some("US"), Some("WA"))) });
    out.extend(account::Account::new(me).events());
    let review = |app_id, recommended, hours: &str, text: &str| model::UserReview {
        app_id,
        recommended,
        hours: hours.into(),
        posted: "Posted 12 October, 2025.".into(),
        text: text.into(),
        helpful: "12 people found this review helpful".into(),
        ..Default::default()
    };
    out.push(Event::Reviews {
        steam_id: me,
        page: 1,
        result: Ok(model::UserReviews {
            items: vec![
                review(413150, true, "212.4 hrs on record", "The coziest farm sim there is. Fishing still beats me."),
                review(1145360, true, "88.1 hrs on record (40.2 hrs at review time)", "Every run feels different, and the music is incredible."),
                review(570, false, "1,204.9 hrs on record", "One more game, they said."),
            ],
            total: 3,
        }),
    });
    let group = |name: &str, members: &str, online: &str| model::UserGroup { name: name.into(), url: groups::NIGHT_OWLS.into(), members: members.into(), online: online.into(), avatar: None };
    out.push(Event::Groups { steam_id: me, result: Ok(vec![group("Night Owls", "1,204 Members", "96 Online"), group("Cozy Farmers", "52,310 Members", "3,021 Online")]) });

    // Demo store state: wishlist, empty cart, discovery queue, and offline game reviews.
    out.push(Event::Wishlist(vec![
        (1245620, now - 86_400 * 60),
        (268910, now - 86_400 * 30),
        (646570, now - 86_400 * 14),
        (367520, now - 86_400 * 7),
    ]));
    out.push(Event::Cart(Vec::new()));
    out.push(Event::DiscoveryQueue(Ok(vec![1145360, 413150, 367520, 646570, 268910, 477160])));
    let sample_reviews = model::AppReviews {
        label: "Overwhelmingly Positive".into(),
        positive: 98,
        negative: 2,
        total: 100,
        cursor: None,
        items: vec![
            model::AppReview {
                id: "1".into(),
                author: 76561197960265729 + 100,
                minutes_played: 5_400,
                minutes_at_review: 1_800,
                recommended: true,
                text: "Crisp combat, reactive writing, and runs effortlessly on every setup I've tried.".into(),
                created: now - 86_400 * 2,
                helpful: 142,
                funny: 12,
                early_access: false,
                free: false,
            },
            model::AppReview {
                id: "2".into(),
                author: 76561197960265729 + 101,
                minutes_played: 12_200,
                minutes_at_review: 9_000,
                recommended: true,
                text: "One more run turned into 200 hours. Dialogue reactivity stays fresh well past the credits.".into(),
                created: now - 86_400 * 12,
                helpful: 89,
                funny: 64,
                early_access: false,
                free: false,
            },
            model::AppReview {
                id: "3".into(),
                author: 76561197960265729 + 102,
                minutes_played: 420,
                minutes_at_review: 360,
                recommended: false,
                text: "Love the art and music, though later difficulty spikes require more grinding than I expected.".into(),
                created: now - 86_400 * 20,
                helpful: 27,
                funny: 4,
                early_access: false,
                free: false,
            },
        ],
    };
    let friend = model::AppReview { id: "4".into(), author: BASE + 100, minutes_played: 3_000, minutes_at_review: 3_000, recommended: true, text: "Play it with a pad.".into(), created: now - 86_400 * 40, ..Default::default() };
    out.push(Event::FriendReviews { steam_id: ME, app_id: 1145360, result: Ok(vec![friend]) });
    out.push(Event::ReviewVoted { review: 2, vote: model::ReviewVote::Helpful, result: Ok(()) });
    for id in [1145360, 413150, 367520, 646570, 268910, 477160, 1245620, 570] {
        out.push(Event::AppReviews { app_id: id, filter: model::ReviewFilter::default(), more: false, result: Ok(sample_reviews.clone()) });
    }
    out
}

fn demo_profile_edit() -> model::ProfileEdit {
    let item = |base_id: u64, i: usize, app: u32, name: &str, game: &str, image: String, large: String| model::ProfileItemChoice {
        id: base_id + i as u64,
        name: name.into(),
        image,
        large,
        app_id: app,
        app_name: game.into(),
        ..Default::default()
    };
    model::ProfileEdit {
        persona_name: "You".into(),
        real_name: "Demo Player".into(),
        custom_url: "demo-player".into(),
        summary: "Collector of indie gems and long co-op nights.\n\nCurrently: replaying Hades on the hardest heat, slowly finishing Stardew Valley's community center, and trying every Portal 2 workshop map my friends send me.\n\nAdd me if you want to play co-op, trade cards or just chat about games. I'm usually online in the evenings.".into(),
        country: "US".into(),
        state: "WA".into(),
        city: "47692".into(),
        location_text: "Seattle, Washington, United States".into(),
        privacy: model::ProfilePrivacy { profile: 3, inventory: 3, gifts: 1, games: 3, playtime: 1, friends: 2, comments: 1 },
        themes: ["Summer", "Midnight", "Steel", "Cosmic", "DarkMode"]
            .iter()
            .map(|n| (n.to_string(), format!("#ProfileTheme_{n}")))
            .collect(),
        theme: "Midnight".into(),
        backgrounds: [
            (1145350, "Mount Olympus", "Hades II"),
            (413150, "Pelican Town", "Stardew Valley"),
            (620, "Aperture Labs", "Portal 2"),
            (440, "Mann Co. Workshop", "Team Fortress 2"),
            (570, "Dire Ancient", "Dota 2"),
        ]
        .iter()
        .enumerate()
        .map(|(i, (app, name, game))| match i {
            0 => model::ProfileItemChoice { movie: model::art::community_item(OLYMPUS[1]), ..item(9100, i, *app, name, game, model::art::header(*app), model::art::community_item(OLYMPUS[0])) },
            _ => item(9100, i, *app, name, game, model::art::header(*app), model::art::hero(*app)),
        })
        .collect(),
        mini_backgrounds: [
            (1145360, "Elysium Fields", "Hades"),
            (413150, "Starry Farm", "Stardew Valley"),
            (730, "Dust II Dawn", "Counter-Strike 2"),
        ]
        .iter()
        .enumerate()
        .map(|(i, (app, name, game))| item(9200, i, *app, name, game, model::art::header(*app), model::art::hero(*app)))
        .collect(),
        frames: [
            (1145360, "Underworld Flame", "Hades"),
            (620, "Aperture Portal", "Portal 2"),
            (570, "Aegis Crest", "Dota 2"),
        ]
        .iter()
        .enumerate()
        .map(|(i, (app, name, game))| item(9400, i, *app, name, game, model::art::capsule(*app), String::new()))
        .collect(),
        animated_avatars: [
            (413150, "Junimo Hop", "Stardew Valley"),
            (1145360, "Zagreus", "Hades"),
            (620, "Turret Blink", "Portal 2"),
            (440, "Heavy Grin", "Team Fortress 2"),
            (570, "Roshan Roar", "Dota 2"),
        ]
        .iter()
        .enumerate()
        .map(|(i, (app, name, game))| item(9300, i, *app, name, game, model::art::capsule(*app), String::new()))
        .collect(),
        equipped: [9100, 9200, 0, 0],
        background_full: true,
        favorite_badge: 2,
        ..Default::default()
    }
}

/// A family of three with two of the demo friends.
fn demo_family(me: model::SteamId) -> model::FamilyStatus {
    use model::FamilyRole::{Adult, Child};
    let member = |steam_id, role| model::FamilyMember { steam_id, role, joined: 1_710_000_000, cooldown: 0 };
    let shared = |app_id, name: &str, owner| model::SharedApp { app_id, name: name.into(), owners: vec![owner], excluded: false };
    let family = model::Family {
        id: 1,
        name: "Demo family".into(),
        members: vec![member(me, Adult), member(me + 99, Adult), member(me + 100, Child)],
        free_spots: 3,
        country: "US".into(),
        shared: vec![shared(1145360, "Hades", me), shared(620, "Portal 2", me + 99)],
        shared_available: true,
        ..Default::default()
    };
    model::FamilyStatus { family: Some(family), role: Adult, ..Default::default() }
}

/// After leaving that family: an invitation as an adult and one as a child.
fn demo_family_invites(me: model::SteamId) -> model::FamilyStatus {
    let invite = |inviter, role| model::FamilyInvite { family_id: 1, inviter, role, invite_id: 1, awaiting_2fa: false };
    let invites = vec![invite(me + 99, model::FamilyRole::Adult), invite(me + 100, model::FamilyRole::Child)];
    model::FamilyStatus { invites, ..Default::default() }
}

/// Devices that are signed in to the demo account.
fn demo_devices(now: u64) -> Vec<model::SignedInDevice> {
    let used = |days: u64, place: &str| Some(model::DeviceUse { time: now - days * 86_400, place: place.into() });
    let device = |id, name: &str, kind, last, first| model::SignedInDevice { id, name: name.into(), kind, this: id == 1, last_seen: last, first_seen: first };
    vec![
        device(1, "Demo PC", model::DeviceKind::Client, used(0, "Lyon, FR"), used(212, "Lyon, FR")),
        device(2, "Demo phone", model::DeviceKind::Mobile, used(1, "Lyon, FR"), used(400, "Paris, FR")),
        device(3, "Firefox", model::DeviceKind::Browser, used(38, "Geneva, CH"), used(38, "Geneva, CH")),
    ]
}

fn demo_purchases() -> model::PurchasePage {
    let row = |date: &str, item: &str, kind: &str, total: &str| model::Purchase {
        date: date.into(),
        items: vec![item.into()],
        kind: kind.into(),
        payment: "Wallet".into(),
        total: total.into(),
        wallet_change: format!("-{total}"),
        ..Default::default()
    };
    model::PurchasePage { rows: vec![row("12 Nov, 2025", "Hades", "Purchase", "$24.99"), row("3 Mar, 2024", "Portal 2", "Gift Purchase", "$9.99")], more: None }
}

fn demo_locations(country: Option<&str>, state: Option<&str>) -> Vec<(String, String)> {
    match (country, state) {
        (None, None) => vec![
            ("US".into(), "United States".into()),
            ("CA".into(), "Canada".into()),
            ("GB".into(), "United Kingdom".into()),
            ("FR".into(), "France".into()),
            ("DE".into(), "Germany".into()),
            ("ES".into(), "Spain".into()),
            ("JP".into(), "Japan".into()),
            ("KZ".into(), "Kazakhstan".into()),
        ],
        (Some("US"), None) => vec![("CA".into(), "California".into()), ("NY".into(), "New York".into()), ("WA".into(), "Washington".into())],
        (Some("CA"), None) => vec![("BC".into(), "British Columbia".into()), ("ON".into(), "Ontario".into())],
        (Some("KZ"), None) => vec![("02".into(), "Almaty".into()), ("01".into(), "Astana".into())],
        (Some("US"), Some("WA")) => vec![("47692".into(), "Seattle".into()), ("47634".into(), "Bellevue".into())],
        (Some("US"), Some("CA")) => vec![("4515".into(), "Los Angeles".into()), ("4801".into(), "San Francisco".into())],
        (Some("US"), Some("NY")) => vec![("31400".into(), "New York".into())],
        (Some("CA"), Some("BC")) => vec![("8432".into(), "Vancouver".into())],
        (Some("CA"), Some("ON")) => vec![("8390".into(), "Toronto".into())],
        (Some("KZ"), Some("02")) => vec![("1234".into(), "Almaty".into())],
        _ => Vec::new(),
    }
}

fn format_demo_location(country: &str, state: &str, city: &str) -> String {
    let country_name = demo_locations(None, None).into_iter().find(|(c, _)| c == country).map(|(_, n)| n).unwrap_or_else(|| country.to_string());
    let state_name = if country.is_empty() || state.is_empty() {
        String::new()
    } else {
        demo_locations(Some(country), None).into_iter().find(|(c, _)| c == state).map(|(_, n)| n).unwrap_or_else(|| state.to_string())
    };
    let city_name = if country.is_empty() || state.is_empty() || city.is_empty() {
        String::new()
    } else {
        demo_locations(Some(country), Some(state)).into_iter().find(|(c, _)| c == city).map(|(_, n)| n).unwrap_or_else(|| city.to_string())
    };
    [city_name, state_name, country_name].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", ")
}

/// Start an offline interactive `--demo` session that seeds demo state and
/// handles profile-edit commands in memory without touching Steam.
pub fn spawn(rt: &tokio::runtime::Handle, local: &local::LocalState, sink: client::Sink) -> client::Client {
    use client::Command;
    let initial = events(local);
    let mut demo_profile = initial
        .iter()
        .find_map(|e| match e {
            Event::Profile(p) => Some(p.clone()),
            _ => None,
        })
        .unwrap_or_default();
    let mut demo_edit = demo_profile_edit();
    let mut people = friends::People::new(&initial);
    let mut community = groups::Community::new(&initial);
    let now = || std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs();
    let mut chats = roles::Groups::new(ME, &initial, now());
    // The group that has voice channels.
    let rooms = initial.iter().find_map(|e| if let Event::ChatGroups(groups) = e { groups.iter().find(|g| g.voice_channels().next().is_some()).map(|g| (g.id, g.rooms.clone())) } else { None });
    let mut limits = parental::Limits::new(std::env::args(), &initial);
    // Before anything that they close.
    limits.events().into_iter().for_each(|e| sink(e));
    for e in initial.into_iter().filter(|e| !matches!(e, Event::Apps(_))) {
        sink(e);
    }
    // Calls are acted out, so that none opens a browser.
    sink(Event::Voice(model::voice::VoiceEvent::Ready(true)));
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let again = tx.downgrade();
    rt.spawn(async move {
        let me = demo_profile.steam_id;
        let mut ordinal = 0;
        let mut opened = std::collections::HashSet::new();
        let (group, rooms) = rooms.unwrap_or_default();
        let mut voice = voice::Voice::new(me, group, rooms);
        let start = tokio::time::Instant::now();
        let (mut web_window, mut web_views) = (client::web_window::Window::default(), client::web_view::Views::default());
        let mut web = client::market::Web::anonymous();
        web.me = me;
        let now = || std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs();
        let mut pcs = remote::Pcs::new(now());
        let mut shots = screenshots::Screenshots::new(now());
        let mut agreed: Vec<String> = Vec::new();
        let mut account = account::Account::new(me);
        loop {
            let next = voice.next();
            let cmd = tokio::select! {
                cmd = rx.recv() => cmd,
                () = async { tokio::time::sleep_until(start + next.unwrap_or_default()).await }, if next.is_some() => {
                    voice.tick(start.elapsed()).into_iter().for_each(|e| sink(e));
                    continue;
                }
            };
            let Some(cmd) = cmd else { break };
            if let Some(answer) = limits.answer(&cmd) {
                // As in the engine: the pages of the website and what was put off.
                if answer.iter().any(|e| matches!(e, Event::Parental(_))) {
                    web_window = Default::default();
                    web_views.renew();
                    limits.guard.again().into_iter().for_each(|cmd| _ = again.upgrade().map(|tx| tx.send(cmd)));
                }
                answer.into_iter().for_each(|e| sink(e));
                continue;
            }
            people.answer(&cmd).into_iter().chain(layouts::answer(&cmd)).chain(chat::events(&cmd, now())).chain(chats.answer(&cmd, now())).chain(account.answer(&cmd, now())).for_each(|e| sink(e));
            match cmd {
                Command::SendMessage { to, text } => {
                    ordinal += 1;
                    if text.eq_ignore_ascii_case("call me") {
                        voice.asked(to, start.elapsed());
                    }
                    sink(Event::Message(ChatMessage::new(to, me, &chat::answer(&model::chat::escape(&text), now()), (now(), ordinal))));
                }
                Command::LoadGamePage { app_id, .. } if opened.insert(app_id) => game_page::events(app_id, now()).into_iter().for_each(|e| sink(e)),
                Command::LoadFriendsOfGame { app_id } => sink(game_page::friends(app_id)),
                Command::LoadGameActivity { app_id, before, .. } => sink(game_page::older_activity(app_id, before)),
                Command::Launch { app_id, install_dir, args } if app_id == extras::PORTAL_2 && !args.entry_chosen => sink(extras::launch_choice(install_dir, args)),
                Command::Launch { app_id, args, .. } if cloud::asks(app_id) => cloud::play(app_id, args, now()).into_iter().for_each(|e| sink(e)),
                Command::Launch { app_id, install_dir, args } => tools::play(app_id, install_dir, args, me + 99).into_iter().for_each(|e| sink(e)),
                Command::BringSaves { app_id, install_dir, args, .. } => sink(Event::SavesBrought { app_id, install_dir, args: client::LaunchArgs { without_saves: true, ..args } }),
                Command::HandOver(errand) => sink(Event::HandOverFailed { errand, error: "The demo starts no other programs.".into() }),
                Command::Voice(op) => {
                    let refuses = matches!(op, model::voice::VoiceOp::CallFriend(f) if people.is_away(f));
                    voice.answer(op, start.elapsed(), refuses).into_iter().for_each(|e| sink(e));
                }
                // The real page, signed out.
                // Public pages show what they hold today, read without an account.
                Command::WebPage(req) => {
                    let sink = sink.clone();
                    tokio::spawn(async move { sink(Event::WebPage(client::web_pages::handle(client::market::Web::anonymous().into(), req).await)) });
                }
                Command::Hub(client::hub::Request::Marks { file_ids, .. }) => sink(Event::Hub(client::hub::Response::Marks { marks: crate::builtin::hub::demo::marks(&file_ids) })),
                Command::Hub(req) => {
                    let own = community.answer(&req, now());
                    if !own.is_empty() {
                        own.into_iter().for_each(|e| sink(e));
                        continue;
                    }
                    let sink = sink.clone();
                    tokio::spawn(async move {
                        if let Some(answer) = client::hub::read_page(&client::market::Web::anonymous(), &req).await {
                            sink(Event::Hub(answer));
                        }
                    });
                }
                Command::OpenWebPage(page) => {
                    if web_window.open(&web, limits.guard.closed(), &page, &sink).is_err() {
                        sink(Event::WebPageFailed(page.url));
                    }
                }
                Command::OpenWebView { door, page } => web_views.open(&web, limits.guard.closed(), &door, &page, &sink),
                Command::Screenshots(request) => sink(shots.answer(request)),
                Command::Recordings(request) => {
                    let sink = sink.clone();
                    let now = now();
                    tokio::task::spawn_blocking(move || sink(recordings::reply(request, now)));
                }
                Command::SetAppsPrivate { app_ids, private } => sink(Event::PrivateAppsChanging { app_ids, private }),
                Command::SendChatPicture { id, .. } => {
                    sink(Event::ChatUpload { id, state: client::ChatUpload::Failed("Attachments require a Steam connection.".into()) });
                }
                Command::ReportMessage { id, .. } => sink(Event::MessageReported { id, result: Ok(()) }),
                Command::LoadTradeOfferUrl => sink(Event::TradeOfferUrl(Ok(format!("https://steamcommunity.com/tradeoffer/new/?partner={}&token=Demo0000", steam_id_to_account(me))))),
                Command::SendGroupMessage { group_id, chat_id, text } => {
                    ordinal += 1;
                    let text = chat::answer(&text, now());
                    let parsed = model::chat::parse_message(&text);
                    sink(Event::GroupMessage(GroupMessage {
                        group_id,
                        chat_id,
                        from: me,
                        text: parsed.text,
                        raw: text,
                        time: now(),
                        ordinal,
                        invite: parsed.invite,
                        group_invite: parsed.group_invite,
                        deleted: false,
                        server_msg: None,
                        reactions: Vec::new(),
                        mentioned_me: false,
                        named_me: false,
                        media: parsed.media,
                    }));
                }
                Command::LoadFriendApps { steam_id } => sink(Event::FriendApps { steam_id, result: Ok(vec![440, 570, 620, 730, 1145360]) }),
                Command::LoadFamily { .. } => sink(Event::Family { steam_id: me, result: Ok(demo_family(me)) }),
                Command::RemoveFromFamily { steam_id, .. } if steam_id == me => {
                    sink(Event::FamilyAction(Ok(model::FamilyActionDone::Left)));
                    sink(Event::Family { steam_id: me, result: Ok(demo_family_invites(me)) });
                }
                Command::JoinFamily { .. } => sink(Event::FamilyAction(Ok(model::FamilyActionDone::Joined(model::FamilyOutcome::ConfirmByEmail)))),
                Command::ConfirmJoinFamily { .. } => {
                    sink(Event::FamilyAction(Ok(model::FamilyActionDone::Joined(model::FamilyOutcome::Done))));
                    sink(Event::Family { steam_id: me, result: Ok(demo_family(me)) });
                }
                Command::LoadAccountSecurity => sink(Event::AccountSecurity(Ok(model::AccountSecurity {
                    steam_guard: true,
                    authenticator: true,
                    authenticator_since: Some(1_700_000_000),
                    password_changed: Some(1_720_000_000),
                    ..Default::default()
                }))),
                Command::SetNotifyPrefs(prefs) => sink(Event::NotifyPrefs(Some(prefs))),
                Command::LoadEmailOptOut => sink(Event::EmailOptOut(Ok(Default::default()))),
                Command::SetEmailOptOut(out) => sink(Event::EmailOptOut(Ok(out))),
                Command::LoadDevices => sink(Event::Devices(Ok(demo_devices(now())))),
                Command::Install(req) if let Some(wait) = extras::agreement(&req, &agreed) => sink(wait),
                Command::AcceptAgreement { id, .. } => agreed.push(id),
                Command::LoadAgreement { url, language } => sink(Event::AgreementText { result: Ok(extras::agreement_text(&language)), url, language }),
                Command::LoadCdKey { app_id, .. } => sink(Event::CdKey { app_id, result: Ok(extras::cd_key(app_id)) }),
                Command::WatchBroadcast(Some(steam_id)) => sink(Event::Broadcast { steam_id, answer: client::broadcast::Answer::Wait(client::broadcast::Wait::Approval) }),
                Command::LoadRemotePcs => sink(pcs.list()),
                Command::AskRemotePc { pc, ask } => pcs.ask(pc, ask).into_iter().for_each(|e| sink(e)),
                Command::SignOutDevice { id } => sink(Event::DeviceSignedOut { id, result: Ok(()) }),
                Command::MarketPrices { app_id, .. } => sink(Event::MarketPricesDone { app_id, busy: false }),
                Command::LoadMyListings => inventory(me, now()).into_iter().filter(|e| matches!(e, Event::MyListings(_))).for_each(|e| sink(e)),
                Command::LoadPurchases { .. } => sink(Event::Purchases { more: false, result: Ok(demo_purchases()) }),
                Command::LoadLicenses { .. } => {
                    let license = |date: &str, name: &str, method: &str| model::License { date: date.into(), name: name.into(), method: method.into(), package_id: None };
                    sink(Event::LicenseList(Ok(vec![license("12 Nov, 2025", "Hades", "Steam Store"), license("3 Mar, 2024", "Portal 2", "Gift/Guest Pass")])));
                }
                Command::LoadProfileEdit { .. } => sink(Event::ProfileEdit(Ok(demo_edit.clone()))),
                Command::LoadProfile { steam_id } if steam_id == me => sink(Event::Profile(demo_profile.clone())),
                Command::LoadLocations { country, state } => {
                    let list = demo_locations(country.as_deref(), state.as_deref());
                    sink(Event::Locations { country, state, result: Ok(list) });
                }
                Command::SaveProfileInfo(e) => {
                    let name_changed = demo_edit.persona_name != e.persona_name;
                    demo_edit.persona_name = e.persona_name;
                    demo_edit.real_name = e.real_name;
                    demo_edit.custom_url = e.custom_url;
                    demo_edit.country = e.country;
                    demo_edit.state = e.state;
                    demo_edit.city = e.city;
                    demo_edit.summary = e.summary;
                    demo_edit.hide_awards = e.hide_awards;
                    demo_edit.location_text = format_demo_location(&demo_edit.country, &demo_edit.state, &demo_edit.city);

                    demo_profile.real_name = demo_edit.real_name.clone();
                    demo_profile.summary = demo_edit.summary.clone();
                    demo_profile.location = demo_edit.location_text.clone();
                    if name_changed {
                        sink(Event::AccountInfo { persona_name: demo_edit.persona_name.clone(), country: "US".into() });
                    }
                    sink(Event::Profile(demo_profile.clone()));
                    sink(Event::ProfileEdit(Ok(demo_edit.clone())));
                    sink(Event::ProfileSaved { what: model::ProfileSave::Info, result: Ok(()) });
                }
                Command::SaveProfilePrivacy(p) => {
                    demo_edit.privacy = p;
                    sink(Event::ProfileEdit(Ok(demo_edit.clone())));
                    sink(Event::ProfileSaved { what: model::ProfileSave::Privacy, result: Ok(()) });
                }
                Command::UploadAvatar { path } => {
                    let result = client::profile_edit::read_avatar_file(&path).map(|_| ());
                    sink(Event::ProfileSaved { what: model::ProfileSave::Avatar, result });
                }
                Command::EquipProfileItem { kind, id } => {
                    if let Some(slot) = demo_edit.equipped.get_mut(kind as usize) {
                        *slot = id;
                    }
                    let find_url = |list: &[model::ProfileItemChoice], large: bool| {
                        list.iter()
                            .find(|i| i.id == id)
                            .map(|i| if large && !i.large.is_empty() { i.large.clone() } else { i.image.clone() })
                    };
                    let film = |list: &[model::ProfileItemChoice]| list.iter().find(|i| i.id == id && !i.movie.is_empty()).map(|i| i.movie.clone());
                    match kind {
                        0 => (demo_profile.background, demo_profile.background_video) = (find_url(&demo_edit.backgrounds, true), film(&demo_edit.backgrounds)),
                        1 => demo_profile.mini_background = find_url(&demo_edit.mini_backgrounds, true),
                        2 => demo_profile.avatar_frame = find_url(&demo_edit.frames, false),
                        3 => demo_profile.animated_avatar = find_url(&demo_edit.animated_avatars, false),
                        _ => {}
                    }
                    sink(Event::Profile(demo_profile.clone()));
                    sink(Event::ProfileEdit(Ok(demo_edit.clone())));
                    sink(Event::ProfileSaved { what: model::ProfileSave::Item, result: Ok(()) });
                }
                Command::SetBackgroundFullScreen { id, full } => {
                    if demo_edit.equipped[0] == id {
                        demo_edit.background_full = full;
                        demo_profile.background_full = full;
                    }
                    sink(Event::Profile(demo_profile.clone()));
                    sink(Event::ProfileEdit(Ok(demo_edit.clone())));
                    sink(Event::ProfileSaved { what: model::ProfileSave::BackgroundFlags, result: Ok(()) });
                }
                Command::SetFavoriteBadge { badge } => {
                    demo_edit.favorite_badge = badge;
                    sink(Event::ProfileEdit(Ok(demo_edit.clone())));
                    sink(Event::ProfileSaved { what: model::ProfileSave::Badge, result: Ok(()) });
                }
                Command::SetProfileTheme(theme) => {
                    demo_edit.theme = theme.clone();
                    demo_profile.theme = theme;
                    sink(Event::Profile(demo_profile.clone()));
                    sink(Event::ProfileEdit(Ok(demo_edit.clone())));
                    sink(Event::ProfileSaved { what: model::ProfileSave::Theme, result: Ok(()) });
                }
                _ => {}
            }
        }
    });
    client::Client::from_sender(tx)
}

/// Items of Portal 2's Workshop, for the page in its properties. One needs an
/// item that the account doesn't have.
fn portal_subscriptions(now: u64) -> Vec<client::workshop::Subscribed> {
    let item = |id: u64, title: &str, tags: &[&str], needs: &[u64], app: u32, days: u64| client::workshop::Subscribed {
        entry: client::hub::FileEntry {
            id,
            app_id: 620,
            title: title.into(),
            preview: Some(model::art::header(app)),
            description: "Two chambers, one laser and a cube that does not want to be moved. For one player".into(),
            size: (id % 7 + 1) * 11 << 20,
            updated: now - days * 86_400,
            tags: tags.iter().map(|t| t.to_string()).collect(),
            ..Default::default()
        },
        since: (now - (2000 - id) * 86_400) as u32,
        needs: needs.to_vec(),
        by_game: false,
    };
    vec![
        item(1006, "The Long Way Down", &["Singleplayer"], &[1001, 1999], 400, 3),
        item(1005, "Gel and Sunlight", &["Singleplayer", "Custom Visuals"], &[], 620, 12),
        item(1004, "Two Doors, One Button", &["Cooperative"], &[1002], 413150, 40),
        item(1003, "Aperture Offices at Night", &["Singleplayer", "Custom Textures"], &[1001], 1145360, 41),
        item(1002, "Better Test Elements", &["Custom Elements"], &[], 292030, 90),
        item(1001, "Old Aperture Textures", &["Custom Textures"], &[], 570, 200),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn demo_spawn_handles_profile_edit_commands() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_time().build().unwrap();
        rt.block_on(async {
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            let sink: client::Sink = std::sync::Arc::new(move |e| {
                let _ = tx.send(e);
            });
            let client = spawn(rt.handle(), &local::LocalState::default(), sink);

            async fn recv_until(
                rx: &mut tokio::sync::mpsc::UnboundedReceiver<Event>,
                expected: model::ProfileSave,
            ) -> Vec<Event> {
                let mut out = Vec::new();
                tokio::time::timeout(Duration::from_secs(2), async {
                    while let Some(ev) = rx.recv().await {
                        let done = matches!(&ev, Event::ProfileSaved { what, result: Ok(()) } if *what == expected);
                        out.push(ev);
                        if done {
                            break;
                        }
                    }
                })
                .await
                .expect("timed out waiting for demo ProfileSaved event");
                out
            }

            // Drain initial seed events before testing command round-trips.
            let mut initial_has_profile = false;
            while let Ok(ev) = rx.try_recv() {
                if matches!(ev, Event::Profile(_)) {
                    initial_has_profile = true;
                }
            }
            assert!(initial_has_profile);

            client.send(client::Command::LoadProfileEdit { language: "english".into() });
            let ev = tokio::time::timeout(Duration::from_secs(2), rx.recv()).await.unwrap().unwrap();
            let mut edit = match ev {
                Event::ProfileEdit(Ok(e)) => e,
                other => panic!("expected ProfileEdit, got {other:?}"),
            };
            assert_eq!(edit.persona_name, "You");
            assert_eq!(edit.theme, "Midnight");

            client.send(client::Command::LoadLocations { country: Some("US".into()), state: Some("WA".into()) });
            let ev = tokio::time::timeout(Duration::from_secs(2), rx.recv()).await.unwrap().unwrap();
            match ev {
                Event::Locations { country, state, result: Ok(list) } => {
                    assert_eq!(country.as_deref(), Some("US"));
                    assert_eq!(state.as_deref(), Some("WA"));
                    assert!(list.iter().any(|(c, n)| c == "47692" && n == "Seattle"));
                }
                other => panic!("expected Locations, got {other:?}"),
            }

            edit.persona_name = "AuroraTester".into();
            edit.real_name = "Alice".into();
            edit.summary = "Updated bio".into();
            edit.country = "CA".into();
            edit.state = "BC".into();
            edit.city = "8432".into();
            client.send(client::Command::SaveProfileInfo(Box::new(edit.clone())));
            let info_events = recv_until(&mut rx, model::ProfileSave::Info).await;
            assert!(info_events.iter().any(|e| matches!(e, Event::AccountInfo { persona_name, .. } if persona_name == "AuroraTester")));
            assert!(info_events.iter().any(|e| matches!(e, Event::Profile(p) if p.real_name == "Alice" && p.summary == "Updated bio" && p.location == "Vancouver, British Columbia, Canada")));
            assert!(info_events.iter().any(|e| matches!(e, Event::ProfileEdit(Ok(pe)) if pe.persona_name == "AuroraTester" && pe.location_text == "Vancouver, British Columbia, Canada")));

            let new_privacy = model::ProfilePrivacy { profile: 2, inventory: 2, gifts: 0, games: 2, playtime: 0, friends: 1, comments: 2 };
            client.send(client::Command::SaveProfilePrivacy(new_privacy.clone()));
            let priv_events = recv_until(&mut rx, model::ProfileSave::Privacy).await;
            assert!(priv_events.iter().any(|e| matches!(e, Event::ProfileEdit(Ok(pe)) if pe.privacy == new_privacy)));

            client.send(client::Command::EquipProfileItem { kind: 0, id: 9101 });
            let item_events = recv_until(&mut rx, model::ProfileSave::Item).await;
            assert!(item_events.iter().any(|e| matches!(e, Event::ProfileEdit(Ok(pe)) if pe.equipped[0] == 9101)));
            // This one does not move, unlike the one before it.
            assert!(item_events.iter().any(|e| matches!(e, Event::Profile(p) if p.background_video.is_none() && p.background.as_deref().is_some_and(|u| u.contains("413150")))));

            client.send(client::Command::SetBackgroundFullScreen { id: 9101, full: false });
            let bg_events = recv_until(&mut rx, model::ProfileSave::BackgroundFlags).await;
            assert!(bg_events.iter().any(|e| matches!(e, Event::Profile(p) if !p.background_full)));
            assert!(bg_events.iter().any(|e| matches!(e, Event::ProfileEdit(Ok(pe)) if !pe.background_full)));

            client.send(client::Command::SetFavoriteBadge { badge: 13 });
            let badge_events = recv_until(&mut rx, model::ProfileSave::Badge).await;
            assert!(badge_events.iter().any(|e| matches!(e, Event::ProfileEdit(Ok(pe)) if pe.favorite_badge == 13)));

            client.send(client::Command::SetProfileTheme("Cosmic".into()));
            let theme_events = recv_until(&mut rx, model::ProfileSave::Theme).await;
            assert!(theme_events.iter().any(|e| matches!(e, Event::Profile(p) if p.theme == "Cosmic")));
            assert!(theme_events.iter().any(|e| matches!(e, Event::ProfileEdit(Ok(pe)) if pe.theme == "Cosmic")));
        });
    }
}
