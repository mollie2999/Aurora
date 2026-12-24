# Writing Aurora plugins

A plugin is a folder with a manifest (`plugin.toml`) and a script written in
[Rhai](https://rhai.rs/book/), a small scripting language. It can react to
events, show notifications, and add its own page to Aurora.

Plugins run in a sandbox. They cannot read files, use the network, or start
programs, and they only get the permissions you approve. They do not change
Aurora's own interface; for that, write a [theme](THEMING.md).

There is no plugin store yet. Plugins made for Millennium or SteamBrew do not
work in Aurora.

## Install a plugin

1. Open **Settings → Plugins** and click **Open plugins folder**.
2. Put the plugin's folder in there, so that you have
   `plugins/<plugin>/plugin.toml`.
3. Click **Reload**, then turn the plugin on. Aurora lists the permissions it
   asks for before it starts.

The plugins folder is normally:

| System | Folder |
|---|---|
| Linux | `~/.config/steaminrust/plugins` |
| Windows | `%APPDATA%\SteamInRust\SteamInRust\config\plugins` |

Two example plugins are already there, turned off:
[Friend Alerts](../crates/plugins/examples/friend-alerts/main.rhai) and
[Backlog Picker](../crates/plugins/examples/backlog/main.rhai). Copy one under a
new folder name and a new `id` to start your own. Aurora puts the originals back
if you delete their folders.

## Your first plugin

Create `plugins/session-counter/plugin.toml`:

```toml
id = "session-counter"
name = "Session Counter"
version = "1.0.0"
author = "Your name"
description = "Counts how many times you started a game."
permissions = ["storage", "notifications"]

[page]
title = "Sessions"
icon = "controller"
```

And `plugins/session-counter/main.rhai`:

```rust
fn count() {
    let saved = storage_get("count");
    if saved == () { 0 } else { parse_int(saved) }
}

fn on_event(name, data) {
    if name == "game_started" {
        let n = count() + 1;
        storage_set("count", n);
        notify("Game session number " + n);
    }
}

fn page() {
    [
        #{ type: "heading", text: "Sessions" },
        #{ type: "stat", label: "Games started", value: count() },
        #{ type: "button", id: "reset", text: "Start again from zero" },
    ]
}

fn on_click(id) {
    if id == "reset" {
        storage_set("count", 0);
    }
}
```

Click **Reload** in **Settings → Plugins** and turn it on.

## The manifest

| Key | Required | Meaning |
|---|---|---|
| `id` | Yes | Unique name: letters, digits, `-` and `_`. If two plugins share an `id`, neither loads |
| `name` | Yes | Name shown to the user |
| `version` | No | Defaults to `0.1.0` |
| `author` | No | Shown in Settings and on the plugin's page |
| `description` | No | Shown in Settings |
| `permissions` | No | List of [permissions](#permissions). An unknown one stops the plugin from loading |
| `main` | No | Script file inside the plugin's folder. Defaults to `main.rhai`; links and `..` are refused |
| `[page]` | No | Adds a page to Aurora's navigation. Needs a `title`; `icon` is optional |

Icons: `bell`, `dice`, `chat`, `star`, `chart`, `trophy`, `fire`, `clock`,
`users`, `note`, `globe`, `controller`, `lightning`, `gear`. Anything else shows
a puzzle piece.

## Permissions

| Permission | Allows |
|---|---|
| `account.read` | `me()` |
| `friends.read` | `friends()` and the `friend_*` events |
| `library.read` | `library()` |
| `chat.read` | The `message` event |
| `chat.write` | `send_message()` |
| `status.write` | `set_status()` |
| `notifications` | `notify()` |
| `storage` | `storage_get()` and `storage_set()` |

`chat.read`, `chat.write` and `status.write` are shown with a warning. Calling a
function without its permission is an error. If an update to your plugin asks for
a new permission, Aurora stops it until the user approves again.

## Functions

| Function | What it does |
|---|---|
| `log(text)` | Adds a line to the plugin's log in Settings. `print` and `debug` do the same |
| `now()` | Current time, in seconds since 1970 (UTC) |
| `notify(text)` | Shows a notification inside Aurora, up to 300 characters |
| `me()` | `#{steam_id, name, status}`, or `()` when it isn't known |
| `friends()` | Array of `#{steam_id, name, status, game}`. `game` is `()` when they aren't playing |
| `library()` | Array of `#{app_id, name, installed, playtime_minutes}` |
| `set_status(status)` | `"online"`, `"away"`, `"busy"` or `"invisible"` |
| `send_message(steam_id, text)` | Sends a chat message to someone on your friends list, up to 2,000 characters |
| `storage_get(key)` | The saved text, or `()` if there is none |
| `storage_set(key, value)` | Saves a value as text |

Good to know:

- `steam_id` is text, not a number. `app_id` is a number.
- `status` is the English name, for example `"Online"`, `"Offline"`, `"Busy"`,
  `"Away"`, `"Snooze"` or `"Invisible"`.
- `playtime_minutes` comes from this PC. It is `0` for games that aren't
  installed.
- Storage only keeps text, so turn numbers back with `parse_int()`. It holds 200
  keys of up to 100 characters, with values of up to 16,384 characters. It is
  saved in the `plugin-data` folder next to `plugins`.

Rhai's own functions (text, arrays, maps, maths) also work. `eval` and `import`
are turned off, so a plugin is a single script.

## Hooks

Aurora calls these functions if your script has them:

| Hook | When |
|---|---|
| `on_load()` | The plugin starts |
| `on_event(name, data)` | Something happened, see below |
| `page()` | The plugin's page is on screen. Returns an array of [widgets](#widgets) |
| `on_click(id)` | A button on the page was clicked |

| Event | `data` | Permission |
|---|---|---|
| `logged_in` | empty | none |
| `game_started`, `game_stopped` | `app_id` | none |
| `friend_online`, `friend_offline` | `steam_id`, `name` | `friends.read` |
| `friend_game` | `steam_id`, `name`, `game` (`()` when they stop playing) | `friends.read` |
| `message` | `steam_id`, `name`, `text` | `chat.read` |

- `on_load()` runs before Aurora hands over any data: `me()` is `()`, and
  `friends()` and `library()` are empty. Read them in `on_event` or `page`.
- `page()` runs again each time the page is drawn, so keep it light and do the
  work in `on_event` or `on_click`.
- Variables declared at the top of the script keep their value between hooks,
  until the plugin is reloaded. Only the hooks see them: pass them as arguments
  to your other functions.

## Widgets

| Widget | Shows |
|---|---|
| `#{type: "heading", text: "Hi"}` | A title |
| `#{type: "text", text: "Hi"}` | Normal text |
| `#{type: "muted", text: "Hi"}` | Dimmed text |
| `#{type: "button", id: "go", text: "Go"}` | A button. A click calls `on_click("go")` |
| `#{type: "stat", label: "Games", value: 12}` | A number or short text with a label |
| `#{type: "progress", value: 0.5}` | A bar from `0.0` to `1.0`. Whole numbers don't work: write `1.0`, not `1` |
| `#{type: "game", app_id: 440}` | A game card that opens the game in the library |
| `#{type: "row", items: [...]}` | Widgets side by side |
| `#{type: "separator"}` | A line |

Widgets with an unknown `type` are left out.

## Limits

| Limit | Value |
|---|---|
| Script size | 512 KiB |
| Operations per hook | 2,000,000 |
| Nested function calls | 32 |
| Text length | 64 KiB |
| Array / map size | 20,000 / 5,000 items |
| Notifications, messages and status changes per hook | 32 |
| Widgets per page | 500, with rows nested up to 8 deep |
| Log | Last 200 lines, of which Settings shows 30 |

A hook that goes over a limit or hits an error stops there. The error is shown
in **Settings → Plugins** and in the plugin's log.
