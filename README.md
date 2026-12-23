<div align="center">

# Spotifry
<p align="center"><img src=".github/assets/desktop-home.jpg" alt="Spotifry Home, with a song playing" width="900"></p>

**Ads are for someone else. Music for your ears.**
An ad-free music player for Linux, Windows and Mac.

[![Download the latest release](https://img.shields.io/badge/download-latest-FF8A3D?style=for-the-badge&labelColor=2B1408)](../../releases/latest)
[![Linux, Windows, Mac](https://img.shields.io/badge/Linux%20%C2%B7%20Windows%20%C2%B7%20Mac-FF8A3D?style=for-the-badge&labelColor=2B1408)](#download)
[![GPL-3.0 license](https://img.shields.io/badge/license-GPL--3.0-FF8A3D?style=for-the-badge&labelColor=2B1408)](LICENSE)

[**Download**](#download) · [**Features**](#features) · [**Music bot**](#discord-music-bot) · [**Disclaimer**](#disclaimer) · [**Build**](#build) · [**Discord**](https://discord.gg/HXEdru9u2y)

</div>

> [!IMPORTANT]
> Spotifry is not affiliated with or endorsed by YouTube, Google, Spotify, JioSaavn or Monochrome. Songs come from YouTube, fetched by your computer itself. Optional switches in Settings add other sources for songs they also have. There is no Spotifry server in between.

---

<h2 align="center"><a id="features"></a>Features</h2>

| Feature | Description |
|---|---|
| Search and play | Songs, albums, artists or playlists from YouTube. |
| Library and playlists | Save songs, build playlists, sort and reorder them. Import a public Spotify playlist from its link. |
| Artists and albums | An artist's songs and albums on one page. |
| Radio | Live stations by country. |
| Equalizer | Ready-made sounds, your own curve on a graph, and headphone corrections from AutoEq. |
| Speed and pitch | Set each one separately. |
| Trim | Cut the start and end of a song yourself. |
| Sleep timer | Fades the music out and stops after a set time. |
| Queue | Reorder, remove, shuffle. |
| Share | Send a song or playlist as a link, text or picture. |
| Lyrics | Line by line or word by word, when a lyrics source has the song. |
| Your rotation | Your minutes, plays, top songs and artists, and the days you played. It stays on your computer. |
| Media keys and tray | Control playback from your keyboard and the system tray. |
| Add-ons | Add extra lossless sources by pasting the link their maker gives you. Drag them into the order you want. They only get the song's title, artist and length. |
| Discord status | Shows the song you are playing on your Discord profile. Off until you turn it on. |
| Music bot | Plays your music into a Discord voice channel (see below). |
| Phone sync | Keeps your phone and computer the same over your own Wi-Fi (see below). |
| Backup | Saves your playlists, history and settings. |
| Look | Choose your accent colour. |
| Updates | The app tells you when a new version is out. |
| Error log | Settings → About → Copy error log, to paste into a bug report. It is kept only on your computer. |

**Optional extra sources.** Both are off by default. When a song is also there, it plays from there instead of YouTube. Without a sure match, it plays from YouTube.

- **320 kbps from JioSaavn.** Unofficial: reads JioSaavn's public website.
- **Lossless from Monochrome.** Unofficial: the server isn't ours and can stop working any day. Uses much more data.

<table>
  <tr>
    <td align="center">
      <img src=".github/assets/desktop-lyrics.jpg" alt="Now playing, with lyrics" width="440">
    </td>
    <td align="center">
      <img src=".github/assets/desktop-playlist.jpg" alt="A playlist in grid view" width="440">
    </td>
  </tr>
  <tr>
    <td align="center">
      <img src=".github/assets/desktop-rotation.jpg" alt="Your rotation" width="440">
    </td>
    <td align="center">
      <img src=".github/assets/desktop-radio.jpg" alt="Radio" width="440">
    </td>
  </tr>
</table>

---

<h2 align="center"><a id="phone-sync"></a>Phone sync</h2>

> [!NOTE]
> Phone sync is new and not in a release yet.

Pair your phone once, and your playlists, notes and listening history stay the same on both. They go straight from one to the other over your Wi-Fi, encrypted, with no account and no server. Saved song files are not copied.

1. On your computer, open **Settings → Sync** and click **Pair a phone**.
2. On your phone, open Spotifry, go to **Settings → Sync** and tap **Scan the code**.
3. If both show the same 6 digits, click **They match**.

Your phone starts each sync by itself while Spotifry is open on both, on the same Wi-Fi. If your phone can't connect, allow port 47821 for both TCP and UDP in your computer's firewall.

---

<h2 align="center"><a id="discord-music-bot"></a>Discord music bot</h2>

Spotifry can play your music into a Discord voice channel through a bot of your own. Friends in the channel use slash commands to add songs, see the queue and skip. The bot only runs while Spotifry is open on your computer, and the sound comes from your computer.

> [!WARNING]
> YouTube's rules don't allow playing its music to others. Use this for you and your friends, on your own server, at your own risk.

1. Go to [discord.com/developers/applications](https://discord.com/developers/applications), click **New Application**, open **Bot** and click **Reset Token**. Copy the token and keep it private.
2. In Spotifry, open **Settings → Discord → Music bot**, paste the token and click **Save**. The token stays on your computer and is never included in backups.
3. Click **Add the bot to a server** and pick the server in your browser.

Join a voice channel first, then type `/play <song>`, `/queue` or `/nowplaying`. DJs can also use `/playlist`, `/skip`, `/pause`, `/resume` and `/leave`. You choose the DJs, and where the bot answers, on the Music bot page. The bot leaves by itself 30 seconds after everyone else has left.

---

<h2 align="center"><a id="download"></a>Download</h2>

Get the newest file from [Releases](../../releases/latest). Replace `x.y.z` with the version.

| System | File | How |
|---|---|---|
| Linux x86_64, Debian and Ubuntu | `.deb` | `sudo apt install ./<file>.deb` |
| Linux x86_64, Fedora and openSUSE | `.rpm` | `sudo dnf install ./<file>.rpm` |
| Linux x86_64, Arch | AUR package `spotifry-bin` | install it with your AUR helper, for example `paru -S spotifry-bin` |
| Linux x86_64, any | `Spotifry-x.y.z-x86_64.AppImage` | `chmod +x` it, then open it |
| Linux x86_64, any | `Spotifry-x.y.z-linux-x86_64.tar.gz` | unpack it and run `spotifry` |
| Linux ARM64 (aarch64) | the same `.deb`, `.rpm`, AUR package, `Spotifry-x.y.z-aarch64.AppImage` and `Spotifry-x.y.z-linux-aarch64.tar.gz` | install the same way as above |
| Windows 64-bit | `Spotifry-x.y.z-windows-x64.msi` | run it |
| Mac, Apple silicon and Intel | `Spotifry-x.y.z-macos-universal.dmg` | open it and drag Spotifry to Applications |

Spotifry draws its window on your graphics card, so Linux needs Vulkan drivers (`mesa-vulkan-drivers` or your card's own). Nothing else needs to be installed.

<!-- TODO: Windows 32-bit is planned but not built yet; add it when it ships. -->

> [!NOTE]
> YouTube changes its site from time to time. When that breaks search or playback, it can stay broken until a new Spotifry release comes out.


**If YouTube playback fails:** Spotifry can use [yt-dlp](https://github.com/yt-dlp/yt-dlp) as a fallback if you have it installed on your system. It isn't bundled with Spotifry, so you'll need to install it separately.

---

<h2 align="center"><a id="disclaimer"></a>Disclaimer</h2>

- **Free and non-commercial.** Spotifry is open-source software for personal use and learning. It makes no money: no ads, no paid features, no subscriptions.
- **A client, not a service.** It shows content that YouTube already makes public, much like a web browser does. With the extra-source switches on, it also reads JioSaavn's or Monochrome's public servers. Everything runs on your computer, and the app collects no account or personal data.
- **No hosting.** Spotifry does not host, upload or share any music or video. Songs stream from the source's servers and belong to their copyright owners. Songs you save stay on your own computer.
- **Support the artists.** If you can, subscribe to [YouTube Music Premium](https://www.youtube.com/musicpremium) or [Spotify Premium](https://www.spotify.com/premium/), buy their music or go to their shows.
- **No affiliation.** Not affiliated with, funded, authorized or endorsed by YouTube, Google LLC, Spotify AB, Apple, JioSaavn, Monochrome, BetterLyrics, LRCLIB, SponsorBlock, or any of their affiliates. All trademarks belong to their owners.
- **As is.** Spotifry comes without warranty of any kind, as the [GPL-3.0 license](LICENSE) says. You are responsible for how you use it, for following the terms of the services it connects to, and for the laws of your country.

---

## Build

You need Rust stable. On Linux, install the system packages first (Debian and Ubuntu names):

```sh
sudo apt-get install libasound2-dev libudev-dev libxkbcommon-dev libwayland-dev libdbus-1-dev libfontconfig1-dev pkg-config mesa-vulkan-drivers
```

Then:

```sh
cargo build --release -p app
```

The program is `target/release/spotifry`. See [CONTRIBUTING.md](CONTRIBUTING.md) for tests.

## Credits

- [BetterLyrics](https://github.com/better-lyrics/better-lyrics) and [LRCLIB](https://lrclib.net) for lyrics
- [SponsorBlock](https://sponsor.ajay.app) for the parts of music videos that aren't music
- [JioSaavn](https://www.jiosaavn.com), only if you turn on the 320 kbps switch: Spotifry reads its public website, unofficially, and is not affiliated with it
- [Monochrome](https://monochrome.st), only if you turn on the Lossless switch: Spotifry reads its track server, unofficially, and is not affiliated with it
- [MusicBrainz](https://musicbrainz.org) for song years
- [Mochy Desktop](https://github.com/ryukeicii/Mochy-Desktop) (GPL-3.0), which the equalizer and filters were adapted from (see `licenses/`)
- [AutoEq](https://github.com/jaakkopasanen/AutoEq) (MIT), whose headphone measurements the equalizer reads
- Fonts under the SIL Open Font License (see `licenses/`)

## License

GPL-3.0, see [LICENSE](LICENSE).
