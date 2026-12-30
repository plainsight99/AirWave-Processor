# AirWave Processor: completing the missing parts

Status: Phase 0 git and Phase 5 steps 1-2 done on request; the rest awaits go-ahead.

## Not buildable (left out on purpose)

- µMPX: closed codec, no public specification.
- Kantar / Nielsen watermarking: needs their licensed SDKs.
- Key9 / CodeMeter licensing: not applicable to our own app.
- Loading the original's factory presets: stored encrypted; ours stay our own.

## Phase 0: housekeeping

- [x] `git init` in `app/`, ignore `target/` and `dist/`, first commit
- [x] Make the version consistent: 0.3.0 everywhere, the Common page reads it from Cargo.toml

## Cleanup: documented, native on macOS, Windows and Linux (requested 2026-11-23)

- [x] Network interface code through cross-platform crates (works on Windows too)
- [x] Windows: no console window, zero warnings, cross-built exe and zip from this Mac
- [x] Linux: type-checks from this Mac; build steps and a package script written
- [x] Tidy: `Info.plist` under `packaging/macos/`, stale screenshots replaced, `--help` /
      `--version`, Cargo metadata
- [x] Docs: README (platform status, build, run, layout), `docs/ARCHITECTURE.md`,
      `docs/USER-GUIDE.md`, `CHANGELOG.md`
- [ ] Run the Windows exe on a Windows machine; build and run on a Linux machine
- [ ] Windows: icon inside the exe file, an installer, code signing
- [ ] Lint: 20 clippy style warnings in the processing code, formatting not rustfmt's
- [x] Choose a licence for the project (MIT)

## Phase 1: offline mode and real tests (foundation for everything else)

- [ ] `--render in.wav out.wav [--station N] [--path fm|hd|mpx]` file-in/file-out mode
- [ ] WAV file as a live station source (looped)
- [ ] Measurement tests: FM peak overshoot at ceiling, pilot and RDS injection level,
      BS.412 power, per-preset loudness, de-emphasized frequency response
- [ ] Tighten the 1.2 peak allowance in `every_factory_preset_stays_in_range`

## Phase 2: real-time hardening

- [ ] Lock-free single-producer/single-consumer rings instead of `Mutex<VecDeque>`
- [ ] No allocation in the audio callback (`blocks` in `Engine::render`)
- [ ] Drift-compensated resampling on secondary outputs (HD A/B, streaming, monitor)
- [ ] Band-limited resampler on the input instead of two-point interpolation
- [ ] Soak test: hours of running with drop-out counters asserted at zero

## Phase 3: finish the processor-side gaps from the manual

- [ ] RDS: alternative frequencies, RT from a URL, PS/RT timeout, separate mono level
- [ ] RDS: UECP input (TCP/UDP)
- [ ] Displays: oscilloscope, RTA, FFT; six display presets; per-display patch point
- [ ] Station settings: five name lengths, input mixer (two sources), HD core count
- [ ] Station count above 6 (manual: up to 64), bounded by CPU
- [ ] AM processing core (own design: asymmetric modulation, NRSC pre-emphasis and low-pass)

## Phase 4: engine/UI split, service and remote control

- [ ] Split into a headless engine and a UI that connects to it (local or remote)
- [ ] Run the engine as a launchd / systemd service; audio survives closing the UI
- [ ] Control protocol with password and IP allow-list; remote meters
- [ ] HTTP control API (preset recall, parameter get/set, status)

## Phase 5: audio over IP

- [x] AES67 receive (station input) and transmit (FM and HD A outputs), SAP announce of
      multicast outputs; loopback-tested only
- [x] AES67: SDP import (paste or file) and export (copy or save), network interface choice
      per station, any payload type / 16-bit / mono inputs, 96 and 192 kHz outputs sent at 48 kHz
- [ ] AES67: HD B / Streaming outputs
- [ ] Test against real AES67 and Livewire equipment (so far: loopback, and multicast between
      two stations on this Mac's en0)
- [ ] PTPv2 follower (software timestamps; accuracy on macOS is limited, so the receive
      buffer is sized for it) plus a host-clock mode
- [x] Livewire interop: channel number to multicast mapping (input and outputs), standard
      stream output (48 kHz, 5 ms packets)
- [ ] Livewire advertisement protocol (so sources show up by name on Livewire devices),
      Livewire clock
- [x] Linear MPX (192 kHz) over the network: sender wired in (open PCM format from
      `mpx_transport.rs`); no receiver app or AES67/Livewire framing yet
- [ ] ST 2022-7 dual-network receive
- [ ] Link Status page: packet loss, late packets, clock sync state

## Phase 6: integrations

- [ ] MQTT (status publish, preset recall)
- [ ] SNMP v1/v2c agent with our own MIB
- [ ] Ember+ provider
- [ ] NMOS IS-04 registration and IS-05 connection
- [ ] Streaming encoders: Icecast/SHOUTcast source with Opus, MP3, AAC

## Phase 7: sound tuning

- [ ] Replace the estimated stages with measured, tuned designs: multiband timing, final
      clipper, MPX clipper, Solar Plexus, stereo enhancer, dry-voice detection, declipper,
      FFT phase scrambler
- [ ] Re-voice factory presets against the Phase 1 measurements and by ear
