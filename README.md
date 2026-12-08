# Quick Replay for OBS

[Русский](README.ru.md)

Replays and clips for any game. Like Steam recording, but without Steam.

## Install

[Download](../../releases/latest). Needs Windows 10 or 11. The app installs [OBS Studio](https://obsproject.com/) and ffmpeg itself if they are missing.

The installer is not signed yet: "More info" → "Run anyway".

## How to use

1. Settings → Games → pick the game from the list of running programs.
2. Play. Recording starts by itself.
3. Open the app from the tray and scroll back.
4. Shift + drag on the timeline → "Save clip".

`Ctrl+Shift+R` replay · `Ctrl+Shift+S` clip of the last 30 seconds · `Ctrl+Shift+M` mark

The whole screen is recorded. The microphone is not.

## Build

```powershell
npm install
```

```powershell
npm run tauri build -- --no-bundle
```

## Code signing policy

Free code signing provided by [SignPath.io](https://signpath.io), certificate by [SignPath Foundation](https://signpath.org).

- Committers and reviewers: [dmitrymuffin](https://github.com/dmitrymuffin)
- Approvers: [dmitrymuffin](https://github.com/dmitrymuffin)

Releases are built from this repository by [GitHub Actions](.github/workflows/release.yml).

## Privacy

This program will not transfer any information to other networked systems unless specifically requested by the user or the person installing or operating it. It checks GitHub for updates and downloads OBS Studio and ffmpeg when asked.

[MIT](LICENSE)
