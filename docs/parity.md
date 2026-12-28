# Steam parity

How much of the official Steam desktop client Aurora covers, area by
area. Last checked against the code on 8 November 2026 (v0.3.0).

Scores: **0** not started · **0.25** started · **0.5** usable, big parts
missing · **0.75** mostly there · **1** complete. Anything marked "opens
Steam's website" still works; it just isn't native yet. On Linux with
WebKitGTK those pages open in Aurora, signed in, the cart and adding funds
included.

| Area | Score | Main gaps |
| --- | ---: | --- |
| Sign-in and accounts | 0.75 | Tokens are in a per-user file, not the Windows credential store; changing email, password or phone opens Steam's website |
| Offline mode and reconnecting | 1 | Whether Steam counts playtime recorded offline is unconfirmed |
| Library | 0.75 | Collection edits aren't saved back to Steam; dynamic collections are skipped |
| Downloads and installs | 1 | Copies from another PC on the local network go through the official client |
| Store | 0.75 | Checkout happens on Steam's website (Steam requires it); no discovery queue; can't write reviews |
| Friends and chat | 0.75 | No group chats or voice chat |
| Community | 0.5 | Someone's friends and reviews open Steam's website |
| Inventory and Market | 0.75 | Trade offers open Steam's website; no Market search page |
| Steam Cloud | 1 | Can't delete files from the cloud |
| Steam features inside games | 0.75 | Networking sockets / messages through Valve's relays (strangers on the official client); hosting game servers; inventory item definitions |
| Shift+Tab overlay | 0.85 | Drawn inside D3D11, D3D12, D3D9, OpenGL and Vulkan games (with window overlay fallback); no in-game web browser or screenshots |
| Notifications and tray | 1 | |
| Settings, languages, updates | 0.75 | English and Russian only; Windows only |
| Big Picture | 0.75 | Fullscreen controller and keyboard navigation for library, store, downloads, friends, chat, and settings |
| Remote Play | 0.25 | Playing on another screen needs Valve's Steam or Steam Link, which Aurora only opens. Steam Input for games is under "Steam features inside games" |

---

## Sign-in and accounts

| | |
| --- | --- |
| Password with Steam Guard (email code, mobile code, approve on the phone) | Done |
| QR code from the Steam Mobile app | Done |
| Remember me, several saved accounts, switch account, ask at startup | Done |
| Refresh token storage | Per-user file in app data. Moving it to the Windows credential store is planned |
| Account details: email, phone, Steam Guard and authenticator with dates, password and email change dates, store country, wallet, VAC | Done, native (Credentials service) |
| Purchase history with "load more", refunds marked | Done, native (read from Steam's history page, like Steam's client) |
| Licenses and product key activations, searchable | Done, native |
| Steam Families: members, roles, cooldowns, invites, shared library with owners, a question before a shared game whose copies are all in use | Done, native (FamilyGroups service). Inviting, removing and limits open Steam's website |
| Family View (PIN) and the limits of a child: allowed games, closed parts of Steam, hours and minutes of play, content left out of the store and the community | Done. They apply to every page, link, shortcut, the tray, Big Picture and the overlay, and without a connection as they were at the last sign-in. A closed part or more time can be asked for. The limits themselves are changed on Steam's website. Tried with made-up families only |
| Playtime and requests of a Steam Family | Done, for reading. An answer is given on Steam's website |
| Changing email, password, phone, Steam Guard | Open Steam's website (they need Steam's own confirmation) |

## Offline mode and reconnecting

| | |
| --- | --- |
| "Connection error" window at startup with Retry and Start offline | Done. A rejected sign-in still goes to the sign-in screen |
| Offline mode sticks until you choose Go online, like Steam | Done |
| Library, installed games and Steam features in games while offline | Done (cached user and stats, stats queued until online) |
| Reconnect after the connection drops, without signing out | Done. Retries after 2, 5, 10, 20, 40 and 60 s, then every minute. A silent drop is noticed within about 100 s |
| Downloads pause while offline and resume after reconnecting | Done |
| Playtime while offline | Recorded and sent with `Player.RecordDisconnectedPlaytime`, the call Steam uses. Steam accepted it in a test, but the profile's playtime didn't change, so it's unconfirmed |
| Anti-cheat games offline | The official client is started in its own offline mode. Not tested live |
| Proxy | `STEAMINRUST_PROXY=http://host:port` for the Steam connection, `HTTPS_PROXY` for the rest |

## Library

| | |
| --- | --- |
| Every owned game (all licenses through PICS) and installed games | Done |
| Search, filters (genre, features, Steam Deck status, installed, played), sort by name, recent, hours, size | Done |
| Home with recent games and shelves, game page with art, play bar, news and achievements | Done |
| Game page: friends who play or played it with their hours, the DLC you own and the rest of the store's | Written from the message definitions, not tried with Steam's servers yet |
| Collections, including your Steam Favorites and Hidden | Read from Steam. Edits stay local for now |
| Removing a free game, or one that came with a subscription, from the account | Under the Steam Desktop theme. Written from the message definitions, not tried with Steam's servers yet |
| Non-Steam games, each with its start folder, icon and pictures | Done |
| A name to sort a game by, in the lists of the library and in Big Picture | Done. It stays on this computer |
| Place and size of the logo on the page of a game | Done under the Steam theme. It stays on this computer |
| Install states everywhere: list row with progress, game page, right-click menu, Properties | Done |
| Properties: general, launch options, language, updates, installed files, versions and betas (not those that need a code: a game on such a version is only updated by Steam), DLC, Steam Cloud, Workshop, controller, privacy | Done |
| Verify files, uninstall, desktop shortcuts, browse local files (also while installing) | Done |
| Achievements with rarity, sorting and comparing with a friend | Done |

## Downloads and installs

| | |
| --- | --- |
| Aurora's own depot downloader (manifests, chunks, decryption, decompression) | Done |
| Queue, pause, resume, cancel; the download survives a restart and resumes | Done |
| Separate network and disk speeds, and what it's doing (downloading, writing to disk, verifying) | Done |
| Every Steam download region and partner CDNs, sorted by measured speed | Done |
| A cache server on the home network (LanCache), found as Steam finds it | Done, but not tried with a real cache yet. Only parts of games come from it, over plain HTTP, and each is checked against the manifest |
| Bandwidth limit, update schedule, downloads while playing, automatic updates | Done |
| Ask before quitting during a download | Done |
| Start a queued download at once, pause all, clear finished ones, start a game when its download is done | Done under the Steam theme |
| Install from another PC | Under the Steam theme, a button in the install window hands the game to the official client. Not tried with a second PC |
| Install, update, pause and uninstall games on another computer of the account | Done under the Steam theme; not tried with a second computer yet |
| Library folders: name, default, repair, removal, and space by kind of content | Done under the Steam theme. The default folder counts for Aurora only; names and the list are shared with Steam |
| Reorder the queue by dragging, taskbar progress | Done |
| Workshop items | Downloaded when you subscribe (installed games) and before each launch, like Steam; legacy single-file items too |

## Store

The pages of the store are native. Only the checkout is Steam's website.

| | |
| --- | --- |
| Front page, search, tags and genres with filters, wishlist | Done |
| Game pages: screenshots, trailers, description, requirements, languages, review score, tags, DLC | Done |
| Pictures and films in descriptions | AVIF pictures and WebM films need `ffmpeg`; not on Windows yet, where a film that also exists as MP4 plays |
| Game pages in the Steam interface: features by group, Steam Deck test, age rating, awards, curators, similar games, early access, time until a release | Done, from Steam's public pages. Friends who want the game and the languages of your account: written from the message definitions, not tried with Steam's servers yet |
| Search in the Steam interface: languages, features, controllers, accessibility, Steam Deck, VR | Done; the filters are part of the address, so Back returns to them |
| Trailers | Native player (`crates/video`): HLS streaming, Media Foundation H.264 and AAC, full screen, quality and volume |
| Prices in your wallet's currency, "In library" marks | Done |
| Cart (the same cart as the website), product keys, wallet balance | Done |
| Gifts, including games you already own, with a check that Steam will deliver to the friend's region | Done |
| Price history | Through IsThereAnyDeal, with your own free key |
| Checkout | Opens Steam's website, on Linux in Aurora's own window. That window also shows the page of PayPal or a bank, with the name of their host, until Steam has it back |
| Points Shop: browse, buy with points, take the free item of a sale, use what was bought | Browsing is done. The rest is in the Steam Desktop theme and wasn't tried with Steam's servers yet |
| Discovery queue, writing reviews, microtrailers on hover | Not yet |

## Friends and chat

| | |
| --- | --- |
| Friends list with live status, the game being played and rich presence | Done |
| One-to-one chat with history, typing indicator and unread counts | Done |
| Separate Friends & Chat window that works while the main window is in the tray | Done |
| Right-click menu: join game, view server info (live A2S query), watch game, view game info, invite to play, nickname, favorites, remove, block | Done |
| Add friends, friend code, accept or ignore requests | Done |
| Categories of friends, kept by Steam: create, rename, choose the members, remove | Written from the message definitions, not tried with Steam's servers yet |
| Invitations to Remote Play Together | The card hands them to Steam, or to Steam's page for the Steam Link app. Not tried with a real invitation |
| Group chats | Not yet |
| Voice chat | Settings, microphone test and the controls of a call, in the Steam interface. There is no connection to Steam's voice servers yet, so the buttons open Steam's web chat in Chrome, Chromium or Edge |

## Community

| | |
| --- | --- |
| Profiles: background, also one that moves, avatar frame, level, badges, showcases, comments (read and post) | Done. A moving background needs ffmpeg on Linux and plays when its video is H.264, which most are |
| Someone's games, inventory, wishlist, screenshots, artwork, videos, Workshop items and guides | Done |
| Your own screenshots, on this computer and on your profile: share with a caption, spoiler tag and visibility, save, send to a chat, delete | Done, with the profile's list in the Steam Desktop theme. Uploading and deleting there weren't tried with a real account. Not for games that aren't from Steam |
| Game recordings that Steam made on this computer: list, play with the timeline and its marks, cut clips, export to MP4 as they are or with another size, frame rate, bitrate and codec | Done in the Steam Desktop theme. Steam does the recording, for games that start through the official client. New clips stay in Aurora: Steam doesn't list them. H.265 and AV1 recordings can be cut and exported but not played. Not tried yet with a recording of Steam's own |
| Recordings: set marks on the timeline, share a clip by link, send it to a chat, a phone or another PC, copy it as a file | Not yet |
| Community hub per game: screenshots, artwork, videos, news | Done |
| Workshop item pages: media, description, required items, change notes, comments; subscribe, rate, favorite | Done. Rating and favoriting weren't tested on a real account |
| Guides: list, sorts, search, reader with contents | Done |
| Discussions: forums, topics, threads with quotes and spoilers, answers, new discussions | Done. Posting wasn't tested on a real account |
| Steam groups: front, announcements, discussions, events, members, comments; joining, leaving, invitations | Done. A single announcement or event opens Steam's website. Joining, leaving and commenting weren't tested on a real account |
| Steam Support: your requests and replies | Done. New requests open Steam's help site |
| Badges and trading cards: the list with Steam's orders, the cards of a set, crafting, the Market page of a missing card | Done in the Steam Desktop theme. Crafting wasn't tested on a real account |
| Someone's friends and reviews | Open Steam's website |

## Inventory and Market

| | |
| --- | --- |
| Every game's inventory with the game's own filters and rarity colors | Done |
| Market price, order book, price chart, estimated value, in your currency | Done. The value of a whole inventory comes from the Market's search, a hundred items at a time |
| Sell, quick sell, sell to the highest buy order, your listings and buy orders | Done. Steam's fees per currency; you confirm in the Steam Mobile app |
| Trade offers | Open Steam's website |
| Market search and history pages | Open Steam's website |

## Steam Cloud

| | |
| --- | --- |
| Per-game toggle, sync before launch and after quit, usage | Done |
| Conflicts, with a backup of the saves that are replaced here or in the cloud | Done |
| Saves changed offline upload by themselves once online | Done |
| Exiting waits up to a minute for saves that are on their way, and asks while a game runs whose saves Aurora sends | Done |
| Question before a game starts while another computer still has saves to upload | Done |
| Deleting cloud files | Not yet |

## Steam features inside games

Details: [steam-compatibility.md](steam-compatibility.md).

| | |
| --- | --- |
| Games can use Aurora's 64-bit or 32-bit `steamclient` as a fallback | Done |
| Games with VAC, Easy Anti-Cheat or BattlEye start through the official client, silently | Done. Our DLL is never used for them |
| User, apps, achievements, stats, cloud, friends, auth tickets, encrypted app tickets | Done |
| Lobbies (`ISteamMatchmaking`) through Steam's matchmaking service | Done |
| P2P (`ISteamNetworking`) between Aurora players | Done, with UDP hole punching |
| P2P (`ISteamNetworking`) with players on the official client | Done: Valve's libjingle protocol, direct or through Valve's relays. Tested joining an official player's Human Fall Flat lobby |
| Leaderboards, global achievement percentages, avatars, `ISteamHTTP` | Done |
| Exact interface layouts for SDK 1.3x–1.6x (91 versions, both bitnesses) | Done |
| `ISteamNetworkingSockets` / `ISteamNetworkingMessages` with players on the official client | Partly: Valve's protocol (Steam-signed certificates, rendezvous, encrypted SNP) over direct ICE connections, which official players allow for friends. No Steam Datagram Relay, which the official client uses for strangers. Not yet tested against an official player |
| `ISteamNetworkingSockets`, `ISteamNetworkingMessages` between Aurora players | Done, on Valve's protocol over ICE (P2P; connecting by IP to dedicated servers isn't possible) |
| Workshop (`ISteamUGC`): queries, subscriptions, votes, favorites, downloads, publishing/updating | Done (publishing supports create, metadata/tags/visibility, preview & single-file cloud content, delete; multi-file depot uploads not yet supported) |
| Inventory (`ISteamInventory`): items, drops, promos, crafting, properties, item definitions | Done (item definitions load via CM / Web API with local digest cache; no purchases) |
| Server browser (`ISteamMatchmakingServers`): internet and LAN lists, ping, players, rules | Done |
| Screenshots (`ISteamScreenshots`) into the Steam screenshot folder | Done. They enter Steam's own list once they are shared |
| Steam Input on Xbox-style pads with the game's bindings, plus SDL3 gyro/accel (`GetMotionData`) | Done. Trackpads on Windows only. No binding panel inside a game |
| Hosting game servers (`ISteamGameServer`, `ISteamGameServerStats`) | Partly: local/listen server lifecycle, metadata, A2S_INFO/PLAYER/RULES responder, fail-closed Steam auth ticket validation and server stats; public master-server registration needs a separate Steam GS connection |

## Shift+Tab overlay

| | |
| --- | --- |
| Opens over the running game with Shift+Tab, or other keys chosen in Settings > In game, only while the game's window is in front | Done |
| Drawn inside the game, like Steam's, so it works in exclusive full screen and the game keeps focus | Done for D3D11, D3D12, D3D9/D3D9Ex, OpenGL, and IAT-linked Vulkan games Aurora starts with its steamclient (32- and 64-bit, Windows and Proton). Vulkan games that load `vulkan-1.dll` strictly via `GetProcAddress` (without a registered implicit Vulkan layer JSON) and any other unhooked games automatically fall back to the window overlay |
| Mouse and keyboard go to the overlay while it's open; the cursor shows and the game gets `GameOverlayActivated_t` | Done |
| Game overview, achievements, friends, chat, notes, guides, discussions, hub, store page | Done, in floating windows |
| Pin windows over the game with adjustable opacity | Done |
| Games with anti-cheat | The official-client fallback uses Steam's overlay. Headless launches show a warning the first time. |
| Game invites in chat show as cards with a Join button (Steam's `[gameinvite]` markup). Friend menus offer "Invite to lobby" or "Invite to game" from what the game reports, else "Invite to play", all sent as real Steam invites | Done |
| In-game web browser, screenshots (F12), FPS counter | Not yet |

## Notifications and tray

| | |
| --- | --- |
| All Steam notification types with game art or avatars, toasts | Done |
| Where each kind shows: email, pop-up, mobile app, bell | Done in the Steam Desktop theme, not tried with a real account. The choice of wishlist categories is missing |
| Tray icon with Steam's menu, close to tray, and on Linux the five games played last | Done |

## Settings, languages, updates

| | |
| --- | --- |
| Settings: account, friends, security, notifications, interface, appearance, store, library, downloads, storage, cloud, in game, accessibility, plugins | Done |
| Devices signed in to the account, and signing one out | Done in the Steam Desktop theme, not tried with a real account. Steam may ask for the website instead |
| System information, and a report with the last crash and the end of the log, to read and to copy | Done. Nothing is sent |
| Themes, accent color, UI scale | Done |
| English and Russian, picked from the system language | Done. Other languages aren't translated yet |
| Installer, uninstaller, background updates checked with SHA-256 | Done |
| Plugins in sandboxed [Rhai](https://rhai.rs) scripts with permissions | Done. Network access for plugins is planned |
| Linux and macOS | Not yet |
