<p align="center">
  <img src="src-tauri/icons/128x128.png" width="96" height="96" alt="">
</p>

<h1 align="center">Hashi</h1>

<p align="center">
  Your osu!mania plays, map leaderboards and rich presence on <a href="https://mania-tracker.com">Mania Tracker</a>, as you play.
</p>

---

Hashi is a small desktop app for Windows and Linux. Connect it to Mania Tracker once and leave it
open while you play. Every mania map you finish on osu!stable or osu!lazer goes to your profile with
its replay, and the app shows where it ranked. While you pick a song, it shows the map's leaderboard
for the mods you have on, including boards osu! doesn't keep, like DT or HT at any rate, Invert or
No Release. Your profile can also show what you're playing right now.

It's also light. In the tray it uses next to no CPU and about 3 MB of memory on Windows.

Watched replays, other modes and plays with Auto or Relax are skipped. If Mania Tracker can't be
reached, plays wait on your computer until it's back.

## What you need

- Windows 10/11 or Linux (x86_64).
- To be logged in to Mania Tracker in your browser.

## Install

Download the latest version from [mania-tracker.com/hashi](https://mania-tracker.com/hashi). Every
release is also on the [Releases](../../releases) page.

On Windows, open `Hashi-Setup.exe`. It installs Hashi for your user in a few seconds, with no admin
rights, and opens it. If Windows says "Windows protected your PC", click "More info", then "Run
anyway". After that, open Hashi from the desktop or the Start menu. The app itself is
`%LOCALAPPDATA%\Hashi\Hashi.exe`, so you can delete `Hashi-Setup.exe`.

On Linux:

| Package | How to install |
|---|---|
| AppImage (any distro) | `chmod +x "Hashi_x.y.z_amd64.AppImage"`, then run it |
| .deb (Debian, Ubuntu, Mint) | `sudo apt install "./Hashi_x.y.z_amd64.deb"` |
| .rpm (Fedora) | `sudo dnf install "./Hashi-x.y.z-1.x86_64.rpm"` |
| .rpm (openSUSE) | `sudo zypper install "./Hashi-x.y.z-1.x86_64.rpm"` |

If the AppImage doesn't start and mentions `libfuse.so.2`, install FUSE 2: `sudo apt install
libfuse2` on Ubuntu 22.04 and Debian, `sudo apt install libfuse2t64` on Ubuntu 24.04 and later,
`sudo dnf install fuse-libs` on Fedora.

The tray icon needs a desktop that shows tray icons (GNOME needs the AppIndicator extension).

## Using it

Open Hashi, click "Connect to Mania Tracker" and approve the connection in your browser. Then leave
it open and play. Plays you finish while it isn't connected aren't sent later.

Each finished map appears at the top of the list and gets a stamp once Mania Tracker has checked it,
along with where it placed on the map's leaderboard. Click a play to open it on Mania Tracker, or
its rank to see the map's leaderboard, which you can narrow to a country or your friends, or search
for a player. While you're picking a song, the podium button next to the gear opens the selected
map's leaderboard. A play that hasn't been sent yet can be held back or removed. A play finished
while sending was off stays in the list, and once sending is back on it can still be sent for 3 days.

The chart icon next to a play's time opens its analysis, worked out on your computer from the
replay: how early or late you hit and let go of long notes, each finger's and each hand's accuracy,
how it went over the course of the map, and what stands out, with what fixing it would have been
worth on that play. On 5K, 7K and 9K the middle column counts for the hand you pick in the settings.
Plays you finish while sending is off are still analyzed, they just aren't sent. If you'd rather not
have any of it, turn off Analysis in the settings. Goals and your profile go with it.

To change a map, select it in osu! and click the pencil next to the gear. The map plays in your skin
with your changes on it, the whole of it laid out underneath. Change its rate (pitch kept or not),
its OD and HP, or turn on full LN, which holds every note until just before the next one in its
column. The new difficulty joins the map's set. To play only part of a long map, open Cut and drag
the two ends around the part you want, or pause on a note and set an end there. That makes a
difficulty with only those notes and the song cut to fit, which opens in osu! right away. Plays of a
part aren't sent. On lazer the pencil is scissors and only cuts, since lazer's own mods cover the rest.

Closing the window quits the app. The hide to tray button keeps it running in the background using
very little memory.

The overlay button in the window's corner (or Overlay in the tray menu) turns the window into a small
card that stays above the game, with the selected map's rating and dan. A play you just finished shows
up big on it while it's submitted, then with its rank and dan. The podium turns it into the selected
map's leaderboard. Drag it anywhere, and drag its corner to make it bigger or smaller. Its gear sets
how see-through it is, whether it shows the map's background, and whether it stays, fades or hides
while you play. Clicks go through it to the game while you play. Hovering over it shows the buttons to go
back to the full window or hide it to the tray. The game has to run borderless or windowed for the
card to show over it.

To show the same card on stream, pick what it shows under Stream overlay in the settings and copy its
link into OBS as a Browser Source. Its width sets how big the card is. It keeps working while Hashi
is in the tray, and shows only what's for your viewers.

The gear opens the settings, where you can choose whether to send your plays, share your live
status on your profile, or both. You can also have Hashi open on startup or start in the tray,
and change the theme. Disconnect signs the app out and revokes its access.

New versions show a note at the top of the app and install from there. Updates are signed, and the
app only installs files signed with Hashi's release key.

## What gets sent

For each play: the replay osu! saved, the chart file if Mania Tracker doesn't have that version, the
app's version and whether it was stable or lazer. With rich presence on, also what you're doing in
osu! and the current map, mods and speed. With Liveplay mode on, also the play as it happens, so
anyone can spectate: the replay osu! is recording (which columns are held and when), the song's
time, your health and counts, and the chart file when Mania Tracker asks for it. While someone is
spectating, it also sends the song file of a map Mania Tracker has no song for. To know what you're
playing, the app reads osu!'s memory on your computer, and only what's listed here leaves it. Apart
from Mania Tracker, the app only talks to osu!'s servers for your avatar and GitHub for updates.

## Troubleshooting

If the app says Linux won't let it read osu!, run the command it shows once (it looks like
`sudo setcap cap_sys_ptrace=eip /path/to/hashi-reader`). The .deb and .rpm do this when they install;
with the AppImage it's needed once, and again after updating Hashi.

If a play doesn't show up, check that the line under your name shows osu! and what you're doing in
it. Only finished plays count. If a play says "Not submitted", the reason is written under the stamp.

If you route apps through a VPN or a firewall, add `%LOCALAPPDATA%\Hashi\Hashi.exe`, not the setup
file.

For anything else, the log `bridge.log` in the data folder is the place to look, and worth
attaching to a report.

## Your data

Settings, unsent plays, the log and the connection live in `%APPDATA%\Hashi` on Windows and
`~/.config/hashi` on Linux. Deleting that folder signs the app out and forgets unsent plays.
Uninstall it the usual way; on Windows the uninstaller asks whether to delete your data too.

## License

MIT, see [LICENSE](LICENSE). Tracker Round in `counter/fonts`, built on Outfit, is under the SIL Open Font License.
osu!'s default skin art in `helper/assets/osu-default`, which the skin editor draws where a skin leaves something out, is
ppy's, under CC BY-NC 4.0 (see [its license](helper/assets/osu-default/LICENSE.txt)).
The part that reads osu!'s memory started from the reader in [LeoBlack's osu!mania map analyser](https://github.com/LeoBlackMT/osumania_map_analyser)
(MIT, see [reader/LICENSE-LEOBLACK](reader/LICENSE-LEOBLACK)) and has since grown Linux support, live play data for
spectating and the overlay, and a lot of fixes for both stable and lazer.
