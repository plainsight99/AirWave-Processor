# AirWave Processor

A broadcast audio processor for FM, HD Radio and streaming, as a desktop program.

**Native, not wrapped.** Pure Rust compiled to real desktop apps for macOS, Windows and Linux.
No Electron, no web views: the screen is drawn on the GPU with [egui](https://github.com/emilk/egui),
and audio goes straight to the system's audio layer (CoreAudio, WASAPI, ALSA) through
[cpal](https://github.com/RustAudio/cpal).

![The main window](docs/images/main.png)

## What it does

- Up to six stations at once, each with its own input, processing and outputs.
- Per station: input gain and balance, Auto Balance, Undo (declipper and five-band expander),
  then a processing chain per output: phase processing, downward expander, input AGC, wideband
  AGCs, bass enhancement, parametric EQ, stereo enhancer, a 2 to 7 band AGC / compressor /
  limiter, and a final limiter and clipper.
- Outputs: FM (with pre-emphasis), two HD paths (A and B), a streaming path and a monitor
  output, each with its own preset.
- FM composite (MPX) at 192 kHz: stereo generator, RDS, ITU-R BS.412 power limiter, MPX clipper.
- Audio over IP: AES67 and Livewire streams in and out, and the composite as PCM over UDP.
- Thirteen factory presets, your own presets as files, and live meters and loudness graphs
  (ITU-R BS.1770).

How to use it is in the [user guide](docs/USER-GUIDE.md); how it is built inside is in
[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## Platforms

| System | State |
|---|---|
| macOS 11 or later (Apple silicon and Intel) | Built, run and tested here. Installers: `.dmg` and `.pkg`. |
| Windows 10 and 11 (64-bit) | Builds into a single `.exe` that needs nothing installed. Not yet run on a Windows machine. |
| Linux (x86-64, arm64) | The code compiles for Linux. Not yet built or run on a Linux machine. |

The same source builds all three; there is no per-platform fork. The only platform-specific
code is the macOS microphone permission (`src/mic.rs`).

## Build and run

You need [Rust](https://rustup.rs) (stable).

```sh
cargo run --release
```

- **Linux** needs the ALSA headers first: `sudo apt install libasound2-dev pkg-config`
  (Debian, Ubuntu) or `sudo dnf install alsa-lib-devel` (Fedora).
- **macOS** asks for microphone access the first time a station uses an audio input, and for
  local network access the first time it uses a network stream. If the microphone was refused,
  allow it in System Settings → Privacy & Security → Microphone (the Audio I/O page has a
  button for it).
- **Windows** asks to allow the program through the firewall the first time it uses a network
  stream.

Settings and your presets are kept in:

| System | Folder |
|---|---|
| macOS | `~/Library/Application Support/airwave-processor` |
| Windows | `%APPDATA%\airwave-processor` |
| Linux | `$XDG_CONFIG_HOME/airwave-processor` (usually `~/.config/airwave-processor`) |

### Command line

```
airwave-processor [options]

  --screenshot FILE.png   Open without audio devices, save a picture of the window, and exit
  --page NAME[:N]         With --screenshot: the menu to show ("audio", "multiband"...),
                          and optionally which of its pages (0 = first)
  --probe-input [FILE]    Report what the default audio input delivers
  --write-icon FILE.png   Write the app icon as a 1024 px picture
  -V, --version           Print the version
  -h, --help              Print the help
```

## Tests

```sh
cargo test --release
```

The tests run the processing, the composite, the network formats, and whole stations sending
audio to each other over the loopback interface; none needs a sound card. Two more tests send
real multicast and need a connected network:

```sh
cargo test --release -- --ignored livewire
```

## Packages

Each script builds a release and puts the result in `dist/`.

| System | Command | Result |
|---|---|---|
| macOS | `./packaging/macos/make-installer.sh` | `AirWave Processor.app`, a `.dmg` and a `.pkg`; universal when the `x86_64-apple-darwin` Rust target is installed |
| Windows | `./packaging/windows/make-zip.sh` | a `.zip` with `airwave-processor.exe`; runs on Windows, or cross-builds from macOS or Linux with MinGW-w64 |
| Linux | `./packaging/linux/make-tarball.sh` | a `.tar.gz` with the program, its menu entry, icon and an `install.sh` (run this one on Linux) |

None of the packages is signed with a publisher certificate. On another Mac, open the app the
first time with right-click → Open (or set `SIGN_ID` to a Developer ID when running the macOS
script). On Windows, SmartScreen asks before the first run.

## Project layout

```
src/
  main.rs            start-up, command line, app icon
  ui.rs              the screen (egui): meters, menus, every page of controls
  audio.rs           audio devices, network streams, one engine per station
  dsp.rs             the processing: Undo, Auto Balance, the per-output chain, RDS encoder
  mpx.rs             the FM composite: stereo generator, power limiter, MPX clipper
  params.rs          settings, presets and their files
  meters.rs          values the audio thread shares with the screen
  mic.rs             macOS microphone permission
  aes67.rs           AES67: RTP, SDP, SAP, sender and receiver      (reusable)
  mpx_transport.rs   the composite in UDP packets                   (reusable)
  watermark.rs       slot for a licensed watermark encoder          (reusable)
packaging/           installer and package scripts per system
docs/                user guide, architecture, pictures
tasks/todo.md        what is planned and what is done
MECHANICS.md         where every constant in the processing comes from
mechanics.json       the same, for tools
```

The three files marked reusable depend only on the Rust standard library, so each can be
copied into another project as it is.

## What is not included

- **Licensed codecs and watermarks.** Low-bitrate MPX codecs and audience-measurement
  watermark encoders are licensed products with unpublished formats. The app has the places
  they plug into (`MpxEncoder` / `MpxDecoder` in `mpx_transport.rs`, `WatermarkEncoder` in
  `watermark.rs`) but not the products.
- **Network clock.** There is no PTP or Livewire clock yet: streams follow this computer's
  clock, and receivers follow the sender's rate with a small buffer.
- **Livewire source advertising.** Livewire devices don't see our streams by name; type the
  channel number on the receiving device.
- **Remote control and integrations.** No remote user interface, HTTP API, SNMP or MQTT yet.

The full list of what is planned is in [tasks/todo.md](tasks/todo.md).

## Where the numbers come from

The processing was written as original code against a sheet of mechanics,
[MECHANICS.md](MECHANICS.md), which records for every constant whether it was found in the
program this app is modelled on, taken from that program's published manual, or estimated.
Read it before distributing the app, so you know what your version is built on.

## License

[MIT](LICENSE)
