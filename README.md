<p align="center">
  <img src="assets/banner.svg" alt="PS5 Presence: Discord Rich Presence for PS5 and PS4" width="100%">
</p>

<p align="center">
  <a href="https://github.com/ZoniBoy00/ps5-presence/releases/latest"><img src="https://img.shields.io/github/v/release/ZoniBoy00/ps5-presence?style=for-the-badge&labelColor=0d1533&color=3f8cff" alt="Latest release"></a>
  <a href="https://github.com/ZoniBoy00/ps5-presence/actions/workflows/build.yml"><img src="https://img.shields.io/github/actions/workflow/status/ZoniBoy00/ps5-presence/build.yml?branch=main&style=for-the-badge&labelColor=0d1533" alt="Build status"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-8f7bff?style=for-the-badge&labelColor=0d1533" alt="MIT license"></a>
</p>

<p align="center">
  <strong>Shows what is running on your jailbroken PS5 or PS4 as Discord Rich Presence.</strong><br>
  Works with etaHEN, nexHEN or its own server payload.
</p>

<p align="center">
  <a href="https://github.com/ZoniBoy00/ps5-presence/releases/latest"><strong>Download</strong></a> &nbsp; / &nbsp;
  <a href="#setup">Setup</a> &nbsp; / &nbsp;
  <a href="#troubleshooting">Troubleshooting</a> &nbsp; / &nbsp;
  <a href="#building">Building</a> &nbsp; / &nbsp;
  <a href="CHANGELOG.md">Changelog</a>
</p>

<p align="center">
  <img src="assets/screenshot.png" alt="The app showing the current game, its cover and the connection to Discord" width="440">
</p>

## Features

- Names and covers for PS4 and PS5 games, with a link to the game
- Recognises homebrew stores and apps, such as BlackBox, Orbit Store and Itemzflow
- Lets you set your own name, cover and type for any title
- Runs in the tray and can start when you sign in
- Clears your profile when the console is turned off, and continues by itself when
  it is back
- Includes a console program for servers and scripts

## Setup

### 1. Console

The console needs one of these RPC servers:

| Server | Consoles | How to turn it on |
| --- | --- | --- |
| [nexHEN](https://github.com/ItsJokerZz/nexHEN) | PS5, PS4 | **Configuration > Services > Discord RPC Server** in the toolbox |
| [etaHEN](https://github.com/etaHEN/etaHEN) 1.4b or newer | PS5 | `discord_rpc=1` under `[Settings]` in `/data/etaHEN/config.ini` |
| [PS5 Presence Server](https://github.com/ZoniBoy00/ps5-presence-server) | PS5, tested on 14.40 | Download the payload and start it after the jailbreak. It needs neither HEN. |

Use only one of them at a time, as they share port 8000.

Give the console a fixed IP address if you can, so you don't have to change it in
the app later.

### 2. Discord

Create an application in the
[Discord developer portal](https://discord.com/developers/applications) and copy
its application ID. Friends see the application's name, so call it something like
"PlayStation 5".

### 3. App

Download the file for your system from the
[latest release](https://github.com/ZoniBoy00/ps5-presence/releases/latest):

- **Windows:** put `ps5-presence.exe` in a folder where it can stay, and run it.
  The file is not signed, so Windows may warn about an unknown publisher: choose
  **More info > Run anyway**.
- **macOS 11 or newer:** unpack `ps5-presence-…-macos-universal.zip` and move
  **PS5 Presence** to Applications. It is not notarised by Apple, so the first
  start is blocked: open **System Settings > Privacy & Security** and choose
  **Open Anyway**. Allow access to the local network when macOS asks.
- **Linux (x86-64):** unpack `ps5-presence-…-linux-x86_64.tar.gz` and run
  `./install.sh`. It installs for your user only, without root. It needs glibc
  2.35 or newer, as in Ubuntu 22.04 and Debian 12.

Open the app, enter the console's IP address and the application ID, and save.

The Discord desktop app has to run on the same computer. Closing the window
leaves PS5 Presence in the tray; quit it from the tray menu. On Linux there is no
tray, so closing the window quits.

## Troubleshooting

| What you see | What to do |
| --- | --- |
| The RPC server is off | Turn it on as described in step 1. |
| Waiting for the PS5, or The PS5 is quiet | Wait 20 seconds. If it stays, close other clients: etaHEN serves only one at a time. |
| The PS5 is off, although it is on | Check its IP address in Settings. |
| The home screen disappears from Discord | It is hidden after 15 minutes, because a console in rest mode can look the same. Change the time in Settings. |
| Unknown application ID | Copy the application ID again from the developer portal. |
| Discord is connected, but your profile shows nothing | Turn on **Share my activity** in Discord's Activity Privacy settings. |
| A title ID instead of a name, or no cover | No database has it yet. Use **Change details**. |
| The wrong name or type for a homebrew app | It shares its ID with a real game. Use **Change details**. |

The HEN itself, its toolbox and payloads can't be shown, because the console only
reports apps.

## Console program

`ps5-presence-cli` does the same without a window:

```sh
ps5-presence-cli --ps5 192.168.1.50 --app-id 123456789012345678 --save
ps5-presence-cli
```

The first line stores the settings, the second one runs with them. The desktop app
uses the same settings. `PS5_HOST`, `PS5_PORT` and `DISCORD_APP_ID` also work as
environment variables, and `--help` lists the rest.

`ps5-presence-cli --check-update` looks for a newer version and exits with 0 when
there is none, 10 when there is one and 1 when the check failed.

## Updates

Once a day the app asks GitHub for the number of the latest release. When there is a
newer one, it shows a link; it never downloads or installs anything by itself. GitHub
sees your IP address and the app's version, but nothing about the console, games or
Discord. Turn off **Look for updates** in Settings to check only when you press
**Check now**.

## Settings file and log

| System | Location |
| --- | --- |
| Windows | `%APPDATA%\ps5-presence\config\config.toml` |
| Linux | `~/.config/ps5-presence/config.toml` |
| macOS | `~/Library/Application Support/ps5-presence/config.toml` |

The log is in the same folder as `config.log`, and older lines are in
`config.old.log`. Each takes up to about 1 MB. The log contains your Discord name, the
console's address and what was played, so look through it before you share it.

## Building

You need Rust 1.95 or newer. On Linux the desktop app also needs `pkg-config` and
`libfontconfig1-dev`.

```sh
cargo build --release                         # both programs
cargo build --release --no-default-features   # only the console program
cargo test
cargo run --example fake_ps5                  # a simulated console on port 8000
```

Every Linux and macOS package is started once on GitHub against a simulated
console, but they have been tried less than the Windows version. Please
[report](https://github.com/ZoniBoy00/ps5-presence/issues) what doesn't work.

## Credits

- [ps5-rpc-client](https://github.com/jeroendev-one/ps5-rpc-client) for the
  original idea and the image for titles without a cover
- [ORBISPatches](https://orbispatches.com),
  [PROSPEROPatches](https://prosperopatches.com),
  [SerialStation](https://serialstation.com),
  [ProsperoStore](https://prosperostore.net) and the PlayStation Store for names
  and covers. The app sends them only the title ID.

## License

[MIT](LICENSE). The license covers the code, not `assets/fallback_ps5.webp` or
game covers.
