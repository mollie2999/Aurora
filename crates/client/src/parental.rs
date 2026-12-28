//! Family View and the limits of a child in a Steam Family. Every [`Command`]
//! passes here before it is carried out, so a link, a shortcut, the tray or a
//! plugin gets no further than the pages do.
//!
//! The limits come with the sign-in and are kept for a start without a
//! connection. The PIN is compared with the hash that Steam sends along, and is
//! neither kept nor logged.

use crate::hub::Request as HubRequest;
use crate::{Command, Event, offline};
use hmac::{Hmac, Mac};
use model::parental::*;
use model::voice::VoiceOp;
use model::{AppId, Article, Secret, SteamId};
use net::Connection;
use proto::Message;
use proto::webui::*;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use std::path::PathBuf;
use std::sync::Arc;

/// The mark of an account with limits among the flags of a sign-in.
pub(crate) const FLAG: u32 = 1 << 28;

/// So many wrong PINs, then no other one is looked at. Steam's client has the same number.
const TRIES: u32 = 5;

/// Longer ago than this, the same day of the week is another day.
const TWO_DAYS: u64 = 2 * 86_400;

/// The minutes of one day.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct Used {
    day: Option<u32>,
    /// When it was last looked at, in seconds since 1970.
    at: u64,
    minutes: u32,
    /// Those that Steam wasn't told about yet.
    unsent: u32,
}

/// What a minute has changed.
#[derive(Debug, Default, PartialEq)]
pub struct Tick {
    /// The day of the week and the minutes to add to it on Steam. Steam answers
    /// with all minutes of the day, those of other computers included.
    pub report: Option<(u32, u32)>,
    pub left: Option<u32>,
    /// Games have to close now.
    pub over: Option<OutOfTime>,
    /// They didn't have to a minute ago.
    pub ended: bool,
    /// Something that was granted for a time has ended.
    pub changed: bool,
}

/// Lets through what the limits of the account allow.
#[derive(Default)]
pub struct Guard {
    me: SteamId,
    now: Parental,
    /// The settings as Steam sent them.
    raw: Vec<u8>,
    hash: Option<Hash>,
    tries: u32,
    used: Used,
    /// A game ran a minute ago, and whether it had to close.
    playing: bool,
    over: bool,
    /// Steam's time at the sign-in, and [`uptime`] then.
    told: Option<(u64, u64)>,
    /// What pages have asked for while it was closed.
    put_off: Vec<Command>,
    /// Where all this is kept. `None`: nowhere.
    folder: Option<PathBuf>,
}

impl Guard {
    /// The limits that were known at the last sign-in on this computer.
    /// `limited`: there were some.
    pub(crate) fn open(me: SteamId, limited: bool) -> Self {
        let folder = offline::dir(me);
        let raw: Vec<u8> = offline::read(&folder.join("parental.json")).unwrap_or_default();
        let used = offline::read(&folder.join("parental-time.json")).unwrap_or_default();
        let mut guard = Guard { me, used, folder: Some(folder), ..Default::default() };
        guard.read(raw);
        // The file is gone or damaged.
        guard.now.unreadable |= limited && !guard.now.enabled();
        guard
    }

    /// For the made-up accounts of the demo and the tests, whose limits are not
    /// kept. `None`: they can't be read.
    pub fn invented(me: SteamId, settings: Option<Settings>, pin: Option<&str>) -> Self {
        let hash = pin.map(|pin| Hash { kind: 2, salt: vec![1; 8], hash: pbkdf2(pin.as_bytes(), &[1; 8], 1_000, 32) });
        let now = Parental { unreadable: settings.is_none(), settings: settings.map(|s| Arc::new(Settings { pin: pin.is_some(), ..s })), ever: true, ..Default::default() };
        Guard { me, now, hash, ..Default::default() }
    }

    pub fn now(&self) -> &Parental {
        &self.now
    }

    /// Steam's answer to the sign-in. True: Steam has to be asked, because the
    /// account has limits and the answer doesn't tell them.
    pub(crate) fn signed_in(&mut self, settings: Option<&[u8]>, flags: u32, time: u32) -> bool {
        if time != 0 {
            self.told = Some((time.into(), uptime()));
            // The clock of this computer was ahead for a while.
            self.used.at = self.used.at.min(time.into());
        }
        match settings.filter(|s| !s.is_empty()) {
            Some(settings) => self.set(settings),
            None if flags & FLAG != 0 || self.now.enabled() => {
                self.now.unreadable |= !self.now.enabled();
                return true;
            }
            None => self.set(&[]),
        }
        self.now.unreadable
    }

    /// New settings. They apply at once, also after the PIN. An empty list means
    /// that there are none.
    pub fn set(&mut self, settings: &[u8]) {
        // The same ones come again after each lost connection.
        if settings == self.raw && !self.now.unreadable {
            return;
        }
        self.read(settings.to_vec());
        if let Some(folder) = &self.folder {
            offline::write(&folder.join("parental.json"), &self.raw);
        }
    }

    fn read(&mut self, raw: Vec<u8>) {
        self.now = Parental { ever: !raw.is_empty(), ..Default::default() };
        self.hash = None;
        match ParentalSettings::decode(&raw[..]) {
            Ok(s) if s.is_enabled() => {
                self.hash = Some(Hash { kind: s.passwordhashtype(), salt: s.salt().to_vec(), hash: s.passwordhash().to_vec() }).filter(|h| !h.hash.is_empty());
                self.now.settings = Some(Arc::new(settings(&s)));
            }
            Ok(_) => {}
            Err(e) => {
                tracing::warn!("the limits of the account can't be read: {e}");
                self.now.unreadable = true;
            }
        }
        self.raw = raw;
    }

    /// Ends Family View until the next start or [`Guard::lock`]. `Ok(false)`:
    /// this kind of hash is not known here, so Steam has to look at the PIN.
    pub fn unlock(&mut self, pin: &Secret) -> Result<bool, BadPin> {
        if self.tries >= TRIES {
            return Err(BadPin::TooMany);
        }
        let Some(hash) = self.hash.as_ref().filter(|_| self.now.locked()) else { return Err(BadPin::Wrong) };
        match hash.fits(pin.0.as_bytes()) {
            None => return Ok(false),
            Some(true) => self.opened(),
            Some(false) => return Err(self.wrong()),
        }
        Ok(true)
    }

    /// The PIN was right.
    pub(crate) fn opened(&mut self) {
        self.tries = 0;
        self.now.unlocked = self.now.settings.is_some();
    }

    /// The PIN was wrong.
    pub(crate) fn wrong(&mut self) -> BadPin {
        self.tries += 1;
        if self.tries >= TRIES { BadPin::TooMany } else { BadPin::Wrong }
    }

    /// Back to Family View.
    pub fn lock(&mut self) {
        self.now.unlocked = false;
    }

    /// The time by Steam's clock, in the time zone of this computer. From a sign-in
    /// on it doesn't matter what the clock of the computer is set to. It never goes
    /// back, so that clock can't give a day twice.
    /// shortcut: a start without a connection has nothing else to go by, so a clock
    /// that is set to tomorrow gives new minutes until the next sign-in.
    pub(crate) fn clock(&self) -> Clock {
        let behind = self.told.map_or(0, |told| behind(told, uptime(), clock(0).now));
        let now = clock(behind);
        let missing = self.used.at.saturating_sub(now.now);
        if missing == 0 { now } else { clock(behind + missing as i64) }
    }

    /// The parts that are closed now, one bit each.
    pub fn closed(&self) -> u32 {
        self.now.closed(self.clock().now)
    }

    /// The minutes of today.
    fn used(&self, clock: Clock) -> u32 {
        if self.used.day == Some(clock.day) && clock.now.saturating_sub(self.used.at) <= TWO_DAYS { self.used.minutes + self.used.unsent } else { 0 }
    }

    /// Steam knows how many minutes all computers have used together.
    pub(crate) fn told_minutes(&mut self, day: u32, minutes: u32) {
        if self.used.day == Some(day) {
            self.used.minutes = minutes;
        }
    }

    /// Once a minute. `playing`: a game that takes time runs.
    pub fn tick(&mut self, clock: Clock, playing: bool) -> Tick {
        let mut tick = Tick { changed: self.expire(clock.now), ..Default::default() };
        if self.used.day != Some(clock.day) || clock.now.saturating_sub(self.used.at) > TWO_DAYS {
            self.used = Used { day: Some(clock.day), ..Default::default() };
            // With no minutes to add, Steam still tells those of other computers.
            tick.report = Some((clock.day, 0));
        }
        self.used.at = clock.now;
        // Steam counts only the minutes that a limit applies to.
        if playing && self.playing && self.now.today(clock).minutes != Day::WHOLE {
            self.used.unsent += 1;
            tick.report = Some((clock.day, self.used.unsent));
        }
        self.playing = playing;
        if playing {
            tick.over = self.now.out_of_time(clock, self.used(clock));
            tick.left = self.now.minutes_left(clock, self.used(clock));
        }
        tick.ended = tick.over.is_some() && !self.over;
        self.over = tick.over.is_some();
        self.keep_time();
        tick
    }

    /// What was granted for a time has ended.
    fn expire(&mut self, now: u64) -> bool {
        let Some(s) = &mut self.now.settings else { return false };
        let ended = (s.more_features.1 != 0 && s.more_features.1 <= now, s.day_until.is_some_and(|(_, until)| until <= now));
        if ended == (false, false) {
            return false;
        }
        let s = Arc::make_mut(s);
        if ended.0 {
            s.more_features = (0, 0);
        }
        if ended.1 {
            s.day_until = None;
        }
        true
    }

    /// The minutes go to Steam now. If they don't get there, [`Guard::not_sent`]
    /// adds them to the next ones.
    pub(crate) fn sent(&mut self) {
        self.used.minutes += std::mem::take(&mut self.used.unsent);
    }

    pub(crate) fn not_sent(&mut self, (day, minutes): (u32, u32)) {
        if self.used.day == Some(day) {
            self.used.minutes = self.used.minutes.saturating_sub(minutes);
            self.used.unsent += minutes;
        }
    }

    fn keep_time(&self) {
        if let Some(folder) = self.folder.as_ref().filter(|_| self.now.enabled()) {
            offline::write(&folder.join("parental-time.json"), &self.used);
        }
    }

    /// Why this game may not run now.
    pub fn refuses_game(&self, app: AppId, clock: Clock) -> Option<Blocked> {
        if self.now.blocks_app(app) {
            return Some(Blocked::App(app));
        }
        self.now.out_of_time(clock, self.used(clock)).filter(|_| self.now.counts(app)).map(|why| Blocked::Time(app, why))
    }

    /// For [`may_start_other`]: Steam limits the time of non-Steam games too, but
    /// has no list of those that are allowed.
    pub(crate) fn tell_others(&self, clock: Clock) {
        let why = if self.now.settings.is_none() && self.now.locked() { Some(UNREADABLE) } else { self.now.out_of_time(clock, self.used(clock)).map(sentence) };
        // shortcut: on Linux only, where `began` can tell a process from a later one with
        // its number. Elsewhere they are free once Aurora was closed.
        let file = self.folder.as_ref().filter(|_| cfg!(target_os = "linux") && self.now.enabled()).map(|folder| folder.join("parental-others.json"));
        with_others(|o| {
            o.closed = why;
            if o.file != file {
                // An earlier Aurora may have started some that still run.
                o.started.extend(file.as_deref().and_then(offline::read::<Vec<(u32, u64)>>).unwrap_or_default());
                o.started.sort_unstable();
                o.started.dedup();
                o.file = file;
            }
        });
    }

    /// Why this command is not carried out. The second half: somebody has asked
    /// for it and is told. A page that only loads what it shows is not worth a
    /// message.
    pub fn refuses(&self, cmd: &Command, clock: Clock) -> Option<(Blocked, bool)> {
        if !self.now.locked() {
            return None;
        }
        match need(cmd, self.me) {
            Need::Nothing => None,
            Need::Game(app) => self.refuses_game(app, clock).map(|why| (why, true)),
            Need::Files(app) => self.now.blocks_app(app).then_some((Blocked::App(app), true)),
            Need::Look(part) => self.now.blocks(part, clock.now).map(|_| (Blocked::Part(part), false)),
            Need::LookAny(parts) => parts.iter().all(|part| self.now.blocks(*part, clock.now).is_some()).then_some((Blocked::Part(parts[0]), false)),
            Need::Act(part) => self.now.blocks(part, clock.now).map(|_| (Blocked::Part(part), true)),
        }
    }

    /// `cmd` was refused. What a page has asked for to show it is kept, because
    /// the page asks only once. Everything else was somebody's click.
    pub fn put_off(&mut self, cmd: Command) {
        // What is printed of a command names it, but for this one.
        let name = |cmd: &Command| if let Command::Screenshots(req) = cmd { format!("{req:?}") } else { format!("{cmd:?}") };
        // A page can ask again every few seconds.
        if matches!(need(&cmd, self.me), Need::Look(_) | Need::LookAny(_)) && !self.put_off.iter().any(|c| name(c) == name(&cmd)) {
            self.put_off.push(cmd);
        }
    }

    /// What was put off, once other limits apply. Some of it may be refused again.
    pub fn again(&mut self) -> Vec<Command> {
        std::mem::take(&mut self.put_off)
    }
}

/// How many seconds the clock of this computer is behind Steam's, which has `told`
/// its time.
fn behind((time, then): (u64, u64), uptime: u64, clock: u64) -> i64 {
    (time + uptime.saturating_sub(then)) as i64 - clock as i64
}

/// Seconds on a clock that nobody can set and that goes on while the computer sleeps.
fn uptime() -> u64 {
    #[cfg(target_os = "linux")]
    {
        let mut time = libc::timespec { tv_sec: 0, tv_nsec: 0 };
        // SAFETY: the call fills in the two numbers.
        unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut time) };
        time.tv_sec as u64
    }
    #[cfg(not(target_os = "linux"))]
    {
        static START: std::sync::LazyLock<std::time::Instant> = std::sync::LazyLock::new(std::time::Instant::now);
        START.elapsed().as_secs()
    }
}

/// The part that a page of the web belongs to, however its address is written.
pub fn feature_of_url(url: &str, me: SteamId) -> Option<Feature> {
    let normal = reqwest::Url::parse(url.trim()).map(String::from);
    model::parental::feature_of_url(normal.as_deref().unwrap_or(url), me)
}

/// Whether this app stays out of the library. What a game needs to run is no
/// game, and an extra goes with its game.
pub fn hides(limits: &Parental, app: &model::OwnedApp) -> bool {
    let game = app.parent.filter(|_| app.kind.eq_ignore_ascii_case("dlc")).unwrap_or(app.app_id);
    !crate::tools::is_tool(app) && limits.blocks_app(game)
}

/// Takes out what the family doesn't want to be seen in the community: `kinds`
/// of content by Steam's numbers.
pub(crate) fn screen(kinds: &[u32], event: &mut Event) {
    use crate::hub::{FileEntry, Response};
    use crate::web_pages::{Page, Shared};
    if kinds.is_empty() {
        return;
    }
    let fits = |e: &FileEntry| !e.kinds.iter().any(|k| kinds.contains(k));
    let shared = |list: &mut Vec<Shared>| list.retain(|s| fits(&s.entry));
    match event {
        Event::Hub(Response::Files { result: Ok(page), .. }) => page.items.retain(fits),
        Event::Hub(Response::Item { result, .. }) => match result {
            Ok(item) if !fits(&item.entry) => *result = Err("Your Steam Family doesn't allow the content of this item for you.".into()),
            Ok(item) => item.required.retain(fits),
            Err(_) => {}
        },
        Event::WebPage(crate::web_pages::Response { result: Ok(Page::WorkshopItems(page)), .. }) => shared(&mut page.items),
        Event::WebPage(crate::web_pages::Response { result: Ok(Page::WorkshopHome(home)), .. }) => {
            [&mut home.week, &mut home.popular, &mut home.subscribed, &mut home.updated, &mut home.newest, &mut home.required].into_iter().for_each(shared);
        }
        _ => {}
    }
}

/// What must be open for a command.
enum Need {
    Nothing,
    /// This game is allowed, now.
    Game(AppId),
    /// This game is allowed.
    Files(AppId),
    /// This part, to show something of it.
    Look(Feature),
    /// One of these parts, whose pages all show it.
    LookAny(&'static [Feature]),
    /// This part, to do something there.
    Act(Feature),
}

/// All commands are named here, so that a new one doesn't build before somebody
/// has decided what it needs.
fn need(cmd: &Command, me: SteamId) -> Need {
    use Command as C;
    use Feature::*;
    use Need::*;
    // One's own profile is another part than those of others.
    let whose = |id: &SteamId| if *id == me { Profile } else { Friends };
    match cmd {
        C::Launch { app_id, .. } | C::LaunchWithoutCloud { app_id, .. } | C::JoinRunningGame { app_id, .. } | C::AttachGame { app_id, .. } | C::BringSaves { app_id, .. } => Game(*app_id),
        C::CloudSync { app_id, then_launch: Some(_), .. } => Game(*app_id),
        C::Install(crate::download::InstallRequest { app_id, .. }) | C::RequestFreeLicense { app_id } | C::LoadCdKey { app_id, .. } => Files(*app_id),
        C::AskRemotePc { ask: crate::client_comm::Ask::Install(app_id), .. } => Files(*app_id),

        C::SendMessage { .. }
        | C::UpdateFriendReaction { .. }
        | C::SendChatPicture { .. }
        | C::ReportMessage { .. }
        | C::RedeemFriendInvite { .. }
        | C::InviteToLobby { .. }
        | C::AddFriend { .. }
        | C::RemoveFriend { .. }
        | C::SetNickname { .. }
        | C::CreateFriendCategory { .. }
        | C::EditFriendCategory { .. }
        | C::DeleteFriendCategory { .. }
        | C::BlockFriend { .. }
        | C::SendGroupMessage { .. }
        | C::CreateChatGroup { .. }
        | C::InviteToChatGroup { .. }
        | C::JoinChatGroup { .. }
        | C::JoinClanChat { .. }
        | C::LeaveChatGroup { .. }
        | C::SaveChatGroup { .. }
        | C::RenameChatGroup { .. }
        | C::SetChatGroupTagline { .. }
        | C::CreateChatChannel { .. }
        | C::RenameChatChannel { .. }
        | C::DeleteChatChannel { .. }
        | C::CreateGroupInviteLink { .. }
        | C::DeleteGroupInviteLink { .. }
        | C::KickGroupMember { .. }
        | C::BanGroupMember { .. }
        | C::UpdateGroupReaction { .. }
        | C::DeleteGroupMessages { .. }
        | C::ChangeGroup { .. }
        | C::SetGroupPicture { .. }
        | C::SetGroupNotificationPrefs { .. } => Act(Friends),
        // Aurora sends its state by itself after a product key.
        C::SetPersonaState(_)
        | C::LoadEmoticons
        | C::FindProfile { .. }
        | C::SearchPeople { .. }
        | C::LoadFriendInvite { .. }
        | C::LoadRecentPlayers
        | C::Typing { .. }
        | C::LoadHistory { .. }
        | C::LoadChatGroups
        | C::OpenChatGroup { .. }
        | C::LoadGroupHistory { .. }
        | C::AckGroupMessage { .. }
        | C::LoadGroupInviteLinks { .. }
        | C::ResolveGroupInvite { .. }
        | C::LoadGroupBanList { .. }
        | C::LoadGroupInvited { .. }
        | C::LoadFriendsOfGame { .. }
        | C::LoadReactors { .. }
        | C::SearchGroupMembers { .. }
        | C::LoadFriendApps { .. }
        | C::LoadFriendReviews { .. } => Look(Friends),
        C::Voice(op) => match op {
            VoiceOp::CallFriend(_) | VoiceOp::JoinRoom { .. } | VoiceOp::NewRoom { .. } | VoiceOp::Accept(_) => Act(Friends),
            // To hang up is always possible, and Aurora sends its settings by itself.
            VoiceOp::Decline(_)
            | VoiceOp::Leave
            | VoiceOp::SetMuted(_)
            | VoiceOp::SetDeaf(_)
            | VoiceOp::SetPersonVolume(..)
            | VoiceOp::DoNotDisturb(_)
            | VoiceOp::SetSettings(_)
            | VoiceOp::ListDevices
            | VoiceOp::MicTest(_) => Nothing,
        },

        C::SendTradeOffer { .. } => Act(Trading),
        C::LoadTradeOfferUrl => Look(Trading),

        C::SaveProfileInfo(_)
        | C::SaveProfilePrivacy(_)
        | C::UploadAvatar { .. }
        | C::EquipProfileItem { .. }
        | C::SetBackgroundFullScreen { .. }
        | C::SetFavoriteBadge { .. }
        | C::SetProfileTheme(_)
        | C::EquipReward { .. }
        | C::CraftBadge { .. }
        | C::ClearAliases => Act(Profile),
        C::LoadProfileEdit { .. } | C::LoadLocations { .. } => Look(Profile),
        C::PostComment { steam_id, .. } | C::DeleteComment { steam_id, .. } => Act(whose(steam_id)),
        C::LoadComments { steam_id, .. }
        | C::LoadShowcases { steam_id, .. }
        | C::LoadProfilePage { steam_id, .. }
        | C::LoadAliases { steam_id }
        | C::LoadBadges { steam_id, .. }
        | C::LoadGroups { steam_id }
        | C::LoadCardSet { steam_id, .. } => Look(whose(steam_id)),
        // Steam's list gives some pages of a profile to other parts than the profile itself.
        C::LoadReviews { steam_id, .. } => LookAny(if *steam_id == me { &[Community, Profile] } else { &[Community, Friends] }),
        C::LoadInventoryApps { steam_id } | C::LoadInventory { steam_id, .. } => LookAny(if *steam_id == me { &[Profile, Trading] } else { &[Profile, Friends, Trading] }),
        // The library says how long the player has played.
        C::LoadPlayerGames { steam_id, .. } if *steam_id == me => Nothing,
        C::LoadPlayerGames { .. } => LookAny(&[Community, Friends, Profile]),
        C::ResolveProfileUrl { .. } => Look(Friends),
        C::Screenshots(crate::screenshots::Request::Upload { .. } | crate::screenshots::Request::Delete { .. }) => Act(Profile),
        C::Screenshots(_) => Look(Profile),

        C::SellItem { .. } | C::CancelListing { .. } | C::CancelBuyOrder { .. } | C::PostReview { .. } | C::DeleteReview { .. } | C::VoteReview { .. } => Act(Community),
        C::WorkshopSubscribe { .. } | C::WorkshopChange { .. } => Act(Community),
        C::MarketPrice { .. } | C::MarketPrices { .. } | C::LoadMyListings | C::WatchBroadcast(Some(_)) | C::WorkshopQuery { .. } | C::LoadWorkshopTags { .. } | C::LoadMyReview { .. } | C::WebPage(_) => Look(Community),
        C::Hub(req) => match req {
            // Pages of the community, by Steam's list too.
            HubRequest::News { .. } | HubRequest::Achievements { .. } => Look(Community),
            HubRequest::Activity { .. } | HubRequest::Group { .. } | HubRequest::GroupPosts { .. } | HubRequest::GroupMembers { .. } | HubRequest::GroupEvents { .. } | HubRequest::GroupComments { .. } => Look(Friends),
            HubRequest::PostStatus { .. } | HubRequest::AnswerGroupInvite { .. } | HubRequest::JoinGroup { .. } | HubRequest::LeaveGroup { .. } | HubRequest::GroupComment { .. } => Act(Friends),
            HubRequest::Vote { .. } | HubRequest::Favorite { .. } | HubRequest::Reply { .. } | HubRequest::NewTopic { .. } => Act(Community),
            HubRequest::Item { .. }
            | HubRequest::Files(_)
            | HubRequest::UserFiles { .. }
            | HubRequest::UserFileGames { .. }
            | HubRequest::Guide { .. }
            | HubRequest::FileComments { .. }
            | HubRequest::Topics { .. }
            | HubRequest::Thread { .. }
            | HubRequest::Marks { .. }
            | HubRequest::Explore(_) => Look(Community),
        },

        C::WishlistAdd { .. } | C::WishlistRemove { .. } | C::WishlistMove { .. } | C::CartAdd { .. } | C::CartModify { .. } | C::CartRemove { .. } | C::IgnoreApp { .. } | C::FollowApp { .. } | C::SkipDiscoveryQueueItem { .. } | C::BuyReward(_) | C::TakeGift { .. } => Act(Store),
        C::LoadWishlist | C::LoadCart | C::LoadDiscoveryQueue { .. } | C::LoadPointsBalance | C::LoadRewardApps | C::LoadGift { .. } | C::LoadStoreRecommendations { .. } | C::LoadAppReviews { .. } | C::LoadUserWishlist { .. } | C::LoadOwnedItems { .. } => Look(Store),
        C::OpenWebPage(page) | C::OpenWebView { page, .. } => feature_of_url(&page.url, me).map_or(Nothing, Act),

        C::SetNotifyPrefs(_) | C::SetEmailOptOut(_) | C::SignOutDevice { .. } | C::GiveUpGame { .. } => Act(Settings),
        C::LoadEmailOptOut | C::LoadAccountSecurity | C::LoadDevices | C::LoadPurchases { .. } | C::LoadLicenses { .. } => Look(Settings),

        // Not in Steam's list, which knows only the address of the page. Without the PIN
        // the family can be looked at, and an invitation answered, but not changed.
        C::CancelFamilyInvite { steam_id, .. } if *steam_id == me => Nothing,
        C::CreateFamily { .. } | C::RenameFamily { .. } | C::InviteToFamily { .. } | C::CancelFamilyInvite { .. } | C::ResendFamilyInvite { .. } | C::RemoveFromFamily { .. } | C::DeleteFamily { .. } => Act(Always),

        C::LoginPassword { .. }
        | C::LoginQr
        | C::LoginSaved { .. }
        | C::StartOffline { .. }
        | C::GoOnline
        | C::GoOffline
        | C::SubmitCode(_)
        | C::CancelLogin
        | C::ForgetAccount { .. }
        | C::LogOut
        | C::UnlockParental(_)
        | C::LockParental
        | C::ReadParental
        | C::AskForFeature(_)
        | C::AskForPlaytime
        | C::LoadFamilyActivity { .. }
        | C::SkipShaderCompile { .. }
        | C::CloudSettings { .. }
        | C::CloudSync { then_launch: None, .. }
        | C::CloudDelete { .. }
        | C::StopGame { .. }
        // Valve's own programs have the same limits.
        | C::HandOver(_)
        | C::NameApps(_)
        | C::QueryServer { .. }
        | C::BrowseGameServers { .. }
        | C::DiscoverLanServers { .. }
        | C::QueryServerDetails { .. }
        // The library and the title row show the player's own name.
        | C::LoadProfile { .. }
        | C::LoadSteamCollections
        | C::SaveSteamCollections { .. }
        | C::LoadPlayNext { .. }
        | C::SetAppsPrivate { .. }
        | C::LoadNotifications
        | C::MarkNotificationsRead { .. }
        | C::LoadSupportTickets
        | C::LoadSupportTicket { .. }
        | C::WatchBroadcast(None)
        | C::LoadRemotePcs
        | C::AskRemotePc { .. }
        | C::LoadFamily { .. }
        | C::JoinFamily { .. }
        | C::ConfirmJoinFamily { .. }
        | C::SetPreferredLender { .. }
        | C::LoadAchievementProgress { .. }
        | C::LoadAchievements { .. }
        | C::LoadGamePage { .. }
        | C::LoadGameActivity { .. }
        | C::CheckAchievementUnlocks { .. }
        | C::LoadAgreement { .. }
        | C::AcceptAgreement { .. }
        // Steam leaves this one open in Family View.
        | C::ActivateKey { .. }
        | C::PauseDownload { .. }
        | C::ResumeDownload { .. }
        | C::CancelDownload { .. }
        | C::RemoveTool { .. }
        | C::ReorderDownloads { .. }
        | C::StartDownload { .. }
        | C::HoldDownloads(_)
        | C::ClearDownloads(_)
        // Aurora sends its settings by itself at the start. Their page is closed.
        | C::SetAutoDownloads(_)
        | C::UpdateRules(_)
        | C::ProbeRegions
        | C::DownloadRegion { .. }
        | C::DownloadLimits { .. }
        | C::VerifyGame { .. }
        | C::CancelVerify { .. }
        | C::MoveGame { .. }
        | C::CancelMove { .. }
        | C::BackupGame { .. }
        | C::CancelBackup { .. }
        | C::RestoreGame { .. }
        | C::CancelRestore
        | C::SyncWorkshop { .. }
        // Items that the account has already, on and off for this computer.
        | C::LoadSubscriptions { .. }
        | C::SubscriptionsSaved { .. }
        | C::InspectInputConfig { .. }
        | C::QueryControllerLayouts { .. }
        | C::DownloadControllerLayout { .. }
        | C::LookAtLeftGames
        | C::SettleMoves { .. }
        // Asks again for what Aurora has shown already.
        | C::WebPageLeft { .. }
        // Videos on this computer.
        | C::Recordings(_)
        | C::MaybePaid => Nothing,
    }
}

/// Steam's message in the words of [`model::parental`].
fn settings(s: &ParentalSettings) -> Settings {
    let day = |d: &ParentalPlaytimeDay| Day { windows: d.allowed_time_windows(), minutes: d.allowed_daily_minutes() };
    let time = s.playtime_restrictions.as_ref().filter(|t| t.apply_playtime_restrictions());
    let granted = s.temporary_playtime_restrictions.as_ref();
    Settings {
        features: s.enabled_features(),
        more_features: (s.temporary_enabled_features(), u64::from(s.rtime_temporary_feature_expiration())),
        apps: (s.applist_base_id() != 0).then(|| s.applist_base.iter().chain(&s.applist_custom).map(|a| (a.appid(), a.is_allowed())).collect()),
        utilities: s.utility_appids.iter().copied().collect(),
        pin: !s.passwordhash().is_empty(),
        site_license: s.is_site_license_lock(),
        // A day that Steam leaves out has no minutes, so the safe side is closed.
        days: time.map(|t| std::array::from_fn(|i| t.playtime_days.get(i).map_or(Day { windows: 0, minutes: 0 }, day))),
        no_store: s.excluded_store_content_descriptors.clone(),
        no_community: s.excluded_community_content_descriptors.clone(),
        day_until: granted.filter(|t| t.rtime_expires() != 0).and_then(|t| Some((day(t.restrictions.as_ref()?), u64::from(t.rtime_expires())))),
    }
}

// ---------- the PIN ----------

/// What Steam knows of the PIN.
struct Hash {
    kind: u32,
    salt: Vec<u8>,
    hash: Vec<u8>,
}

impl Hash {
    /// Whether this is the PIN. `None`: made in a way that isn't known here.
    fn fits(&self, pin: &[u8]) -> Option<bool> {
        let made = match self.kind {
            2 => pbkdf2(pin, &self.salt, 1_000, 32),
            3 => pbkdf2(pin, &self.salt, 5_000, 32),
            4 => pbkdf2(pin, &self.salt, 10_000, 32),
            6 => scrypt(pin, &self.salt, 1 << 13),
            _ => return None,
        };
        Some(made == self.hash)
    }
}

/// PBKDF2 with HMAC-SHA-256.
fn pbkdf2(password: &[u8], salt: &[u8], rounds: u32, len: usize) -> Vec<u8> {
    let mac = Hmac::<Sha256>::new_from_slice(password).expect("a key of any length");
    let next = |data: &[&[u8]]| {
        let mut mac = mac.clone();
        data.iter().for_each(|d| mac.update(d));
        <[u8; 32]>::from(mac.finalize().into_bytes())
    };
    let mut out = Vec::with_capacity(len + 32);
    for block in 1u32.. {
        let mut u = next(&[salt, &block.to_be_bytes()]);
        let mut sum = u;
        for _ in 1..rounds {
            u = next(&[&u]);
            sum.iter_mut().zip(u).for_each(|(a, b)| *a ^= b);
        }
        out.extend(sum);
        if out.len() >= len {
            break;
        }
    }
    out.truncate(len);
    out
}

/// scrypt (RFC 7914) with blocks of 1 KB, one lane and 32 bytes at the end, as
/// Steam uses it.
fn scrypt(password: &[u8], salt: &[u8], n: usize) -> Vec<u8> {
    const WORDS: usize = 256;
    fn salsa(b: &mut [u32; 16]) {
        let mut x = *b;
        for _ in 0..4 {
            for quarter in [[0, 4, 8, 12], [5, 9, 13, 1], [10, 14, 2, 6], [15, 3, 7, 11], [0, 1, 2, 3], [5, 6, 7, 4], [10, 11, 8, 9], [15, 12, 13, 14]] {
                for (i, turn) in [7, 9, 13, 18].into_iter().enumerate() {
                    let [to, a, b] = [quarter[(i + 1) % 4], quarter[i], quarter[(i + 3) % 4]];
                    x[to] ^= x[a].wrapping_add(x[b]).rotate_left(turn);
                }
            }
        }
        b.iter_mut().zip(x).for_each(|(b, x)| *b = b.wrapping_add(x));
    }
    fn mix(block: &mut [u32; WORDS]) {
        let mut x: [u32; 16] = block[WORDS - 16..].try_into().expect("16 words");
        let mut out = [0; WORDS];
        for (i, part) in block.chunks_exact(16).enumerate() {
            x.iter_mut().zip(part).for_each(|(x, p)| *x ^= p);
            salsa(&mut x);
            // The even ones first, then the odd ones.
            let at = (i / 2 + i % 2 * (WORDS / 32)) * 16;
            out[at..at + 16].copy_from_slice(&x);
        }
        *block = out;
    }
    let first = pbkdf2(password, salt, 1, WORDS * 4);
    let mut x: [u32; WORDS] = std::array::from_fn(|i| u32::from_le_bytes(first[i * 4..i * 4 + 4].try_into().expect("4 bytes")));
    let mut seen = Vec::with_capacity(n);
    for _ in 0..n {
        seen.push(x);
        mix(&mut x);
    }
    for _ in 0..n {
        let other = &seen[x[WORDS - 16] as usize % n];
        x.iter_mut().zip(other).for_each(|(x, o)| *x ^= o);
        mix(&mut x);
    }
    let last: Vec<u8> = x.iter().flat_map(|w| w.to_le_bytes()).collect();
    pbkdf2(password, &last, 1, 32)
}

// ---------- what Steam is asked ----------

/// The settings, when the sign-in didn't bring them.
pub(crate) async fn fetch(conn: &Connection) -> Result<Vec<u8>, String> {
    let r: CParentalGetSignedParentalSettingsResponse =
        conn.call("Parental.GetSignedParentalSettings#1", &CParentalGetSignedParentalSettingsRequest::default()).await.map_err(|e| e.to_string())?;
    Ok(r.serialized_settings().to_vec())
}

/// The mark that opens Steam's website after the PIN, for this run only.
/// `Err`: Steam's number for the error.
pub(crate) async fn token(conn: &Connection, pin: &Secret, session: &str) -> Result<Secret, i32> {
    let ask = CParentalValidatePasswordRequest { password: Some(pin.0.clone()), session: Some(session.into()), send_unlock_on_success: Some(false) };
    let r: CParentalValidatePasswordResponse = conn.call("Parental.ValidatePassword#1", &ask).await.map_err(number)?;
    Ok(Secret(r.token().into()))
}

fn number(e: net::Error) -> i32 {
    if let net::Error::EResult(code, _) = e { code } else { 0 }
}

/// Steam answers with this when the same thing was asked for already.
const ASKED_BEFORE: i32 = 84;

/// Ask the adults of the family to open a part of Steam.
pub(crate) async fn ask_for_feature(conn: &Connection, me: SteamId, feature: Feature) -> Result<(), i32> {
    let ask = CParentalRequestFeatureAccessRequest { features: Some(feature.bit()), steamid: Some(me) };
    asked(conn.call::<_, CParentalRequestFeatureAccessResponse>("Parental.RequestFeatureAccess#1", &ask).await.map(drop))
}

/// Ask them for more time until midnight.
pub(crate) async fn ask_for_playtime(conn: &Connection, me: SteamId, today: Day, clock: Clock) -> Result<(), i32> {
    let midnight = clock.now - clock.now % 60 + 60 * u64::from(Day::WHOLE - clock.minute);
    let ask = CParentalRequestPlaytimeRequest {
        time_expires: Some(midnight as u32),
        current_playtime_restrictions: Some(ParentalPlaytimeDay { allowed_time_windows: Some(today.windows), allowed_daily_minutes: Some(today.minutes) }),
        steamid: Some(me),
    };
    asked(conn.call::<_, CParentalRequestPlaytimeResponse>("Parental.RequestPlaytime#1", &ask).await.map(drop))
}

fn asked(answer: Result<(), net::Error>) -> Result<(), i32> {
    match answer.map_err(number) {
        Err(ASKED_BEFORE) => Ok(()),
        other => other,
    }
}

pub(crate) async fn report(conn: &Connection, me: SteamId, (day, minutes): (u32, u32)) -> Result<(), net::Error> {
    let ask = CParentalReportPlaytimeAndNotifyRequest { day_of_week: Some(day), minutes_used: Some(minutes), steamid: Some(me) };
    conn.call::<_, CParentalReportPlaytimeAndNotifyResponse>("Parental.ReportPlaytimeAndNotify#1", &ask).await.map(drop)
}

/// How far back the answered requests of a family go.
const ANSWERED: u64 = 30 * 86_400;

/// What the family plays and has asked for. Only to look at: an answer is given
/// on Steam's own page.
pub(crate) async fn activity(conn: &Connection, family: u64, now: u64, country: &str, language: &str) -> FamilyActivity {
    let since = Some(now.saturating_sub(ANSWERED) as u32);
    let playtime = async {
        let r: CFamilyGroupsGetPlaytimeSummaryResponse =
            conn.call("FamilyGroups.GetPlaytimeSummary#1", &CFamilyGroupsGetPlaytimeSummaryRequest { family_groupid: Some(family) }).await.map_err(|e| e.to_string())?;
        let mut list: Vec<_> = r.entries.iter().map(played).filter(|p| p.seconds > 0).collect();
        list.sort_by_key(|p| std::cmp::Reverse(p.seconds));
        Ok(list)
    };
    let requests = async {
        let purchases = CFamilyGroupsGetPurchaseRequestsRequest { family_groupid: Some(family), rt_include_completed_since: since, ..Default::default() };
        let others = CParentalGetRequestsRequest { rt_include_completed_since: since, family_groupid: Some(family) };
        let (purchases, others) = tokio::join!(
            conn.call::<_, CFamilyGroupsGetPurchaseRequestsResponse>("FamilyGroups.GetPurchaseRequests#1", &purchases),
            conn.call::<_, CParentalGetRequestsResponse>("Parental.GetRequests#1", &others),
        );
        let mut list = requests(purchases.map_err(|e| e.to_string())?, others.map_err(|e| e.to_string())?);
        name(&mut list, country, language).await;
        Ok(list)
    };
    let (playtime, requests) = tokio::join!(playtime, requests);
    FamilyActivity { playtime: Some(playtime), requests: Some(requests) }
}

/// The store's names for what was asked for. Without them the list still has the numbers.
async fn name(list: &mut [FamilyRequest], country: &str, language: &str) {
    let wanted: Vec<_> = list.iter().filter_map(|r| if let Wanted::Purchase { articles, .. } = &r.what { Some(articles) } else { None }).flatten().copied().collect();
    if wanted.is_empty() {
        return;
    }
    let store = ::store::StoreClient::new(country, language);
    let found = match tokio::time::timeout(std::time::Duration::from_secs(10), store.articles(&wanted)).await {
        Ok(Ok(found)) => found,
        Ok(Err(e)) => return tracing::warn!("names of a family's requests: {e}"),
        Err(_) => return tracing::warn!("names of a family's requests: no answer"),
    };
    for r in list {
        if let Wanted::Purchase { articles, names } = &mut r.what {
            *names = articles.iter().filter_map(|a| found.iter().find(|f| f.0 == *a)).map(|f| f.1.clone()).collect();
        }
    }
}

fn played(p: &CFamilyGroupsPlaytimeEntry) -> FamilyPlaytime {
    FamilyPlaytime { steam_id: p.steamid(), app_id: p.appid(), last: p.latest_played().into(), seconds: p.seconds_played().into() }
}

fn requests(purchases: CFamilyGroupsGetPurchaseRequestsResponse, others: CParentalGetRequestsResponse) -> Vec<FamilyRequest> {
    /// Steam's number for a purchase that was refused.
    const DECLINED: i32 = 1;
    let answer = |by: SteamId, when: u32, approved| (by != 0 || when != 0).then_some(Answer { by, when: when.into(), approved });
    let bought = |r: &PurchaseRequest| !r.purchased_packageids.is_empty() || !r.purchased_bundleids.is_empty();
    let mut list: Vec<_> = purchases.requests.iter().map(|r| FamilyRequest {
        id: r.request_id(),
        from: r.requester_steamid(),
        asked: r.time_requested().into(),
        what: Wanted::Purchase {
            articles: r.requested_packageids.iter().map(|id| Article::Package(*id)).chain(r.requested_bundleids.iter().map(|id| Article::Bundle(*id))).collect(),
            names: Vec::new(),
        },
        answer: answer(r.responder_steamid(), r.time_responded(), if bought(r) { Some(true) } else { (r.response_action() == DECLINED).then_some(false) }),
    }).collect();
    list.extend(others.feature_requests.iter().map(|r| FamilyRequest {
        id: r.requestid(),
        from: r.steamid(),
        asked: r.time_requested().into(),
        what: Wanted::Features(r.features()),
        answer: answer(r.steamid_responder(), r.time_responded(), Some(r.approved())),
    }));
    list.extend(others.playtime_requests.iter().map(|r| FamilyRequest {
        id: r.requestid(),
        from: r.steamid(),
        asked: r.time_requested().into(),
        what: Wanted::Playtime,
        answer: answer(r.steamid_responder(), r.time_responded(), Some(r.approved())),
    }));
    list.sort_by_key(|r| std::cmp::Reverse(r.asked));
    list
}

// ---------- games that aren't Steam's ----------

/// The window starts them by itself, so [`crate::spawn_non_steam`] asks here.
#[derive(Default)]
struct Others {
    /// Why no other one may start now.
    closed: Option<&'static str>,
    /// Those that were started: the process, and when it [`began`].
    started: Vec<(u32, u64)>,
    /// Where they are kept, for the next Aurora.
    file: Option<PathBuf>,
}

impl Others {
    fn keep(&self) {
        if let Some(file) = &self.file {
            offline::write(file, &self.started);
        }
    }
}

/// When this process began, by a clock of the system. `None`: it has ended.
fn began(pid: u32) -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        // "1234 (name) S 1 …": the 22nd of all.
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        stat.rsplit_once(") ")?.1.split(' ').nth(19)?.parse().ok()
    }
    #[cfg(not(target_os = "linux"))]
    crate::launch::is_alive(pid).then_some(0)
}

#[cfg(not(test))]
fn with_others<R>(f: impl FnOnce(&mut Others) -> R) -> R {
    static OTHERS: std::sync::Mutex<Others> = std::sync::Mutex::new(Others { closed: None, started: Vec::new(), file: None });
    f(&mut OTHERS.lock().unwrap())
}

/// Each test has its own.
#[cfg(test)]
fn with_others<R>(f: impl FnOnce(&mut Others) -> R) -> R {
    thread_local!(static OTHERS: std::cell::RefCell<Others> = Default::default());
    OTHERS.with_borrow_mut(f)
}

pub(crate) fn may_start_other() -> Result<(), String> {
    with_others(|o| o.closed).map_or(Ok(()), |why| Err(why.into()))
}

const UNREADABLE: &str = "Aurora knows that this account has limits, but could not read them. Until it can, everything they may apply to stays closed.";

/// What the player reads. The window translates it.
pub fn sentence(why: OutOfTime) -> &'static str {
    match why {
        OutOfTime::Minutes => "Your playtime for today is used up.",
        OutOfTime::Window => "This is outside the hours in which you may play.",
    }
}

pub(crate) fn other_started(pid: u32) {
    let Some(at) = began(pid) else { return };
    with_others(|o| {
        o.started.push((pid, at));
        o.keep();
    });
}

/// Those that still run.
pub(crate) fn others() -> Vec<u32> {
    with_others(|o| {
        let before = o.started.len();
        o.started.retain(|(pid, at)| began(*pid) == Some(*at));
        if o.started.len() != before {
            o.keep();
        }
        o.started.iter().map(|(pid, _)| *pid).collect()
    })
}

/// The time on the clock of this computer, `behind` seconds later.
pub fn clock(behind: i64) -> Clock {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    later(now, crate::session::local_day(), behind)
}

/// The day and the minute `seconds` after `now`, which is this day and minute.
fn later(now: i64, (day, minute): (u32, u32), seconds: i64) -> Clock {
    let minutes = i64::from(day * Day::WHOLE + minute) + (now % 60 + seconds).div_euclid(60);
    let minutes = minutes.rem_euclid(7 * i64::from(Day::WHOLE)) as u32;
    Clock { now: (now + seconds).max(0) as u64, day: minutes / Day::WHOLE, minute: minutes % Day::WHOLE }
}

#[cfg(test)]
#[path = "parental_tests.rs"]
mod tests;
