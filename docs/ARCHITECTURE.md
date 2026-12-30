# Architecture

AirWave Processor is one Rust program. This page says how its parts fit together; the details
are in the comments at the top of each source file.

## The parts

| File | Role |
|---|---|
| `main.rs` | Reads the command line and opens the window. |
| `ui.rs` | The screen. Owns the settings, starts and stops each station's audio, draws meters and controls. |
| `audio.rs` | Opens audio devices and network streams and runs one engine per station. |
| `dsp.rs` | The processing itself: `StationDsp` per station, `PathProcessor` per output. |
| `mpx.rs` | `MpxGenerator`: the FM composite. |
| `params.rs` | Every setting and preset as plain data, and their files. |
| `meters.rs` | Meter values the audio side writes and the screen reads. |
| `aes67.rs`, `mpx_transport.rs`, `watermark.rs` | Self-contained modules (standard library only). |

The libraries underneath: `eframe` / `egui` draw the window on the GPU, `cpal` talks to
CoreAudio, WASAPI or ALSA, `socket2` and `if-addrs` cover the socket options and interface
list the standard library lacks, `serde` reads and writes the settings, `rfd` opens the
system's file dialogs.

## Signal path

```
input (device, AES67 / Livewire stream, test programme or silence)
  → input gain and balance → Auto Balance → Undo → watermark slot
      ├─ FM path:        processing chain → bass clipper → pre-emphasis → limiter → clipper → low-pass
      │                    → FM output, and → stereo generator + RDS → composite (MPX)
      ├─ HD A path:      processing chain → bass clipper → treble → limiter → HD A output
      ├─ HD B, Streaming: the same as HD A, each with its own preset
      └─ monitor (Client Audio): a chosen point in the chain
```

The processing chain, the same for every path with its own preset: phase processing →
downward expander → input AGC → wideband AGC 1 → bass enhancement → parametric EQ → stereo
enhancer → 2 to 7 band AGC, compressor and limiter with band mix → wideband AGCs 2 and 3.

`StationDsp::process` takes one stereo sample and returns a `StationOut` with every output's
sample. The composite exists only when the engine runs at 192 kHz with the stereo generator
on; at lower rates it is metered but not produced.

## Threads

- **The screen thread** runs `ui.rs`. It never touches audio samples.
- **One audio thread per station.** A station's `Engine` (in `audio.rs`) renders inside the
  callback of its FM output device. When the FM output is set to "(none)", a timed thread
  renders at the same pace instead, so a station with only network outputs works the same.
- **Other device outputs** (HD A, HD B, Streaming, monitor) have their own device callbacks;
  the engine feeds each through a ring buffer.
- **Network threads.** A receiver thread per network input fills the same kind of ring a
  sound-card input does. A sender thread per network output takes blocks from the engine over
  a bounded channel, so the engine never waits on a socket.

The input side reads its ring through `InputReader`, which converts the sample rate and trims
it slightly to follow the sender's clock.

## How the screen and the audio talk

`StationShared` is the one object both sides hold for a station:

- **Settings go down.** The screen writes a new `StationConfig` and bumps a version number;
  the engine notices at the start of its next block and applies it.
- **Meters come up.** `StationMeters` is a set of atomic values the engine writes and the
  screen reads; no lock is involved.
- **Counters** (packets sent and received, drop-outs) are atomics too.

Changes to devices, sample rate or stream addresses restart the station's audio; changes to
processing controls apply while it runs.

## Settings and presets

Everything is `serde` data in `params.rs`, saved as JSON in the config folder (see the
README). `settings-v2.json` holds the stations; each user preset is its own file under
`presets/` and `undo-presets/`. New fields get defaults when an older file is read, so
settings survive upgrades.

## Network audio

| What | Format | Where |
|---|---|---|
| AES67 in and out | RTP, 16 or 24-bit PCM, SDP description, SAP announcement | `aes67.rs`, wired in `audio.rs` |
| Livewire in and out | AES67-compatible streams; channel N is multicast group 239.192.(N / 256).(N mod 256), port 5004; outputs use 5 ms packets | `stream_addr` in `audio.rs` |
| Composite out | Numbered PCM packets with a checksum over UDP (the app's own open format) | `mpx_transport.rs` |

Network outputs are always sent at 48 kHz when the station runs at 48, 96 or 192 kHz (the
higher rates are low-pass filtered and reduced). Multicast receivers bind in a way that lets
several stations listen on the same port without hearing each other's streams
(`open_stream_socket`).

## Extension points

- `WatermarkEncoder` (`watermark.rs`): wrap a licensed watermark SDK and install it in the
  station's slot; it then runs ahead of every output.
- `MpxEncoder` / `MpxDecoder` (`mpx_transport.rs`): the seam for another composite codec.

## Known weak spots

These are tracked in `tasks/todo.md` (Phase 2):

- The rings between threads use a lock, and the engine allocates a block per network output;
  both belong outside an audio callback.
- The ring-fed device outputs have no clock-drift correction.
- The input sample-rate converter is two-point interpolation.
