# Changelog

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
