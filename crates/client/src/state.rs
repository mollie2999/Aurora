//! A snapshot of the session built purely from [`Event`]s.

use crate::{Event, Guard};
use model::voice::{AudioDevice, VoiceEvent};
use model::{
    AppId, ChatGroup, ChatMessage, ChatRoomId, GroupBanInfo, GroupChatId, GroupInviteInfo, GroupInviteLink, GroupMessage, OwnedApp, Persona,
    PersonaState, ProfileInfo, Relationship, SteamId, steam_id_to_account,
};
use std::collections::{BTreeMap, HashMap};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Phase {
    #[default]
    LoggedOut,
    Connecting,
    /// Waiting for a QR code scan.
    Qr(String),
    Guard(Vec<Guard>),
    LoggedIn,
}

#[derive(Debug, Clone, Default)]
pub struct State {
    pub phase: Phase,
    pub steam_id: SteamId,
    pub account: String,
    pub persona_name: String,
    pub country: String,
    pub level: Option<u32>,
    /// Wallet balance (cents) and currency code.
    pub wallet: Option<(i64, i32)>,
    /// Wallet money not released yet (recent Market sales, refunds), in cents.
    pub wallet_pending: i64,
    /// The wallet's country; empty until Steam has named it.
    pub wallet_country: String,
    pub profiles: crate::read_cache::ReadCache<SteamId, ProfileInfo, 64>,
    /// Loaded inventories by (account, app, context).
    pub inventories: crate::read_cache::ReadCache<(SteamId, AppId, u64), model::Inventory, 32>,
    /// Market prices by (app, market hash name), all in [`State::wallet_currency`].
    pub market_prices: crate::read_cache::ReadCache<(AppId, String), Result<model::MarketPrice, String>, 4096>,
    pub my_listings: Option<Result<model::MyListings, String>>,
    /// Why the last request for them failed. The list from before stays in `my_listings`.
    pub my_listings_error: Option<String>,
    pub profile_edit: Option<Result<model::ProfileEdit, String>>,
    /// Location lists by (country, state).
    pub locations: HashMap<(Option<String>, Option<String>), Vec<(String, String)>>,
    /// Names of games not in your library.
    pub app_names: HashMap<AppId, String>,
    pub email: Option<(String, bool)>,
    /// Steam said that the account is limited: it bought nothing yet.
    pub limited: bool,
    /// Last Steam Cloud result per game, and games syncing right now.
    pub cloud: HashMap<AppId, model::CloudReport>,
    pub cloud_syncing: std::collections::HashSet<AppId>,
    /// Those of `cloud_syncing` whose saves are on their way up.
    pub cloud_sending: std::collections::HashSet<AppId>,
    /// Games whose shaders are compiling before launch: (done, total).
    pub shader_compiling: HashMap<AppId, (u32, u32)>,
    /// Games whose install script is running before they start: the step.
    pub install_script: HashMap<AppId, String>,
    pub comments: crate::read_cache::ReadCache<SteamId, Result<model::Comments, String>, 64>,
    /// Profile showcases, in the owner's order.
    pub showcases: crate::read_cache::ReadCache<SteamId, Result<Vec<model::Showcase>, String>, 64>,
    /// Steam's profile page data (right column, top friends, recent activity).
    pub profile_pages: crate::read_cache::ReadCache<SteamId, Result<model::ProfilePage, String>, 64>,
    /// Previous names per profile.
    pub aliases: crate::read_cache::ReadCache<SteamId, Result<Vec<model::Alias>, String>, 64>,
    /// Custom profile URLs (lowercase) resolved to SteamIDs.
    pub vanity_ids: crate::read_cache::ReadCache<String, Result<SteamId, String>, 64>,
    pub badges: crate::read_cache::ReadCache<SteamId, Result<model::Badges, String>, 64>,
    /// Profile reviews by (profile, page).
    pub reviews: crate::read_cache::ReadCache<(SteamId, u32), Result<model::UserReviews, String>, 64>,
    /// Reviews of games by filter (summary and pages loaded so far).
    pub app_reviews: crate::read_cache::ReadCache<(AppId, model::ReviewFilter), Result<model::AppReviews, String>, 64>,
    /// Games you marked "Not interested" in the store.
    pub ignored_apps: std::collections::HashSet<AppId>,
    /// Your Steam Points Shop balance, when loaded.
    pub points_balance: Option<u64>,
    /// The community items of the games that were asked about: the number of
    /// each by its number among those of its game.
    pub owned_items: HashMap<AppId, HashMap<u32, u64>>,
    /// The games whose emoticons and backgrounds the account may buy with points.
    pub reward_apps: Option<std::collections::HashSet<AppId>>,
    /// Games you follow in the store.
    pub followed_apps: std::collections::HashSet<AppId>,
    /// Games marked as private (`None`: unknown, Steam hasn't said).
    pub private_apps: Option<std::collections::HashSet<AppId>>,
    /// Your own review of each game looked up (`None`: none written).
    pub my_reviews: HashMap<AppId, Result<Option<model::UserReview>, String>>,
    /// What your friends wrote about each game that was looked at.
    pub friend_reviews: HashMap<AppId, Result<Vec<model::AppReview>, String>>,
    /// Your votes on reviews since the start of Aurora. Steam's lists don't say how you voted before.
    pub review_votes: HashMap<u64, model::ReviewVote>,
    /// The store's personal picks for this account (after sign-in).
    pub store_recs: Option<model::StoreRecommendations>,
    pub groups: HashMap<SteamId, Result<Vec<model::UserGroup>, String>>,
    /// Card collections by (profile, game, foil).
    pub card_sets: HashMap<(SteamId, AppId, bool), Result<model::CardSet, String>>,
    /// What the bell lists and counts: `sent_notifications` without the kinds
    /// that the account keeps out of its feed.
    pub notifications: Option<model::Notifications>,
    /// All of them, as Steam sent them.
    pub sent_notifications: Option<model::Notifications>,
    /// Where each kind of notification shows (`None`: unknown, Steam hasn't said).
    pub notify_prefs: Option<model::NotifyPrefs>,
    pub email_opt_out: Option<Result<model::EmailOptOut, String>>,
    /// Aurora can make and take voice calls.
    pub voice_ready: bool,
    /// The voice call you're in and who's ringing you.
    pub voice: model::voice::VoiceState,
    /// What the chats with friends tell of calls, with the times. Steam does not
    /// keep these lines.
    pub call_lines: HashMap<SteamId, Vec<(u64, model::voice::CallLine)>>,
    pub voice_settings: model::voice::VoiceSettings,
    /// Microphones and speakers, once asked for.
    pub voice_devices: (Vec<AudioDevice>, Vec<AudioDevice>),
    /// The microphone test, and how loud the microphone is while it records.
    pub mic_test: (model::voice::MicTest, f32),
    pub support_tickets: Option<Result<Vec<model::SupportTicket>, String>>,
    pub account_security: Option<Result<model::AccountSecurity, String>>,
    pub devices: Option<Result<Vec<model::SignedInDevice>, String>>,
    /// The other computers that are signed in to the account, as far as a page
    /// has asked for them.
    pub remote_pcs: Vec<crate::client_comm::Pc>,
    /// Purchase history loaded so far (pages appended).
    pub purchases: Option<Result<model::PurchasePage, String>>,
    pub licenses: Option<Result<Vec<model::License>, String>>,
    pub family: Option<Result<model::FamilyStatus, String>>,
    /// What the family plays and asks for, once a page has asked.
    pub family_activity: model::parental::FamilyActivity,
    /// Family View and the limits of a child. Games that they close are not in `apps`.
    pub parental: model::parental::Parental,
    /// How many minutes the running game may still run.
    pub playtime_left: Option<u32>,
    /// Who in the family plays which game, as Steam last said.
    pub family_running: HashMap<AppId, Vec<SteamId>>,
    /// Sequence number and outcome of the most recent family management action.
    pub family_action: Option<(u64, Result<model::FamilyActionDone, String>)>,
    pub support_messages: HashMap<String, Result<Vec<model::SupportMessage>, String>>,
    /// Market fee rules for your wallet currency (USD-style until Steam says).
    pub fee_rules: model::fees::Rules,
    /// Games with inventories, by account.
    pub inventory_apps: HashMap<SteamId, Result<Vec<model::InventoryApp>, String>>,
    /// Games on profiles (yours and friends'), or why they're hidden.
    pub player_games: crate::read_cache::ReadCache<SteamId, Result<Vec<model::PlayerGame>, String>, 32>,
    /// One's own games, with those that the limits of the account close. They are
    /// not in `player_games`.
    pub all_my_games: Vec<model::PlayerGame>,
    /// Every app in the library of the friends that a filter of the library asks for.
    pub friend_apps: HashMap<SteamId, Result<std::collections::HashSet<AppId>, String>>,
    /// Your achievements per game: (unlocked, total).
    pub achievements: HashMap<AppId, (u32, u32)>,
    /// The last request for the progress in many games got no answer.
    pub achievement_progress_failed: bool,
    /// Game server details asked for with "View server info".
    pub servers: HashMap<String, Result<crate::a2s::ServerInfo, String>>,
    /// Cached A2S_PLAYER lists keyed by `"ip:port"`.
    pub server_players: HashMap<String, Result<Vec<crate::a2s::ServerPlayer>, String>>,
    /// Cached A2S_RULES key/value lists keyed by `"ip:port"`.
    pub server_rules: HashMap<String, Result<Vec<(String, String)>, String>>,
    /// Steam Community "Recently Played With" coplay list.
    pub recent_players: Option<Result<Vec<model::RecentPlayer>, String>>,
    /// Players seen in-session via `ISteamFriends::SetPlayedWith`.
    pub session_coplay: Vec<(SteamId, AppId, u64)>,
    /// A game's achievement list, once loaded.
    pub achievement_list: crate::read_cache::ReadCache<AppId, Result<Vec<model::Achievement>, String>, 64>,
    /// What the pages of the games opened so far show.
    pub game_pages: HashMap<AppId, crate::game_page::GamePage>,
    pub downloads: HashMap<AppId, model::DownloadStatus>,
    /// The games that download next. An update that waits for its hours, or for
    /// the player, is only in `download_requests`.
    pub download_queue: Vec<AppId>,
    /// What was asked for each game of the queue.
    pub download_requests: Vec<crate::download::InstallRequest>,
    /// The whole queue. The limits of the account keep closed games out of those two.
    pub sent_queue: Vec<crate::download::InstallRequest>,
    /// All downloads are paused, and the queue waits with them.
    pub downloads_held: bool,
    /// Proton versions and runtimes that Steam lists for Linux.
    pub tools: Vec<crate::tools::Tool>,
    pub wishlist: Option<Vec<(AppId, u64)>>,
    /// Wishlists of other people, in their order. One that is hidden is empty.
    pub user_wishlists: crate::read_cache::ReadCache<SteamId, Result<Vec<(AppId, u64)>, String>, 64>,
    pub cart: Option<Vec<model::CartLine>>,
    /// The packages the account has a license of. A game can come in several.
    pub packages: std::collections::HashSet<u32>,
    /// `None` until PICS has answered.
    pub apps: Option<BTreeMap<AppId, OwnedApp>>,
    pub friends: HashMap<SteamId, Relationship>,
    /// Steam has sent the list of friends, which may be empty.
    pub friends_loaded: bool,
    /// Groups the account is in, is invited to or has asked to join. Their names
    /// and pictures are in `personas`, for those that invite it.
    pub clans: HashMap<SteamId, crate::community_actions::ClanRelationship>,
    /// When that list last changed.
    pub clans_changed: Option<std::time::Instant>,
    /// Members, online and in a game, of the groups that invite the account.
    pub clan_counts: HashMap<SteamId, (u32, u32, u32)>,
    pub personas: HashMap<SteamId, Persona>,
    /// Your categories of friends, by name.
    pub friend_categories: Vec<model::FriendCategory>,
    /// The emoticons, stickers and chat effects you own, once Steam has sent them.
    pub emoticons: Option<model::chat::Emoticons>,
    /// How the pictures for chats fare, by the number of the upload.
    pub chat_uploads: HashMap<u64, crate::ChatUpload>,
    /// Who gave a reaction in a group, the first few, once it was asked for.
    pub reactors: HashMap<crate::GroupReaction, Vec<SteamId>>,
    /// What Steam said to reports of messages, by their number.
    pub chat_reports: HashMap<u64, Result<(), i32>>,
    /// Where others can offer this account a trade, once it was asked for.
    pub trade_offer_url: Option<String>,
    /// Conversations by friend, oldest message first.
    pub chats: crate::read_cache::ReadCache<SteamId, Vec<ChatMessage>, 128>,
    /// Unread message counts by friend.
    pub unread: HashMap<SteamId, usize>,
    /// When each friend last sent a typing notice (unix seconds).
    pub typing: HashMap<SteamId, u64>,
    /// Joined Steam group chats keyed by `chat_group_id`.
    pub chat_groups: BTreeMap<GroupChatId, ChatGroup>,
    /// Group chat channel histories by `(chat_group_id, chat_id)`.
    pub group_messages: crate::read_cache::ReadCache<(GroupChatId, ChatRoomId), Vec<GroupMessage>, 128>,
    /// Whether older history pages exist for `(chat_group_id, chat_id)`.
    pub group_more_history: HashMap<(GroupChatId, ChatRoomId), bool>,
    /// Resolved group invite previews keyed by `GroupInviteRef::key()`.
    pub group_invite_previews: HashMap<String, Result<GroupInviteInfo, String>>,
    /// Active invite links per group.
    pub group_invite_links: HashMap<GroupChatId, Result<Vec<GroupInviteLink>, String>>,
    /// Ban lists per group.
    pub group_bans: HashMap<GroupChatId, Result<Vec<GroupBanInfo>, String>>,
    /// Who was invited and has not answered, per group.
    pub group_invited: HashMap<GroupChatId, Result<Vec<model::GroupInvited>, String>>,
    /// Member search results for large/virtualized groups.
    pub group_member_search: HashMap<GroupChatId, Vec<Persona>>,
    pub launching: Option<AppId>,
    pub playing: Option<AppId>,
    /// Everything that Aurora has started and that runs: SteamVR goes on behind its games.
    pub running: std::collections::HashSet<AppId>,
    /// The running game's lobby, if it's in one ("Invite to lobby").
    pub game_lobby: Option<u64>,
    /// The running game's join string, rich presence `connect` ("Invite to game").
    pub game_connect: Option<String>,
    /// How each game was last started (Aurora / official Steam / no Steam).
    pub launch_modes: HashMap<AppId, crate::LaunchMode>,
    pub last_error: Option<String>,
    pub guard_error: Option<String>,
    /// Community pages loaded so far (Workshop items, guides, discussions).
    pub hub: crate::hub::Cache,
    /// The Workshop items that the account subscribes to, for the games whose list was asked for.
    pub subscriptions: HashMap<AppId, Vec<crate::workshop::Subscribed>>,
    /// Why Steam didn't send the list of a game the last time. The one that came before stays.
    pub subscription_errors: HashMap<AppId, String>,
    /// How often subscriptions have changed. A list that was asked for before is out of date.
    pub subscription_changes: u32,
    /// The Workshop, the Market and Steam's forums, as far as they were opened.
    pub web_pages: crate::web_pages::Cache,
    /// Online, offline mode, or reconnecting.
    pub link: crate::Link,
    /// Play time recorded while not connected: game -> (seconds in all,
    /// seconds not on Steam yet).
    pub offline_playtime: HashMap<AppId, (u64, u64)>,
    /// Games whose Steam Cloud upload waits for a connection.
    pub cloud_pending: std::collections::HashSet<AppId>,
    /// Games currently being moved between library folders.
    pub moving: HashMap<AppId, TransferProgress>,
    /// Games currently being backed up.
    pub backing_up: HashMap<AppId, TransferProgress>,
    /// Backup currently being restored into a library folder.
    pub restoring: Option<RestoreProgress>,
}

/// Progress of an in-flight move or backup operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransferProgress {
    pub done_bytes: u64,
    pub total_bytes: u64,
    /// The library folder that gets the game, in a move.
    pub to: Option<std::path::PathBuf>,
}

impl TransferProgress {
    pub fn fraction(&self) -> f32 {
        (self.done_bytes as f32 / self.total_bytes.max(1) as f32).clamp(0.0, 1.0)
    }
}

/// Progress of an in-flight backup restore operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestoreProgress {
    pub app_id: AppId,
    pub name: String,
    pub done_bytes: u64,
    pub total_bytes: u64,
}

impl RestoreProgress {
    pub fn fraction(&self) -> f32 {
        (self.done_bytes as f32 / self.total_bytes.max(1) as f32).clamp(0.0, 1.0)
    }
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

impl State {
    /// An update of this game has made room before its end, so its files are of
    /// two builds.
    pub fn half_updated(&self, id: AppId) -> bool {
        self.download_requests.iter().any(|r| r.app_id == id && r.fetched.0 > 0)
    }

    /// The `cc` of the store with this account's prices; `None` until known.
    pub fn store_country(&self) -> Option<String> {
        model::store_country(&self.wallet_country, self.wallet.map(|(_, currency)| currency), &self.country)
    }

    /// The currency code of prices: the wallet's, and dollars without one.
    pub fn wallet_currency(&self) -> i32 {
        self.wallet.map(|w| w.1).filter(|c| *c > 0).unwrap_or(1)
    }

    pub fn apply(&mut self, e: &Event) {
        match e {
            Event::Connecting => {
                self.phase = Phase::Connecting;
                self.last_error = None;
            }
            Event::QrChallenge { url } => self.phase = Phase::Qr(url.clone()),
            Event::GuardRequired { guards } => {
                self.phase = Phase::Guard(guards.clone());
                self.guard_error = None;
            }
            Event::GuardCodeRejected(msg) => self.guard_error = Some(msg.clone()),
            Event::LoginFailed(msg) => {
                *self = State { last_error: Some(msg.clone()), ..Default::default() };
            }
            Event::LoggedIn { steam_id, account } => {
                if self.steam_id != *steam_id {
                    self.call_lines.clear();
                    self.family = None;
                    self.family_action = None;
                    self.family_running.clear();
                    self.private_apps = None;
                    self.packages.clear();
                    self.notify_prefs = None;
                    self.email_opt_out = None;
                    self.devices = None;
                    self.remote_pcs.clear();
                    self.friend_categories.clear();
                    self.emoticons = None;
                    self.trade_offer_url = None;
                    self.friends_loaded = false;
                    self.clans.clear();
                    self.friend_apps.clear();
                    self.friend_reviews.clear();
                    self.review_votes.clear();
                    self.wallet_country.clear();
                    self.limited = false;
                }
                self.phase = Phase::LoggedIn;
                self.steam_id = *steam_id;
                self.account = account.clone();
            }
            Event::AccountInfo { persona_name, country } => {
                self.persona_name = persona_name.clone();
                self.country = country.clone();
            }
            Event::Level(l) => self.level = Some(*l),
            Event::Wallet { balance, currency, pending } => {
                let before = self.wallet_currency();
                self.wallet = Some((*balance, *currency));
                if self.wallet_currency() != before {
                    self.market_prices.clear();
                }
                self.wallet_pending = *pending;
            }
            Event::WalletCountry(c) => self.wallet_country = c.clone(),
            Event::Profile(p) => {
                self.profiles.insert(p.steam_id, p.clone());
            }
            Event::Inventory(inv) => {
                self.inventories.insert((inv.steam_id, inv.app_id, inv.context_id), inv.clone());
            }
            // Asked for with another wallet: by the account before, or before this one was known.
            Event::MarketPrice { result: Ok(price), .. } if price.currency != self.wallet_currency() => {}
            Event::MarketPrice { app_id, hash_name, result } => {
                // Keep what only a full load has, whichever came first.
                let mut result = result.clone();
                if let (Ok(new), Some(Ok(old))) = (&mut result, self.market_prices.get(&(*app_id, hash_name.clone()))) {
                    new.lowest_sell = new.lowest_sell.or(old.lowest_sell);
                    new.highest_buy = new.highest_buy.or(old.highest_buy);
                    new.sell_count = new.sell_count.or(old.sell_count);
                    new.buy_count = new.buy_count.or(old.buy_count);
                    new.median = new.median.take().or_else(|| old.median.clone());
                    new.volume = new.volume.or(old.volume);
                    new.fee_rules = new.fee_rules.or(old.fee_rules);
                    for (new, old) in [(&mut new.sell_ladder, &old.sell_ladder), (&mut new.buy_ladder, &old.buy_ladder)] {
                        if new.is_empty() {
                            new.clone_from(old);
                        }
                    }
                    if new.history.is_empty() {
                        new.history.clone_from(&old.history);
                    }
                }
                if let Ok(Some(r)) = result.as_ref().map(|p| p.fee_rules) {
                    self.fee_rules = r;
                }
                self.market_prices.insert((*app_id, hash_name.clone()), result);
            }
            Event::MarketPricesDone { .. } => {}
            Event::MyListings(r) => {
                // A failed reload leaves the list from before.
                self.my_listings_error = r.as_ref().err().cloned();
                if r.is_ok() || !matches!(self.my_listings, Some(Ok(_))) {
                    self.my_listings = Some(r.clone());
                }
            }
            // What is there stays when it could not be asked for once more.
            Event::ProfileEdit(Err(_)) if matches!(self.profile_edit, Some(Ok(_))) => {}
            Event::ProfileEdit(r) => self.profile_edit = Some(r.clone()),
            Event::Locations { country, state, result: Ok(l) } => {
                self.locations.insert((country.clone(), state.clone()), l.clone());
            }
            Event::Locations { .. } | Event::ProfileSaved { .. } | Event::Broadcast { .. } | Event::CdKey { .. } | Event::AgreementText { .. } => {}
            Event::Comments { steam_id, result } => {
                self.comments.insert(*steam_id, result.clone());
            }
            Event::Showcases { steam_id, result } => {
                self.showcases.insert(*steam_id, result.clone());
            }
            Event::ProfilePage { steam_id, result } => {
                self.profile_pages.insert(*steam_id, result.clone());
            }
            Event::Aliases { steam_id, result } => {
                self.aliases.insert(*steam_id, result.clone());
            }
            Event::ProfileUrlResolved { vanity, result } => {
                self.vanity_ids.insert(vanity.clone(), result.clone());
            }
            Event::AliasesCleared(Ok(())) => {
                let me = self.steam_id;
                self.aliases.insert(me, Ok(Vec::new()));
            }
            Event::AliasesCleared(Err(_)) => {}
            // What a profile shows is the first page as Steam sorts it. The other
            // pages are for the one who turned to them.
            Event::Badges { steam_id, order, page, result } => {
                if (*order, *page) == (Default::default(), 1) {
                    self.badges.insert(*steam_id, result.clone());
                }
            }
            Event::Reviews { steam_id, page, result } => {
                self.reviews.insert((*steam_id, *page), result.clone());
            }
            Event::AppReviews { app_id, filter, more, result } => match (result, self.app_reviews.get_mut(&(*app_id, *filter))) {
                (Ok(page), Some(Ok(have))) if *more => {
                    have.items.extend(page.items.iter().cloned());
                    have.cursor = page.cursor.clone();
                }
                _ => {
                    self.app_reviews.insert((*app_id, *filter), result.clone());
                }
            },
            Event::MyReview { app_id, result } => {
                self.my_reviews.insert(*app_id, result.clone());
            }
            Event::ReviewSaved { app_id, result: Ok(()), .. } => {
                self.app_reviews.retain(|(id, _), _| id != app_id);
            }
            Event::ReviewSaved { .. } => {}
            Event::DiscoveryQueue(_) => {}
            Event::PointsBalance(Ok(pts)) => {
                self.points_balance = Some(*pts);
            }
            // An older number would be wrong after a purchase.
            Event::PointsBalance(Err(_)) => self.points_balance = None,
            Event::OwnedItems { apps, result: Ok(items) } => {
                for app in apps {
                    self.owned_items.insert(*app, items.iter().filter(|i| i.0 == *app).map(|i| (i.1, i.2)).collect());
                }
            }
            Event::RewardApps(Ok(apps)) => self.reward_apps = Some(apps.iter().copied().collect()),
            Event::OwnedItems { .. } | Event::RewardApps(_) | Event::RewardBought { .. } | Event::Gift { .. } | Event::RewardEquipped { .. } | Event::BadgeCrafted { .. } => {}
            // Steam sends the new licenses too; until they are read the game would still be listed.
            Event::GameGivenUp { app_id, result: Ok(()) } => {
                if let Some(apps) = &mut self.apps {
                    apps.remove(app_id);
                }
            }
            Event::GameGivenUp { .. } => {}
            Event::AppIgnored { app_id, ignored, result } => {
                if result.is_ok() && *ignored {
                    self.ignored_apps.insert(*app_id);
                } else if result.is_ok() {
                    self.ignored_apps.remove(app_id);
                }
            }
            Event::FollowedApps(ids) => {
                self.followed_apps = ids.iter().copied().collect();
            }
            Event::AppFollowed { app_id, result: Ok(followed) } => {
                if *followed {
                    self.followed_apps.insert(*app_id);
                } else {
                    self.followed_apps.remove(app_id);
                }
            }
            Event::AppFollowed { .. } | Event::WishlistChanging { .. } => {}
            Event::PrivateApps(ids) => self.private_apps = ids.as_ref().map(|ids| ids.iter().copied().collect()),
            Event::PrivateAppsChanging { app_ids, private } => {
                if let Some(apps) = &mut self.private_apps {
                    for id in app_ids {
                        if *private { apps.insert(*id) } else { apps.remove(id) };
                    }
                }
            }
            Event::StoreRecommendations(r) => self.store_recs = Some(r.clone()),
            Event::TradeOfferSent { .. } => {}
            Event::Groups { steam_id, result } => {
                self.groups.insert(*steam_id, result.clone());
            }
            Event::CardSet { steam_id, app_id, foil, result } => {
                self.card_sets.insert((*steam_id, *app_id, *foil), result.clone());
            }
            Event::CommentPosted { .. } => {}
            Event::ServerInfo { addr, result } => {
                self.servers.insert(addr.clone(), result.clone());
            }
            Event::Blocked { steam_id, result: Ok(true) } => {
                self.friends.remove(steam_id);
            }
            Event::Blocked { .. } => {}
            Event::WorkshopTags { .. } => {}
            Event::RelaunchForSteamDrm { .. } => {}
            Event::AppNames(list) => self.app_names.extend(list.iter().cloned()),
            Event::LimitedAccount(limited) => self.limited = *limited,
            Event::Email { address, validated } => self.email = Some((address.clone(), *validated)),
            Event::Regions(_) => {}
            Event::SteamCollections(_) | Event::SteamCollectionsSaved { .. } | Event::PlayNext(_) => {}
            Event::ShaderCompile { app_id, done, total } => {
                self.shader_compiling.insert(*app_id, (*done, *total));
            }
            Event::ShaderCompileDone { app_id } => {
                self.shader_compiling.remove(app_id);
            }
            Event::InstallScript { app_id, step } => match step {
                Some(s) => {
                    self.install_script.insert(*app_id, s.clone());
                }
                None => {
                    self.install_script.remove(app_id);
                }
            },
            Event::CloudSyncing { app_id, sends } => {
                self.cloud_syncing.insert(*app_id);
                if *sends {
                    self.cloud_sending.insert(*app_id);
                }
            }
            Event::CloudReport { report, held_launch } => {
                self.cloud_syncing.remove(&report.app_id);
                self.cloud_sending.remove(&report.app_id);
                if held_launch.is_some() && self.launching == Some(report.app_id) {
                    self.launching = None;
                }
                let mut report = report.clone();
                // Only a start hears of other computers. What it heard holds until the cloud changes.
                if let Some(old) = self.cloud.get(&report.app_id).filter(|old| !report.asked && old.change == report.change) {
                    report.elsewhere = old.elsewhere.clone();
                }
                self.cloud.insert(report.app_id, report);
            }
            Event::Notifications(n) => {
                let mut notifications = n.clone();
                notifications.items.sort_by_key(|n| std::cmp::Reverse(n.time));
                self.sent_notifications = Some(notifications);
                self.fill_feed();
            }
            Event::NotificationsArrived(_) => {}
            Event::NotifyPrefs(prefs) => {
                self.notify_prefs = prefs.clone();
                self.fill_feed();
            }
            Event::EmailOptOut(r) => self.email_opt_out = Some(r.clone()),
            Event::SupportTickets(r) => self.support_tickets = Some(r.clone()),
            Event::AccountSecurity(r) => self.account_security = Some(r.clone()),
            Event::Devices(r) => self.devices = Some(r.clone()),
            Event::DeviceSignedOut { id, result } => {
                if let (Ok(()), Some(Ok(devices))) = (result, &mut self.devices) {
                    devices.retain(|d| d.id != *id);
                }
            }
            Event::RemotePcs(pcs) => {
                self.remote_pcs = pcs.clone();
                self.forget_remote_games();
            }
            Event::RemotePcAsked { .. } => {}
            Event::Purchases { more, result } => match (more, &mut self.purchases, result) {
                (true, Some(Ok(page)), Ok(next)) => {
                    page.rows.extend(next.rows.iter().cloned());
                    page.more = next.more.clone();
                }
                _ => self.purchases = Some(result.clone()),
            },
            Event::LicenseList(r) => self.licenses = Some(r.clone()),
            Event::Family { steam_id, result } => {
                if self.phase == Phase::LoggedIn && self.steam_id == *steam_id {
                    self.family = Some(result.clone());
                }
            }
            Event::FamilyRunning(running) => self.family_running = running.clone(),
            Event::PreferredCopyChanged { steam_id, family_id, app_id, lender, result, .. } => {
                if self.phase == Phase::LoggedIn
                    && self.steam_id == *steam_id
                    && result.is_ok()
                    && let Some(Ok(status)) = self.family.as_mut()
                    && let Some(family) = status.family.as_mut()
                    && family.id == *family_id
                {
                    family.set_preferred_copy(*app_id, *lender);
                }
            }
            Event::FamilyAction(r) => {
                let seq = self.family_action.as_ref().map_or(1, |(s, _)| s.saturating_add(1));
                self.family_action = Some((seq, r.clone()));
            }
            Event::SupportTicket { id, result } => {
                self.support_messages.insert(id.clone(), result.clone());
            }
            Event::FeeRules(r) => self.fee_rules = *r,
            Event::ListingCancelled { listing_id, result: Ok(()) } => {
                if let Some(Ok(l)) = &mut self.my_listings {
                    l.listings.retain(|x| x.listing_id != *listing_id);
                }
            }
            Event::BuyOrderCancelled { order_id, result: Ok(()) } => {
                if let Some(Ok(l)) = &mut self.my_listings {
                    l.buy_orders.retain(|x| x.order_id != *order_id);
                }
            }
            Event::ItemListed { asset_id, result: Ok(_) } => {
                // The item leaves the inventory once listed.
                for inv in self.inventories.values_mut() {
                    inv.items.retain(|i| i.asset_id != *asset_id);
                }
            }
            Event::ItemListed { .. } | Event::ListingCancelled { .. } | Event::BuyOrderCancelled { .. } => {}
            Event::InventoryApps { steam_id, result } => {
                self.inventory_apps.insert(*steam_id, result.clone());
            }
            Event::PlayerGames { steam_id, result } => {
                if !failed_after(self.player_games.get(steam_id), result) {
                    self.player_games.insert(*steam_id, result.clone());
                    if *steam_id == self.steam_id && let Ok(all) = result {
                        self.all_my_games = all.clone();
                        self.show_my_games();
                    }
                }
            }
            Event::FriendApps { steam_id, result } => {
                if !failed_after(self.friend_apps.get(steam_id), result) {
                    self.friend_apps.insert(*steam_id, result.clone().map(|apps| apps.into_iter().collect()));
                }
            }
            // Asked for by an account that has signed out since.
            Event::Achievements { steam_id, .. } | Event::AchievementProgress { steam_id, .. } | Event::GamePage { steam_id, .. } | Event::FriendReviews { steam_id, .. } if *steam_id != self.steam_id => {}
            Event::FriendReviews { app_id, result, .. } => {
                self.friend_reviews.insert(*app_id, result.clone());
            }
            Event::ReviewVoted { review, vote, result: Ok(()) } => {
                // One vote at a time, as on Steam's pages.
                self.review_votes.insert(*review, *vote);
            }
            Event::ReviewVoted { .. } => {}
            Event::Achievements { app_id, result, .. } => {
                if let Ok(list) = result {
                    let unlocked = list.iter().filter(|a| a.unlocked).count() as u32;
                    self.achievements.insert(*app_id, (unlocked, list.len() as u32));
                }
                // A failed update leaves the list from before.
                if result.is_ok() || !matches!(self.achievement_list.get(app_id), Some(Ok(_))) {
                    self.achievement_list.insert(*app_id, result.clone());
                }
            }
            Event::GamePage { app_id, part, .. } => self.game_pages.entry(*app_id).or_default().apply(part.clone()),
            Event::AchievementUnlocks { .. } | Event::GameAchievementsUnlocked { .. } => {}
            Event::AchievementProgress { result, .. } => {
                self.achievement_progress_failed = result.is_err();
                for (app, unlocked, total) in result.iter().flatten() {
                    self.achievements.insert(*app, (*unlocked, *total));
                }
            }
            Event::Licenses(packages) => self.packages = packages.iter().copied().collect(),
            Event::Apps(apps) => {
                let known: std::collections::HashSet<AppId> = apps.iter().map(|a| a.app_id).collect();
                self.downloads.retain(|id, _| known.contains(id) || !self.parental.blocks_app(*id));
                for a in apps.iter() {
                    for path in &a.art {
                        model::art::remember(a.app_id, path);
                    }
                }
                self.apps = Some(apps.iter().map(|a| (a.app_id, a.clone())).collect());
                self.show_my_games();
                self.show_queue();
            }
            Event::Friends(list) => {
                self.friends = list.iter().copied().collect();
                self.friends_loaded = true;
            }
            Event::Clans(list) => {
                let before = std::mem::replace(&mut self.clans, list.iter().copied().collect());
                let changed: std::collections::HashSet<SteamId> = before.keys().chain(self.clans.keys()).filter(|id| before.get(id) != self.clans.get(id)).copied().collect();
                if !changed.is_empty() {
                    self.clans_changed = Some(std::time::Instant::now());
                    self.hub.place_changed(&changed);
                }
            }
            Event::ClanCounts { clan, members, online, in_game } => _ = self.clan_counts.insert(*clan, (*members, *online, *in_game)),
            Event::FriendCategories(list) => {
                self.friend_categories = list.clone();
                self.friend_categories.sort_by(|a, b| model::cmp_ignore_case(&a.name, &b.name));
            }
            Event::FriendCategoryChanged { id, name, add, remove } => {
                let list = &mut self.friend_categories;
                let at = list.iter().position(|c| c.id == *id).unwrap_or_else(|| {
                    list.push(model::FriendCategory { id: *id, ..Default::default() });
                    list.len() - 1
                });
                let category = &mut list[at];
                if let Some(name) = name {
                    category.name = name.clone();
                }
                category.members.retain(|m| !remove.contains(m) && !add.contains(m));
                category.members.extend(add);
                list.sort_by(|a, b| model::cmp_ignore_case(&a.name, &b.name));
            }
            Event::FriendCategoryDeleted(id) => self.friend_categories.retain(|c| c.id != *id),
            Event::Personas(list) => {
                for p in list {
                    let mut p = p.clone();
                    if p.steam_id == self.steam_id {
                        if p.state == model::PersonaState::Invisible {
                            // Invisible: friends don't see our game, so we
                            // don't show it on our own status either.
                            hide_game(&mut p);
                        } else if !p.in_game() {
                            // Steam's echoes of our own persona often leave
                            // the game out; keep the game we know is running
                            // so our status stays "In game" (green) instead
                            // of falling back to Online.
                            p.game_app_id = self.playing;
                        }
                    }
                    self.personas.insert(p.steam_id, p);
                }
            }
            Event::Message(m) => {
                let chat = self.chats.get_or_default(m.friend);
                // Steam echoes our own messages. The time and the ordinal are the name of a message.
                if !chat.iter().rev().any(|c| (c.time, c.ordinal) == (m.time, m.ordinal)) {
                    chat.push(m.clone());
                }
                if m.from != self.steam_id {
                    *self.unread.entry(m.friend).or_default() += 1;
                    self.typing.remove(&m.friend);
                } else if let Some(e) = &mut self.emoticons {
                    e.used_in(&m.raw, m.time);
                }
            }
            Event::MessageReaction { friend, timestamp, ordinal, reaction_type, reaction, reactor, is_add } => {
                let mine = *reactor == self.steam_id;
                if let Some(m) = self.chats.get_mut(friend).and_then(|chat| chat.iter_mut().find(|m| (m.time, m.ordinal) == (*timestamp as u64, *ordinal))) {
                    model::MessageReaction::count(&mut m.reactions, *reaction_type, reaction, mine, *is_add);
                }
                self.reaction_used(*reaction_type, reaction, mine && *is_add);
            }
            Event::Emoticons(e) => self.emoticons = Some(e.clone()),
            Event::Typing { from } => {
                self.typing.insert(*from, now());
            }
            Event::History { friend, messages } => {
                let chat = self.chats.get_or_default(*friend);
                let newest_loaded = messages.last().map(|m| (m.time, m.ordinal));
                let mut merged = messages.clone();
                merged.extend(chat.iter().filter(|m| Some((m.time, m.ordinal)) > newest_loaded).cloned());
                *chat = merged;
            }
            Event::ChatGroups(list) => {
                let mut next = BTreeMap::new();
                for g in list {
                    let mut merged = g.clone();
                    if let Some(prev) = self.chat_groups.get(&g.id) {
                        merge_group(&mut merged, prev, true);
                    }
                    next.insert(merged.id, merged);
                }
                self.chat_groups = next;
            }
            Event::ChatGroupUpdated(g) => {
                let entry = self.chat_groups.entry(g.id).or_default();
                let prev = entry.clone();
                let mut merged = g.clone();
                merge_group(&mut merged, &prev, false);
                *entry = merged;
            }
            Event::GroupHeaderUpdated(g) => {
                let entry = self.chat_groups.entry(g.id).or_insert_with(|| ChatGroup { id: g.id, ..Default::default() });
                entry.name = g.name.clone();
                entry.tagline = g.tagline.clone();
                entry.avatar_url = g.avatar_url.clone();
                // Nobody owns it once the owner has left.
                entry.owner_id = g.owner_id;
                entry.clan_id = g.clan_id;
                entry.app_id = g.app_id;
                if g.default_role_id != 0 {
                    entry.default_role_id = g.default_role_id;
                }
                if !g.roles.is_empty() {
                    entry.roles = g.roles.clone();
                }
                if !g.role_actions.is_empty() {
                    entry.role_actions = g.role_actions.clone();
                }
            }
            Event::GroupMembersUpdated { group_id, members, total, virtualized } => {
                let entry = self.chat_groups.entry(*group_id).or_insert_with(|| ChatGroup { id: *group_id, ..Default::default() });
                if *virtualized {
                    // Virtualized view updates can arrive as incremental deltas; merge by account_id
                    // instead of replacing the whole list with a 1-member delta.
                    for m in members {
                        if let Some(existing) = entry.members.iter_mut().find(|e| e.account_id == m.account_id) {
                            existing.state = m.state;
                        } else {
                            entry.members.push(m.clone());
                        }
                    }
                    if entry.members.len() > 200 {
                        entry.members.truncate(200);
                    }
                } else {
                    entry.members = members.clone();
                }
                entry.virtualized_members = *virtualized;
                if let Some(n) = total {
                    entry.active_member_count = *n;
                }
            }
            Event::ChatGroupRemoved { group_id: id, .. } => {
                self.chat_groups.remove(id);
                self.group_invite_links.remove(id);
                self.group_bans.remove(id);
                self.group_invited.remove(id);
                self.group_member_search.remove(id);
                self.group_messages.retain(|(gid, _), _| gid != id);
                self.group_more_history.retain(|(gid, _), _| gid != id);
            }
            Event::GroupJoined(_) => {}
            Event::GroupHistory { group_id, chat_id, prepend, more, messages } => {
                self.group_more_history.insert((*group_id, *chat_id), *more);
                let chat = self.group_messages.get_or_default((*group_id, *chat_id));
                let mut merged = if *prepend {
                    let mut all = messages.clone();
                    for existing in chat.iter() {
                        if !all.iter().any(|m| same_group_msg(m, existing)) {
                            all.push(existing.clone());
                        }
                    }
                    all
                } else {
                    let newest_loaded = messages.last().map(|m| (m.time, m.ordinal)).unwrap_or((0, 0));
                    let mut all = messages.clone();
                    for existing in chat.iter() {
                        if (existing.time, existing.ordinal) > newest_loaded && !all.iter().any(|m| same_group_msg(m, existing)) {
                            all.push(existing.clone());
                        }
                    }
                    all
                };
                merged.sort_by_key(|m| (m.time, m.ordinal));
                *chat = merged;
            }
            Event::GroupMessage(m) => {
                let chat = self.group_messages.get_or_default((m.group_id, m.chat_id));
                let is_new = !chat.iter().rev().take(10).any(|c| same_group_msg(c, m));
                if is_new {
                    chat.push(m.clone());
                    chat.sort_by_key(|x| (x.time, x.ordinal));
                }
                if m.from == self.steam_id && let Some(e) = &mut self.emoticons {
                    e.used_in(&m.raw, m.time);
                }
                let blocked = self.is_blocked(m.from);
                if let Some(g) = self.chat_groups.get_mut(&m.group_id) {
                    let group_muted = g.unread_muted;
                    if let Some(ch) = g.channel_mut(m.chat_id) {
                        // As in Steam, what blocked people write is read, unless something else waits already.
                        let read = m.from == self.steam_id || blocked && ch.unread_badge() == 0;
                        ch.time_last_message = ch.time_last_message.max(m.time as u32);
                        ch.accountid_last_message = steam_id_to_account(m.from);
                        if !m.text.is_empty() {
                            ch.last_message = m.text.clone();
                        }
                        if read {
                            ch.time_last_ack = ch.time_last_ack.max(m.time as u32);
                            ch.unread = 0;
                        } else if is_new && m.server_msg.is_none() && !group_muted && !ch.unread_muted {
                            ch.unread += 1;
                        }
                    }
                }
            }
            Event::GroupMessageDeleted { group_id, chat_id, messages } => {
                if let Some(list) = self.group_messages.get_mut(&(*group_id, *chat_id)) {
                    for msg in list {
                        if messages.iter().any(|&(t, o)| msg.time as u32 == t && msg.ordinal == o) {
                            msg.deleted = true;
                        }
                    }
                }
            }
            Event::GroupMessageReaction { group_id, chat_id, timestamp, ordinal, reaction_type, reaction, reactor, is_add } => {
                if let Some(list) = self.group_messages.get_mut(&(*group_id, *chat_id)) {
                    if let Some(msg) = list.iter_mut().find(|m| m.time as u32 == *timestamp && m.ordinal == *ordinal) {
                        model::MessageReaction::count(&mut msg.reactions, *reaction_type, reaction, *reactor == self.steam_id, *is_add);
                    }
                }
                self.reaction_used(*reaction_type, reaction, *is_add && *reactor == self.steam_id);
                self.reactors.remove(&crate::GroupReaction { chat_id: *chat_id, message: (*timestamp, *ordinal), reaction: reaction.clone() });
            }
            Event::Reactors { reaction, people } => _ = self.reactors.insert(reaction.clone(), people.clone()),
            Event::GroupAck { group_id, chat_id, timestamp } => {
                if let Some(ch) = self.chat_groups.get_mut(group_id).and_then(|g| g.channel_mut(*chat_id)) {
                    ch.time_last_ack = ch.time_last_ack.max(*timestamp);
                    ch.unread = 0;
                }
            }
            Event::GroupMemberChanged { group_id, member, change } => {
                if let Some(g) = self.chat_groups.get_mut(group_id) {
                    // 2 = Parted, 3 = Kicked, 10 = Banned
                    if matches!(change, 2 | 3 | 10) {
                        if member.steam_id == self.steam_id {
                            self.chat_groups.remove(group_id);
                        } else {
                            let before = g.members.len();
                            g.members.retain(|m| m.steam_id != member.steam_id);
                            if g.members.len() < before {
                                g.active_member_count = g.active_member_count.saturating_sub(1);
                            }
                        }
                    } else {
                        if let Some(existing) = g.members.iter_mut().find(|m| m.steam_id == member.steam_id) {
                            *existing = member.clone();
                        } else if *change == 1 {
                            // Of somebody who was only invited Steam tells too.
                            g.members.push(member.clone());
                            g.active_member_count = g.active_member_count.max(g.members.len() as u32);
                        }
                        if member.steam_id == self.steam_id {
                            g.my_rank = member.rank;
                            g.my_role_ids = member.role_ids.clone();
                        }
                    }
                }
            }
            Event::GroupRoomsChanged { group_id, default_chat_id, rooms } => {
                if let Some(g) = self.chat_groups.get_mut(group_id) {
                    let old = std::mem::take(&mut g.rooms);
                    g.rooms = rooms
                        .iter()
                        .map(|r| {
                            let mut ch = r.clone();
                            if let Some(prev) = old.iter().find(|p| p.id == ch.id) {
                                ch.time_last_ack = prev.time_last_ack;
                                ch.time_first_unread = prev.time_first_unread;
                                ch.time_last_mention = prev.time_last_mention;
                                ch.unread_muted = prev.unread_muted;
                                ch.desktop_notification_level = prev.desktop_notification_level;
                                ch.unread = prev.unread;
                            }
                            ch
                        })
                        .collect();
                    g.sort_rooms();
                    if *default_chat_id != 0 {
                        g.default_chat_id = *default_chat_id;
                    }
                    g.active_voice_member_count = g.rooms.iter().map(|r| r.members_in_voice.len() as u32).sum();
                }
            }
            Event::GroupInviteResolved { key, result } => {
                self.group_invite_previews.insert(key.clone(), result.clone());
            }
            Event::GroupInviteLinks { group_id, result } => {
                self.group_invite_links.insert(*group_id, result.clone());
            }
            Event::GroupBanList { group_id, result } => {
                self.group_bans.insert(*group_id, result.clone());
            }
            Event::GroupInvited { group_id, result } => {
                self.group_invited.insert(*group_id, result.clone());
            }
            Event::GroupChanged { group_id, change, result: Ok(()) } => {
                if let Some(g) = self.chat_groups.get_mut(group_id) {
                    g.apply(change);
                }
                if let (model::GroupChange::RevokeInvite { steam_id }, Some(Ok(list))) = (change, self.group_invited.get_mut(group_id)) {
                    list.retain(|i| i.steam_id != *steam_id);
                }
            }
            // The window that asked shows why.
            Event::GroupChanged { .. } | Event::GroupPictureSet { .. } | Event::GroupLinkMade { .. } => {}
            Event::GroupMemberSearch { group_id, results } => {
                self.group_member_search.insert(*group_id, results.clone());
            }
            // A developer attaching a game by hand: nothing to show.
            Event::GameAttached { .. } | Event::GameOverlay { .. } => {}
            Event::GameLaunching { app_id } => {
                self.launching = Some(*app_id);
            }
            Event::GameStarted { app_id } => {
                if self.launching == Some(*app_id) {
                    self.launching = None;
                }
                self.playing = Some(*app_id);
                self.running.insert(*app_id);
                self.game_lobby = None;
                self.game_connect = None;
                // Show it on our own status right away, like Steam (unless
                // we're invisible).
                let me = self.steam_id;
                let p = self.personas.entry(me).or_insert_with(|| Persona { steam_id: me, ..Default::default() });
                if p.state != model::PersonaState::Invisible {
                    p.game_app_id = Some(*app_id);
                }
            }
            Event::GameStopped { app_id } => {
                self.running.remove(app_id);
                if self.launching == Some(*app_id) {
                    self.launching = None;
                }
                if self.playing == Some(*app_id) {
                    self.playing = None;
                    self.game_lobby = None;
                    self.game_connect = None;
                    if let Some(p) = self.personas.get_mut(&self.steam_id) {
                        p.game_app_id = None;
                        p.game_name = None;
                    }
                }
            }
            Event::SteamTools(list) => {
                self.tools = list.clone();
                self.show_queue();
            }
            Event::ToolRemoved { .. } => {}
            Event::AntiCheatWarning { app_id, .. } | Event::AgreementsWait { app_id, .. } | Event::LaunchChoice { app_id, .. } | Event::CdKeyFirst { app_id, .. } | Event::ToolsMissing { app_id, .. } | Event::SharedCopyInUse { app_id, .. } | Event::SavesElsewhere { app_id, .. } | Event::LaunchCancelled { app_id } => {
                if self.launching == Some(*app_id) {
                    self.launching = None;
                }
            }
            Event::GameLobby { app_id, lobby } if self.playing == Some(*app_id) => self.game_lobby = *lobby,
            Event::GameConnect { app_id, connect } if self.playing == Some(*app_id) => self.game_connect = connect.clone(),
            Event::GameLobby { .. } | Event::GameConnect { .. } => {}
            Event::LoggedOut { reason } => {
                *self = State { last_error: Some(reason.clone()), ..Default::default() };
            }
            Event::ChatUpload { id, state } => _ = self.chat_uploads.insert(*id, state.clone()),
            // The page that asked keeps the answer.
            Event::ProfileFound { .. } | Event::PeopleFound { .. } | Event::FriendInvite(_) | Event::FriendRequestRefused | Event::FriendInviteRedeemed { .. } => {}
            Event::MessageReported { id, result } => _ = self.chat_reports.insert(*id, *result),
            Event::TradeOfferUrl(result) => self.trade_offer_url = result.as_ref().ok().cloned(),
            Event::HandOverFailed { .. } => {}
            // The pages that have asked for more ask again.
            Event::WebPageLeft { .. } => {}
            // The page of the screenshots keeps them.
            Event::Screenshots(_) | Event::Recordings(_) => {}
            Event::Error(msg) => {
                if self.playing.is_none() {
                    self.launching = None;
                }
                self.last_error = Some(msg.clone());
            }
            Event::StoreError(_) => {
                if self.playing.is_none() {
                    self.launching = None;
                }
            }
            Event::WorkshopSubscribed { file_id, result: Ok(()) } => {
                self.hub.subscribe(&[*file_id], true);
                self.subscription_changes += 1;
            }
            Event::WorkshopChanged { on, off } => {
                self.hub.subscribe(on, true);
                self.hub.subscribe(off, false);
                for list in self.subscriptions.values_mut() {
                    list.retain(|s| !off.contains(&s.entry.id));
                }
            }
            Event::WorkshopChangeDone { .. } => self.subscription_changes += 1,
            Event::Subscriptions { app_id, result: Ok(list) } => {
                self.subscription_errors.remove(app_id);
                self.subscriptions.insert(*app_id, list.clone());
            }
            Event::Subscriptions { app_id, result: Err(e) } => _ = self.subscription_errors.insert(*app_id, e.clone()),
            Event::KeyActivated(_) => {}
            Event::WorkshopResults { .. } | Event::WorkshopSubscribed { .. } | Event::WorkshopSync { .. } | Event::FreeLicense { .. } => {}
            Event::Download(d) if self.hides(d.app_id) => {}
            Event::Download(d) => {
                self.downloads.insert(d.app_id, d.clone());
            }
            Event::DownloadQueue(q) => {
                self.sent_queue = q.clone();
                self.show_queue();
            }
            Event::DownloadsHeld(on) => self.downloads_held = *on,
            Event::DownloadsCleared(ids) => self.downloads.retain(|id, _| !ids.contains(id)),
            Event::VerifyFinished { app_id, .. } => {
                if self.downloads.get(app_id).is_some_and(|d| d.verifying()) {
                    self.downloads.remove(app_id);
                }
            }
            Event::MoveProgress { app_id, to, done_bytes, total_bytes } => {
                self.moving.insert(*app_id, TransferProgress { done_bytes: *done_bytes, total_bytes: *total_bytes, to: Some(to.clone()) });
            }
            Event::MoveFinished { app_id, .. } | Event::SavesBrought { app_id, .. } => {
                self.moving.remove(app_id);
            }
            Event::BackupProgress { app_id, done_bytes, total_bytes } => {
                self.backing_up.insert(*app_id, TransferProgress { done_bytes: *done_bytes, total_bytes: *total_bytes, to: None });
            }
            Event::BackupFinished { app_id, .. } => {
                self.backing_up.remove(app_id);
            }
            Event::RestoreProgress { app_id, name, done_bytes, total_bytes } => {
                self.restoring = Some(RestoreProgress {
                    app_id: *app_id,
                    name: name.clone(),
                    done_bytes: *done_bytes,
                    total_bytes: *total_bytes,
                });
            }
            Event::RestoreFinished { .. } => {
                self.restoring = None;
            }
            Event::DownloadFinished { app_id, result } => {
                if let Some(d) = self.downloads.get_mut(app_id) {
                    d.ended = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok().map(|t| t.as_secs());
                    match result {
                        Ok(_) => d.phase = model::DownloadPhase::Done,
                        Err(e) => {
                            d.phase = model::DownloadPhase::Failed;
                            d.error = Some(e.clone());
                        }
                    }
                }
            }
            Event::Wishlist(w) => self.wishlist = Some(w.clone()),
            Event::UserWishlist { steam_id, result } => self.user_wishlists.insert(*steam_id, result.clone()),
            Event::Cart(c) => self.cart = Some(c.clone()),
            Event::Unhandled { .. } => {}
            Event::Parental(limits) => {
                self.parental = limits.clone();
                if !limits.enabled() {
                    self.playtime_left = None;
                }
                self.fill_feed();
                self.show_my_games();
                self.show_queue();
            }
            Event::PlaytimeLeft(minutes) => self.playtime_left = *minutes,
            Event::FamilyActivity { family_id, activity } if self.family_id() == Some(*family_id) => self.family_activity = activity.clone(),
            Event::FamilyActivity { .. } | Event::ParentalBlocked(_) | Event::ParentalUnlocked(_) | Event::FeatureAskedFor { .. } | Event::PlaytimeAskedFor(_) => {}
            Event::Voice(e) => match e {
                VoiceEvent::Ready(ready) => self.voice_ready = *ready,
                VoiceEvent::State(v) => self.voice = v.clone(),
                VoiceEvent::Line { friend, line, time } => self.call_lines.entry(*friend).or_default().push((*time, *line)),
                VoiceEvent::Settings(s) => self.voice_settings = s.clone(),
                VoiceEvent::Devices { inputs, outputs } => self.voice_devices = (inputs.clone(), outputs.clone()),
                VoiceEvent::MicTest { state, level } => self.mic_test = (*state, *level),
                VoiceEvent::Ended(_) | VoiceEvent::Problem(_) => {}
            },
            Event::LaunchMode { app_id, mode } => {
                self.launch_modes.insert(*app_id, mode.clone());
            }
            Event::Hub(r) => self.hub.apply(r),
            Event::WebPage(r) => self.web_pages.apply(r),
            Event::ConnectionError { message, .. } => {
                *self = State { last_error: Some(message.clone()), ..Default::default() };
            }
            Event::Link(l) => {
                self.link = *l;
                if !self.online() {
                    self.family_running.clear();
                    self.forget_remote_games();
                }
            }
            Event::OfflinePlaytime(list) => self.offline_playtime = list.iter().map(|&(a, total, pending)| (a, (total, pending))).collect(),
            Event::CloudPending(list) => self.cloud_pending = list.iter().copied().collect(),
            Event::CloudSkipped { .. } => {}
            Event::InputConfigInspected { .. }
            | Event::ControllerLayouts { .. }
            | Event::ControllerLayoutDownloaded { .. }
            | Event::ControllerLayoutRoute { .. }
            | Event::ControllerLayoutApplied { .. }
            | Event::WebLink(_)
            | Event::WebBeside(_)
            | Event::WebPageFailed(_)
            | Event::WebPageWaits
            | Event::MaybePaid
            | Event::WebWindowClosed
            | Event::WebWindowToFront { .. } => {}
            Event::GameServerList { .. } | Event::LanServerList { .. } => {}
            Event::ServerPlayers { addr, result } => {
                self.server_players.insert(addr.clone(), result.clone());
            }
            Event::ServerRules { addr, result } => {
                self.server_rules.insert(addr.clone(), result.clone());
            }
            Event::RecentPlayers(r) => {
                self.recent_players = Some(r.clone());
            }
            Event::CoplayRecorded { steam_id, app_id, time } => {
                self.session_coplay.retain(|(id, _, _)| *id != *steam_id);
                self.session_coplay.insert(0, (*steam_id, *app_id, *time));
                self.session_coplay.truncate(200);
            }
        }
    }

    /// Connected to Steam (not offline mode, not reconnecting).
    pub fn online(&self) -> bool {
        self.link == crate::Link::Online
    }

    /// Without a connection nobody knows what the other computers do. They stay
    /// listed: only Steam's next list says which of them have gone.
    fn forget_remote_games(&mut self) {
        if !self.online() {
            self.remote_pcs.iter_mut().for_each(|pc| (pc.apps, pc.error) = (None, None));
        }
    }

    /// Whether this running game can be told to join somebody. It can on our
    /// steamclient, but not on Valve's (the windowless host, the official client).
    pub fn hears_joins(&self, app_id: AppId) -> bool {
        self.launch_modes.get(&app_id) == Some(&crate::LaunchMode::Aurora)
    }

    pub fn me(&self) -> Option<&Persona> {
        self.personas.get(&self.steam_id)
    }

    pub fn persona(&self, id: SteamId) -> Persona {
        self.personas.get(&id).cloned().unwrap_or_else(|| Persona { steam_id: id, ..Default::default() })
    }

    /// Whether the player wants to hear nothing of somebody.
    pub fn is_blocked(&self, id: SteamId) -> bool {
        matches!(self.friends.get(&id), Some(Relationship::Blocked | Relationship::Ignored))
    }

    /// Accepted friends with their persona (if known yet).
    pub fn friend_list(&self) -> Vec<Persona> {
        if self.closed(model::parental::Feature::Friends) {
            return Vec::new();
        }
        let mut out: Vec<Persona> = self
            .friends
            .iter()
            .filter(|(_, r)| **r == Relationship::Friend)
            .map(|(id, _)| self.persona(*id))
            .collect();
        out.sort_by(|a, b| model::cmp_ignore_case(&a.name, &b.name));
        out
    }

    /// Accepted friends in display order, including IDs whose persona has not arrived.
    pub fn friend_refs(&self) -> Vec<(SteamId, Option<&Persona>)> {
        let mut friends: Vec<_> = self.friends.iter()
            .filter(|(_, relationship)| **relationship == Relationship::Friend)
            .map(|(&id, _)| (id, self.personas.get(&id)))
            .collect();
        friends.sort_by(|(_, a), (_, b)| {
            model::cmp_ignore_case(a.map_or("", |p| p.name.as_str()), b.map_or("", |p| p.name.as_str()))
        });
        friends
    }

    pub fn friend_count(&self) -> usize {
        self.friends.values().filter(|r| **r == Relationship::Friend).count()
    }

    pub fn online_friend_count(&self) -> usize {
        if self.closed(model::parental::Feature::Friends) {
            return 0;
        }
        self.friends
            .iter()
            .filter(|(id, relationship)| {
                **relationship == Relationship::Friend
                    && self.personas.get(*id).is_some_and(|p| p.state != PersonaState::Offline)
            })
            .count()
    }

    pub fn friends_playing(&self, app_id: AppId) -> Vec<&Persona> {
        if self.closed(model::parental::Feature::Friends) {
            return Vec::new();
        }
        let mut out: Vec<_> = self
            .friends
            .iter()
            .filter(|(_, relationship)| **relationship == Relationship::Friend)
            .filter_map(|(id, _)| self.personas.get(id))
            .filter(|p| p.game_app_id == Some(app_id))
            .collect();
        out.sort_by(|a, b| model::cmp_ignore_case(&a.name, &b.name));
        out
    }

    pub fn pending_requests(&self) -> usize {
        self.friends.values().filter(|r| **r == Relationship::RequestRecipient).count()
    }

    pub fn total_unread(&self) -> usize {
        if self.closed(model::parental::Feature::Friends) {
            return 0;
        }
        self.unread.values().sum::<usize>() + self.chat_groups.values().map(ChatGroup::unread_count).sum::<usize>()
    }

    pub fn group_display_name(&self, g: &ChatGroup) -> String {
        g.display_name(|id| self.personas.get(&id).map(|p| p.display_name()), self.steam_id)
    }

    /// Joined group chats, unread first, then saved groups, then most recently active.
    pub fn group_list(&self) -> Vec<&ChatGroup> {
        let mut out: Vec<&ChatGroup> = self.chat_groups.values().collect();
        out.sort_by_key(|g| {
            let latest = g.rooms.iter().map(|r| r.time_last_message).max().unwrap_or(0);
            (g.unread_count() == 0, !g.is_saved(), std::cmp::Reverse(latest), self.group_display_name(g).to_lowercase())
        });
        out
    }

    /// Clear unread state for a channel and return the timestamp to ack on Steam.
    pub fn mark_group_read(&mut self, group_id: GroupChatId, chat_id: ChatRoomId) -> Option<u32> {
        let msg_ts = self.group_messages.get(&(group_id, chat_id)).and_then(|v| v.last()).map(|m| m.time as u32).unwrap_or(0);
        let ch = self.chat_groups.get_mut(&group_id)?.channel_mut(chat_id)?;
        let ts = ch.time_last_message.max(msg_ts);
        let had_unread = ch.unread > 0 || (ts > ch.time_last_ack && ts > 0);
        ch.unread = 0;
        if ts > ch.time_last_ack {
            ch.time_last_ack = ts;
        }
        (had_unread && ts > 0).then_some(ts)
    }

    /// A reaction of one's own makes its emoticon or sticker a recent one.
    fn reaction_used(&mut self, reaction_type: i32, reaction: &str, add: bool) {
        if add && let Some(e) = &mut self.emoticons {
            e.used(reaction_type == 2, reaction.trim_matches(':'), now());
        }
    }

    /// True if the friend sent a typing notice in the last 8 seconds.
    pub fn is_typing(&self, id: SteamId) -> bool {
        self.typing.get(&id).is_some_and(|t| now().saturating_sub(*t) < 8)
    }

    /// Whether a game is marked as private. `None` while that can't be read or
    /// changed: not connected, or Steam didn't give the list.
    pub fn app_private(&self, id: AppId) -> Option<bool> {
        self.private_apps.as_ref().filter(|_| self.link == crate::Link::Online).map(|apps| apps.contains(&id))
    }

    /// Whether the account wants a pop-up for this notification.
    pub fn wants_toast(&self, n: &model::Notification) -> bool {
        self.wants(n, model::NotifyPrefs::TOAST)
    }

    /// Whether the account wants this notification at `place`. Steam's word for
    /// the single one counts where there is no choice for its kind.
    fn wants(&self, n: &model::Notification, place: u32) -> bool {
        if model::parental::part_of_notification(n.kind).is_some_and(|part| self.closed(part)) {
            return false;
        }
        match self.notify_prefs.as_ref().and_then(|prefs| prefs.targets(n.kind)) {
            Some(targets) => targets & place != 0,
            None => n.targets == 0 || n.targets & place != 0,
        }
    }

    /// As in Steam's client, a kind that is kept out of the feed is neither
    /// listed nor counted. Gifts, friend requests and confirmations that wait
    /// for an answer have counts of their own and stay.
    fn fill_feed(&mut self) {
        let Some(mut feed) = self.sent_notifications.clone() else { return };
        feed.items.retain(|n| {
            let wanted = self.wants(n, model::NotifyPrefs::FEED);
            if !wanted && !n.read {
                feed.unread = feed.unread.saturating_sub(1);
            }
            wanted
        });
        if self.closed(model::parental::Feature::Friends) {
            feed.pending_friends = 0;
        }
        if self.closed(model::parental::Feature::Store) {
            feed.pending_gifts = 0;
        }
        self.notifications = Some(feed);
    }

    /// Leaves the closed games out of one's own list, or puts them back.
    fn show_my_games(&mut self) {
        if !self.all_my_games.is_empty() {
            let open = self.all_my_games.iter().filter(|g| !self.hides(g.app_id)).cloned().collect();
            self.player_games.insert(self.steam_id, Ok(open));
        }
    }

    /// The queue without the closed games.
    fn show_queue(&mut self) {
        self.download_requests = self.sent_queue.iter().filter(|r| !self.hides(r.app_id)).cloned().collect();
        self.download_queue = self.download_requests.iter().filter(|r| !r.waits).map(|r| r.app_id).collect();
    }

    /// The limits of the account close this part of Steam now.
    pub fn closed(&self, part: model::parental::Feature) -> bool {
        self.parental.blocks(part, now()).is_some()
    }

    /// The limits of the account keep this game out of the library and the
    /// downloads.
    pub fn hides(&self, id: AppId) -> bool {
        self.parental.blocks_app(id) && !self.apps.as_ref().is_some_and(|a| a.contains_key(&id)) && !self.tools.iter().any(|t| t.app_id == id)
    }

    /// The Steam Family of the account.
    pub fn family_id(&self) -> Option<u64> {
        self.family.as_ref()?.as_ref().ok()?.family.as_ref().map(|f| f.id)
    }

    pub fn app_name(&self, id: AppId) -> Option<&str> {
        self.apps.as_ref().and_then(|a| a.get(&id)).map(|a| a.name.as_str()).or_else(|| self.app_names.get(&id).map(|s| s.as_str()))
    }
}

/// Drop everything that says what a persona is playing.
fn hide_game(p: &mut Persona) {
    p.game_app_id = None;
    p.game_name = None;
    p.rich_status = None;
    p.server = None;
    p.lobby = None;
    p.connect = None;
}

/// Whether a library could not be read after it was read before: what is known
/// stays then, unless the library is private now.
fn failed_after<A, B>(known: Option<&Result<A, String>>, answer: &Result<B, String>) -> bool {
    matches!(known, Some(Ok(_))) && answer.as_ref().is_err_and(|e| e != "private")
}

fn same_group_msg(a: &GroupMessage, b: &GroupMessage) -> bool {
    if a.ordinal != 0 && b.ordinal != 0 {
        a.time == b.time && a.ordinal == b.ordinal
    } else {
        a.from == b.from && a.text == b.text && a.invite == b.invite && a.group_invite == b.group_invite && a.time.abs_diff(b.time) < 5
    }
}

fn merge_group(dst: &mut ChatGroup, prev: &ChatGroup, summary_only: bool) {
    if dst.name.is_empty() && summary_only {
        dst.name = prev.name.clone();
    }
    if dst.tagline.is_empty() && !prev.tagline.is_empty() && summary_only {
        dst.tagline = prev.tagline.clone();
    }
    if dst.avatar_url.is_none() {
        dst.avatar_url = prev.avatar_url.clone();
    }
    if dst.owner_id == 0 && summary_only {
        dst.owner_id = prev.owner_id;
    }
    if dst.clan_id == 0 {
        dst.clan_id = prev.clan_id;
    }
    if dst.app_id == 0 {
        dst.app_id = prev.app_id;
    }
    if dst.default_chat_id == 0 {
        dst.default_chat_id = prev.default_chat_id;
    }
    if dst.top_members.is_empty() {
        dst.top_members = prev.top_members.clone();
    }
    if dst.members.is_empty() {
        dst.members = prev.members.clone();
    }
    if dst.roles.is_empty() {
        dst.roles = prev.roles.clone();
    }
    if dst.role_actions.is_empty() {
        dst.role_actions = prev.role_actions.clone();
    }
    if dst.default_role_id == 0 {
        dst.default_role_id = prev.default_role_id;
    }
    if dst.my_rank == 0 {
        dst.my_rank = prev.my_rank;
    }
    if dst.my_role_ids.is_empty() {
        dst.my_role_ids = prev.my_role_ids.clone();
    }
    if dst.time_joined == 0 {
        dst.time_joined = prev.time_joined;
    }
    if dst.time_last_group_ack == 0 {
        dst.time_last_group_ack = prev.time_last_group_ack;
    }
    if !summary_only && prev.unread_muted {
        dst.unread_muted = prev.unread_muted;
    }
    if !summary_only && dst.desktop_notification_level == 0 {
        dst.desktop_notification_level = prev.desktop_notification_level;
    }
    if !summary_only && prev.direct_messages_allowed {
        dst.direct_messages_allowed = true;
    }
    if dst.active_member_count == 0 {
        dst.active_member_count = prev.active_member_count;
    }
    dst.full_loaded |= prev.full_loaded;
    dst.virtualized_members |= prev.virtualized_members;
    if dst.rooms.is_empty() {
        dst.rooms = prev.rooms.clone();
    } else {
        for ch in &mut dst.rooms {
            if let Some(old) = prev.rooms.iter().find(|r| r.id == ch.id) {
                if (ch.name.trim().is_empty() || ch.name == "General") && !old.name.trim().is_empty() {
                    ch.name = old.name.clone();
                }
                ch.unread = old.unread;
                if ch.time_last_ack == 0 {
                    ch.time_last_ack = old.time_last_ack;
                }
                if ch.time_first_unread == 0 {
                    ch.time_first_unread = old.time_first_unread;
                }
                if ch.time_last_mention == 0 {
                    ch.time_last_mention = old.time_last_mention;
                }
                if !summary_only {
                    ch.unread_muted = old.unread_muted;
                    ch.desktop_notification_level = old.desktop_notification_level;
                }
            }
        }
    }
}

#[cfg(test)]
mod family_tests {
    use super::*;
    use model::{Family, FamilyStatus, SharedApp};

    fn snapshot(steam_id: SteamId) -> Event {
        let family = Family {
            id: 5,
            shared: vec![SharedApp { app_id: 10, name: "Game".into(), owners: vec![20, 30], excluded: false }],
            shared_available: true,
            ..Default::default()
        };
        Event::Family { steam_id, result: Ok(FamilyStatus { family: Some(family), ..Default::default() }) }
    }

    #[test]
    fn a_price_from_a_list_leaves_what_the_page_of_the_item_had() {
        let mut state = State::default();
        let mut price = |p| state.apply(&Event::MarketPrice { app_id: 730, hash_name: "Case".into(), result: Ok(model::MarketPrice { currency: 1, ..p }) });
        price(model::MarketPrice { lowest_sell: Some(16), median: Some("0,17€".into()), volume: Some(9), history: vec![(1, 0.2, 3)], sell_ladder: vec![(16, 2)], ..Default::default() });
        price(model::MarketPrice { lowest_sell: Some(15), lowest: Some("0,15€".into()), ..Default::default() });
        let Some(Ok(p)) = state.market_prices.get(&(730, "Case".into())) else { panic!() };
        assert_eq!((p.lowest_sell, p.lowest.as_deref(), p.median.as_deref(), p.volume), (Some(15), Some("0,15€"), Some("0,17€"), Some(9)));
        assert_eq!((p.history.len(), p.sell_ladder.len()), (1, 1));
    }

    #[test]
    fn prices_are_those_of_the_wallet() {
        let mut state = State::default();
        let wallet = |currency| Event::Wallet { balance: 0, currency, pending: 0 };
        let price = |lowest_sell, currency| Event::MarketPrice { app_id: 730, hash_name: "Case".into(), result: Ok(model::MarketPrice { lowest_sell: Some(lowest_sell), currency, ..Default::default() }) };
        let seen = |state: &State| state.market_prices.get(&(730, "Case".into())).map(|p| p.as_ref().unwrap().lowest_sell.unwrap());
        // Dollars until the wallet is known, or when there is none.
        state.apply(&price(12, 1));
        assert_eq!(seen(&state), Some(12));
        state.apply(&wallet(3));
        assert_eq!(seen(&state), None);
        state.apply(&price(10, 3));
        state.apply(&wallet(3));
        assert_eq!(seen(&state), Some(10));

        // Somebody else signs in, and then an answer of the account before arrives.
        state.apply(&Event::LoggedOut { reason: String::new() });
        state.apply(&wallet(5));
        state.apply(&price(10, 3));
        assert_eq!(seen(&state), None);
        state.apply(&price(900, 5));
        state.apply(&price(10, 3));
        assert_eq!(seen(&state), Some(900));
    }

    #[test]
    fn account_switch_discards_late_family_snapshots() {
        let mut state = State::default();
        state.apply(&Event::LoggedIn { steam_id: 20, account: "first".into() });
        state.apply(&snapshot(20));
        assert!(state.family.is_some());

        state.apply(&Event::LoggedIn { steam_id: 30, account: "second".into() });
        state.apply(&snapshot(20));
        assert!(state.family.is_none());
        state.apply(&snapshot(30));
        assert!(state.family.is_some());
    }

    #[test]
    fn categories_of_friends_follow_steam() {
        let mut state = State::default();
        let change = |id, name: Option<&str>, add: &[SteamId], remove: &[SteamId]| Event::FriendCategoryChanged { id, name: name.map(String::from), add: add.into(), remove: remove.into() };
        let seen = |state: &State| state.friend_categories.iter().map(|c| (c.id, c.name.clone(), c.members.clone())).collect::<Vec<_>>();
        state.apply(&Event::LoggedIn { steam_id: 20, account: "me".into() });
        state.apply(&Event::FriendCategories(vec![model::FriendCategory { id: 4, name: "raid".into(), members: vec![1, 2] }]));
        state.apply(&change(7, Some("Chess"), &[2], &[]));
        assert_eq!(seen(&state), [(7, "Chess".into(), vec![2]), (4, "raid".into(), vec![1, 2])]);
        state.apply(&change(4, None, &[2, 3], &[1]));
        state.apply(&change(7, Some("Zen"), &[], &[]));
        assert_eq!(seen(&state), [(4, "raid".into(), vec![2, 3]), (7, "Zen".into(), vec![2])]);
        state.apply(&Event::FriendCategoryDeleted(4));
        assert_eq!(seen(&state), [(7, "Zen".into(), vec![2])]);
        state.apply(&Event::LoggedIn { steam_id: 30, account: "other".into() });
        assert!(state.friend_categories.is_empty());
    }

    #[test]
    fn only_games_on_our_steamclient_hear_a_join() {
        use crate::LaunchMode;
        let mut state = State::default();
        assert!(!state.hears_joins(10));
        for (mode, hears) in [
            (LaunchMode::Aurora, true),
            (LaunchMode::HeadlessHost { steam_drm: false }, false),
            (LaunchMode::OfficialSteam { anti_cheat: "Steam".into() }, false),
            (LaunchMode::NoSteam { reason: String::new() }, false),
        ] {
            state.apply(&Event::LaunchMode { app_id: 10, mode });
            assert_eq!(state.hears_joins(10), hears);
        }
    }

    #[test]
    fn votes_and_reviews_of_friends_belong_to_the_account() {
        use model::ReviewVote::*;
        let mut state = State::default();
        let login = |steam_id| Event::LoggedIn { steam_id, account: "a".into() };
        let reviews = |steam_id| Event::FriendReviews { steam_id, app_id: 570, result: Ok(vec![Default::default()]) };
        state.apply(&login(20));
        state.apply(&reviews(20));
        state.apply(&Event::ReviewVoted { review: 1, vote: Helpful, result: Ok(()) });
        state.apply(&Event::ReviewVoted { review: 1, vote: Funny(true), result: Ok(()) });
        state.apply(&Event::ReviewVoted { review: 1, vote: NotHelpful, result: Err("no".into()) });
        assert_eq!(state.review_votes[&1], Funny(true), "a refused vote changes nothing");
        // Somebody else signs in, then the last answer for the first account comes.
        state.apply(&login(30));
        state.apply(&reviews(20));
        assert!(state.review_votes.is_empty() && state.friend_reviews.is_empty());
    }

    #[test]
    fn a_list_without_friends_is_not_one_that_has_yet_to_come() {
        let mut state = State::default();
        let login = |steam_id| Event::LoggedIn { steam_id, account: "a".into() };
        state.apply(&login(20));
        assert!(!state.friends_loaded);
        state.apply(&Event::Friends(vec![]));
        assert!(state.friends_loaded);
        // The connection came back, then somebody else signs in.
        state.apply(&login(20));
        assert!(state.friends_loaded);
        state.apply(&login(30));
        assert!(!state.friends_loaded);
    }

    #[test]
    fn packages_belong_to_the_account() {
        let mut state = State::default();
        let login = |steam_id| Event::LoggedIn { steam_id, account: "a".into() };
        state.apply(&login(20));
        state.apply(&Event::Licenses(vec![7, 8]));
        // The connection came back, then somebody else signs in.
        state.apply(&login(20));
        assert!(state.packages.contains(&7));
        state.apply(&login(30));
        assert!(state.packages.is_empty());
    }

    #[test]
    fn a_pop_up_follows_the_choice_for_its_kind_and_then_what_steam_says() {
        let mut state = State::default();
        let n = |kind, targets| model::Notification { kind, targets, ..Default::default() };
        assert!(state.wants_toast(&n(2, 9)) && !state.wants_toast(&n(2, 3)) && state.wants_toast(&n(2, 0)));
        state.apply(&Event::NotifyPrefs(Some(model::NotifyPrefs(vec![(2, 1), (4, 9)]))));
        assert!(!state.wants_toast(&n(2, 9)) && state.wants_toast(&n(4, 1)));
        assert!(!state.wants_toast(&n(10, 1)), "a kind without a choice");
        // The choices belong to the account.
        state.apply(&Event::LoggedIn { steam_id: 20, account: "me".into() });
        assert!(state.notify_prefs.is_none());
    }

    #[test]
    fn private_games_are_known_only_from_steam_and_while_connected() {
        let mut state = State::default();
        state.apply(&Event::LoggedIn { steam_id: 20, account: "me".into() });
        // Nothing heard yet: a change in flight doesn't make up a list.
        state.apply(&Event::PrivateAppsChanging { app_ids: vec![620], private: true });
        assert_eq!(state.app_private(620), None);

        state.apply(&Event::PrivateApps(Some(vec![570])));
        assert_eq!((state.app_private(570), state.app_private(620)), (Some(true), Some(false)));
        state.apply(&Event::PrivateAppsChanging { app_ids: vec![620, 621], private: true });
        state.apply(&Event::PrivateAppsChanging { app_ids: vec![570], private: false });
        assert_eq!((state.app_private(570), state.app_private(621)), (Some(false), Some(true)));
        // Steam refused: its list comes back.
        state.apply(&Event::PrivateApps(Some(vec![570])));
        assert_eq!((state.app_private(570), state.app_private(620)), (Some(true), Some(false)));

        state.apply(&Event::Link(crate::Link::Offline));
        assert_eq!(state.app_private(570), None);
        state.apply(&Event::Link(crate::Link::Online));
        assert_eq!(state.app_private(570), Some(true));
        // It can't be read any more, or somebody else signs in.
        state.apply(&Event::PrivateApps(None));
        assert_eq!(state.app_private(570), None);
        state.apply(&Event::PrivateApps(Some(vec![570])));
        state.apply(&Event::LoggedIn { steam_id: 30, account: "other".into() });
        assert_eq!(state.app_private(570), None);
    }

    #[test]
    fn preferred_copy_changes_only_when_steam_accepts_for_this_family() {
        let mut state = State::default();
        state.apply(&Event::LoggedIn { steam_id: 20, account: "me".into() });
        state.apply(&snapshot(20));
        let reply = |steam_id, family_id, result| Event::PreferredCopyChanged {
            request_id: 1, steam_id, family_id, app_id: 10, lender: 30, result,
        };
        let preferred = |state: &State| state.family.as_ref().unwrap().as_ref().unwrap().family.as_ref().unwrap().preferred_copy(10);

        for event in [reply(20, 5, Err("rejected".into())), reply(30, 5, Ok(())), reply(20, 6, Ok(()))] {
            state.apply(&event);
            assert_eq!(preferred(&state), None);
        }
        state.apply(&reply(20, 5, Ok(())));
        assert_eq!(preferred(&state), Some(30));
    }
}

#[cfg(test)]
mod market_tests {
    use super::*;

    #[test]
    fn a_failed_reload_keeps_the_listings() {
        let mut state = State::default();
        state.apply(&Event::MyListings(Err("busy".into())));
        assert!(matches!(&state.my_listings, Some(Err(_))));
        let order = model::BuyOrder { order_id: 7, ..Default::default() };
        let list = model::MyListings { buy_orders: vec![order], ..Default::default() };
        state.apply(&Event::MyListings(Ok(list.clone())));
        assert_eq!(state.my_listings_error, None);
        state.apply(&Event::MyListings(Err("busy".into())));
        assert_eq!(state.my_listings_error.as_deref(), Some("busy"));
        assert!(matches!(&state.my_listings, Some(Ok(l)) if l.buy_orders.len() == 1));
        state.apply(&Event::MyListings(Ok(list)));
        assert_eq!(state.my_listings_error, None);
    }
}

#[cfg(test)]
mod notification_tests {
    use super::*;
    use model::{Notification, Notifications};

    #[test]
    fn stores_notifications_newest_first_with_stable_ties() {
        let mut state = State::default();
        let items = [(1, 10), (2, 20), (3, 20), (4, 5)]
            .map(|(id, time)| Notification { id, time, ..Default::default() })
            .to_vec();

        state.apply(&Event::Notifications(Notifications { items, ..Default::default() }));

        let ids: Vec<_> = state.notifications.unwrap().items.iter().map(|n| n.id).collect();
        assert_eq!(ids, [2, 3, 1, 4]);
    }

    #[test]
    fn the_bell_leaves_out_what_the_account_wants_nowhere() {
        let mut state = State::default();
        let item = |id, kind, read, targets| Notification { id, kind, read, targets, ..Default::default() };
        // Of kind 7 there is no choice: Steam's word for each of them counts.
        let items = vec![item(1, 4, false, 9), item(2, 4, true, 9), item(3, 8, false, 0), item(4, 7, false, 2), item(5, 7, false, 0)];
        state.apply(&Event::Notifications(Notifications { items, unread: 4, pending_gifts: 1, ..Default::default() }));
        let seen = |state: &State| {
            let bell = state.notifications.as_ref().unwrap();
            (bell.items.iter().map(|n| n.id).collect::<Vec<_>>(), bell.unread, bell.pending_gifts)
        };
        assert_eq!(seen(&state), (vec![1, 2, 3, 5], 3, 1));
        // A choice counts at once, and gives back what it had hidden.
        let choose = |state: &mut State, items| state.apply(&Event::NotifyPrefs(Some(model::NotifyPrefs(vec![(4, items), (8, 1), (2, 0)]))));
        choose(&mut state, 0);
        assert_eq!(seen(&state), (vec![3, 5], 2, 1));
        choose(&mut state, 1);
        assert_eq!(seen(&state), (vec![1, 2, 3, 5], 3, 1));
    }
}

#[cfg(test)]
mod group_tests {
    use super::*;
    use model::{ChatGroup, ChatRoomChannel, GroupMessage};

    #[test]
    fn my_choices_for_a_group_outlive_what_is_read_of_it_later() {
        use model::GroupChange;
        let (me, friend) = (76561197960265729, 76561197960265730);
        let mut s = State { steam_id: me, ..Default::default() };
        let room = ChatRoomChannel { id: 1, name: "raids".into(), ..Default::default() };
        let known = ChatGroup { id: 100, name: "Squad".into(), owner_id: friend, rooms: vec![room.clone()], ..Default::default() };
        s.apply(&Event::ChatGroups(vec![known.clone()]));
        for change in [GroupChange::Notify { chat_id: None, level: 2 }, GroupChange::Notify { chat_id: Some(1), level: 1 }, GroupChange::AllowDirectMessages(true)] {
            s.apply(&Event::GroupChanged { group_id: 100, change, result: Ok(()) });
        }
        s.apply(&Event::GroupChanged { group_id: 100, change: GroupChange::Notify { chat_id: None, level: 4 }, result: Err("no".into()) });
        let mine = |s: &State| (s.chat_groups[&100].desktop_notification_level, s.chat_groups[&100].rooms[0].desktop_notification_level, s.chat_groups[&100].direct_messages_allowed);
        assert_eq!(mine(&s), (2, 1, true));
        // The whole state of the group and a change of its channels say nothing of them.
        s.apply(&Event::ChatGroupUpdated(ChatGroup { full_loaded: true, ..known.clone() }));
        s.apply(&Event::GroupRoomsChanged { group_id: 100, default_chat_id: 1, rooms: vec![room] });
        assert_eq!(mine(&s), (2, 1, true));
        // My list of groups does.
        s.apply(&Event::ChatGroups(vec![known.clone()]));
        assert_eq!(mine(&s), (0, 0, false));

        // The owner went: nobody owns it.
        s.apply(&Event::ChatGroupUpdated(ChatGroup { owner_id: 0, full_loaded: true, ..known.clone() }));
        assert_eq!(s.chat_groups[&100].owner_id, 0);
        // Somebody who was invited is no member yet, and stands in the list until the invitation is taken back.
        let member = model::ChatGroupMember { steam_id: friend, account_id: 2, ..Default::default() };
        s.apply(&Event::GroupMemberChanged { group_id: 100, member: member.clone(), change: 4 });
        assert!(s.chat_groups[&100].members.is_empty());
        s.apply(&Event::GroupMemberChanged { group_id: 100, member, change: 1 });
        assert_eq!(s.chat_groups[&100].members.len(), 1);
        s.apply(&Event::GroupInvited { group_id: 100, result: Ok(vec![model::GroupInvited { steam_id: 5, actor: me, time: 1 }]) });
        s.apply(&Event::GroupChanged { group_id: 100, change: GroupChange::RevokeInvite { steam_id: 5 }, result: Ok(()) });
        assert_eq!(s.group_invited[&100], Ok(vec![]));
    }

    #[test]
    fn group_unread_ack_reactions_and_deletes() {
        let mut s = State::default();
        let me = 76561197960265729;
        let friend = 76561197960265730;
        s.apply(&Event::LoggedIn { steam_id: me, account: "me".into() });
        s.apply(&Event::ChatGroups(vec![ChatGroup {
            id: 100,
            name: "Squad".into(),
            default_chat_id: 1,
            rooms: vec![ChatRoomChannel { id: 1, name: "general".into(), time_last_ack: 10, ..Default::default() }],
            ..Default::default()
        }]));

        let msg = GroupMessage {
            group_id: 100,
            chat_id: 1,
            from: friend,
            text: "hi squad".into(),
            time: 50,
            ordinal: 1,
            invite: None,
            group_invite: None,
            deleted: false,
            server_msg: None,
            reactions: Vec::new(),
            mentioned_me: false,
            media: Vec::new(),
            ..Default::default()
        };
        // What somebody who is blocked writes is read as it comes.
        s.friends.insert(9, Relationship::Blocked);
        let unwanted = GroupMessage { from: 9, time: 40, ..msg.clone() };
        s.apply(&Event::GroupMessage(unwanted));
        assert_eq!((s.total_unread(), s.chat_groups[&100].rooms[0].time_last_ack), (0, 40));
        s.group_messages.clear();
        s.apply(&Event::GroupMessage(msg.clone()));
        // Duplicate delivery is ignored.
        s.apply(&Event::GroupMessage(msg));
        assert_eq!(s.group_messages.get(&(100, 1)).unwrap().len(), 1);
        assert_eq!(s.total_unread(), 1);

        // Reaction add / remove toggles count & reacted state.
        s.apply(&Event::GroupMessageReaction {
            group_id: 100,
            chat_id: 1,
            timestamp: 50,
            ordinal: 1,
            reaction_type: 1,
            reaction: ":thumbsup:".into(),
            reactor: me,
            is_add: true,
        });
        let r = &s.group_messages.get(&(100, 1)).unwrap()[0].reactions[0];
        assert_eq!((r.count, r.reacted), (1, true));
        // Who reacted is asked for anew when somebody else does.
        let reaction = crate::GroupReaction { chat_id: 1, message: (50, 1), reaction: ":thumbsup:".into() };
        s.apply(&Event::Reactors { reaction: reaction.clone(), people: vec![me] });
        assert_eq!(s.reactors[&reaction], [me]);
        s.apply(&Event::GroupMessageReaction { group_id: 100, chat_id: 1, timestamp: 50, ordinal: 1, reaction_type: 1, reaction: ":thumbsup:".into(), reactor: 7, is_add: true });
        assert!(s.reactors.is_empty());

        // Ack clears unread.
        assert_eq!(s.mark_group_read(100, 1), Some(50));
        assert_eq!(s.total_unread(), 0);

        // Delete marks message deleted.
        s.apply(&Event::GroupMessageDeleted { group_id: 100, chat_id: 1, messages: vec![(50, 1)] });
        assert!(s.group_messages.get(&(100, 1)).unwrap()[0].deleted);
    }

    #[test]
    fn a_message_is_known_by_its_time_and_ordinal() {
        let (me, friend) = (76561197960265729, 76561197960265730);
        let mut s = State { steam_id: me, ..Default::default() };
        let message = |raw: &str, name| ChatMessage::new(friend, me, raw, name);
        let texts = |s: &State| s.chats.get(&friend).unwrap().iter().map(|m| (m.text.clone(), m.time, m.ordinal)).collect::<Vec<_>>();
        // The same words again after a second, and twice in one second.
        for name in [(50, 0), (51, 0), (51, 1)] {
            s.apply(&Event::Message(message("ok", name)));
            // The echo of Steam.
            s.apply(&Event::Message(message("ok", name)));
        }
        assert_eq!(texts(&s), [("ok".into(), 50, 0), ("ok".into(), 51, 0), ("ok".into(), 51, 1)]);
        // A history that ends in the middle of a second keeps what came after it.
        s.apply(&Event::History { friend, messages: vec![message("hello", (40, 0)), message("ok", (50, 0)), message("ok", (51, 0))] });
        assert_eq!(texts(&s).len(), 4);
        s.apply(&Event::History { friend, messages: vec![] });
        assert_eq!(texts(&s).len(), 4);
    }

    #[test]
    fn a_reaction_counts_once_for_its_answer_and_its_notice() {
        let (me, friend) = (76561197960265729, 76561197960265730);
        let mut s = State { steam_id: me, ..Default::default() };
        let owned = |name: &str| model::chat::Owned { name: name.into(), ..Default::default() };
        s.apply(&Event::Emoticons(model::chat::Emoticons { emoticons: vec![owned("steamhappy")], stickers: vec![owned("Sticker_Hi")], effects: Vec::new() }));
        s.apply(&Event::Message(ChatMessage::new(friend, friend, "hi", (50, 0))));
        s.apply(&Event::Message(ChatMessage::new(friend, friend, "there", (50, 1))));
        let react = |s: &mut State, reactor, (reaction_type, reaction): (i32, &str), is_add| {
            s.apply(&Event::MessageReaction { friend, timestamp: 50, ordinal: 1, reaction_type, reaction: reaction.into(), reactor, is_add });
            s.chats.get(&friend).unwrap()[1].reactions.iter().map(|r| (r.reaction.clone(), r.count, r.reacted)).collect::<Vec<_>>()
        };
        let happy = (1, ":steamhappy:");
        react(&mut s, me, happy, true);
        assert_eq!(react(&mut s, me, happy, true), [(":steamhappy:".into(), 1, true)]);
        assert_eq!(react(&mut s, friend, happy, true), [(":steamhappy:".into(), 2, true)]);
        react(&mut s, me, happy, false);
        assert_eq!(react(&mut s, me, happy, false), [(":steamhappy:".into(), 1, false)]);
        assert_eq!(react(&mut s, friend, happy, false), []);
        // Taking back what nobody gave changes nothing.
        assert_eq!(react(&mut s, me, happy, false), []);
        assert_eq!(react(&mut s, me, (2, "Sticker_Hi"), true), [("Sticker_Hi".into(), 1, true)]);
        assert!(s.chats.get(&friend).unwrap()[0].reactions.is_empty());
        // What one reacted with is a recent emoticon or sticker, and another account has its own.
        let e = s.emoticons.as_ref().unwrap();
        assert!(e.emoticons[0].last_used > 0 && e.stickers[0].last_used > 0);
        s.apply(&Event::LoggedIn { steam_id: friend, account: "other".into() });
        assert!(s.emoticons.is_none());
    }

    #[test]
    fn tracks_storage_move_backup_and_restore_progress() {
        let mut s = State::default();
        s.apply(&Event::MoveProgress { app_id: 620, to: "/games".into(), done_bytes: 50, total_bytes: 100 });
        assert_eq!(s.moving.get(&620).unwrap().fraction(), 0.5);
        s.apply(&Event::MoveFinished { app_id: 620, result: Err("cancelled".into()) });
        assert!(s.moving.is_empty());

        s.apply(&Event::BackupProgress { app_id: 440, done_bytes: 25, total_bytes: 100 });
        assert_eq!(s.backing_up.get(&440).unwrap().fraction(), 0.25);
        s.apply(&Event::BackupFinished { app_id: 440, result: Err("cancelled".into()) });
        assert!(s.backing_up.is_empty());

        s.apply(&Event::RestoreProgress { app_id: 730, name: "CS2".into(), done_bytes: 80, total_bytes: 100 });
        let r = s.restoring.as_ref().unwrap();
        assert_eq!(r.app_id, 730);
        assert_eq!(r.name, "CS2");
        assert_eq!(r.fraction(), 0.8);
        s.apply(&Event::RestoreFinished { result: Err("cancelled".into()) });
        assert!(s.restoring.is_none());
    }

    #[test]
    fn own_persona_stays_in_game_while_playing() {
        let mut s = State { steam_id: 7, ..Default::default() };
        s.apply(&Event::GameStarted { app_id: 730 });
        // Steam echoes our persona without the game.
        s.apply(&Event::Personas(vec![Persona { steam_id: 7, state: model::PersonaState::Online, ..Default::default() }]));
        assert_eq!(s.me().unwrap().game_app_id, Some(730));
        // Friends are taken as Steam sends them.
        s.apply(&Event::Personas(vec![Persona { steam_id: 8, ..Default::default() }]));
        assert!(!s.persona(8).in_game());
        // Once the game closes, a later echo shows plain Online again.
        s.apply(&Event::GameStopped { app_id: 730 });
        s.apply(&Event::Personas(vec![Persona { steam_id: 7, ..Default::default() }]));
        assert!(!s.me().unwrap().in_game());
    }

    #[test]
    fn own_persona_hides_game_while_invisible() {
        use model::PersonaState::{Invisible, Online};
        let mut s = State { steam_id: 7, ..Default::default() };
        s.apply(&Event::Personas(vec![Persona { steam_id: 7, state: Invisible, ..Default::default() }]));
        // Starting a game while invisible doesn't show it.
        s.apply(&Event::GameStarted { app_id: 730 });
        assert!(!s.me().unwrap().in_game());
        // Nor does an echo that carries the game.
        s.apply(&Event::Personas(vec![Persona {
            steam_id: 7,
            state: Invisible,
            game_app_id: Some(730),
            rich_status: Some("In a match".into()),
            ..Default::default()
        }]));
        let me = s.me().unwrap();
        assert!(!me.in_game());
        assert!(me.rich_status.is_none());
        // Going online again while still playing shows the game.
        s.apply(&Event::Personas(vec![Persona { steam_id: 7, state: Online, ..Default::default() }]));
        assert_eq!(s.me().unwrap().game_app_id, Some(730));
        // Going invisible mid-game hides it again.
        s.apply(&Event::Personas(vec![Persona { steam_id: 7, state: Invisible, game_app_id: Some(730), ..Default::default() }]));
        assert!(!s.me().unwrap().in_game());
    }

    #[test]
    fn tracks_game_launching_and_playing_transitions() {
        let mut s = State::default();
        s.apply(&Event::GameLaunching { app_id: 730 });
        assert_eq!(s.launching, Some(730));
        assert_eq!(s.playing, None);

        s.apply(&Event::GameStarted { app_id: 730 });
        assert_eq!(s.launching, None);
        assert_eq!(s.playing, Some(730));

        // Unrelated GameStopped does not clear active playing app.
        s.apply(&Event::GameStopped { app_id: 440 });
        assert_eq!(s.playing, Some(730));

        s.apply(&Event::GameStopped { app_id: 730 });
        assert_eq!(s.playing, None);

        // Launch failure clears launching state.
        s.apply(&Event::GameLaunching { app_id: 570 });
        s.apply(&Event::Error("failed".into()));
        assert_eq!(s.launching, None);

        // Anti-cheat warning pauses launch and clears launching state.
        s.apply(&Event::GameLaunching { app_id: 570 });
        s.apply(&Event::AntiCheatWarning {
            app_id: 570,
            install_dir: std::path::PathBuf::new(),
            args: crate::LaunchArgs::default(),
            skip_cloud: false,
        });
        assert_eq!(s.launching, None);

        // So does Cancel.
        s.apply(&Event::GameLaunching { app_id: 570 });
        s.apply(&Event::LaunchCancelled { app_id: 570 });
        assert_eq!(s.launching, None);
    }

    #[test]
    fn closed_games_leave_the_list_of_what_was_played_and_come_back() {
        let game = |app_id| model::PlayerGame { app_id, ..Default::default() };
        let mut s = State { steam_id: 1, ..Default::default() };
        let settings = model::parental::Settings { apps: Some([(620, true)].into()), ..Default::default() };
        let mut limits = model::parental::Parental { settings: Some(settings.into()), ..Default::default() };
        s.apply(&Event::Parental(limits.clone()));
        for steam_id in [1, 2] {
            s.apply(&Event::PlayerGames { steam_id, result: Ok(vec![game(620), game(440)]) });
        }
        let ids = |s: &State, who: SteamId| s.player_games.get(&who).unwrap().as_ref().unwrap().iter().map(|g| g.app_id).collect::<Vec<_>>();
        assert_eq!((ids(&s, 1), ids(&s, 2)), (vec![620], vec![620, 440]));
        limits.unlocked = true;
        s.apply(&Event::Parental(limits.clone()));
        assert_eq!(ids(&s, 1), [620, 440]);
        limits.unlocked = false;
        s.apply(&Event::Parental(limits));
        assert_eq!(ids(&s, 1), [620]);
    }

    #[test]
    fn closed_games_leave_the_queue_and_come_back() {
        let mut s = State { steam_id: 1, ..Default::default() };
        let settings = model::parental::Settings { apps: Some([(620, true)].into()), pin: true, ..Default::default() };
        let mut limits = model::parental::Parental { settings: Some(settings.into()), ..Default::default() };
        let waiting = |app_id, waits| crate::download::InstallRequest { app_id, waits, ..Default::default() };
        s.apply(&Event::Parental(limits.clone()));
        s.apply(&Event::DownloadQueue(vec![waiting(440, false), waiting(620, false), waiting(730, true)]));
        let shown = |s: &State| (s.download_queue.clone(), s.download_requests.iter().map(|r| r.app_id).collect::<Vec<_>>());
        assert_eq!(shown(&s), (vec![620], vec![620]));
        limits.unlocked = true;
        s.apply(&Event::Parental(limits.clone()));
        assert_eq!(shown(&s), (vec![440, 620], vec![440, 620, 730]));
        // Family View is back, and the library still has the game for a moment.
        let app = |app_id| OwnedApp { app_id, ..Default::default() };
        s.apply(&Event::Apps(vec![app(440), app(620)]));
        limits.unlocked = false;
        s.apply(&Event::Parental(limits));
        s.apply(&Event::Apps(vec![app(620)]));
        assert_eq!(shown(&s), (vec![620], vec![620]));
    }

    #[test]
    fn a_library_that_was_read_stays_after_a_failure() {
        let mut s = State::default();
        s.apply(&Event::LoggedIn { steam_id: 1, account: "one".into() });
        let games = |result: Result<(), &str>| Event::PlayerGames { steam_id: 1, result: result.map(|_| vec![model::PlayerGame::default()]).map_err(Into::into) };
        let apps = |result: Result<(), &str>| Event::FriendApps { steam_id: 7, result: result.map(|_| vec![620]).map_err(Into::into) };
        for (answer, known) in [(Err("timeout"), false), (Ok(()), true), (Err("timeout"), true), (Err("private"), false), (Err("timeout"), false)] {
            s.apply(&games(answer));
            s.apply(&apps(answer));
            assert_eq!((s.player_games.get(&1).unwrap().is_ok(), s.friend_apps[&7].is_ok()), (known, known), "{answer:?}");
        }
        s.apply(&Event::LoggedIn { steam_id: 2, account: "two".into() });
        assert!(s.friend_apps.is_empty(), "another account may see other libraries");
    }

    #[test]
    fn a_look_at_the_cloud_does_not_forget_the_other_computer() {
        let mut s = State::default();
        let mut hear = |asked, change, computers| {
            let report = model::CloudReport { app_id: 570, asked, change, elsewhere: vec![Default::default(); computers], ..Default::default() };
            s.apply(&Event::CloudReport { report, held_launch: None });
            s.cloud[&570].elsewhere.len()
        };
        assert_eq!(hear(true, 7, 1), 1);
        assert_eq!(hear(false, 7, 0), 1, "a look, and nothing has come");
        assert_eq!(hear(false, 8, 0), 0, "its saves are there");
        assert_eq!(hear(true, 8, 1), 1);
        assert_eq!(hear(true, 8, 0), 0, "Steam doesn't wait for it any more");
    }
}
