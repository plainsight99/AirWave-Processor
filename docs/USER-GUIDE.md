# User guide

## The window

![Multiband setup](images/multiband.png)

From top to bottom:

1. **Top bar**: the station's name, this computer, the processing load, and the station
   buttons 1 to 6. Click a number to work on that station.
2. **Meters**: input level, stereo enhancer, AGC and multiband gain, and loudness of the input
   and the FM output.
3. **Loudness graphs**: the last 30 seconds of input and output.
4. **Menu area**: who the controls below belong to (a station, Common, or Client Audio), then
   tabs for each part of a station: Overview, Undo, FM, MPX, A, B and Streaming.
5. **Controls**: the pages of the menu you picked. Drag a control, double-click it to type a
   value, or right-click it to go back to the preset's value. Hold Shift for fine steps.

The **Adjustment Level** (Basic, Intermediate, Expert) decides how many processing menus are
shown.

## Getting audio through

Everything for this is on **Overview → Audio I/O**, which has four pages.

![Audio I/O](images/audio-io.png)

1. **Status**: start, stop or restart audio, and choose the network interface.
2. **Input**: choose where the station's audio comes from: an audio device, a network stream,
   the built-in test programme, or silence.
3. **FM Output**: choose the output device and the sample rate. Pick "(none: meters only)" to
   run without a sound card, for example when the station only feeds network streams.
4. **HD Outputs**: switch on the HD A, HD B and Streaming paths and give each a device.

A new station starts with the built-in test programme, so the meters move before anything is
connected.

## Presets

On the **FM**, **A**, **B** and **Streaming** tabs, **Load Preset** lists the thirteen factory
presets and your own. Each output keeps its own preset. **Save Preset** writes yours to a
file. **Preset Protection** locks a preset: it can still be loaded and listened to, but not
changed or saved over. Loading a preset keeps the previous one as a backup.

**Undo** has its own presets: it repairs clipped and over-compressed source audio before the
processing.

## FM composite and RDS

![Stereo generator](images/stereo-generator.png)

The **MPX** tab holds the stereo generator, Auto Pilot, the MPX clipper, the power limiter
(ITU-R BS.412), RDS and the MPX meter.

The composite needs a sample rate of 192000. To send it to a transmitter from a sound card,
set **FM Output** to the composite on the FM Output page and use a 192 kHz device. At lower
rates the MPX meters still work, but no composite is produced.

RDS carries the programme identification (PI), the station name (PS), RadioText, programme
type and the traffic flags.

## Audio over the network

### Choosing the network

On **Audio I/O → Status**, **Network Interface** picks the network the station's streams use.
Leave it on "System default" unless the audio network is on its own interface.

### Receiving a stream

On the **Input** page, choose **AES67 / Livewire stream** and fill in **Stream** with either:

- an address and port, such as `239.69.1.1:5004`, or
- a Livewire channel number, such as `1201`.

If the sending equipment gives you an SDP description, paste it into **Stream Description
(SDP)** and press **Use pasted text**, or use **Load file…**. That sets the address and the
format together, which is needed when the stream is not 24-bit, 48 kHz, stereo.

**Packets received** should climb steadily and **refused** should stay at 0.

### Sending a stream

- **FM output**: on the **FM Output** page, switch on **Send FM Output to Network**.
- **HD A output**: on the **HD Outputs** page, switch on **Send HD A to Network**.

Give each a **Destination**: an address and port, or a Livewire channel number. A channel
number sends a Livewire standard stream (5 ms packets); an address sends AES67 (1 ms packets).

While the stream runs, its **Stream Description (SDP)** is shown underneath. Use **Copy** or
**Save…** to hand it to the receiving equipment. Multicast streams are also announced on the
network (SAP), so AES67 equipment that listens for announcements finds them by itself.
Livewire devices need the channel number typed in.

Streams are sent at 48 kHz when the station runs at 48000, 96000 or 192000.

### Sending the composite

On the **FM Output** page, **MPX over Network** sends the 192 kHz composite as PCM packets to
a destination you give. The receiver has to understand the same format (it is described at
the top of `src/mpx_transport.rs`).

### What to expect

There is no network clock (PTP) yet. A receiver that locks to its own clock will, over time,
drop or repeat a few samples to stay in step with us; our own inputs follow the sender's rate
with a small buffer.

## When something is wrong

| What you see | What to check |
|---|---|
| Input meters stay still with a device selected | On macOS, microphone access (Audio I/O → Input). On any system, the right input device. |
| "Packets received" stays at 0 | The address or channel, the Network Interface, and the firewall. On a managed switch, multicast needs IGMP snooping with a querier. |
| "refused" climbs | The stream's format differs from what is set: load the sender's SDP. |
| A warning under the top bar after starting audio | It says which device or stream could not be opened; the rest of the station still runs. |
| Drop-out counters rise on Overview → Link Status | The device's buffer is too small or the computer is overloaded. |
