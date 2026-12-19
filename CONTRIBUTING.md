# Contributing

Thanks for helping with Spotifry. Bug reports, ideas and pull requests are all welcome.

By taking part you agree to follow the [Code of Conduct](CODE_OF_CONDUCT.md).

## Reporting a bug

Open an [issue](../../issues/new/choose) with:

- your system: Linux (which distro), Windows or Mac (Apple silicon or Intel)
- the Spotifry version (Settings → About)
- what you did, what you expected and what happened instead
- for a song that won't play or sounds wrong, the song's name, and whether it's a saved song or a stream
- for a radio station, the station's name and country
- a screenshot or short screen recording if it's something you can see
- the error log: Settings → About → Copy error log, then paste it in

## Before you start on a change

For anything bigger than a small fix, open an issue first and say what you plan to do. It saves you from building something that clashes with work already under way. A new look for a screen is easiest to agree on as a picture first, before any code.

## Building and testing

You need Rust stable. On Linux, install the system packages first (Debian and Ubuntu names):

```sh
sudo apt-get install libasound2-dev libudev-dev libxkbcommon-dev libwayland-dev libdbus-1-dev libfontconfig1-dev pkg-config mesa-vulkan-drivers
```

`mesa-vulkan-drivers` is a software graphics driver, so the screenshot tests run without a GPU.

```sh
cargo run --release -p app                       # run the app
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

`cargo test -p app` as one command hangs. Run `cargo test -p app --lib` and then each file in `crates/app/tests/` on its own with `cargo test -p app --test <name>`.

When you try a change by hand, use a copy of your data folder, not the real one.

All checks must pass before a pull request is merged. A change to how something behaves should come with a test that fails without the change.

## Where things live

- `crates/app/`: the app itself: pages, window, wiring. The binary is `spotifry`.
- `crates/engine/`: our own GPU user interface: layout, text, drawing.
- `crates/audio/`: decoding, playback, equalizer and effects.
- `crates/sources/`: YouTube, lyrics, radio, optional extra sources, imports.
- `crates/store/`: the local database, settings, backups.
- `crates/model/`: the plain types the other crates share.
- `crates/platform/`: system parts: media keys, tray, Discord, updates.
- `packaging/`: Linux, Windows and macOS installers.

## Things to keep in mind

- **No ads, no accounts.** Spotifry has no server of its own. Anything that sends data off the computer must send as little as possible, have a switch in Settings and be described in the README: what is sent, to whom, and how to turn it off.
- **Every system.** The app runs on Linux, Windows and Mac. Don't add something that works on only one without a fallback.
- **Plain words.** Text in the app is short and says what happens, with no jargon. Comments in code say why something is done, in one line. Match the style of the code around your change.

## Commits and pull requests

Commit subjects look like `prefix: short lowercase description`:

```
fix: the cover fade on playlist pages starts lower
feat: radio page with live stations
```

Prefixes: `feat`, `fix`, `docs`, `chore`, `refactor`, `test`, `build`, `ci`.

Keep one topic per pull request. In the description, say:

- **What** changes, as the person using the app would see it
- **Why** it's needed
- **Testing**: how you checked it, which tests you added, and screenshots for anything visual

## License

Spotifry is released under the [GPL-3.0](LICENSE). By contributing you agree that your work is released under the same license.
