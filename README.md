# PS5 Presence

Shows the game running on your jailbroken PS5 as Discord Rich Presence. A Rust
rewrite of the idea behind
[ps5-rpc-client](https://github.com/jeroendev-one/ps5-rpc-client).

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

Run `ps5-presence`, fill in the PS5's address and the application ID, and save.
On Windows and macOS the app stays in the tray when you close the window; quit
it from the tray menu. On Linux closing the window quits.

Homebrew has no public database to ask, so it shows up as its title ID. **Change
name or cover** gives any title a name and cover of your own.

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

## Not yet tested

Developed on Windows against a simulated console. Not yet tried: a real PS5, a
presence accepted by a real Discord client, starting at sign-in, and the Linux
and macOS builds.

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
[PROSPEROPatches](https://prosperopatches.com) (PS5). Only the title ID is sent
to them, once per title. The image for
titles without a cover (`assets/fallback_ps5.webp`) comes from
[ps5-rpc-client](https://github.com/jeroendev-one/ps5-rpc-client).
