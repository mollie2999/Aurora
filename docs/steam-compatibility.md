# Steam features in games started by Aurora

Games built with Steamworks call into Steam while they run: who is signed
in, achievements, cloud saves, friends. Before this, games started by
Aurora found no Steam and said "no connection to Steam" (or quit).

The game page shows how a Steam game will start. Aurora prefers the
windowless host when online and with Steam's engine and the host helper
available. Games with anti-cheat are the exception: they start through the
official client. On Linux, the official-client setting does the same for every
game.

| Route | Steam features from |
|---|---|
| Windowless Steam host | The engine in your own Steam installation |
| Official Steam client | The full Steam client |
| Aurora fallback for supported games without anti-cheat or Steam DRM | Aurora's own 32-bit or 64-bit `steamclient` |
| Plain start for compatible games | None |

The host calls Valve's engine by method number, and those numbers change
between builds. It therefore looks at the installed engine before loading it. On
Linux it reads from the file which method each number stands for: the methods
carry their names in the code (`crates/steamhost/src/sys/slots.rs`). A Steam
update that keeps the numbers is accepted without a new Aurora. Builds whose
SHA-256 is listed in `crates/steamhost/src/sys/mod.rs` skip this. With any other
build the host stays off on Linux: Aurora asks it with `steamhost check` before
it picks a route, and games start the way they do without a host. The game page
says so under **Steam features**. On Windows the numbers can't be read yet. A
build that isn't listed is used there too, with a line in the log, and the host
checks only the class names and that the methods lie inside the engine's code.

The engine doesn't sync saves on the host: in the official client `steamui` asks
it to, and the host doesn't load that. Aurora downloads newer saves before the
game starts and uploads changed ones after it closes, for games with Steam DRM
as well. The calls and their order are in `crates/client/src/cloud_game.rs`.
If one save of a game has a conflict, none of them moves until the player has
chosen a side.

**Manage › Launch route** picks the host or the official client for one game.
Aurora asks for confirmation the first time it starts a detected anti-cheat
game through the host. Continuing saves that acknowledgement for the game.

## 1. Our steamclient (games without anti-cheat)

A game's `steam_api64.dll` never talks to Steam itself. It loads the
`steamclient64.dll` named in
`HKCU\Software\Valve\Steam\ActiveProcess\SteamClientDll64`, checks that the
process in `ActiveProcess\pid` is alive, then uses Steam's C++ interfaces.

`crates/steamclient` is a Rust replacement for that DLL (same 41 exports as
Valve's). For a launch, Aurora:

1. registers a one-time token on its pipe (`\\.\pipe\steaminrust-<pid>-…`);
2. points `SteamClientDll64` (64-bit games) or `SteamClientDll` (32-bit
   games) at its DLL, sets `pid` to itself and
   `ActiveUser` to your account (old values are saved);
3. starts the game with `SteamAppId`, `SteamGameId`, `SteamClientLaunch=1`
   and `STEAMINRUST_IPC=<pipe>|<token>`;
4. puts Valve's DLL path back as soon as the game has connected (or after
   5 minutes, for games that never use Steam), and the rest when the game
   closes. Values the official client
   changed in between are left alone. A crash is repaired at the next
   sign-in.

The DLL answers from what the app sends over the pipe, using the app's own
connection to Steam. Loaded into any process **without** the token (for
example a game the official client starts while the registry briefly points
at us), it loads Valve's real `steamclient64.dll` and forwards every call, so
that game talks to real Steam.

Interface layouts were read from the flat-API wrappers
(`SteamAPI_ISteamX_Method` → `call [vtable+offset]`) of the `steam_api.dll`
and `steam_api64.dll` of 22 Steamworks SDK releases (the redistributables
Steamworks.NET ships with each release, SDK 1.3x to 1.6x) and games on the
dev PC: 91 interface versions, every one with the same slots on both
bitnesses and, for 32-bit, the bytes each method pops. Two details matter:
MSVC puts overloads in reverse order (`GetStatFloat` before
`GetStatInt32`), and a few exports are inline helpers that call another
method (`InitRelayNetworkAccess` calls `CheckPingDataUpToDate`,
`SetGlobalConfigValue*` call `SetConfigValue`), so the slot belongs to the
method they call. Valve sometimes appended methods without a new version
number; the tables keep the longest list. Versions older than all of these
(`SteamClient014–016`) use the nearest layout.

### 32-bit games

The same crate builds for `i686-pc-windows-gnu` (needs a 32-bit MinGW, e.g.
WinLibs i686; `tools/package.ps1` ships it as `steamclient32.dll` when one is
on PATH or in `SIR_MINGW32`). 32-bit games call interface methods with
`thiscall`: `this` in ECX, arguments on the stack, popped by the method. The
DLL keeps one C implementation for both: on x86 every vtable slot is a small
trampoline generated at start-up that copies the arguments, calls the C
function with `this` first and pops exactly the bytes the real method pops.
Those byte counts come from the flat-API thunks of a 32-bit `steam_api.dll`
(`tables32.rs`, read from Human Fall Flat's copy). Tested: Human Fall Flat
(32-bit, SDK ~1.50) starts signed in, with its stats, and the Spacewar probe
built for 32-bit passes the same checks as 64-bit (stats, auth tickets
validated by Steam, encrypted tickets, lobbies).

Build it by hand:

```
rustup target add i686-pc-windows-gnu
set CARGO_TARGET_I686_PC_WINDOWS_GNU_LINKER=<mingw32>\bin\i686-w64-mingw32-gcc.exe
cargo build -p steamclient --target i686-pc-windows-gnu
```

While developing, the launcher also finds
`target/i686-pc-windows-gnu/<profile>/steamclient.dll` next to
`target/<profile>/aurora.exe`.

### What works

- **Signing in**: `SteamAPI_Init` succeeds; your SteamID, persona name,
  level, country, Steam UI language; `BIsSubscribed`, owned apps and your
  DLC for the game; app id, install folder, build id and beta branch.
- **Stats and achievements**: loaded with the game's schema
  (`ClientGetUserStats`), read, set, cleared, stored
  (`ClientStoreUserStats2`). `UserStatsReceived`, `UserStatsStored` and
  `UserAchievementStored` callbacks fire like on Steam. Other players' stats
  (`RequestUserStats`), current player count.
- **Steam Cloud (API files)**: `ISteamRemoteStorage` reads and writes
  `<Steam>/userdata/<account>/<app>/remote/`, which Aurora syncs with
  Steam Cloud before the game starts and after it closes (Auto-Cloud games
  were already covered).
- **Friends**: friends list, names, online state, what they're playing.
- **Rich presence**: what the game sets is sent to Steam, so friends see it.
- **Friends' games**: the game sees which game, lobby and server a friend is
  in, and the rich presence of friends in the same game, at the start and when
  Steam says that they change (`PersonaStateChange_t`,
  `FriendRichPresenceUpdate_t`). Games that list the sessions of friends use
  this.
- **Playing status and playtime**: Aurora reports the game as played.
- **In-game overlay**: in D3D11, D3D12, D3D9/D3D9Ex, OpenGL, and Vulkan games
  our steamclient draws Aurora's Shift+Tab overlay inside the game, like
  Steam's, and sends the game `GameOverlayActivated_t` when it opens and
  closes. While it's open the game doesn't get mouse or keyboard input. Games
  whose API hook isn't active (including Vulkan loaders that resolve
  `vkGetInstanceProcAddr` purely via `GetProcAddress` without a separate
  implicit Vulkan layer JSON) automatically fall back to the separate overlay
  window. Set `STEAMINRUST_NO_INGAME_OVERLAY=1` to turn the in-game one off.
- **Invites**: the game's lobby and its rich presence `connect` decide what
  the friend menus offer ("Invite to lobby", "Invite to game", or just
  "Invite to play"). All are sent as Steam's own chat invites.
- **Overlay links**: "open web page" and "open store page" open in your
  browser.
- **Multiplayer sign-in (auth tickets)**: `GetAuthSessionTicket` builds
  tickets like Valve's client (a game connect token Steam sends at sign-in,
  a session header, the game's ownership ticket) and registers them with
  Steam (`ClientAuthList`), so game servers and Epic Online Services can
  check them; `GetAuthSessionTicketResponse` fires once Steam accepted it.
  As a host, `BeginAuthSession` asks Steam about another player's ticket
  (`ValidateAuthTicketResponse`). `CancelAuthTicket` / `EndAuthSession`
  withdraw them, and they're dropped when the game closes. Encrypted app
  tickets (`RequestEncryptedAppTicket`) come from Steam. Tested with
  Spacewar: Steam validated our ticket ("OK", owner = the account).
  `GetAuthTicketForWebApi` returns the same kind of ticket; services that
  check the identity string may still refuse it (not tested yet).
- **Lobbies and matchmaking** (`ISteamMatchmaking`): Steam's real lobbies,
  through Aurora's connection to Steam's matchmaking service (the
  messages carry the game's app id in `routing_appid`, which is how Steam
  routes them). Create, join, leave, search with string/number/near/slot/
  distance filters and result counts, lobby and member data, owner, member
  limit and type, invites, lobby chat. What Steam pushes (lobby data,
  members joining and leaving, chat, game server) reaches the game through
  a long-poll on the pipe as the usual callbacks (`LobbyEnter_t`,
  `LobbyDataUpdate_t`, `LobbyChatUpdate_t`, `LobbyChatMsg_t`,
  `LobbyGameCreated_t`). These are the same lobbies players on the official
  client see. Tested on Spacewar: create → set data → Steam's push → found
  by a filtered search → leave.
- **P2P with players on the official client** (`ISteamNetworking`:
  `SendP2PPacket`, `ReadP2PPacket`, `IsP2PPacketAvailable`,
  `AcceptP2PSessionWithUser`, session state). Valve's client still runs
  this API on libjingle 0.4.0 (the Google Talk P2P library; its sources are
  in Steam's client build as `src/external/libjingle-0.4.0`), not on
  SteamNetworkingSockets, and Aurora speaks the same protocol
  (`crates/steamclient/src/jingle.rs`, `pseudotcp.rs`):
  one `ClientP2PConnectionInfo` per candidate in Valve's serialization,
  libjingle's STUN connectivity checks (RFC 3489, username fragments),
  Valve's "mixed" socket (`[0]` unreliable / `[1]` PseudoTcp segment,
  `0xBEEFFACE` to close), a port of libjingle's PseudoTcp (conversation 0)
  for reliable packets with `[u32 length]` framing, and Valve's packet
  header (`[0][data]` on channel 0, `[1][i32 channel][data]`). Official
  players behind NAT offer a candidate on Valve's libjingle relay servers;
  those forward to the player anything carrying their binding's name, so
  Aurora reaches them through the relay with no relay account of its
  own, and it works behind any NAT on our side. Each official peer gets
  its own UDP socket (players on one relay share its address). Tested
  live: Human Fall Flat joined a public lobby hosted by an official-client
  player; the session opened through Valve's relay in Chicago and the game
  loaded the host's level ("Siege", 2 players). Hosting for official
  players uses the same code (tested against a stand-in libjingle peer
  over real UDP in both directions; not yet live).
- **P2P between Aurora players** (the same API). Each side learns its LAN and
  public (STUN) addresses, the two exchange them with a random session
  token through Steam (a lobby message addressed to that player when both
  are in a lobby, plus Steam's `ClientP2PConnectionInfo`), then connect
  directly with UDP hole punching. Reliable sends get sequence numbers,
  acks, retransmission, in-order delivery and fragmentation (up to 1 MB);
  unreliable ones go as they are (up to 1200 bytes, like Steam).
  `P2PSessionRequest_t` on the first packet, `P2PSessionConnectFail_t`
  after 15 s without an answer. Tested in-process with two endpoints; a
  real two-player test needs a second account.
- **Several processes of one game** (a launcher that stays open): each gets
  every event, but only a process that has called `ISteamNetworking` answers
  a signal of this API, from official players or Aurora ones. Before its
  first call a game gets `P2PSessionRequest_t` for the signal itself, and the
  signal waits up to 15 s for that call.
- **Leaderboards**: find / find-or-create, name, entry count, sort and
  display type, download (global, around the player, friends, given users)
  with details, upload scores. Tested: Spacewar's "Feet Traveled" (top 5).
- **Global achievement percentages**: `RequestGlobalAchievementPercentages`,
  `GetAchievementAchievedPercent`, most-achieved iteration.
- **Avatars**: `GetSmall/Medium/LargeFriendAvatar` (32/64/184 px) with
  `GetImageSize` / `GetImageRGBA`; `AvatarImageLoaded_t` when one arrives.
- **HTTP** (`ISteamHTTP`): requests made by Aurora for the game (GET,
  POST, …; headers, parameters, raw bodies, timeouts; body and headers of
  the answer; `HTTPRequestCompleted_t`).
- **Networking sockets and messages** (`ISteamNetworkingSockets`,
  `ISteamNetworkingMessages`, the networking utils games wait on): P2P
  connections by Steam ID and virtual port (listen, connect, accept, close,
  status callbacks, reliable and unreliable messages up to 512 KB, poll
  groups, real-time status with measured ping, socket pairs, connecting to
  yourself) and per-user message sessions with their request/failed
  callbacks. Connections to other players speak Valve's own
  SteamNetworkingSockets protocol, ported from the open-source
  GameNetworkingSockets (`crates/steamclient/src/gns/`), so they work with
  players on the official client as well as between Aurora players:
  - a certificate Steam signs for our Ed25519 key
    (`ClientNetworkingCertRequest`, EMsg 5621, raw 32-byte public key and
    the game's app id), fetched once per game in about 0.3 s;
  - ConnectRequest / ConnectOK and ICE details in
    `CMsgSteamNetworkingP2PRendezvous` signals through Steam
    (`ClientP2PConnectionInfo.rendezvous`), with their reliable-message acks;
  - X25519 key exchange signed with the certificate key, Valve's
    HMAC-SHA256 key derivation, AES-256-GCM packets;
  - SNP inside the packets: reliable stream with message framing,
    unreliable segments, acks with nack blocks, stop-waiting, retransmits;
  - ICE for the direct path the way Steam's WebRTC-based ICE runs it (ufrag
    from the connection id, 5-character password, SDP candidate lines,
    STUN checks with MESSAGE-INTEGRITY and FINGERPRINT; the side that
    accepts is the controlling agent). Our public address comes from Valve's
    STUN server.
  ISteamNetworkingMessages sessions are P2P connections on virtual port
  0x7fffffff with Valve's 5-byte channel header; when both players start a
  session at once, one side becomes the server the same way Valve resolves
  it. GameNetworkingSockets-style config callbacks (function pointers set
  with `SetConfigValue`) run during `SteamAPI_RunCallbacks`. Tested: unit
  tests for the crypto, SNP (with loss), ICE (including the RFC 5769 STUN
  vectors) and a full connection; two processes over real UDP (`p2p_pair`
  example: sockets, a messages session, a 200 KB message, closing); a real
  Valve-signed certificate for Spacewar and for Content Warning. Not yet
  tried against a player on the official client (see below).
- **Workshop** (`ISteamUGC`): queries (a user's lists, all items ranked or
  by text, tags, tag groups, key-value tags, dates, page or cursor, details
  by id) with every result getter; the player's subscriptions;
  subscribe/unsubscribe, favorites and votes; item downloads into
  `steamapps/workshop/content/<app>/<item>` from the content servers (or a
  legacy item's file URL) with `DownloadItemResult_t` / `ItemInstalled_t`.
  Subscribed items missing on disk download when the game first asks for
  its subscriptions, like Steam does. Tested on Spacewar's Workshop: 50 of
  6325 items with details, one downloaded.
  The load order and the items that are turned off come from
  `userdata/<account>/ugc/<app>_subscriptions.vdf`, the file that Steam's
  client keeps them in, so games on the windowless host read the same list.
  An item that is off is left out of `GetSubscribedItems` unless the game
  asks for it (interface 021), and `GetItemState` gives it
  `k_EItemStateDisabledLocally`. `SetItemsDisabledLocally` and
  `SetSubscriptionsLoadOrder` write that file. They return false while Steam
  or the host runs, because both keep the list in memory. Once the file is
  there, each answer from Steam's servers brings it up to date, and a start
  without a connection uses it with the items that are installed. This part
  is only covered by unit tests with made-up lists.
- **Inventory** (`ISteamInventory`): the player's items (all, or by id) with
  their properties, playtime drops, promo items, consuming, crafting
  (`ExchangeItems`), stack splits and merges, dynamic property updates,
  `SerializeResult`. Tested: Spacewar's 7 items on the test account.
- **Server browser** (`ISteamMatchmakingServers`): internet lists from
  Steam's master server, each server then asked for its state and ping with
  A2S_INFO; LAN lists by broadcast; ping, player and rules queries. Results
  reach the game's response objects on its thread. Tested: 2185 Team
  Fortress 2 servers, 1770 answering with real pings; players and rules of
  one server.
- **Screenshots** (`ISteamScreenshots`): `WriteScreenshot` and
  `AddScreenshotToLibrary` save a JPEG and thumbnail into
  `userdata/<account>/760/remote/<app>/screenshots`; `TriggerScreenshot`
  asks the game when it hooked screenshots, else captures the game's window.
- **Steam Input** (`ISteamInput`, `ISteamController`): Xbox-style pads
  through XInput, mapped to the game's actions by its Steam Input bindings:
  the player's own config, their Workshop choice per controller type, a
  config the game ships, or the game's official configs from its app info.
  Action sets and layers, digital and analog actions, origins, rumble.
  A layout without actions of the game reports no controller, so the game
  keeps its own controller support. Tested: Spacewar's bindings found and
  parsed (no pad was connected for a button test).
- **Controller layouts**: Aurora reads Steam's `.vdf` layouts (version 2 and
  3) and runs them itself: every activator with its delays, toggle, turbo and
  cycle, mode shifts, action sets and layers, stick, trackpad, trigger and
  gyro modes, radial and touch menus. In a game started with Aurora's
  steamclient the layout runs inside the game. With the windowless Steam host
  on Linux it runs in Aurora and reaches the game through a virtual pad,
  keyboard and mouse. Settings and commands Aurora does not know stay in the
  file and are named once in the log. All 79 layouts of an installed
  `controller_base` and 265 public Workshop layouts were read in a test.
- **Callbacks and call results**: both the `Steam_BGetCallback` path
  (steam_api's manual dispatch) and `ISteamUtils::GetAPICallResult`.

### What doesn't (yet)

- **Networking sockets and messages through Valve's relays** (Steam
  Datagram Relay). Connections to official-client players work when the
  direct (ICE) path is allowed. The official client's default "Steam
  Networking" setting shares IP addresses with friends but usually routes
  strangers through Valve's relays, and Aurora has no relay client: a
  connection that needs a relay ends after the route search with a NAT
  traversal end reason. Two players who are both behind strict
  (symmetric) NATs have the same problem, since there's no relay to fall
  back on. Untested so far: a live connection with an official-client
  player (Content Warning's random games run on Photon and never use Steam
  networking; a friend lobby is needed).
- **Connecting by IP address** (`ConnectByIPAddress`, dedicated servers):
  Steam's sockets speak Valve's encrypted UDP protocol to those servers;
  Aurora doesn't implement it, so these connections fail at once with
  a clear end reason instead of hanging. Listen sockets by IP get only P2P
  connections.
- **Game servers** (`ISteamGameServer`, `ISteamGameServerStats`): local/listen
  server lifecycle (`InitGameServer`, `LogOnAnonymous`, `LogOff`, metadata,
  A2S_INFO / A2S_PLAYER / A2S_RULES query responder, fail-closed Steam auth
  ticket validation via `BeginAuthSession`, and `ISteamGameServerStats`) is
  implemented; public Valve master-server listing still needs a separate
  game-server CM connection, and `BSecure` stays `false` (fail-closed).
- **Workshop publishing** (`CreateItem`, `StartItemUpdate`, `SetItem*`,
  `SubmitItemUpdate`, `GetItemUpdateProgress`, `DeleteItem`): creates items
  via `PublishedFile.Publish#1`, uploads preview images and single-file
  content via Steam Cloud shared files, and commits via
  `PublishedFile.Update#1`. Multi-file Workshop depot uploads are not yet
  supported.
- **Inventory**: item definitions try CM `Inventory.GetItemDefMeta#1` and
  `IInventoryService/GetItemDefMeta/v1` (with an account web access token),
  fetch `IGameInventory/GetItemDefArchive/v0001` with bounded reads, and cache
  by `(app_id, digest)` locally; buying items needs Steam's overlay checkout;
  another player's serialized result can't be checked (Valve's signature), so
  `DeserializeResult` reports `k_EResultFail`.
- **Screenshots** stay on this PC: Steam's client uploads them and lists
  them in its own index.
- **Steam Input**: gyro and accelerometer (`GetMotionData`) are bridged from
  SDL3 pads. Trackpads and gyro reach a layout inside the game on Windows
  only; under Proton the game sees sticks, triggers and buttons. The binding
  panel that a game can open (Steam's overlay configurator) is missing.
- **Controller layouts**: commands for what belongs to Steam's own client do
  nothing: the light bar, the on-screen keyboard, brightness, the magnifier,
  the screen reader, Game Recording, turning the controller off, quitting the
  game. Neither do the modes that send camera angles to a game. The windowless
  host on Windows runs no layouts. Its Linux version cannot put the pointer on
  a fixed place of the screen. It types only while the game's window is in
  front and Aurora's overlay is closed. On Wayland desktops other than Hyprland
  it sees the window in front only when the game uses X11: one that is a Wayland
  program gets the pad of its layout, but no keys and no mouse. The command for
  a screenshot works there only where the overlay runs inside the game.
- **Server browser**: friends, favorites, history and spectator lists come
  back empty.
- **The overlay**: Aurora's own Shift+Tab overlay, not Steam's. Global
  stats (`RequestGlobalStats`): "failed".
- **Joining while the game runs**: "Join game" in Aurora's friends list and
  in the overlay reaches the running game: `GameLobbyJoinRequested_t` for a
  lobby, `GameRichPresenceJoinRequested_t` for the text a friend's game
  gives, `GameServerChangeRequested_t` for a server from the server list or
  the one a friend plays on. On the windowless host and with the official
  client it doesn't; join from the game's own menu there.

## 2. Anti-cheat and the official Steam fallback

Detected anti-cheat games start through the official Steam client, unless you
chose the windowless host for the game. The warning before such a launch covers
launch failures, kicks and bans.

Detection (`launch::anti_cheat`), safe side when unsure:

- Steam's store category 8 "Valve Anti-Cheat enabled";
- launch options or files in the install folder (three levels deep) named
  like `EasyAntiCheat`, `start_protected_game.exe`, `eac_launcher`,
  `BattlEye`, `BEService`, `EAAntiCheat`, PunkBuster, XIGNCODE, GameGuard,
  EQU8, ACE, FACEIT, RICOCHET and other known names, or anything with
  "anticheat" in it;
- an install folder that can't be read.

How the Windows official Steam fallback runs:

1. Valve's DLL path is put back in the registry first, if a swap is active.
2. Steam is found through `HKCU\Software\Valve\Steam\SteamExe`. If it isn't
   running, `steam.exe -silent` starts it in the background and Aurora
   waits for it (`ActiveProcess\pid` alive).
3. **Auto sign-in.** Before starting Steam, Aurora makes it sign in to
   the same account as Aurora, the way Steam does after you pick an
   account in its list: `AutoLoginUser` in the registry, `AutoLogin "1"` for
   that account in `config/loginusers.vdf`, and Steam's "Ask which account
   to use each time Steam starts" off (`AlwaysShowUserChooser` in
   `config/config.vdf`). These changes are temporary. The values they
   replace are saved first (`steam-sign-in-restore.json` in Aurora's
   config folder). `AutoLoginUser` goes back as soon as Steam has signed in.
   The two files go back once Steam has closed, because Steam rewrites them
   when it exits: a background watcher does it while Aurora runs, and
   the next Aurora sign-in does it otherwise. A value you changed
   yourself in the meantime is left alone. This only works for accounts the
   official client already remembers ("Remember me"); Aurora never
   passes your password or tokens to it. If Steam is already open at its
   account picker or sign-in window, nobody is signed in, so it's restarted
   signed in to the account. If it still isn't signed in
   (`ActiveProcess\ActiveUser` stays 0), you get a message asking you to sign
   in to the Steam window.
4. `steam.exe -applaunch <appid> <args>` starts the game.
5. Aurora follows `HKCU\Software\Valve\Steam\Apps\<appid>\Running` to
   show the game as running and when it closes. It doesn't send its own
   "playing" status (Steam does, and two would clash) and doesn't sync the
   cloud (Steam does). Stop closes processes running from the game folder.

The official client keeps running afterwards, like after any Steam launch.

Messages you may see: "Steam isn't installed" (install it from
store.steampowered.com), "Steam is running but not signed in", "Steam didn't
start the game" (Steam may be showing an update or EULA prompt).

## Testing

- `cargo test --workspace` covers layouts, schema parsing, anti-cheat
  detection and callback structs.
- `crates/steamclient/examples/probe.rs`: a fake game that loads a real
  `steam_api64.dll` (or `steam_api.dll` when built for 32-bit) and prints
  what Steam answers. `--lobby`, `--ticket`, `--extras` (leaderboards,
  percentages, avatar, HTTP), `--unlock`, `--stat`, `--cloud`,
  `--sockets`. With `--direct <steamclient.dll> --test ugc|inventory|servers|input|lobbies`
  it loads our DLL without steam_api and checks one area through the
  vtables (read-only on the account, except one Workshop item download).
- `probe --direct <steamclient.dll> --test cert` (attached with
  `steamclient_attach`): asks Steam for a networking certificate; the DLL
  log shows the result.
- `crates/client/examples/steamclient_attach.rs <appid> <dir> <probe> [args]`:
  signs in and attaches the probe with `Command::AttachGame`, without
  launching a game or reporting one as played (so a game running on
  another PC isn't disturbed).
- `crates/client/examples/p2p_pair.rs <probe> <dll>`: plays Steam for two
  made-up players and runs two probes against each other over real UDP
  (networking sockets and messages); no account needed.
- `crates/client/examples/steamclient_test.rs <appid> <install dir>`: signs
  in with the saved account and starts a game exactly like the Play button.
  `STEAMINRUST_STEAMCLIENT64=<dll>` picks the DLL,
  `STEAMINRUST_STEAMCLIENT_LOG=<file>` logs every interface the game asks for.
  A Steam Cloud conflict holds the launch like in the app;
  `STEAMINRUST_TEST_CLOUD=local` (or `cloud`) settles it that way.
