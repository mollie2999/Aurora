//! Screenshots of the demo: some on this computer, some on the profile, some
//! on both. The pictures are the store's. Uploading and deleting work on these
//! lists; nothing leaves the computer.

use client::Event;
use client::hub::FileEntry;
use client::screenshots::{Online, Page, Request, Response};
use local::screenshots::{Note, Shot, Visibility};

const HOUR: u64 = 3600;
const DAY: u64 = 24 * HOUR;

/// Game, picture of the store, hours ago, and what is on the profile: the
/// caption and who sees it.
type Picture = (u32, &'static str, u64, Option<(&'static str, Visibility)>);

const PICTURES: [Picture; 15] = [
    (620, "ss_f3f6787d74739d3b2ec8a484b5c994b3d31ef325", 2, None),
    (620, "ss_6a4f5afdaa98402de9cf0b59fed27bab3256a6f4", 2, Some(("The way out", Visibility::Friends))),
    (620, "ss_0cdd90fafc160b52d08b303d205f9fd4e83cf164", 3, None),
    (1145360, "ss_c0fed447426b69981cf1721756acf75369801b31", 27, None),
    (1145360, "ss_8a9f0953e8a014bd3df2789c2835cb787cd3764d", 27, Some(("", Visibility::Private))),
    (1145360, "ss_68300459a8c3daacb2ec687adcdbf4442fcc4f47", 28, None),
    (1145360, "ss_bcb499a0dd001f4101823f99ec5094d2872ba6ee", 28, None),
    (1145360, "ss_8e07e477fa7ff2f88c8984bc89b9652a655da0e9", 28, None),
    (413150, "ss_b887651a93b0525739049eb4194f633de2df75be", 6 * 24, None),
    (413150, "ss_9ac899fe2cda15d48b0549bba77ef8c4a090a71c", 6 * 24, None),
    (413150, "ss_4fa0866709ede3753fdf2745349b528d5e8c4054", 6 * 24 + 1, Some(("First harvest", Visibility::Public))),
    (620, "ss_ec35a739b4b33270eb170d9e561c5b016cba50a6", 40 * 24, None),
    (620, "ss_3d13161104a04603a0524536770c5f74626db4c0", 40 * 24, None),
    (413150, "ss_d836f0a5b0447fb6a2bdb0a6ac5f954949d3c41e", 400 * 24, Some(("Rain at last", Visibility::Public))),
    (413150, "ss_10628b4a811c0a925a1433d4323f78c7017dbbe4", 400 * 24, None),
];

pub struct Screenshots {
    shots: Vec<Shot>,
    online: Vec<Online>,
}

fn address(game: u32, picture: &str) -> String {
    format!("https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/{game}/{picture}.1920x1080.jpg")
}

fn online(id: u64, shot: &Shot, image: String) -> Online {
    let game = shot.game as u32;
    let file = FileEntry { id, app_id: game, description: shot.note.caption.clone(), image: Some(image), size: shot.bytes, created: shot.created, spoiler: shot.note.spoiler, ..Default::default() };
    Online { file, handle: id, visibility: shot.note.visibility, ..Default::default() }
}

impl Screenshots {
    pub fn new(now: u64) -> Self {
        let mut all = Self { shots: Vec::new(), online: Vec::new() };
        for (n, (game, picture, hours, shared)) in PICTURES.into_iter().enumerate() {
            let id = 9000 + n as u64;
            let ids = shared.is_some().then_some(id);
            let note = shared.map_or_else(Note::default, |(caption, visibility)| Note { caption: caption.into(), visibility, published: ids, handle: ids, spoiler: false });
            let shot = Shot {
                game: game.into(),
                name: format!("{picture}.jpg"),
                path: address(game, picture).into(),
                created: now - hours * HOUR - n as u64 * 130,
                bytes: 412_000 + n as u64 * 23_517,
                note,
                ..Default::default()
            };
            if shared.is_some() {
                let mut on_profile = online(id, &shot, address(game, picture));
                (on_profile.file.votes_up, on_profile.file.comments, on_profile.file.favorited) = (12, 3, 1);
                on_profile.reactions = vec![(3, 2), (4, 1)];
                push(&mut all.online, on_profile);
            }
            // The oldest one on the profile was deleted here.
            if shared.is_none() || hours < 300 * DAY / HOUR {
                all.shots.push(shot);
            }
        }
        all
    }

    pub fn answer(&mut self, request: Request) -> Event {
        Event::Screenshots(match request {
            Request::Local { .. } => Response::Local(self.shots.clone()),
            Request::Space => Response::Space { used: 31 << 20, total: 20 << 30 },
            Request::List { game, page } => {
                let items: Vec<Online> = self.online.iter().filter(|o| game.is_none_or(|g| o.file.app_id == g)).cloned().collect();
                let games = vec![(620, "Portal 2".into()), (1145360, "Hades".into()), (413150, "Stardew Valley".into())];
                Response::List { game, page, result: Ok(Page { total: items.len() as u64, items, games }) }
            }
            Request::Upload { shot, note, .. } => {
                let id = 9100 + self.online.len() as u64;
                if let Some(ours) = self.shots.iter_mut().find(|s| s.path == shot.path) {
                    ours.note = Note { published: Some(id), handle: Some(id), ..note };
                    push(&mut self.online, online(id, ours, ours.path.display().to_string()));
                }
                Response::Uploaded { path: shot.path, result: Ok(()) }
            }
            Request::Delete { published, shot, .. } => {
                self.online.retain(|o| Some(o.file.id) != published);
                let path = shot.map(|s| s.path);
                self.shots.retain(|s| Some(&s.path) != path.as_ref());
                Response::Deleted { published, path, result: Ok(()) }
            }
        })
    }
}

fn push(list: &mut Vec<Online>, new: Online) {
    list.push(new);
    list.sort_by_key(|o| std::cmp::Reverse(o.file.created));
}
