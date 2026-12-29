![orchestre banner](./assets/banner-outlined.svg)

_The only music player you'll ever need_

![Stage view](./assets/stage.png)

Orchestre plays the music files on your computer, on Linux and Windows. The
window is a stage you arrange yourself: put the lyrics next to the queue, give
the visualizer half the screen, or keep nothing but the cover.

## Features

- **A stage of your own.** Now playing, queue, lyrics, visualizer, tracks,
  albums, artists and genres are tiles. Drag them around, resize them, open one
  over the whole window. Your arrangement is there the next time.
- **Lyrics that follow the song**, from an `.lrc`, `.ttml` or `.lyricsfile.yaml`
  file next to the track, or from its tags.
- **A visualizer** that moves with what you hear, in the colors of the cover.
- **A tag editor** for titles, artists, albums, genres, covers and lyrics. A file
  is only replaced once its new copy has been checked.
- **A search that forgives** typos and missing accents.
- **Likes and play counts**, kept on your computer.
- **Gapless playback**, with an option to even out the loudness between tracks.
- **At home on your system**: media keys and media controls, light and dark
  themes, and a pause when you unplug your headphones.

It plays MP3, FLAC, M4A (AAC and ALAC), Ogg Vorbis and WAV. Opus is not supported
yet.

## Install

Every file is on the [releases page](https://github.com/luxluth/orchestre/releases).

### Windows

Download the `.msi` and open it. It installs for your user only, without an
administrator.

The installer is not signed yet, so Windows may show a blue "Windows protected
your PC" screen. Choose **More info**, then **Run anyway**.

Orchestre is tested on Windows 11.

### Linux

Orchestre needs a graphics driver with Vulkan. Pick the file for your
distribution, and run its command from the folder you downloaded it to:

| Distribution | File | Command |
| --- | --- | --- |
| Debian, Ubuntu | `.deb` | `sudo apt install ./orchestre_*.deb` |
| Fedora | `.rpm` | `sudo dnf install ./orchestre-*.rpm` |
| Arch Linux | `.pkg.tar.zst` | `sudo pacman -U ./orchestre-*.pkg.tar.zst` |
| Any other | `.AppImage` | `chmod +x orchestre-*.AppImage`, then open it |

The Arch package is for x86_64 only. The others also exist for ARM (`arm64` or
`aarch64`).

## Getting started

1. Open Orchestre and add the folder where your music is.
2. Pick something in Tracks or Albums.
3. Use **Add** at the top to bring more tiles to the stage, and right-click a
   track, an album, an artist or a genre to see what you can do with it.

The settings are behind the gear. They are also in a text file you can edit:

- Linux: `~/.config/orchestre/orchestre.conf`
- Windows: `%APPDATA%\orchestre\orchestre.conf`

## Roadmap

Everything should stay fast and snappy. With that in mind, what comes next:

- [ ] **Automatic playlists**, made from rules you combine: by genre, by artist,
      by what you like or play the most.
- [ ] **Marks** of your own on tracks, to filter the library with.
- [ ] **Opus** files.

Do you want to work on one of these, or do you have another idea?
[Open an issue](https://github.com/luxluth/orchestre/issues) to talk about it
first.

## Build from source

You need a recent stable [Rust](https://rustup.rs). On Debian and Ubuntu, also
install:

```sh
sudo apt install pkg-config clang libasound2-dev libfontconfig1-dev \
  libxkbcommon-dev libwayland-dev libpipewire-0.3-dev
```

The project is set up to build with `sccache`, and `mold` on Linux. To build
without them:

```sh
# Linux
RUSTC_WRAPPER= RUSTFLAGS= cargo build --release
```

```powershell
# Windows
cargo build --release --config "build.rustc-wrapper=''"
```

The app is then in `target/release`. The scripts that make the packages are in
[`packaging`](./packaging).

Orchestre is drawn with [mtk](https://github.com/luxluth/mtk).

## License

[GPL-3.0-or-later](./LICENSE)
