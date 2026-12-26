# PS5 Presence

Shows the game running on your jailbroken PS5 (or PS4 with nexHEN) as Discord
Rich Presence. A Rust rewrite of the idea behind
[ps5-rpc-client](https://github.com/jeroendev-one/ps5-rpc-client).

![The app showing the current game](assets/screenshot.png)

**[Download for Windows](https://github.com/ZoniBoy00/ps5-presence/releases/latest)**
· [Changelog](CHANGELOG.md)

- Names and covers for PS4 and PS5 games, with a link to the game
- Knows homebrew stores and apps too, such as BlackBox, Orbit Store,
  ProsperoStore, RecompStore, Itemzflow and PS4-Xplorer
- Stays in the tray and can start when you sign in
- Reconnects by itself when the console, etaHEN, nexHEN or Discord restarts
- Your own name and cover for any title, homebrew included
- A console program for servers and scripts

## What you need

- A console with a Discord RPC server, from either of these:
  - [nexHEN](https://github.com/ItsJokerZz/nexHEN) on a PS5 or PS4: turn on
    **Configuration > Services > Discord RPC Server** in its toolbox.
  - [etaHEN](https://github.com/etaHEN/etaHEN) 1.4b or newer on a PS5: set this in
    `/data/etaHEN/config.ini`:

    ```ini
    [Settings]
    discord_rpc=1
    ```

- The Discord desktop app on the computer that runs PS5 Presence.
- A Discord application: create one in the
  [developer portal](https://discord.com/developers/applications) and copy its
  application ID. Friends see its name, so "PlayStation 5" is a good one.

A fixed IP address for the PS5 saves you from changing it here later.

## Desktop app

1. Download `ps5-presence.exe` from the
   [latest release](https://github.com/ZoniBoy00/ps5-presence/releases/latest) and
   put it in a folder where it can stay. There is no installer.
2. Run it. The file is not signed, so Windows may warn about an unknown
   publisher: choose **More info > Run anyway**.
3. Fill in the console's address and the application ID, and save.

On Windows and macOS the app stays in the tray when you close the window; quit
it from the tray menu. On Linux closing the window quits.

**Change name or cover** gives any title a name and cover of your own. Use it
when no database knows a title, or when homebrew shares its ID with a real game
and the wrong one shows up.

Only what runs as an app on the console can be shown. The HEN itself, its toolbox
and payloads are not, and count as the home screen or the game behind them.

## Without a window

```sh
ps5-presence-cli --ps5 192.168.1.50 --app-id 123456789012345678 --save
ps5-presence-cli
```

`--save` stores the settings, which the desktop app shares. `PS5_HOST`,
`PS5_PORT` and `DISCORD_APP_ID` work too. See `--help`.

## Settings file

| System  | Location |
| ------- | -------- |
| Windows | `%APPDATA%\ps5-presence\config\config.toml` |
| Linux   | `~/.config/ps5-presence/config.toml` |
| macOS   | `~/Library/Application Support/ps5-presence/config.toml` |

## When it doesn't work

- **Connected, waiting for data:** etaHEN serves one client at a time, nexHEN
  eight. Close other clients. After a reconnect, up to 20 seconds of waiting is
  normal with etaHEN.
- **Its Discord RPC server is not running:** turn it on as described above.
- **Discord is connected but nothing shows:** in Discord, turn on *Share my
  activity* under Activity Privacy.

- **A game shows up as its title ID or without a cover:** the databases don't
  have it yet. Set them with **Change name or cover**.

## Status

Used on Windows with a real PS5. The Linux version compiles but has not been run
yet, and macOS is untested. Neither has a download; build them as below.

## Building

Needs Rust 1.95 or newer. On Linux the desktop app also needs `pkg-config` and
fontconfig's development package (`libfontconfig1-dev` on Debian and Ubuntu).

```sh
cargo build --release                         # both programs
cargo build --release --no-default-features   # only the console program
cargo test
cargo run --example fake_ps5                  # a stand-in for the console, port 8000
```

`cargo test -- --ignored` also asks the real title databases, and checks that a
running Discord refuses a made-up application ID.

Names and covers come from [ORBISPatches](https://orbispatches.com) (PS4) and
[PROSPEROPatches](https://prosperopatches.com) (PS5). What they lack comes from
[SerialStation](https://serialstation.com) and the PlayStation Store, and
homebrew from [ProsperoStore](https://prosperostore.net). Only the title ID is sent to them.
The image for titles without a cover (`assets/fallback_ps5.webp`) comes from
[ps5-rpc-client](https://github.com/jeroendev-one/ps5-rpc-client).

Not affiliated with Sony, Discord or Rockstar Games. Game art and trademarks
belong to their owners.
