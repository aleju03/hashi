<p align="center">
  <img src="src-tauri/icons/128x128.png" width="96" height="96" alt="">
</p>

<h1 align="center">Hashi</h1>

---

Hashi is a small desktop app for Windows and Linux. Leave it open while you play, and every mania map
you finish on osu!stable, osu!lazer or Etterna goes to your [Mania Tracker](https://mania-tracker.com)
profile with its replay. Watching a replay or Auto doesn't count. If Mania Tracker can't be reached,
your plays wait on your computer until it's back.

It also shows the Mania Tracker leaderboard for the selected map and the mods you have on, even for
mods osu! doesn't keep a leaderboard for, like DT set to any rate or Invert. You also get an overlay you
can use over the game or in OBS, an analysis after each play and a skin editor, and you can change a
map's rate, OD and HP or cut out a part of it to practice.

## Install

Download it from [mania-tracker.com/hashi](https://mania-tracker.com/hashi) or the
[Releases](../../releases) page.

On Windows 10 or 11, open `Hashi-Setup.exe`. If Windows says "Windows protected your PC", click
"More info", then "Run anyway".

On Linux (x86_64):

| Package | How to install |
|---|---|
| AppImage (any distro) | `chmod +x "Hashi_x.y.z_amd64.AppImage"`, then run it |
| .deb (Debian, Ubuntu, Mint) | `sudo apt install "./Hashi_x.y.z_amd64.deb"` |
| .rpm (Fedora) | `sudo dnf install "./Hashi-x.y.z-1.x86_64.rpm"` |
| .rpm (openSUSE) | `sudo zypper install "./Hashi-x.y.z-1.x86_64.rpm"` |

Then click "Connect to Mania Tracker" and approve it in your browser.

Closing the window quits the app, so use the hide to tray button if you want it to keep running.

## What gets sent

With each play it sends the replay, the app's version, which game it was, and the map's chart file if
Mania Tracker doesn't have it. Plays osu! saved before you had Hashi are only sent if you pick them in
Local plays in the settings.

If you turn on rich presence, it also sends what you're doing in the game and the current map, mods
and speed. Liveplay mode also sends the keys you hold, the song's time, your health and your
judgements live while you play. If Mania Tracker doesn't have the map's chart, background or song,
those can be sent too.

It reads the game's memory to know what you're playing, but nothing leaves your computer apart from
what's above. Besides Mania Tracker, it only connects to osu!'s servers for your avatar and to GitHub
for updates.

## Troubleshooting

If a play doesn't show up, check that the line under your name shows the game and what you're doing
in it. If a play says "Not submitted", the reason is written under it.

If the overlay doesn't show over the game, play in borderless or windowed mode.

If Linux won't let it read osu!, run the `sudo setcap` command the app shows, and if you use the
AppImage, run it again after each update.

If the AppImage mentions `libfuse.so.2`, install `libfuse2` (Debian, Ubuntu 22.04), `libfuse2t64`
(Ubuntu 24.04 and later) or `fuse-libs` (Fedora).

If the tray icon doesn't show on GNOME, install the AppIndicator extension.

If you use a VPN or firewall on Windows, add `%LOCALAPPDATA%\Hashi\Hashi.exe` to it.

For anything else, use "Report a problem" in the settings.

## Your data

Settings, unsent plays and the log (`bridge.log`) are in `%APPDATA%\Hashi` on Windows and
`~/.config/hashi` on Linux. Deleting that folder signs you out and deletes any plays that weren't sent
yet.

## License

MIT, see [LICENSE](LICENSE).

- The font in `counter/fonts` is built on Outfit, under the SIL Open Font License.
- osu!'s default skin art in `helper/assets/osu-default` is ppy's, under
  [CC BY-NC 4.0](helper/assets/osu-default/LICENSE.txt).
- The memory reader started from [LeoBlack's osu!mania map analyser](https://github.com/LeoBlackMT/osumania_map_analyser),
  under [MIT](reader/LICENSE-LEOBLACK).
