# Changelog

## 0.3.0 – 2026-12-29

### Added

- The app also tells how to use
  [PS5 Presence Server](https://github.com/ZoniBoy00/ps5-presence-server), which
  needs neither etaHEN nor nexHEN.
- Tells when a newer version has been released and links to it. It asks GitHub once
  a day, which can be turned off in Settings, and installs nothing by itself.
- `ps5-presence-cli --check-update` does the same check once.
- The log is also written to a file next to the settings. The Log tab can copy it
  and show the file.
- The log tells more: how long a game was running, changed settings, what Discord
  shows, and when the PS5 goes off or quiet. **Show details** adds the lookups.

### Changed

- The log shows the time of day, and problems in colour.
- `ps5-presence-cli` prints the time on every line. `--verbose` adds the details.

## 0.2.1 – 2026-12-27

### Added

- Recognises the Overdrive store, with its icon.

## 0.2.0 – 2026-12-27

### Added

- A state of its own for a console that is off, in rest mode or without its RPC
  server. Discord shows nothing then, and sharing continues by itself.
- Packages for Linux and macOS.
- Settings for how soon the presence is cleared after the PS5 goes quiet
  (1 minute by default) and how long the home screen is shown (15 minutes).

### Changed

- New look: the cover colours the whole window, and one line shows whether
  anything is reaching Discord.
- New icon. With an offline dot, it also stands in for the game while the PS5 is off.
- Sharing is turned on and off with a switch.

### Fixed

- A console that keeps reporting the home screen in rest mode no longer stays on
  Discord for good.
- A game no longer stays on Discord when the console can't name the title for
  five minutes.

## 0.1.0 - 2026-12-26

First release.

### Added

- Desktop app with connection status, current game, settings and log. It stays
  in the tray and can start when you sign in.
- Console program for use without a window.
- Support for the Discord RPC servers of etaHEN (PS5) and nexHEN (PS5 and PS4).
- Names, covers and a View game button for PS4 and PS5 games.
- SerialStation and the PlayStation Store as further sources of names and covers,
  for games and regional versions the patch sites miss. All three known versions
  of Grand Theft Auto VI are recognised.
- Homebrew stores and apps by name, from ProsperoStore's list of about 300 and a
  few well-known ones it lacks. They show up as "Homebrew" or "Homebrew store"
  instead of "PS5 game".
- Your own name, cover and type for any title.

### Compared with ps5-rpc-client

- Keeps one steady connection instead of reconnecting all the time.
- Keeps the elapsed time through short connection drops, and clears the presence
  when the console is gone.
- Brings the game back after Discord restarts.
- Says so when Discord refuses the application ID.
- Homebrew comes from ProsperoStore, as pkg-zone's API no longer finds it.
- No Docker image.
