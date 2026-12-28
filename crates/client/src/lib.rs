//! The Steam client "engine". It runs on a tokio runtime and talks to the rest
//! of the app through two plain message types:
//!
//! - [`Command`]: what the UI (or an extension) asks for.
//! - [`Event`]: what happened. Every event goes to one [`Sink`] callback; the
//!   desktop app fans it out to the UI state and to all extensions.
//!
//! [`State`] is a ready-made reducer that folds events into a snapshot the UI
//! can render, so extensions see exactly the same data as built-in pages.

pub mod download;
mod given_up;
pub mod feed;
pub mod workshop;
pub mod hub;
pub mod read_cache;
pub mod ingame;
pub mod ipc;
mod launch;
#[cfg(not(windows))]
pub mod shaders;
mod installscript;
pub mod market;
pub mod web_pages;
pub mod web_view;
pub mod web_window;
pub mod profile_edit;
pub mod social;
pub mod community_actions;
pub mod showcases;
pub mod profile_page;
pub mod cloud;
mod cloud_game;
pub mod reviews;
pub mod discovery;
pub mod store_recs;
pub mod wishlist;
pub mod collections;
pub mod regions;
pub mod a2s;
pub mod game_ugc;
pub mod game_inventory;
pub mod game_servers;
mod input_config;
pub mod account;
mod chat;
pub mod chat_groups;
mod chat_attachments;
pub use chat_attachments::ChatPicture;
mod devices;
pub mod agreements;
pub mod broadcast;
pub mod client_comm;
mod notify;
mod notify_prefs;
#[cfg_attr(windows, allow(dead_code))] // the reader on Windows leaves layouts to the game's library
mod host_input;
pub mod pads;
pub(crate) mod vpad;

/// One HTTP client for plain requests (one connection pool and TLS setup,
/// instead of a new client per request).
pub(crate) fn http() -> reqwest::Client {
    static HTTP: std::sync::LazyLock<reqwest::Client> = std::sync::LazyLock::new(reqwest::Client::new);
    HTTP.clone()
}
pub mod offline;
pub mod game_page;
mod private_apps;
pub mod once;
pub mod recordings;
pub mod screenshots;
mod friend_categories;
pub mod friends_add;
pub mod support;
pub mod voice;
mod pics;
mod session;
#[cfg_attr(windows, allow(dead_code))]
pub mod tools;
pub mod state;
pub mod store;
pub mod parental;

pub use auth::Guard;
pub use cloud_game::machine_name;
pub use host_input::{controller_menus, controller_screenshot, set_front_probe, set_game_covered};
pub use input_config::{
    ActionSetSummary, BindingChoice, BindingOption, BindingOrigin, BuiltInTemplate, CommunityCursor, CommunityLayout,
    CommunityPage, Control, InputConfigReport, LayoutDocument, LayoutId, LayoutRequest, Output, TemplateChoice,
    TemplateFileName, app_binding, app_bindings, binding_document, controller_key_name,
    delete_layout, inspect_local as inspect_input_config_local, layout_address, layout_at, update_custom_layout,
    managed_bindings_dir, managed_options, parse_vdf_summary, player_config_dir, read_layout, save_custom_layout,
    set_app_binding, set_app_bindings,
};
pub use pads::{
    ConnectedPadSummary, ConnectionKind, ControllerFamily, ControllerSettings, DetectedController, DetectionSnapshot,
    FamilyToggles, HapticSide, TouchpadHaptic, LauncherPadFrame, LauncherPadSample, LiveInput, PadCalibration, PadParts, SteamInputDecision, TouchpadFinger,
    app_controller, connected_summary as connected_pad_summary, effective_controller_override, poll_ui as poll_controllers,
    refresh_ui as refresh_controllers, resolve_steam_input, set_app_controller, set_app_controllers,
    set_settings as set_controller_settings, settings as controller_settings, subscribe_launcher_pads,
    trigger_touchpad_haptic, trigger_test_rumble, virtual_pad_available, virtual_pad_backend, virtual_pad_hint,
};
pub use launch::{Errand, choose_launch_entry, LaunchArgs, LaunchMode, STEAM_DRM, acknowledge_anti_cheat, app_overlay_enabled, mode as launch_mode, mode_cached as launch_mode_cached, mode_peek as launch_mode_peek, overlay_enabled, proton_builds, proton_override, app_proton, app_protons, default_proton, native_build, NATIVE, DEFAULT_PROTON, non_steam_compat_data, non_steam_uses_proton, safe_connect_args, set_app_overlay, set_app_proton, set_app_protons, set_anti_cheat_acknowledged, set_overlay_disabled_apps, set_overlay_enabled, set_overlay_hotkeys, set_prefer_official as launch_through_steam, set_proton_override, set_steam_setting, steam_build_unknown, steam_setting, steam_or_host_running, steam_settings_locked, SteamSetting, apply_steam_prefs, gameplay_downloads, set_gameplay_downloads, in_use, spawn_non_steam, launch_entries, launch_entry_key, set_app_launch_entries, set_app_launch_entry, LaunchRoute, app_launch_route, set_app_launch_route, set_app_launch_routes};
pub use state::State;
/// The layouts of Steam Input: what a file says, and the engine that carries it out.
pub use vdf::controller;
pub use store::SavedAccount;
pub use session::set_startup_status;

use model::{
    AppId, ChatGroup, ChatGroupMember, ChatMessage, ChatRoomChannel, ChatRoomId, GroupBanInfo, GroupChange, GroupChatId, GroupInviteInfo, GroupInviteLink,
    GroupInviteRef, GroupInvited, GroupMessage, OwnedApp, Persona, PersonaState, ProfileInfo, Relationship, SteamId,
};
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::mpsc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ChatRecipient {
    Friend(SteamId),
    Group { group_id: GroupChatId, chat_id: ChatRoomId },
}

/// One of the reactions to a message in a group.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct GroupReaction {
    pub chat_id: ChatRoomId,
    /// Time and ordinal of the message.
    pub message: (u32, u32),
    pub reaction: String,
}

/// How a picture for a chat fares.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChatUpload {
    Running,
    Done,
    Failed(String),
}

#[derive(Clone)]
pub enum Command {
    /// Log in with account name and password.
    LoginPassword { account: String, password: String },
    /// Log in by scanning a QR code with the Steam Mobile app.
    LoginQr,
    /// Log in with a refresh token saved from an earlier login.
    LoginSaved { account: String },
    /// Start a saved account in offline mode, from what was cached at its
    /// last sign-in (no network needed).
    StartOffline { account: String },
    /// Leave offline mode / reconnect now.
    GoOnline,
    /// Disconnect from Steam and keep going in offline mode.
    GoOffline,
    /// Answer a Steam Guard prompt.
    SubmitCode(String),
    /// Give up on the login in progress.
    CancelLogin,
    /// Remove a saved login from this machine.
    ForgetAccount { account: String },
    SetPersonaState(PersonaState),
    /// Start an installed game from its folder.
    Launch { app_id: AppId, install_dir: PathBuf, args: LaunchArgs },
    /// Start a game without the Steam Cloud check (after a conflict, "play anyway").
    LaunchWithoutCloud { app_id: AppId, install_dir: PathBuf, args: LaunchArgs },
    /// Stop compiling a game's shaders and start it now.
    SkipShaderCompile { app_id: AppId },
    /// Where Steam keeps `userdata`, and games with Steam Cloud turned off.
    CloudSettings { steam_root: Option<PathBuf>, disabled: Vec<AppId> },
    /// Sync a game's saves now. After a conflict, `keep` is the player's
    /// answer. `then_launch` starts the game afterwards.
    CloudSync { app_id: AppId, install_dir: PathBuf, mode: cloud::Mode, keep: Option<cloud::Keep>, then_launch: Option<LaunchArgs> },
    /// Delete files from a game's Steam Cloud (`CloudFile::raw` names),
    /// then report the cloud again.
    CloudDelete { app_id: AppId, install_dir: PathBuf, names: Vec<String> },
    /// Close a running game (and the processes it started).
    StopGame { app_id: AppId },
    /// Hand something to Valve's own programs. [`Event::WebLink`] or
    /// [`Event::HandOverFailed`] tells when that isn't possible.
    HandOver(Errand),
    /// Ask for the names of apps, [`Event::AppNames`]. Those of the library and
    /// those that were asked for before are left out.
    NameApps(Vec<AppId>),
    /// For developers: let a game started by hand (a debugger, a test probe)
    /// use this session's Steam features. Answered with
    /// [`Event::GameAttached`]; nothing is reported to Steam as played.
    AttachGame { app_id: AppId, install_dir: PathBuf },
    /// The player accepted an invite (or "Join game") for a game that's
    /// running: hand it to the game like Steam does (GameLobbyJoinRequested_t
    /// for "+connect_lobby <id>", else GameRichPresenceJoinRequested_t).
    /// Only games on our steamclient hear it ([`State::hears_joins`]). `friend`
    /// is whose game it is; with 0, "+connect <address>" is a server that the
    /// player picked (GameServerChangeRequested_t). Start a game that isn't
    /// running with `connect` as its arguments instead.
    JoinRunningGame { app_id: AppId, friend: SteamId, connect: String },
    /// Send `text` as it was typed.
    SendMessage { to: SteamId, text: String },
    /// Add a reaction to a message of a chat with a friend, or take it back.
    /// See [`model::MessageReaction`] for the form of `reaction`.
    UpdateFriendReaction { friend: SteamId, timestamp: u32, ordinal: u32, reaction_type: i32, reaction: String, add: bool },
    /// Ask Steam for the emoticons, stickers and chat effects you own.
    LoadEmoticons,
    /// Uploads a picture, which Steam then puts in the chat. `id` tells it from
    /// other pictures in [`Event::ChatUpload`].
    SendChatPicture { id: u64, recipient: ChatRecipient, picture: ChatPicture, spoiler: bool },
    /// Tells Steam's moderators of a message that `from` wrote. `id` tells it from
    /// other reports in [`Event::MessageReported`].
    ReportMessage { id: u64, to: ChatRecipient, from: SteamId, timestamp: u32, ordinal: u32, reason: i32, text: String, language: String },
    /// Looks for the profile of somebody to add.
    FindProfile { who: friends_add::Who },
    /// People by their name, 20 on each page. The first page is 1.
    SearchPeople { text: String, page: u32, language: String },
    /// The link that invites a friend. `create`: makes a new one, otherwise only
    /// one that is there already is shown.
    LoadFriendInvite { create: bool },
    /// Uses such a link of somebody else.
    RedeemFriendInvite { steam_id: SteamId, token: String },
    /// Asks for the address where others can offer this account a trade.
    LoadTradeOfferUrl,
    /// Invite a friend into the running game's lobby: lets them in (private
    /// lobbies) and sends a game invite that joins it.
    InviteToLobby { app_id: AppId, lobby: u64, friend: SteamId },
    /// Send a friend request, or accept one you received.
    AddFriend { steam_id: SteamId },
    /// Remove a friend, or ignore a friend request.
    RemoveFriend { steam_id: SteamId },
    /// Set (or clear, with `None`) your nickname for someone.
    SetNickname { steam_id: SteamId, nickname: Option<String> },
    /// Make a category of friends, with its first members.
    CreateFriendCategory { name: String, friends: Vec<SteamId> },
    /// Name a category, put friends in it and take friends out of it.
    EditFriendCategory { id: i32, name: String, add: Vec<SteamId>, remove: Vec<SteamId> },
    /// Delete a category. Its friends stay friends.
    DeleteFriendCategory { id: i32 },
    /// Block (or unblock) all communication with someone.
    BlockFriend { steam_id: SteamId, block: bool },
    /// Ask a game server about itself ("ip:port").
    QueryServer { addr: String },
    /// Browse Internet master game servers matching a `\key\value` filter.
    BrowseGameServers { request_id: u64, filter: String, max: u32 },
    /// Discover game servers on the LAN via UDP A2S_INFO broadcast.
    DiscoverLanServers { request_id: u64 },
    /// Query A2S info, player list, and server rules/convars for `"ip:port"`.
    QueryServerDetails { addr: String },
    /// Load Steam Community's "Recently Played With" coplay list.
    LoadRecentPlayers,
    /// Tell a friend you're typing.
    Typing { to: SteamId },
    /// Fetch recent chat history with a friend.
    LoadHistory { friend: SteamId },
    /// Load all group chats you belong to.
    LoadChatGroups,
    /// Mark a group chat as active in this session and fetch its full state (channels, members, roles).
    OpenChatGroup { group_id: GroupChatId },
    /// Fetch message history for a group chat channel (`before`: `(server_timestamp, ordinal)` for older messages).
    LoadGroupHistory { group_id: GroupChatId, chat_id: ChatRoomId, before: Option<(u32, u32)> },
    /// `text` is markup, see [`model::chat::encode_mentions`] and [`model::chat::escape`].
    SendGroupMessage { group_id: GroupChatId, chat_id: ChatRoomId, text: String },
    AckGroupMessage { group_id: GroupChatId, chat_id: ChatRoomId, timestamp: u32 },
    /// Create a new group chat with optional initial name and invited friends.
    CreateChatGroup { name: Option<String>, invitees: Vec<SteamId> },
    InviteToChatGroup { group_id: GroupChatId, chat_id: Option<ChatRoomId>, friend: SteamId },
    JoinChatGroup { group_id: Option<GroupChatId>, chat_id: Option<ChatRoomId>, invite_code: Option<String> },
    /// Go into the chat of a Steam group.
    JoinClanChat { clan: SteamId },
    LeaveChatGroup { group_id: GroupChatId },
    SaveChatGroup { group_id: GroupChatId, name: String },
    RenameChatGroup { group_id: GroupChatId, name: String },
    SetChatGroupTagline { group_id: GroupChatId, tagline: String },
    CreateChatChannel { group_id: GroupChatId, name: String, allow_voice: bool },
    RenameChatChannel { group_id: GroupChatId, chat_id: ChatRoomId, name: String },
    DeleteChatChannel { group_id: GroupChatId, chat_id: ChatRoomId },
    CreateGroupInviteLink { group_id: GroupChatId, chat_id: Option<ChatRoomId>, seconds_valid: u32 },
    LoadGroupInviteLinks { group_id: GroupChatId },
    DeleteGroupInviteLink { group_id: GroupChatId, code: String },
    ResolveGroupInvite { invite: GroupInviteRef },
    /// `expiration_secs`: how long they cannot come back.
    KickGroupMember { group_id: GroupChatId, steam_id: SteamId, expiration_secs: i32 },
    BanGroupMember { group_id: GroupChatId, steam_id: SteamId, ban: bool },
    LoadGroupBanList { group_id: GroupChatId },
    LoadGroupInvited { group_id: GroupChatId },
    /// Roles, their rights, who has them, the order of the channels, what a group tells of.
    ChangeGroup { group_id: GroupChatId, change: GroupChange },
    SetGroupPicture { group_id: GroupChatId, picture: ChatPicture },
    UpdateGroupReaction { group_id: GroupChatId, chat_id: ChatRoomId, timestamp: u32, ordinal: u32, reaction_type: i32, reaction: String, add: bool },
    /// Asks who gave a reaction in a group, for the first few of them.
    LoadReactors { group_id: GroupChatId, reaction: GroupReaction, reaction_type: i32 },
    DeleteGroupMessages { group_id: GroupChatId, chat_id: ChatRoomId, messages: Vec<(u32, u32)> },
    SetGroupNotificationPrefs { group_id: GroupChatId, unread_muted: bool, desktop_level: Option<i32> },
    SearchGroupMembers { group_id: GroupChatId, query: String },
    /// Fetch someone's profile background, frame and bio.
    LoadProfile { steam_id: SteamId },
    /// Fetch one game's inventory for an account (753/6 is the Steam
    /// inventory: cards, backgrounds, emoticons). `language` is Steam's name.
    LoadInventory { steam_id: SteamId, app_id: AppId, context_id: u64, language: String },
    /// Send a trade offer (`token` from the partner's trade URL, for non-friends).
    SendTradeOffer { partner: SteamId, token: Option<String>, message: String, give: Vec<model::TradeAsset>, take: Vec<model::TradeAsset> },
    /// Find every game that has items in an account's inventory.
    LoadInventoryApps { steam_id: SteamId },
    /// Community Market price of an item in your wallet currency. `full` also
    /// reads the order book (highest buy order, cheapest listing in cents).
    MarketPrice { app_id: AppId, hash_name: String, currency: i32, country: String, full: bool },
    /// The cheapest offers for many items of one game, a page of them at a time.
    /// Ends with [`Event::MarketPricesDone`], also when some were not found.
    MarketPrices { app_id: AppId, names: Vec<String>, currency: i32 },
    /// List an item on the Community Market. `receive` is what you get, in cents.
    /// Steam then asks for confirmation in the Steam Mobile app.
    SellItem { app_id: AppId, context_id: u64, asset_id: u64, amount: u64, receive: u64 },
    LoadMyListings,
    /// Your profile's editable details, privacy, owned items, themes, and featured badge.
    LoadProfileEdit { language: String },
    SaveProfileInfo(Box<model::ProfileEdit>),
    SaveProfilePrivacy(model::ProfilePrivacy),
    /// Upload a picture file as your avatar.
    UploadAvatar { path: std::path::PathBuf },
    /// Equip a profile item (0 background, 1 mini profile background, 2 avatar
    /// frame, 3 animated avatar); `id` 0 takes it off.
    EquipProfileItem { kind: u8, id: u64 },
    /// Steam's "Full Screen" vs "Original Size" flag for an equipped background.
    SetBackgroundFullScreen { id: u64, full: bool },
    /// Feature a community badge on your profile (0 takes it off).
    SetFavoriteBadge { badge: u32 },
    SetProfileTheme(String),
    /// Countries, a country's states, or a state's cities.
    LoadLocations { country: Option<String>, state: Option<String> },
    /// Your library collections from Steam (Favorites, Hidden, your own).
    LoadSteamCollections,
    /// Write library collections to Steam: `save` are created or replaced
    /// (by Steam id), `delete` removed.
    SaveSteamCollections { save: Vec<collections::Change>, delete: Vec<String> },
    /// Games of the library that people with the same taste like, without those in `ignore`.
    LoadPlayNext { ignore: Vec<AppId> },
    /// Comments on a profile (newest first), from `start`.
    LoadComments { steam_id: SteamId, start: u32 },
    /// A profile's showcases (favorite game, group, artwork…). `language` is Steam's name.
    LoadShowcases { steam_id: SteamId, language: String },
    /// Steam's profile page: right column, top friends, recent activity.
    LoadProfilePage { steam_id: SteamId, language: String },
    /// A profile's previous names.
    LoadAliases { steam_id: SteamId },
    /// The SteamID behind a custom profile URL (steamcommunity.com/id/<vanity>).
    ResolveProfileUrl { vanity: String },
    /// Clear your own previous names.
    ClearAliases,
    /// Leave a comment on a profile.
    PostComment { steam_id: SteamId, text: String },
    /// Delete a comment (on your profile, or one you wrote).
    DeleteComment { steam_id: SteamId, comment_id: u64 },
    /// Its level and a page (from 1) of its badges. `language` is Steam's name.
    LoadBadges { steam_id: SteamId, language: String, order: model::BadgeOrder, page: u32 },
    /// A page (1-based) of a profile's reviews.
    LoadReviews { steam_id: SteamId, page: u32 },
    /// A game's reviews (Steam language name or "all"). `cursor`: the next
    /// page after the ones loaded (`AppReviews::cursor`); `None` for the first.
    LoadAppReviews { app_id: AppId, language: String, cursor: Option<String>, filter: model::ReviewFilter },
    /// Your store discovery queue (`rebuild` skips the current one and asks Steam for a fresh dozen).
    LoadDiscoveryQueue { country: String, rebuild: bool },
    /// Load your Steam Points Shop balance.
    LoadPointsBalance,
    /// What the account has of the community items of these games.
    LoadOwnedItems { apps: Vec<AppId> },
    /// The games whose emoticons and backgrounds the account may buy with points.
    LoadRewardApps,
    /// Spend points: only for a click of the user on the price.
    BuyReward(once::Order),
    /// Whether a sale gives an item away today. `language` is Steam's name.
    LoadGift { language: String },
    /// Take it: only for a click of the user.
    TakeGift { language: String },
    /// Use an item of the Points Shop that the account has. `class`: [`store::points::class`].
    EquipReward { class: u32, app_id: AppId, id: u64 },
    /// Mark a game in your discovery queue as seen ("Next in queue").
    SkipDiscoveryQueueItem { app_id: AppId },
    /// "Not interested" (or undo it) on a store game.
    IgnoreApp { app_id: AppId, ignore: bool },
    /// Follow or unfollow a game's store hub.
    FollowApp { app_id: AppId, follow: bool },
    /// Mark games as private (nobody else sees them or that you play them),
    /// or take the mark off.
    SetAppsPrivate { app_ids: Vec<AppId>, private: bool },
    /// Your own review of a game, if any.
    LoadMyReview { app_id: AppId },
    /// Write or replace your review of a game.
    PostReview { app_id: AppId, text: String, recommended: bool, public: bool, allow_comments: bool, language: String },
    DeleteReview { app_id: AppId },
    /// What your friends wrote about a game.
    LoadFriendReviews { app_id: AppId },
    /// Vote on somebody's review: only for a click of the user.
    VoteReview { review: u64, vote: model::ReviewVote },
    /// The store's personal picks (discovery queues, friends, tags).
    LoadStoreRecommendations { language: String },
    /// The groups a profile belongs to.
    LoadGroups { steam_id: SteamId },
    /// A game's trading-card collection on a profile (`foil`: the foil set).
    LoadCardSet { steam_id: SteamId, app_id: AppId, foil: bool, language: String },
    /// Make the cards of your set into its badge: only for a click of the user.
    CraftBadge { app_id: AppId, foil: bool, craft: model::Craft },
    LoadNotifications,
    /// Mark notifications as read (empty = all).
    MarkNotificationsRead { ids: Vec<u64> },
    /// Change where each kind of notification shows (the whole list).
    SetNotifyPrefs(model::NotifyPrefs),
    /// Which emails the account refuses.
    LoadEmailOptOut,
    SetEmailOptOut(model::EmailOptOut),
    /// Your Steam Support requests.
    LoadSupportTickets,
    /// The messages in one support request.
    LoadSupportTicket { id: String, url: String },
    /// Steam Guard, authenticator, phone, remembered devices (read only).
    LoadAccountSecurity,
    /// The computers, phones and browsers signed in to the account.
    LoadDevices,
    /// Sign one of them out, by its [`model::SignedInDevice::id`].
    SignOutDevice { id: u64 },
    /// Watch the Steam broadcast of somebody, who is asked first if need be.
    /// Answered with [`Event::Broadcast`], also more than once. `None` stops.
    WatchBroadcast(Option<SteamId>),
    /// A page that shows the other computers of the account is open. Send it
    /// again now and then while it stays open: only what is due goes to Steam.
    LoadRemotePcs,
    /// Ask one of them ([`client_comm::Pc::id`]) for something, once. Answered
    /// with [`Event::RemotePcAsked`].
    AskRemotePc { pc: u64, ask: client_comm::Ask },
    /// Purchase history: the first page, or the next after `cursor`.
    LoadPurchases { language: String, cursor: Option<String> },
    /// Licenses and product key activations.
    LoadLicenses { language: String },
    /// Your Steam Family and its shared library.
    LoadFamily { language: String },
    /// Create a new Steam Family with you as its first adult member.
    CreateFamily { name: String, language: String },
    /// Rename your Steam Family (adult role required).
    RenameFamily { family_id: u64, name: String, language: String },
    /// Invite a Steam user to your family.
    InviteToFamily { family_id: u64, steam_id: SteamId, role: model::FamilyRole, language: String },
    /// Cancel a pending outgoing invite, or decline an incoming invite (`steam_id == me`).
    CancelFamilyInvite { family_id: u64, steam_id: SteamId, language: String },
    /// Resend a pending family invitation.
    ResendFamilyInvite { family_id: u64, steam_id: SteamId },
    /// Accept a pending invitation and join a Steam Family.
    JoinFamily { family_id: u64, language: String },
    /// Finish joining with the code that Steam has sent by email.
    ConfirmJoinFamily { family_id: u64, invite_id: u64, code: u64, language: String },
    /// Remove a member from the family, or leave the family (`steam_id == me`).
    RemoveFromFamily { family_id: u64, steam_id: SteamId, language: String },
    /// Delete a Steam Family (adult role required).
    DeleteFamily { family_id: u64, language: String },
    /// Play `lender`'s copy of a family-shared game.
    SetPreferredLender { request_id: u64, family_id: u64, app_id: AppId, lender: SteamId },
    CancelListing { listing_id: u64 },
    CancelBuyOrder { order_id: u64 },
    /// Fetch the games on someone's profile with their playtime.
    LoadPlayerGames { steam_id: SteamId, language: String },
    /// Fetch every app in a friend's library, for the filters of the library:
    /// also free games never played and apps that Steam has not looked at yet,
    /// which a profile leaves out.
    LoadFriendApps { steam_id: SteamId },
    /// Your achievement progress (unlocked / total) for these games.
    LoadAchievementProgress { app_ids: Vec<AppId> },
    /// A game's achievements with which ones you've unlocked.
    LoadAchievements { app_id: AppId, language: String },
    /// A game's page is open: load what it shows ([`game_page`]) and the
    /// game's achievements. Send it again now and then while the page stays
    /// open: only what is no longer fresh goes to Steam.
    LoadGamePage { app_id: AppId, language: String },
    /// Only your friends in the game, for its store page. Answers like the
    /// command above, with [`game_page::Part::Friends`].
    LoadFriendsOfGame { app_id: AppId },
    /// More of a game's activity (`before`: [`game_page::GameActivity::older`]).
    /// Ignored while the same page is on its way. [`game_page::GamePage::more`]
    /// says how it goes: a view that sends this by itself while the end of the
    /// list is visible has to stop at `Failed`, or it asks on every frame.
    LoadGameActivity { app_id: AppId, language: String, before: u64 },
    CheckAchievementUnlocks { app_id: AppId, language: String, since: u64, seen: Vec<u32> },
    /// Ask for the product key of an owned game. Answered with [`Event::CdKey`].
    LoadCdKey { app_id: AppId, key: model::CdKey },
    /// Ask for the text of an agreement. Answered with [`Event::AgreementText`].
    LoadAgreement { url: String, language: String },
    /// The player accepted an agreement of a game.
    AcceptAgreement { id: String, version: u32 },
    /// Redeem a product key (CD key).
    ActivateKey { key: String },
    /// Install or update a game (queued; one download runs at a time).
    Install(download::InstallRequest),
    PauseDownload { app_id: AppId },
    /// Go on after a pause that Aurora made by itself. For the player it is
    /// `StartDownload`: what was asked for doesn't wait for any hours.
    ResumeDownload { app_id: AppId },
    CancelDownload { app_id: AppId },
    /// Delete an installed Proton, runtime or the redistributables.
    RemoveTool { tool: model::InstalledGame },
    /// Put the queued downloads in this order (games left out keep their
    /// place after the ones listed). The running download isn't touched.
    /// `moved`: the one that the player has given another place.
    ReorderDownloads { order: Vec<AppId>, moved: AppId },
    /// Start this queued game at once, or go on with the one that is paused. Another
    /// one that is downloading comes next, and goes on from what it has. Ends
    /// a pause of all downloads.
    StartDownload { app_id: AppId },
    /// Pause all downloads, or let them go on: while they are paused the
    /// queue doesn't move either.
    HoldDownloads(bool),
    /// Forget these finished or failed downloads.
    ClearDownloads(Vec<AppId>),
    /// Whether downloads may resume by themselves on startup ("Automatic
    /// updates"), and whether updates that Aurora has queued by itself may run.
    /// Sent at launch and whenever the setting changes.
    SetAutoDownloads(bool),
    /// When these updates may run otherwise.
    UpdateRules(download::UpdateRules),
    /// Measure every download region from this PC.
    ProbeRegions,
    /// Download from this Steam region (`None` = automatic), or prefer one
    /// content host (a partner CDN such as Akamai).
    DownloadRegion { cell_id: Option<u32>, host: Option<String> },
    /// Speed limit (KB/s, 0 = none) and parallel chunk downloads.
    DownloadLimits { limit_kbps: u64, concurrency: u32 },
    /// Browse a game's Workshop. `query_type` is Steam's
    /// EPublishedFileQueryType (0 top rated, 1 newest, 3 trending, 9 most subscribed, 12 text search).
    WorkshopQuery { request_id: u64, app_id: AppId, query_type: u32, page: u32, search: String, days: u32, tags: Vec<String> },
    WorkshopSubscribe { app_id: AppId, file_id: u64 },
    /// Change many subscriptions of a game at once. The files of items that the
    /// account leaves are deleted, once Steam has agreed.
    WorkshopChange { app_id: AppId, change: workshop::Change },
    /// The items of a game's Workshop that the account subscribes to:
    /// [`Event::Subscriptions`].
    LoadSubscriptions { app_id: AppId, language: String },
    /// The player turned items off or on, or put them in another order
    /// ([`local::subscriptions`]): a running game is told.
    SubscriptionsSaved { app_id: AppId },
    /// Check an installed game's files against Steam's manifests, shown on
    /// the Downloads page like Steam's "Verify integrity of game files".
    VerifyGame { game: model::InstalledGame, steam_root: PathBuf },
    CancelVerify { app_id: AppId },
    /// Move an installed game (and its manifest / workshop content) to another library folder.
    MoveGame { game: model::InstalledGame, dest_library: PathBuf },
    CancelMove { app_id: AppId },
    /// Look now which games have closed that an earlier Aurora left running, and
    /// send their saves: somebody waits for them.
    LookAtLeftGames,
    /// Finish or undo the moves in these libraries that were cut off when Aurora
    /// or the computer stopped. Each one ends with [`Event::MoveFinished`].
    SettleMoves { libraries: Vec<PathBuf> },
    /// The answer to [`Event::SavesElsewhere`]: move them to the library of the
    /// game first. [`Event::SavesBrought`] follows, or a failed move.
    BringSaves { app_id: AppId, install_dir: PathBuf, from: PathBuf, args: LaunchArgs },
    /// Back up an installed game's manifest and files into `dest_dir`.
    BackupGame { game: model::InstalledGame, dest_dir: PathBuf },
    CancelBackup { app_id: AppId },
    /// Restore a game backup (Aurora or standard Steam `.acf` backup) into `dest_library`.
    RestoreGame { backup_dir: PathBuf, dest_library: PathBuf },
    CancelRestore,
    /// Add a free-to-play game to the account, like Steam's "Play Game" /
    /// "Add to Library" on a free game's store page.
    RequestFreeLicense { app_id: AppId },
    /// Take a game off the account for good: only for a click of the user.
    GiveUpGame { app_id: AppId },
    /// Download every subscribed Workshop item of an installed game that
    /// is missing or outdated (also done before each launch, like Steam).
    SyncWorkshop { app_id: AppId },
    /// Inspect Steam Input controller configurations (local + Workshop + official) for a game.
    InspectInputConfig { key: LayoutRequest, install_dir: PathBuf },
    QueryControllerLayouts { key: LayoutRequest, cursor: Option<CommunityCursor> },
    DownloadControllerLayout { key: LayoutRequest, id: u64 },
    /// The game's own Workshop tag groups (for filters).
    LoadWorkshopTags { app_id: AppId, language: String },
    LoadWishlist,
    /// The wishlist of somebody else.
    LoadUserWishlist { steam_id: SteamId },
    WishlistAdd { app_id: AppId },
    WishlistRemove { app_id: AppId },
    /// Put wishlisted `app_id` at `to` (0-based in "Your rank" order).
    WishlistMove { app_id: AppId, to: usize },
    /// Something may have been paid in the web window: ask again for the cart, the
    /// wallet and the wishlist. A few seconds later, as such news comes in bursts.
    MaybePaid,
    /// Pages of Steam's website were left: ask again for what the account may have
    /// changed there and Aurora shows as well. That is the cart, the wallet, the
    /// wishlist, the followed games and `profiles`. Steam tells about friends by itself.
    /// [`Event::WebPageLeft`] follows for those who have asked for more.
    WebPageLeft { profiles: Vec<SteamId>, language: String },
    LoadCart,
    /// Add a package to the cart, optionally as a gift for a friend.
    /// Add a copy to the cart: for this account, or as a gift (optionally
    /// already for a friend).
    CartAdd { article: model::Article, gift: bool, gift_to: Option<SteamId> },
    /// Switch a cart line between "For my account" and "This is a gift"
    /// (optionally for a friend), like the dropdown in Steam's cart.
    CartModify { line_item_id: u64, gift: bool, gift_to: Option<SteamId> },
    CartRemove { line_item_id: u64 },
    /// Community pages: Workshop items, guides, discussions, hub, achievements.
    Hub(hub::Request),
    /// Your screenshots on Steam: list, upload, delete.
    Screenshots(screenshots::Request),
    /// What Steam recorded on this computer, and clips of it.
    Recordings(recordings::Request),
    /// A page of steamcommunity.com that Aurora draws itself: Workshop, Market, forums.
    WebPage(web_pages::Request),
    /// Show a page of Steam's website in a window of Aurora, signed in.
    OpenWebPage(web_window::WebPage),
    /// Show a page of Steam's website inside Aurora's own window, signed in.
    OpenWebView { door: web_view::Door, page: web_window::WebPage },
    /// Voice chat: calls, its settings and the microphone test.
    Voice(model::voice::VoiceOp),
    /// End Family View with its PIN, until the next start or [`Command::LockParental`].
    UnlockParental(model::Secret),
    LockParental,
    /// The limits of the account could not be read: try again.
    ReadParental,
    /// Ask the adults of the family to open a part of Steam.
    AskForFeature(model::parental::Feature),
    /// Ask them for more time to play today.
    AskForPlaytime,
    /// What the family plays, and what its children have asked for.
    LoadFamilyActivity { family_id: u64, language: String },
    LogOut,
}

impl std::fmt::Debug for Command {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Command::LoginPassword { account, .. } => f.debug_struct("LoginPassword").field("account", account).field("password", &"[REDACTED]").finish(),
            Command::LoginQr => f.write_str("LoginQr"),
            Command::LoginSaved { account } => f.debug_struct("LoginSaved").field("account", account).finish(),
            Command::StartOffline { account } => f.debug_struct("StartOffline").field("account", account).finish(),
            Command::GoOnline => f.write_str("GoOnline"),
            Command::GoOffline => f.write_str("GoOffline"),
            Command::SubmitCode(_) => f.debug_tuple("SubmitCode").field(&"[REDACTED]").finish(),
            Command::CancelLogin => f.write_str("CancelLogin"),
            Command::ForgetAccount { account } => f.debug_struct("ForgetAccount").field("account", account).finish(),
            Command::SetPersonaState(s) => f.debug_tuple("SetPersonaState").field(s).finish(),
            Command::Launch { app_id, install_dir, args } => f.debug_struct("Launch").field("app_id", app_id).field("install_dir", install_dir).field("args", args).finish(),
            Command::LaunchWithoutCloud { app_id, install_dir, args } => f.debug_struct("LaunchWithoutCloud").field("app_id", app_id).field("install_dir", install_dir).field("args", args).finish(),
            Command::SkipShaderCompile { app_id } => f.debug_struct("SkipShaderCompile").field("app_id", app_id).finish(),
            Command::CloudSettings { steam_root, disabled } => f.debug_struct("CloudSettings").field("steam_root", steam_root).field("disabled", disabled).finish(),
            Command::CloudSync { app_id, install_dir, mode, keep, then_launch } => f.debug_struct("CloudSync").field("app_id", app_id).field("install_dir", install_dir).field("mode", mode).field("keep", keep).field("then_launch", then_launch).finish(),
            Command::CloudDelete { app_id, install_dir, names } => f.debug_struct("CloudDelete").field("app_id", app_id).field("install_dir", install_dir).field("names", names).finish(),
            Command::HandOver(errand) => f.debug_tuple("HandOver").field(errand).finish(),
            Command::NameApps(apps) => f.debug_tuple("NameApps").field(apps).finish(),
            Command::StopGame { app_id } => f.debug_struct("StopGame").field("app_id", app_id).finish(),
            Command::AttachGame { app_id, install_dir } => f.debug_struct("AttachGame").field("app_id", app_id).field("install_dir", install_dir).finish(),
            Command::JoinRunningGame { app_id, friend, connect } => f.debug_struct("JoinRunningGame").field("app_id", app_id).field("friend", friend).field("connect", connect).finish(),
            Command::SendMessage { to, text } => f.debug_struct("SendMessage").field("to", to).field("text", text).finish(),
            Command::UpdateFriendReaction { friend, timestamp, ordinal, reaction_type, reaction, add } => f.debug_struct("UpdateFriendReaction").field("friend", friend).field("timestamp", timestamp).field("ordinal", ordinal).field("reaction_type", reaction_type).field("reaction", reaction).field("add", add).finish(),
            Command::LoadEmoticons => f.write_str("LoadEmoticons"),
            Command::SendChatPicture { id, recipient, picture, spoiler } => f.debug_struct("SendChatPicture").field("id", id).field("recipient", recipient).field("picture", picture).field("spoiler", spoiler).finish(),
            Command::ReportMessage { id, to, from, timestamp, ordinal, reason, .. } => {
                f.debug_struct("ReportMessage").field("id", id).field("to", to).field("from", from).field("timestamp", timestamp).field("ordinal", ordinal).field("reason", reason).finish_non_exhaustive()
            }
            Command::FindProfile { .. } => f.write_str("FindProfile"),
            Command::SearchPeople { page, .. } => f.debug_struct("SearchPeople").field("page", page).finish_non_exhaustive(),
            Command::LoadFriendInvite { create } => f.debug_struct("LoadFriendInvite").field("create", create).finish(),
            Command::RedeemFriendInvite { steam_id, .. } => f.debug_struct("RedeemFriendInvite").field("steam_id", steam_id).finish_non_exhaustive(),
            Command::LoadTradeOfferUrl => f.write_str("LoadTradeOfferUrl"),
            Command::InviteToLobby { app_id, lobby, friend } => f.debug_struct("InviteToLobby").field("app_id", app_id).field("lobby", lobby).field("friend", friend).finish(),
            Command::AddFriend { steam_id } => f.debug_struct("AddFriend").field("steam_id", steam_id).finish(),
            Command::RemoveFriend { steam_id } => f.debug_struct("RemoveFriend").field("steam_id", steam_id).finish(),
            Command::SetNickname { steam_id, nickname } => f.debug_struct("SetNickname").field("steam_id", steam_id).field("nickname", nickname).finish(),
            Command::CreateFriendCategory { name, friends } => f.debug_struct("CreateFriendCategory").field("name", name).field("friends", friends).finish(),
            Command::EditFriendCategory { id, name, add, remove } => {
                f.debug_struct("EditFriendCategory").field("id", id).field("name", name).field("add", add).field("remove", remove).finish()
            }
            Command::DeleteFriendCategory { id } => f.debug_struct("DeleteFriendCategory").field("id", id).finish(),
            Command::BlockFriend { steam_id, block } => f.debug_struct("BlockFriend").field("steam_id", steam_id).field("block", block).finish(),
            Command::QueryServer { addr } => f.debug_struct("QueryServer").field("addr", addr).finish(),
            Command::BrowseGameServers { request_id, filter, max } => f.debug_struct("BrowseGameServers").field("request_id", request_id).field("filter", filter).field("max", max).finish(),
            Command::DiscoverLanServers { request_id } => f.debug_struct("DiscoverLanServers").field("request_id", request_id).finish(),
            Command::QueryServerDetails { addr } => f.debug_struct("QueryServerDetails").field("addr", addr).finish(),
            Command::LoadRecentPlayers => f.write_str("LoadRecentPlayers"),
            Command::Typing { to } => f.debug_struct("Typing").field("to", to).finish(),
            Command::LoadHistory { friend } => f.debug_struct("LoadHistory").field("friend", friend).finish(),
            Command::LoadChatGroups => f.write_str("LoadChatGroups"),
            Command::OpenChatGroup { group_id } => f.debug_struct("OpenChatGroup").field("group_id", group_id).finish(),
            Command::LoadGroupHistory { group_id, chat_id, before } => f.debug_struct("LoadGroupHistory").field("group_id", group_id).field("chat_id", chat_id).field("before", before).finish(),
            Command::SendGroupMessage { group_id, chat_id, text } => f.debug_struct("SendGroupMessage").field("group_id", group_id).field("chat_id", chat_id).field("text", text).finish(),
            Command::AckGroupMessage { group_id, chat_id, timestamp } => f.debug_struct("AckGroupMessage").field("group_id", group_id).field("chat_id", chat_id).field("timestamp", timestamp).finish(),
            Command::CreateChatGroup { name, invitees } => f.debug_struct("CreateChatGroup").field("name", name).field("invitees", invitees).finish(),
            Command::InviteToChatGroup { group_id, chat_id, friend } => f.debug_struct("InviteToChatGroup").field("group_id", group_id).field("chat_id", chat_id).field("friend", friend).finish(),
            Command::JoinClanChat { clan } => f.debug_struct("JoinClanChat").field("clan", clan).finish(),
            Command::JoinChatGroup { group_id, chat_id, invite_code } => f.debug_struct("JoinChatGroup").field("group_id", group_id).field("chat_id", chat_id).field("invite_code", invite_code).finish(),
            Command::LeaveChatGroup { group_id } => f.debug_struct("LeaveChatGroup").field("group_id", group_id).finish(),
            Command::SaveChatGroup { group_id, name } => f.debug_struct("SaveChatGroup").field("group_id", group_id).field("name", name).finish(),
            Command::RenameChatGroup { group_id, name } => f.debug_struct("RenameChatGroup").field("group_id", group_id).field("name", name).finish(),
            Command::SetChatGroupTagline { group_id, tagline } => f.debug_struct("SetChatGroupTagline").field("group_id", group_id).field("tagline", tagline).finish(),
            Command::CreateChatChannel { group_id, name, allow_voice } => f.debug_struct("CreateChatChannel").field("group_id", group_id).field("name", name).field("allow_voice", allow_voice).finish(),
            Command::RenameChatChannel { group_id, chat_id, name } => f.debug_struct("RenameChatChannel").field("group_id", group_id).field("chat_id", chat_id).field("name", name).finish(),
            Command::DeleteChatChannel { group_id, chat_id } => f.debug_struct("DeleteChatChannel").field("group_id", group_id).field("chat_id", chat_id).finish(),
            Command::CreateGroupInviteLink { group_id, chat_id, seconds_valid } => f.debug_struct("CreateGroupInviteLink").field("group_id", group_id).field("chat_id", chat_id).field("seconds_valid", seconds_valid).finish(),
            Command::LoadGroupInviteLinks { group_id } => f.debug_struct("LoadGroupInviteLinks").field("group_id", group_id).finish(),
            Command::DeleteGroupInviteLink { group_id, code } => f.debug_struct("DeleteGroupInviteLink").field("group_id", group_id).field("code", code).finish(),
            Command::ResolveGroupInvite { invite } => f.debug_struct("ResolveGroupInvite").field("invite", invite).finish(),
            Command::KickGroupMember { group_id, steam_id, expiration_secs } => f.debug_struct("KickGroupMember").field("group_id", group_id).field("steam_id", steam_id).field("expiration_secs", expiration_secs).finish(),
            Command::BanGroupMember { group_id, steam_id, ban } => f.debug_struct("BanGroupMember").field("group_id", group_id).field("steam_id", steam_id).field("ban", ban).finish(),
            Command::LoadGroupBanList { group_id } => f.debug_struct("LoadGroupBanList").field("group_id", group_id).finish(),
            Command::LoadGroupInvited { group_id } => f.debug_struct("LoadGroupInvited").field("group_id", group_id).finish(),
            Command::ChangeGroup { group_id, change } => f.debug_struct("ChangeGroup").field("group_id", group_id).field("change", change).finish(),
            Command::SetGroupPicture { group_id, picture } => f.debug_struct("SetGroupPicture").field("group_id", group_id).field("picture", picture).finish(),
            Command::UpdateGroupReaction { group_id, chat_id, timestamp, ordinal, reaction_type, reaction, add } => f.debug_struct("UpdateGroupReaction").field("group_id", group_id).field("chat_id", chat_id).field("timestamp", timestamp).field("ordinal", ordinal).field("reaction_type", reaction_type).field("reaction", reaction).field("add", add).finish(),
            Command::LoadReactors { group_id, reaction, reaction_type } => f.debug_struct("LoadReactors").field("group_id", group_id).field("reaction", reaction).field("reaction_type", reaction_type).finish(),
            Command::DeleteGroupMessages { group_id, chat_id, messages } => f.debug_struct("DeleteGroupMessages").field("group_id", group_id).field("chat_id", chat_id).field("messages", messages).finish(),
            Command::SetGroupNotificationPrefs { group_id, unread_muted, desktop_level } => f.debug_struct("SetGroupNotificationPrefs").field("group_id", group_id).field("unread_muted", unread_muted).field("desktop_level", desktop_level).finish(),
            Command::SearchGroupMembers { group_id, query } => f.debug_struct("SearchGroupMembers").field("group_id", group_id).field("query", query).finish(),
            Command::LoadProfile { steam_id } => f.debug_struct("LoadProfile").field("steam_id", steam_id).finish(),
            Command::LoadInventory { steam_id, app_id, context_id, language } => f.debug_struct("LoadInventory").field("steam_id", steam_id).field("app_id", app_id).field("context_id", context_id).field("language", language).finish(),
            Command::SendTradeOffer { partner, token, message, give, take } => f.debug_struct("SendTradeOffer").field("partner", partner).field("token", &token.as_ref().map(|_| "[REDACTED]")).field("message", message).field("give", give).field("take", take).finish(),
            Command::LoadInventoryApps { steam_id } => f.debug_struct("LoadInventoryApps").field("steam_id", steam_id).finish(),
            Command::MarketPrices { app_id, names, currency } => f.debug_struct("MarketPrices").field("app_id", app_id).field("names", names).field("currency", currency).finish(),
            Command::MarketPrice { app_id, hash_name, currency, country, full } => f.debug_struct("MarketPrice").field("app_id", app_id).field("hash_name", hash_name).field("currency", currency).field("country", country).field("full", full).finish(),
            Command::SellItem { app_id, context_id, asset_id, amount, receive } => f.debug_struct("SellItem").field("app_id", app_id).field("context_id", context_id).field("asset_id", asset_id).field("amount", amount).field("receive", receive).finish(),
            Command::LoadMyListings => f.write_str("LoadMyListings"),
            Command::LoadProfileEdit { language } => f.debug_struct("LoadProfileEdit").field("language", language).finish(),
            Command::SaveProfileInfo(_) => f.write_str("SaveProfileInfo"),
            Command::SaveProfilePrivacy(p) => f.debug_tuple("SaveProfilePrivacy").field(p).finish(),
            Command::UploadAvatar { path } => f.debug_struct("UploadAvatar").field("path", path).finish(),
            Command::EquipProfileItem { kind, id } => f.debug_struct("EquipProfileItem").field("kind", kind).field("id", id).finish(),
            Command::SetBackgroundFullScreen { id, full } => f.debug_struct("SetBackgroundFullScreen").field("id", id).field("full", full).finish(),
            Command::SetFavoriteBadge { badge } => f.debug_struct("SetFavoriteBadge").field("badge", badge).finish(),
            Command::SetProfileTheme(t) => f.debug_tuple("SetProfileTheme").field(t).finish(),
            Command::LoadLocations { country, state } => f.debug_struct("LoadLocations").field("country", country).field("state", state).finish(),
            Command::LoadSteamCollections => f.write_str("LoadSteamCollections"),
            Command::LoadPlayNext { ignore } => f.debug_struct("LoadPlayNext").field("ignore", ignore).finish(),
            Command::SaveSteamCollections { save, delete } => f.debug_struct("SaveSteamCollections").field("save", save).field("delete", delete).finish(),
            Command::LoadComments { steam_id, start } => f.debug_struct("LoadComments").field("steam_id", steam_id).field("start", start).finish(),
            Command::LoadShowcases { steam_id, language } => f.debug_struct("LoadShowcases").field("steam_id", steam_id).field("language", language).finish(),
            Command::LoadProfilePage { steam_id, language } => f.debug_struct("LoadProfilePage").field("steam_id", steam_id).field("language", language).finish(),
            Command::LoadAliases { steam_id } => f.debug_struct("LoadAliases").field("steam_id", steam_id).finish(),
            Command::ResolveProfileUrl { vanity } => f.debug_struct("ResolveProfileUrl").field("vanity", vanity).finish(),
            Command::ClearAliases => f.write_str("ClearAliases"),
            Command::PostComment { steam_id, text } => f.debug_struct("PostComment").field("steam_id", steam_id).field("text", text).finish(),
            Command::DeleteComment { steam_id, comment_id } => f.debug_struct("DeleteComment").field("steam_id", steam_id).field("comment_id", comment_id).finish(),
            Command::LoadBadges { steam_id, language, order, page } => f.debug_struct("LoadBadges").field("steam_id", steam_id).field("language", language).field("order", order).field("page", page).finish(),
            Command::LoadReviews { steam_id, page } => f.debug_struct("LoadReviews").field("steam_id", steam_id).field("page", page).finish(),
            Command::LoadAppReviews { app_id, language, cursor, filter } => {
                f.debug_struct("LoadAppReviews").field("app_id", app_id).field("language", language).field("cursor", cursor).field("filter", filter).finish()
            }
            Command::LoadDiscoveryQueue { country, rebuild } => f.debug_struct("LoadDiscoveryQueue").field("country", country).field("rebuild", rebuild).finish(),
            Command::LoadPointsBalance => write!(f, "LoadPointsBalance"),
            Command::LoadOwnedItems { apps } => f.debug_struct("LoadOwnedItems").field("apps", apps).finish(),
            Command::LoadRewardApps => f.write_str("LoadRewardApps"),
            Command::BuyReward(order) => f.debug_tuple("BuyReward").field(order).finish(),
            Command::LoadGift { language } => f.debug_struct("LoadGift").field("language", language).finish(),
            Command::TakeGift { language } => f.debug_struct("TakeGift").field("language", language).finish(),
            Command::EquipReward { class, app_id, id } => f.debug_struct("EquipReward").field("class", class).field("app_id", app_id).field("id", id).finish(),
            Command::SkipDiscoveryQueueItem { app_id } => f.debug_struct("SkipDiscoveryQueueItem").field("app_id", app_id).finish(),
            Command::IgnoreApp { app_id, ignore } => f.debug_struct("IgnoreApp").field("app_id", app_id).field("ignore", ignore).finish(),
            Command::FollowApp { app_id, follow } => f.debug_struct("FollowApp").field("app_id", app_id).field("follow", follow).finish(),
            Command::SetAppsPrivate { app_ids, private } => f.debug_struct("SetAppsPrivate").field("app_ids", app_ids).field("private", private).finish(),
            Command::LoadMyReview { app_id } => f.debug_struct("LoadMyReview").field("app_id", app_id).finish(),
            Command::PostReview { app_id, text, recommended, public, allow_comments, language } => f.debug_struct("PostReview").field("app_id", app_id).field("text", text).field("recommended", recommended).field("public", public).field("allow_comments", allow_comments).field("language", language).finish(),
            Command::DeleteReview { app_id } => f.debug_struct("DeleteReview").field("app_id", app_id).finish(),
            Command::LoadFriendReviews { app_id } => f.debug_struct("LoadFriendReviews").field("app_id", app_id).finish(),
            Command::VoteReview { review, vote } => f.debug_struct("VoteReview").field("review", review).field("vote", vote).finish(),
            Command::LoadStoreRecommendations { language } => f.debug_struct("LoadStoreRecommendations").field("language", language).finish(),
            Command::LoadGroups { steam_id } => f.debug_struct("LoadGroups").field("steam_id", steam_id).finish(),
            Command::LoadCardSet { steam_id, app_id, foil, language } => f.debug_struct("LoadCardSet").field("steam_id", steam_id).field("app_id", app_id).field("foil", foil).field("language", language).finish(),
            Command::CraftBadge { app_id, foil, craft } => f.debug_struct("CraftBadge").field("app_id", app_id).field("foil", foil).field("craft", craft).finish(),
            Command::LoadNotifications => f.write_str("LoadNotifications"),
            Command::MarkNotificationsRead { ids } => f.debug_struct("MarkNotificationsRead").field("ids", ids).finish(),
            Command::SetNotifyPrefs(prefs) => f.debug_tuple("SetNotifyPrefs").field(prefs).finish(),
            Command::LoadEmailOptOut => f.write_str("LoadEmailOptOut"),
            Command::SetEmailOptOut(out) => f.debug_tuple("SetEmailOptOut").field(out).finish(),
            Command::LoadSupportTickets => f.write_str("LoadSupportTickets"),
            Command::LoadSupportTicket { id, url } => f.debug_struct("LoadSupportTicket").field("id", id).field("url", url).finish(),
            Command::LoadAccountSecurity => f.write_str("LoadAccountSecurity"),
            Command::LoadDevices => f.write_str("LoadDevices"),
            Command::LoadAgreement { url, language } => f.debug_struct("LoadAgreement").field("url", url).field("language", language).finish(),
            Command::AcceptAgreement { id, version } => f.debug_struct("AcceptAgreement").field("id", id).field("version", version).finish(),
            Command::LoadCdKey { app_id, .. } => f.debug_struct("LoadCdKey").field("app_id", app_id).finish_non_exhaustive(),
            Command::WatchBroadcast(who) => f.debug_tuple("WatchBroadcast").field(who).finish(),
            Command::SignOutDevice { id } => f.debug_struct("SignOutDevice").field("id", id).finish(),
            Command::LoadRemotePcs => f.write_str("LoadRemotePcs"),
            Command::AskRemotePc { pc, ask } => f.debug_struct("AskRemotePc").field("pc", pc).field("ask", ask).finish(),
            Command::LoadPurchases { language, cursor } => f.debug_struct("LoadPurchases").field("language", language).field("cursor", cursor).finish(),
            Command::LoadLicenses { language } => f.debug_struct("LoadLicenses").field("language", language).finish(),
            Command::LoadFamily { language } => f.debug_struct("LoadFamily").field("language", language).finish(),
            Command::CreateFamily { name, language } => f.debug_struct("CreateFamily").field("name", name).field("language", language).finish(),
            Command::RenameFamily { family_id, name, language } => f.debug_struct("RenameFamily").field("family_id", family_id).field("name", name).field("language", language).finish(),
            Command::InviteToFamily { family_id, steam_id, role, language } => {
                f.debug_struct("InviteToFamily").field("family_id", family_id).field("steam_id", steam_id).field("role", role).field("language", language).finish()
            }
            Command::CancelFamilyInvite { family_id, steam_id, language } => {
                f.debug_struct("CancelFamilyInvite").field("family_id", family_id).field("steam_id", steam_id).field("language", language).finish()
            }
            Command::ResendFamilyInvite { family_id, steam_id } => f.debug_struct("ResendFamilyInvite").field("family_id", family_id).field("steam_id", steam_id).finish(),
            Command::JoinFamily { family_id, language } => f.debug_struct("JoinFamily").field("family_id", family_id).field("language", language).finish(),
            Command::ConfirmJoinFamily { family_id, invite_id, .. } => f.debug_struct("ConfirmJoinFamily").field("family_id", family_id).field("invite_id", invite_id).finish_non_exhaustive(),
            Command::RemoveFromFamily { family_id, steam_id, language } => {
                f.debug_struct("RemoveFromFamily").field("family_id", family_id).field("steam_id", steam_id).field("language", language).finish()
            }
            Command::DeleteFamily { family_id, language } => f.debug_struct("DeleteFamily").field("family_id", family_id).field("language", language).finish(),
            Command::SetPreferredLender { request_id, family_id, app_id, lender } => {
                f.debug_struct("SetPreferredLender").field("request_id", request_id).field("family_id", family_id).field("app_id", app_id).field("lender", lender).finish()
            }
            Command::CancelListing { listing_id } => f.debug_struct("CancelListing").field("listing_id", listing_id).finish(),
            Command::CancelBuyOrder { order_id } => f.debug_struct("CancelBuyOrder").field("order_id", order_id).finish(),
            Command::LoadPlayerGames { steam_id, language } => f.debug_struct("LoadPlayerGames").field("steam_id", steam_id).field("language", language).finish(),
            Command::LoadFriendApps { steam_id } => f.debug_struct("LoadFriendApps").field("steam_id", steam_id).finish(),
            Command::LoadAchievementProgress { app_ids } => f.debug_struct("LoadAchievementProgress").field("app_ids", app_ids).finish(),
            Command::LoadAchievements { app_id, language } => f.debug_struct("LoadAchievements").field("app_id", app_id).field("language", language).finish(),
            Command::LoadGamePage { app_id, language } => f.debug_struct("LoadGamePage").field("app_id", app_id).field("language", language).finish(),
            Command::LoadFriendsOfGame { app_id } => f.debug_struct("LoadFriendsOfGame").field("app_id", app_id).finish(),
            Command::LoadGameActivity { app_id, language, before } => f.debug_struct("LoadGameActivity").field("app_id", app_id).field("language", language).field("before", before).finish(),
            Command::CheckAchievementUnlocks { app_id, .. } => f.debug_struct("CheckAchievementUnlocks").field("app_id", app_id).finish(),
            Command::ActivateKey { .. } => f.debug_struct("ActivateKey").field("key", &"[REDACTED]").finish(),
            Command::Install(req) => f.debug_tuple("Install").field(req).finish(),
            Command::PauseDownload { app_id } => f.debug_struct("PauseDownload").field("app_id", app_id).finish(),
            Command::ResumeDownload { app_id } => f.debug_struct("ResumeDownload").field("app_id", app_id).finish(),
            Command::CancelDownload { app_id } => f.debug_struct("CancelDownload").field("app_id", app_id).finish(),
            Command::RemoveTool { tool } => f.debug_struct("RemoveTool").field("app_id", &tool.app_id).finish(),
            Command::ReorderDownloads { order, moved } => f.debug_struct("ReorderDownloads").field("order", order).field("moved", moved).finish(),
            Command::StartDownload { app_id } => f.debug_struct("StartDownload").field("app_id", app_id).finish(),
            Command::HoldDownloads(on) => f.debug_tuple("HoldDownloads").field(on).finish(),
            Command::ClearDownloads(ids) => f.debug_tuple("ClearDownloads").field(ids).finish(),
            Command::SetAutoDownloads(on) => f.debug_tuple("SetAutoDownloads").field(on).finish(),
            Command::UpdateRules(rules) => f.debug_tuple("UpdateRules").field(rules).finish(),
            Command::ProbeRegions => f.write_str("ProbeRegions"),
            Command::DownloadRegion { cell_id, host } => f.debug_struct("DownloadRegion").field("cell_id", cell_id).field("host", host).finish(),
            Command::DownloadLimits { limit_kbps, concurrency } => f.debug_struct("DownloadLimits").field("limit_kbps", limit_kbps).field("concurrency", concurrency).finish(),
            Command::WorkshopQuery { request_id, app_id, query_type, page, search, days, tags } => f.debug_struct("WorkshopQuery").field("request_id", request_id).field("app_id", app_id).field("query_type", query_type).field("page", page).field("search", search).field("days", days).field("tags", tags).finish(),
            Command::WorkshopChange { app_id, change } => f.debug_struct("WorkshopChange").field("app_id", app_id).field("change", change).finish(),
            Command::WorkshopSubscribe { app_id, file_id } => f.debug_struct("WorkshopSubscribe").field("app_id", app_id).field("file_id", file_id).finish(),
            Command::LoadSubscriptions { app_id, language } => f.debug_struct("LoadSubscriptions").field("app_id", app_id).field("language", language).finish(),
            Command::SubscriptionsSaved { app_id } => f.debug_struct("SubscriptionsSaved").field("app_id", app_id).finish(),
            Command::VerifyGame { game, steam_root } => f.debug_struct("VerifyGame").field("game", game).field("steam_root", steam_root).finish(),
            Command::CancelVerify { app_id } => f.debug_struct("CancelVerify").field("app_id", app_id).finish(),
            Command::MoveGame { game, dest_library } => f.debug_struct("MoveGame").field("app_id", &game.app_id).field("dest_library", dest_library).finish(),
            Command::LookAtLeftGames => f.write_str("LookAtLeftGames"),
            Command::SettleMoves { libraries } => f.debug_struct("SettleMoves").field("libraries", libraries).finish(),
            Command::BringSaves { app_id, from, .. } => f.debug_struct("BringSaves").field("app_id", app_id).field("from", from).finish(),
            Command::CancelMove { app_id } => f.debug_struct("CancelMove").field("app_id", app_id).finish(),
            Command::BackupGame { game, dest_dir } => f.debug_struct("BackupGame").field("app_id", &game.app_id).field("dest_dir", dest_dir).finish(),
            Command::CancelBackup { app_id } => f.debug_struct("CancelBackup").field("app_id", app_id).finish(),
            Command::RestoreGame { backup_dir, dest_library } => f.debug_struct("RestoreGame").field("backup_dir", backup_dir).field("dest_library", dest_library).finish(),
            Command::CancelRestore => f.write_str("CancelRestore"),
            Command::RequestFreeLicense { app_id } => f.debug_struct("RequestFreeLicense").field("app_id", app_id).finish(),
            Command::GiveUpGame { app_id } => f.debug_struct("GiveUpGame").field("app_id", app_id).finish(),
            Command::SyncWorkshop { app_id } => f.debug_struct("SyncWorkshop").field("app_id", app_id).finish(),
            Command::InspectInputConfig { key, .. } => f.debug_tuple("InspectInputConfig").field(key).finish(),
            Command::QueryControllerLayouts { key, .. } => f.debug_tuple("QueryControllerLayouts").field(key).finish(),
            Command::DownloadControllerLayout { key, id } => f.debug_tuple("DownloadControllerLayout").field(key).field(id).finish(),
            Command::LoadWorkshopTags { app_id, language } => f.debug_struct("LoadWorkshopTags").field("app_id", app_id).field("language", language).finish(),
            Command::LoadWishlist => f.write_str("LoadWishlist"),
            Command::LoadUserWishlist { steam_id } => f.debug_struct("LoadUserWishlist").field("steam_id", steam_id).finish(),
            Command::WishlistAdd { app_id } => f.debug_struct("WishlistAdd").field("app_id", app_id).finish(),
            Command::WishlistRemove { app_id } => f.debug_struct("WishlistRemove").field("app_id", app_id).finish(),
            Command::WishlistMove { app_id, to } => f.debug_struct("WishlistMove").field("app_id", app_id).field("to", to).finish(),
            Command::MaybePaid => f.write_str("MaybePaid"),
            Command::WebPageLeft { profiles, .. } => f.debug_struct("WebPageLeft").field("profiles", profiles).finish(),
            Command::LoadCart => f.write_str("LoadCart"),
            Command::CartAdd { article, gift, gift_to } => f.debug_struct("CartAdd").field("article", article).field("gift", gift).field("gift_to", gift_to).finish(),
            Command::CartModify { line_item_id, gift, gift_to } => f.debug_struct("CartModify").field("line_item_id", line_item_id).field("gift", gift).field("gift_to", gift_to).finish(),
            Command::CartRemove { line_item_id } => f.debug_struct("CartRemove").field("line_item_id", line_item_id).finish(),
            Command::Hub(hub::Request::PostStatus { app_id, .. }) => f.debug_struct("HubPostStatus").field("app_id", app_id).finish_non_exhaustive(),
            Command::Hub(hub::Request::Reply { thread_url, .. }) => f.debug_struct("HubReply").field("thread_url", thread_url).finish_non_exhaustive(),
            Command::Hub(hub::Request::NewTopic { key, .. }) => f.debug_struct("HubNewTopic").field("key", key).finish_non_exhaustive(),
            Command::Hub(hub::Request::GroupComment { group, .. }) => f.debug_struct("HubGroupComment").field("group", group).finish_non_exhaustive(),
            Command::Hub(req) => f.debug_tuple("Hub").field(req).finish(),
            Command::Screenshots(_) => f.write_str("Screenshots"),
            Command::Recordings(_) => f.write_str("Recordings"),
            Command::WebPage(req) => f.debug_tuple("WebPage").field(req).finish(),
            Command::OpenWebPage(_) => f.write_str("OpenWebPage"),
            Command::OpenWebView { .. } => f.write_str("OpenWebView"),
            Command::Voice(op) => f.debug_tuple("Voice").field(op).finish(),
            Command::UnlockParental(pin) => f.debug_tuple("UnlockParental").field(pin).finish(),
            Command::LockParental => f.write_str("LockParental"),
            Command::ReadParental => f.write_str("ReadParental"),
            Command::AskForFeature(feature) => f.debug_tuple("AskForFeature").field(feature).finish(),
            Command::AskForPlaytime => f.write_str("AskForPlaytime"),
            Command::LoadFamilyActivity { family_id, language } => f.debug_struct("LoadFamilyActivity").field("family_id", family_id).field("language", language).finish(),
            Command::LogOut => f.write_str("LogOut"),
        }
    }
}

#[derive(Debug, Clone)]
pub enum Event {
    /// An address in the web window that isn't Steam's, a file or `steam://`; or
    /// the page that does what [`Command::HandOver`] can't.
    WebLink(String),
    /// An address for the web window, or for the browser, from a page inside
    /// Aurora's window: something is paid there, or it is to open beside the page.
    WebBeside(String),
    /// Valve's programs did not get this, and why.
    HandOverFailed { errand: Errand, error: String },
    /// The web window can't show this page, so it is for the browser.
    WebPageFailed(String),
    /// The page for the web window still waits for Steam's web sign-in.
    WebPageWaits,
    /// Something may have been paid in the web window: the cart and the wallet can be old.
    MaybePaid,
    /// The player has closed the web window.
    WebWindowClosed,
    /// The web window with this title was open already and has a new page.
    WebWindowToFront { pid: u32, title: String },
    ChatUpload { id: u64, state: ChatUpload },
    /// With Steam's number for the error if it did not take the report, 0 without one.
    MessageReported { id: u64, result: Result<(), i32> },
    ProfileFound { who: friends_add::Who, result: Result<Option<model::FoundUser>, String> },
    PeopleFound { text: String, page: u32, result: Result<model::PeopleSearch, String> },
    FriendInvite(Result<Option<model::FriendInvite>, String>),
    /// [`Command::AddFriend`] was not carried out.
    FriendRequestRefused,
    FriendInviteRedeemed { steam_id: SteamId, result: Result<(), String> },
    TradeOfferUrl(Result<String, String>),
    Connecting,
    /// Show this URL as a QR code (it may be replaced by a newer one).
    QrChallenge { url: String },
    /// Steam Guard needs the user. `guards` lists allowed options, preferred first.
    GuardRequired { guards: Vec<Guard> },
    GuardCodeRejected(String),
    LoginFailed(String),
    /// A saved login couldn't reach Steam (no network, servers down). The
    /// login itself is fine; offline mode is possible if `offline_ready`.
    ConnectionError { account: String, message: String, offline_ready: bool },
    /// The connection to Steam changed (online, offline mode, reconnecting).
    Link(Link),
    /// Play sessions recorded while not connected: (game, seconds in all,
    /// seconds not on Steam yet). Replaces the earlier list.
    OfflinePlaytime(Vec<(AppId, u64, u64)>),
    /// Games whose Steam Cloud upload waits for a connection (full list).
    CloudPending(Vec<AppId>),
    /// A game started offline without its Steam Cloud download.
    CloudSkipped { app_id: AppId },
    LoggedIn { steam_id: SteamId, account: String },
    AccountInfo { persona_name: String, country: String },
    /// The packages the account has a license of; owned apps follow in [`Event::Apps`].
    Licenses(Vec<u32>),
    Apps(Vec<OwnedApp>),
    /// Full friends list (replaces any earlier one).
    Friends(Vec<(SteamId, Relationship)>),
    /// Every group the account has to do with, and how (replaces any earlier list).
    Clans(Vec<(SteamId, community_actions::ClanRelationship)>),
    /// How many are in a group that invites the account.
    ClanCounts { clan: SteamId, members: u32, online: u32, in_game: u32 },
    /// Personas whose details changed (friends and yourself).
    Personas(Vec<Persona>),
    /// All your categories of friends.
    FriendCategories(Vec<model::FriendCategory>),
    /// A category is new or has changed. Without a name it keeps the one it has.
    FriendCategoryChanged { id: i32, name: Option<String>, add: Vec<SteamId>, remove: Vec<SteamId> },
    FriendCategoryDeleted(i32),
    /// Names of games outside your library (e.g. what friends are playing).
    AppNames(Vec<(AppId, String)>),
    /// A game has been asked to launch and is preparing (workshop/cloud/host startup).
    GameLaunching { app_id: AppId },
    /// [`Command::StopGame`] called a start off that still waited for Steam Cloud.
    LaunchCancelled { app_id: AppId },
    GameStarted { app_id: AppId },
    /// The `STEAMINRUST_IPC` value for a game started by hand ([`Command::AttachGame`]).
    GameAttached { app_id: AppId, env: String },
    /// A game asked for Steam's overlay (see `ipc::protocol::Request::Overlay`
    /// for `dialog` and `target`): Aurora's overlay should open there.
    GameOverlay { app_id: AppId, dialog: String, target: String },
    /// Launch paused before a detected anti-cheat game uses the headless host.
    AntiCheatWarning { app_id: AppId, install_dir: PathBuf, args: LaunchArgs, skip_cloud: bool },
    /// Launch paused because the game's Proton, its runtime or its
    /// redistributables aren't installed. Send the launch again with
    /// [`LaunchArgs::without_tools`] to start on what there is.
    ToolsMissing { app_id: AppId, install_dir: PathBuf, args: LaunchArgs, skip_cloud: bool, missing: tools::Missing },
    /// Launch paused because members of the family (`playing`) play every copy
    /// of a game that isn't yours. Steam tells late, so this is a question: send
    /// the launch again with [`LaunchArgs::copies_anyway`] to start anyway.
    SharedCopyInUse { app_id: AppId, install_dir: PathBuf, args: LaunchArgs, playing: Vec<SteamId> },
    /// Launch paused because the game would start with a new Proton prefix while
    /// the library `from` still has one: an earlier Aurora moved games without
    /// it. Send [`Command::BringSaves`], or the launch again with
    /// [`LaunchArgs::without_saves`].
    SavesElsewhere { app_id: AppId, install_dir: PathBuf, args: LaunchArgs, from: PathBuf },
    /// They are where the game is now, and it can be launched.
    SavesBrought { app_id: AppId, install_dir: PathBuf, args: LaunchArgs },
    /// A start or a first install paused because the game has license agreements
    /// that the player hasn't accepted. Send `then` again once they are.
    AgreementsWait { app_id: AppId, agreements: Vec<model::Agreement>, then: Box<Command> },
    /// A start paused because the game has several launch entries. Choose one with
    /// [`choose_launch_entry`] or [`set_app_launch_entry`], then send the launch
    /// again with [`LaunchArgs::entry_chosen`].
    LaunchChoice { app_id: AppId, install_dir: PathBuf, args: LaunchArgs, entries: Vec<model::LaunchOption> },
    /// A start paused because the game may ask for its product key. Show that, then
    /// send the launch again with [`LaunchArgs::key_shown`].
    CdKeyFirst { app_id: AppId, install_dir: PathBuf, args: LaunchArgs },
    AgreementText { url: String, language: String, result: Result<agreements::Text, String> },
    /// The tools that Steam lists for Linux.
    SteamTools(Vec<tools::Tool>),
    ToolRemoved { app_id: AppId, result: Result<(), String> },
    /// How a game is being started.
    LaunchMode { app_id: AppId, mode: LaunchMode },
    /// A game's shaders are compiling before it starts (`done` of `total`
    /// pipelines; `total` is 0 until Fossilize has counted them).
    ShaderCompile { app_id: AppId, done: u32, total: u32 },
    /// Shader compiling ended (finished or skipped); the game starts next.
    ShaderCompileDone { app_id: AppId },
    /// The game's install script is running (first launch): the step's
    /// name, or `None` once it's done and the game starts next.
    InstallScript { app_id: AppId, step: Option<String> },
    /// Steam Cloud is syncing a game's saves (before launch or after exit).
    /// `sends`: saves of this computer go up, if there are new ones. Without
    /// it they are only looked at, or come down.
    CloudSyncing { app_id: AppId, sends: bool },
    /// Result of a Steam Cloud sync. `held_launch` is set when the game
    /// wasn't started because of conflicts (its launch arguments).
    CloudReport { report: model::CloudReport, held_launch: Option<LaunchArgs> },
    GameStopped { app_id: AppId },
    /// A game was stopped because its Steam DRM refused Aurora's
    /// steamclient; Play it again (it now starts on Valve's engine).
    RelaunchForSteamDrm { app_id: AppId },
    /// The running game entered (`Some`) or left a matchmaking lobby, so
    /// friends can be invited to it.
    GameLobby { app_id: AppId, lobby: Option<u64> },
    /// The running game's join string (rich presence `connect`), so friends
    /// can be invited to the game itself.
    GameConnect { app_id: AppId, connect: Option<String> },
    /// A chat message, incoming or sent by you (`from == your SteamID`).
    Message(ChatMessage),
    Typing { from: SteamId },
    History { friend: SteamId, messages: Vec<ChatMessage> },
    /// `reactor` reacted to a message of the chat with `friend`, or took it back.
    MessageReaction { friend: SteamId, timestamp: u32, ordinal: u32, reaction_type: i32, reaction: String, reactor: SteamId, is_add: bool },
    /// The emoticons, stickers and chat effects you own.
    Emoticons(model::chat::Emoticons),
    ChatGroups(Vec<ChatGroup>),
    ChatGroupUpdated(ChatGroup),
    GroupHeaderUpdated(ChatGroup),
    GroupMembersUpdated { group_id: GroupChatId, members: Vec<ChatGroupMember>, total: Option<u32>, virtualized: bool },
    /// I am no longer in it. `change`: 2 I left, 3 I was kicked, 10 I was banned.
    ChatGroupRemoved { group_id: GroupChatId, change: i32 },
    GroupJoined(GroupChatId),
    GroupHistory { group_id: GroupChatId, chat_id: ChatRoomId, prepend: bool, more: bool, messages: Vec<GroupMessage> },
    GroupMessage(GroupMessage),
    GroupMessageDeleted { group_id: GroupChatId, chat_id: ChatRoomId, messages: Vec<(u32, u32)> },
    GroupMessageReaction { group_id: GroupChatId, chat_id: ChatRoomId, timestamp: u32, ordinal: u32, reaction_type: i32, reaction: String, reactor: SteamId, is_add: bool },
    Reactors { reaction: GroupReaction, people: Vec<SteamId> },
    GroupAck { group_id: GroupChatId, chat_id: ChatRoomId, timestamp: u32 },
    GroupMemberChanged { group_id: GroupChatId, member: ChatGroupMember, change: i32 },
    GroupRoomsChanged { group_id: GroupChatId, default_chat_id: ChatRoomId, rooms: Vec<ChatRoomChannel> },
    GroupInviteResolved { key: String, result: Result<GroupInviteInfo, String> },
    GroupInviteLinks { group_id: GroupChatId, result: Result<Vec<GroupInviteLink>, String> },
    /// The answer to [`Command::CreateGroupInviteLink`]: the code of the new link, or the whole sentence about what went wrong.
    GroupLinkMade { group_id: GroupChatId, result: Result<String, String> },
    GroupBanList { group_id: GroupChatId, result: Result<Vec<GroupBanInfo>, String> },
    GroupInvited { group_id: GroupChatId, result: Result<Vec<GroupInvited>, String> },
    /// Steam has made the change, or why not.
    GroupChanged { group_id: GroupChatId, change: GroupChange, result: Result<(), String> },
    GroupPictureSet { group_id: GroupChatId, result: Result<(), String> },
    GroupMemberSearch { group_id: GroupChatId, results: Vec<Persona> },
    /// Your Steam level.
    Level(u32),
    /// Steam Wallet balance in cents, with Steam's currency code.
    /// `pending` is money Steam hasn't released yet (recent Market sales, refunds).
    Wallet { balance: i64, currency: i32, pending: i64 },
    /// The wallet's country in capitals, once Steam has named it (see
    /// [`model::store_country`]).
    WalletCountry(String),
    Profile(ProfileInfo),
    /// Your account's email address (shown in Settings → Account).
    Email { address: String, validated: bool },
    /// Whether Steam limits your account, as long as it bought nothing.
    LimitedAccount(bool),
    Inventory(model::Inventory),
    MarketPrice { app_id: AppId, hash_name: String, result: Result<model::MarketPrice, String> },
    /// `busy`: Steam refused a page of the search, and refuses more for a while.
    MarketPricesDone { app_id: AppId, busy: bool },
    /// Result of [`Command::SellItem`]: `Ok(true)` = needs confirming on your phone.
    ItemListed { asset_id: u64, result: Result<bool, String> },
    MyListings(Result<model::MyListings, String>),
    ProfileEdit(Result<model::ProfileEdit, String>),
    /// Pages of Steam's website were left, those of these profiles among them.
    WebPageLeft { profiles: Vec<SteamId> },
    ProfileSaved { what: model::ProfileSave, result: Result<(), String> },
    /// (code, name) for [`Command::LoadLocations`].
    Locations { country: Option<String>, state: Option<String>, result: Result<Vec<(String, String)>, String> },
    SteamCollections(Result<collections::Collections, String>),
    /// A `SaveSteamCollections` finished (the same lists, so the library
    /// knows what Steam now has).
    SteamCollectionsSaved { save: Vec<collections::Change>, delete: Vec<String>, result: Result<(), String> },
    /// The games of [`Command::LoadPlayNext`], the most popular one first.
    PlayNext(Result<Vec<AppId>, String>),
    /// Comments on a profile, or why they can't be shown (private, turned off).
    Comments { steam_id: SteamId, result: Result<model::Comments, String> },
    Showcases { steam_id: SteamId, result: Result<Vec<model::Showcase>, String> },
    ProfilePage { steam_id: SteamId, result: Result<model::ProfilePage, String> },
    Aliases { steam_id: SteamId, result: Result<Vec<model::Alias>, String> },
    /// A custom profile URL's SteamID (`vanity` as asked, lowercase).
    ProfileUrlResolved { vanity: String, result: Result<SteamId, String> },
    /// Outcome of "Clear Previous Aliases".
    AliasesCleared(Result<(), String>),
    CommentPosted { steam_id: SteamId, result: Result<(), String> },
    ServerInfo { addr: String, result: Result<crate::a2s::ServerInfo, String> },
    GameServerList { request_id: u64, result: Result<Vec<model::GameServerEntry>, String> },
    LanServerList { request_id: u64, servers: Vec<model::GameServerEntry> },
    ServerPlayers { addr: String, result: Result<Vec<crate::a2s::ServerPlayer>, String> },
    ServerRules { addr: String, result: Result<Vec<(String, String)>, String> },
    RecentPlayers(Result<Vec<model::RecentPlayer>, String>),
    CoplayRecorded { steam_id: SteamId, app_id: AppId, time: u64 },
    Blocked { steam_id: SteamId, result: Result<bool, String> },
    /// Answer to [`Command::LoadBadges`].
    Badges { steam_id: SteamId, order: model::BadgeOrder, page: u32, result: Result<model::Badges, String> },
    Reviews { steam_id: SteamId, page: u32, result: Result<model::UserReviews, String> },
    /// A page of a game's reviews (`more`: added after the loaded ones).
    AppReviews { app_id: AppId, filter: model::ReviewFilter, more: bool, result: Result<model::AppReviews, String> },
    /// Your store discovery queue (app ids, next to see first).
    DiscoveryQueue(Result<Vec<AppId>, String>),
    /// Your Steam Points Shop balance.
    PointsBalance(Result<u64, String>),
    /// What the account has of the community items of these games.
    OwnedItems { apps: Vec<AppId>, result: Result<Vec<once::OwnedItem>, String> },
    /// The games whose emoticons and backgrounds the account may buy.
    RewardApps(Result<Vec<AppId>, String>),
    /// Answer to [`Command::BuyReward`]. [`Event::OwnedItems`] and the balance come before it.
    RewardBought { defid: u64, result: Result<(), once::Miss> },
    /// Answer to [`Command::LoadGift`] and [`Command::TakeGift`] (`taken`).
    Gift { taken: bool, result: Result<once::Gift, once::Miss> },
    /// Answer to [`Command::EquipReward`].
    RewardEquipped { id: u64, result: Result<(), String> },
    /// "Not interested" was saved (or reverted if `result.is_err()`).
    AppIgnored { app_id: AppId, ignored: bool, result: Result<(), String> },
    /// Games you follow on Steam.
    FollowedApps(Vec<AppId>),
    /// Follow/unfollow finished (`result` holds the new followed state on `Ok`).
    AppFollowed { app_id: AppId, result: Result<bool, String> },
    MyReview { app_id: AppId, result: Result<Option<model::UserReview>, String> },
    /// A review was posted (`deleted`: removed) or failed.
    ReviewSaved { app_id: AppId, deleted: bool, result: Result<(), String> },
    /// The reviews of a game by the friends of `steam_id`.
    FriendReviews { steam_id: SteamId, app_id: AppId, result: Result<Vec<model::AppReview>, String> },
    /// Steam took a vote on a review, or refused it.
    ReviewVoted { review: u64, vote: model::ReviewVote, result: Result<(), String> },
    StoreRecommendations(model::StoreRecommendations),
    TradeOfferSent { partner: SteamId, result: Result<model::TradeOfferSent, String> },
    Groups { steam_id: SteamId, result: Result<Vec<model::UserGroup>, String> },
    CardSet { steam_id: SteamId, app_id: AppId, foil: bool, result: Result<model::CardSet, String> },
    /// Answer to [`Command::CraftBadge`].
    BadgeCrafted { app_id: AppId, foil: bool, result: Result<model::Crafted, once::Miss> },
    /// The full notification list (replaces the old one).
    Notifications(model::Notifications),
    /// New notifications just arrived (for a toast).
    NotificationsArrived(Vec<model::Notification>),
    /// Where each kind of notification shows; `None` when Steam didn't say.
    NotifyPrefs(Option<model::NotifyPrefs>),
    EmailOptOut(Result<model::EmailOptOut, String>),
    SupportTickets(Result<Vec<model::SupportTicket>, String>),
    SupportTicket { id: String, result: Result<Vec<model::SupportMessage>, String> },
    AccountSecurity(Result<model::AccountSecurity, String>),
    Devices(Result<Vec<model::SignedInDevice>, String>),
    Broadcast { steam_id: SteamId, answer: broadcast::Answer },
    /// The product key of a game, or why there is none. [`State`] doesn't keep
    /// it: it belongs to the dialog that asked.
    CdKey { app_id: AppId, result: Result<model::Secret, String> },
    /// Answer to [`Command::SignOutDevice`].
    DeviceSignedOut { id: u64, result: Result<(), String> },
    /// The other computers that are signed in to the account (full list).
    RemotePcs(Vec<client_comm::Pc>),
    /// Whether Steam has passed on what one of them was asked for. Without an
    /// answer it may have done it all the same.
    RemotePcAsked { pc: u64, ask: client_comm::Ask, result: Result<(), String> },
    /// A page of purchase history; `more` is true when it continues the list.
    Purchases { more: bool, result: Result<model::PurchasePage, String> },
    LicenseList(Result<Vec<model::License>, String>),
    Family { steam_id: SteamId, result: Result<model::FamilyStatus, String> },
    /// Who in the family plays which game now, all of them each time.
    FamilyRunning(std::collections::HashMap<AppId, Vec<SteamId>>),
    /// Steam's response to a preferred-copy change from the Library.
    PreferredCopyChanged { request_id: u64, steam_id: SteamId, family_id: u64, app_id: AppId, lender: SteamId, result: Result<(), String> },
    /// Outcome of a Steam Family management action.
    FamilyAction(Result<model::FamilyActionDone, String>),
    /// Community Market fee rules for your wallet currency.
    FeeRules(model::fees::Rules),
    ListingCancelled { listing_id: u64, result: Result<(), String> },
    BuyOrderCancelled { order_id: u64, result: Result<(), String> },
    /// Games with inventories for an account, or why it's unknown ("private").
    InventoryApps { steam_id: SteamId, result: Result<Vec<model::InventoryApp>, String> },
    /// Games on a profile, or why they can't be shown ("private").
    PlayerGames { steam_id: SteamId, result: Result<Vec<model::PlayerGame>, String> },
    /// Every app in a friend's library, or why it can't be read ("private").
    FriendApps { steam_id: SteamId, result: Result<Vec<AppId>, String> },
    /// Your achievement progress: (game, unlocked, total).
    AchievementProgress { steam_id: SteamId, result: Result<Vec<(AppId, u32, u32)>, String> },
    /// `steam_id`: whose they are. They may arrive after a sign-out.
    Achievements { steam_id: SteamId, app_id: AppId, result: Result<Vec<model::Achievement>, String> },
    /// A piece of a game's page arrived, as `steam_id` sees it.
    GamePage { steam_id: SteamId, app_id: AppId, part: game_page::Part },
    AchievementUnlocks { app_id: AppId, since: u64, achievements: Vec<(u32, model::Achievement)> },
    GameAchievementsUnlocked { app_id: AppId, achievements: Vec<model::Achievement> },
    /// Result of [`Command::ActivateKey`]: `Ok(items)` or `Err(reason)`.
    KeyActivated(Result<Vec<String>, String>),
    Download(model::DownloadStatus),
    /// Download regions, fastest first.
    Regions(Vec<model::DownloadRegion>),
    DownloadQueue(Vec<download::InstallRequest>),
    /// All downloads are paused, or go on.
    DownloadsHeld(bool),
    /// These are no downloads any more: cleared, or back in the queue.
    DownloadsCleared(Vec<AppId>),
    DownloadFinished { app_id: AppId, result: Result<String, String> },
    WorkshopResults { request_id: u64, total: u64, items: Vec<model::WorkshopEntry> },
    WorkshopSubscribed { file_id: u64, result: Result<(), String> },
    /// A part of a [`Command::WorkshopChange`] is done: items that are
    /// subscribed to now, and items that no longer are.
    WorkshopChanged { on: Vec<u64>, off: Vec<u64> },
    /// All of it is done: how many came and went, and how many Steam refused,
    /// with its last reason.
    WorkshopChangeDone { on: usize, off: usize, failed: usize, why: String },
    /// Answer to [`Command::LoadSubscriptions`], the newest subscription first.
    Subscriptions { app_id: AppId, result: Result<Vec<workshop::Subscribed>, String> },
    /// A verification ended (its row leaves the Downloads page).
    VerifyFinished { app_id: AppId, result: Result<local::manage::VerifyReport, String> },
    /// `to`: the library folder that gets the game.
    MoveProgress { app_id: AppId, to: PathBuf, done_bytes: u64, total_bytes: u64 },
    MoveFinished { app_id: AppId, result: Result<local::manage::MoveReport, String> },
    BackupProgress { app_id: AppId, done_bytes: u64, total_bytes: u64 },
    BackupFinished { app_id: AppId, result: Result<local::manage::BackupReport, String> },
    RestoreProgress { app_id: AppId, name: String, done_bytes: u64, total_bytes: u64 },
    RestoreFinished { result: Result<local::manage::RestoreReport, String> },
    /// Answer to [`Command::RequestFreeLicense`].
    FreeLicense { app_id: AppId, result: Result<(), String> },
    /// Answer to [`Command::GiveUpGame`].
    GameGivenUp { app_id: AppId, result: Result<(), once::Miss> },
    /// Workshop items were downloaded (or failed) for a game.
    WorkshopSync { app_id: AppId, result: Result<crate::workshop::Report, String> },
    /// Controller bindings / action sets inspected for a game.
    InputConfigInspected { key: LayoutRequest, report: InputConfigReport },
    ControllerLayouts { key: LayoutRequest, result: Result<CommunityPage, String> },
    ControllerLayoutDownloaded { key: LayoutRequest, result: Result<BindingChoice, String> },
    ControllerLayoutRoute { app_id: AppId, enabled: bool },
    ControllerLayoutApplied { app_id: AppId, source: String },
    WorkshopTags { app_id: AppId, result: Result<Vec<model::WorkshopTagCategory>, String> },
    /// (app id, date added)
    Wishlist(Vec<(AppId, u64)>),
    /// Empty also when Steam does not show it to this account.
    UserWishlist { steam_id: SteamId, result: Result<Vec<(AppId, u64)>, String> },
    /// The games marked as private; `None` when Steam didn't give the list.
    PrivateApps(Option<Vec<AppId>>),
    /// A change of that list is in flight ([`Event::PrivateApps`] follows).
    PrivateAppsChanging { app_ids: Vec<AppId>, private: bool },
    /// A wishlist add/remove is in flight.
    WishlistChanging { app_id: AppId, add: bool },
    Cart(Vec<model::CartLine>),
    /// A store action failed (cart, wishlist).
    StoreError(String),
    /// A message the client doesn't handle yet; useful for extension authors.
    Unhandled { emsg: u32, name: String },
    LoggedOut { reason: String },
    Error(String),
    /// Answer to a [`Command::Hub`] request.
    Hub(hub::Response),
    /// Answer to a [`Command::Screenshots`] request.
    Screenshots(screenshots::Response),
    /// Answer to a [`Command::Recordings`] request.
    Recordings(recordings::Response),
    /// Answer to a [`Command::WebPage`] request.
    WebPage(web_pages::Response),
    Voice(model::voice::VoiceEvent),
    /// The limits of the account, each time that something about them changes.
    Parental(model::parental::Parental),
    /// The limits don't allow what was asked for.
    ParentalBlocked(model::parental::Blocked),
    /// Answer to [`Command::UnlockParental`].
    ParentalUnlocked(Result<(), model::parental::BadPin>),
    /// Answers to [`Command::AskForFeature`] and [`Command::AskForPlaytime`],
    /// with Steam's number for the error, 0 without a connection.
    FeatureAskedFor { feature: model::parental::Feature, result: Result<(), i32> },
    PlaytimeAskedFor(Result<(), i32>),
    /// How many minutes the running game may still run, once a minute.
    PlaytimeLeft(Option<u32>),
    FamilyActivity { family_id: u64, activity: model::parental::FamilyActivity },
}

/// How the client is connected to Steam right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Link {
    #[default]
    Online,
    /// Offline mode: everything from the local cache, no connection attempts.
    Offline,
    /// The connection dropped; trying again (`attempt` from 1, next try in
    /// `retry_in` seconds, 0 = trying now).
    Reconnecting { attempt: u32, retry_in: u32 },
}

pub type Sink = Arc<dyn Fn(Event) + Send + Sync>;

/// Handle used to send commands to the running engine. Cheap to clone.
#[derive(Clone)]
pub struct Client {
    tx: mpsc::UnboundedSender<Command>,
}

impl Client {
    /// Start the engine on `rt`. `sink` is called for every event, from a
    /// background thread.
    pub fn spawn(rt: &tokio::runtime::Handle, sink: Sink) -> Self {
        let (tx, rx) = mpsc::unbounded_channel();
        rt.spawn(session::run(rx, sink));
        Self { tx }
    }

    /// Create a client whose commands go to a custom channel (e.g. demo mode or tests).
    pub fn from_sender(tx: mpsc::UnboundedSender<Command>) -> Self {
        Self { tx }
    }

    pub fn send(&self, cmd: Command) {
        let _ = self.tx.send(cmd);
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Net(#[from] net::Error),
    #[error(transparent)]
    Auth(#[from] auth::Error),
    #[error("{0}")]
    Other(String),
}

// Setters publish their new value before advancing this revision. The desktop
// reads the revision before copying preferences, so concurrent writes get
// picked up again on its next pass.
static PREFERENCES_REVISION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub fn preferences_revision() -> u64 {
    PREFERENCES_REVISION.load(std::sync::atomic::Ordering::Acquire)
}

fn preferences_changed() {
    PREFERENCES_REVISION.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
}
