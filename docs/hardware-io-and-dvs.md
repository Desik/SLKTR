---
title: Hardware I/O and DVS
description: Route Master, Cue, Booth and deck inputs across audio interfaces, set up software RIAA, and calibrate timecode vinyl.
order: 5
---

# Hardware I/O and DVS

This guide covers audio interfaces with more than two channels, turntables and timecode vinyl (DVS, Digital Vinyl System). New in 0.2.0.

> **Test your own setup before you play to an audience.** Version 0.2.0 has been tested with simulated audio, but not yet with physical turntables or multi-channel interfaces. See [Known limits in 0.2.0](#known-limits-in-020).

## Open the audio settings

Open the menu in the top bar and choose **AUDIO I/O & CHANNEL MATRIX**. Your edits do nothing until you press **APPLY**. If a setting cannot work, **APPLY** is dimmed and the reason is shown. **APPLY** works even while a deck is playing, and can interrupt the sound.

Click a device button for the next device. Right-click it for the previous one.

### Outputs

Each output uses one stereo pair of channels: `1/2`, `3/4`, `5/6` and so on.

| Output | What it plays | Default |
| --- | --- | --- |
| **MASTER** | The main mix. | System default device, channels `1/2` |
| **CUE** | The headphone mix. | Off |
| **BOOTH** | The main mix with its own level. | Off |

- **CUE** and **BOOTH** can share the master's device or use another one.
- Outputs on the same device need different channel pairs. SLKTR refuses pairs that overlap.
- Set the booth level with `slktr-cli audio set --booth-gain-db -6`. The range is `-60` to `6` dB, and `-60` is silent. The window has no booth level control.

### Inputs

**DECK A**, **DECK B** and **MIC** each have a device and a stereo pair. By default, Deck A uses `1/2`, Deck B uses `3/4` and the Mic uses `1/2`.

All three can share one interface. SLKTR opens the interface once and gives each input its own pair. A mono input feeds both sides of `1/2`.

### Audio systems

| Platform | Audio system |
| --- | --- |
| Windows | WASAPI |
| macOS | CoreAudio |
| Linux | ALSA. On PipeWire, SLKTR connects through its ALSA and PulseAudio compatibility layers. |

**ASIO is not in the release downloads.** To use it on Windows, build SLKTR yourself with the `asio` Cargo feature and the Steinberg ASIO SDK:

```powershell
cargo build -p slktr --release --locked --features asio
```

### Sample rate: 48 kHz only

The SLKTR engine always runs at 48 kHz.

- The main output device must support 48 kHz.
- The window shows the other standard rates your device supports, but they are dimmed and you cannot choose them.
- `slktr-cli audio set --rate` and `slktr_audio_set` refuse any other rate.
- Inputs, and a separate Cue or Booth device, can run at their own rate. SLKTR converts them.

### Buffer size

Choose `64`, `128`, `256`, `512` or `1024` frames. A smaller buffer has less delay but may crackle. At 48 kHz, 256 frames last 5.3 ms. Sizes the device does not support are dimmed.

The badge at the top of the window shows the buffer size and its length in milliseconds. It does not include the delay of your interface or its driver.

### How audio moves between devices

Audio threads never wait for each other. They pass sound through single-producer, single-consumer (SPSC) ring buffers: small queues that need no locks. If a queue fills up, SLKTR drops and counts the extra audio instead of stopping the mix.

Timecode has its own 250 ms queue at the interface's own sample rate. It skips LIVE buffering, filtering and drift correction, because those would look like movement of the record.

## If a device disconnects

| What disconnects | What SLKTR does |
| --- | --- |
| Main output | Pauses playback and switches to the system default output. |
| Separate Cue or Booth device | Closes that output. The main mix keeps playing. |
| Input of a **LIVE** deck | Reports the lost input and returns the deck to **FILE**. |
| Turntable input of a **FILE** deck in ABS, REL or THRU | Reports the lost input. The deck stays on **FILE**. |
| Mic input | Turns the Mic off. The decks keep playing. |

SLKTR keeps your chosen output routing, so a temporary switch never replaces it. The window shows the state:

| Badge | Meaning |
| --- | --- |
| `HOT-PLUG READY` | Your chosen outputs are in use. |
| `HOT-PLUG FALLBACK` | A chosen output is missing, so SLKTR uses a substitute or leaves it off. |
| `HOT-PLUG LOST` | There is no working output. |
| `HOT-PLUG RESTORING` | SLKTR is returning to your chosen output. |

### Reconnect an output

Reconnect the device. SLKTR returns to it and restores your routing by itself. While the state is not `HOT-PLUG READY`, SLKTR looks for the device every 2 seconds, or at once when the system reports a device change.

- If the main output was lost, playback stays paused. Start it again when you are ready.
- If you are already playing through the substitute output, the sound may drop out briefly during the switch.
- SLKTR tries once each time the device returns. If the device does not open, open **AUDIO I/O & CHANNEL MATRIX** and press **APPLY** to try again.

### Reconnect a turntable input

SLKTR does not reopen a lost turntable input by itself. Reconnect the device, set the deck's DVS mode to **INT**, then choose **ABS**, **REL** or **THRU** again.

A short dropout does not count as a lost device. `slktr-cli audio status` shows the dropout count.

## Connect a turntable

| Turntable connected to | Preamp setting |
| --- | --- |
| Phono input, or a line input after a phono preamp | **LINE** |
| Line input with no phono preamp | **RIAA** |

**RIAA** is the tone curve that every record needs on playback. A phono preamp applies it in hardware. The **RIAA** setting applies it in software, for both timecode and THRU. Do not use both, or the bass will be far too loud.

A cartridge without a preamp is also very quiet. Raise the level in this order:

1. Turn up the gain on your interface, without clipping.
2. Choose **RIAA**.
3. Set **INPUT GAIN** in SLKTR (`-24` to `48` dB), or let calibration recommend it. Software gain raises the noise too.

Connect the turntable's ground wire if you hear hum.

## Set up timecode vinyl

### Turn DVS on

DVS is **off by default** so DJs who do not use turntables keep a clean deck header.

- Open the top-left menu and turn on **ENABLE DVS** in the General section (or run `slktr-cli dvs set a --dvs-enabled true`).
- While DVS is off, the deck `INT / ABS / REL / THRU` pills and `CAL` button are hidden, **DVS SCOPE & CALIBRATION** is dimmed in the menu, and both decks stay in `INT`.
- Turning **ENABLE DVS** off returns both decks to `INT`, stops any running calibration, and closes the scope window.

### Supported formats

| Setting | Record or CD | Tone at normal speed |
| --- | --- | --- |
| **SERATO A**, **SERATO B** | Serato vinyl, side A or B | 1,000 Hz |
| **SERATO CD** | Serato CD | 1,000 Hz |
| **TRAKTOR A**, **TRAKTOR B** | Traktor vinyl (first version), side A or B | 2,000 Hz |
| **TRAKTOR MK2** | Traktor MK2 vinyl, **REL only** | 2,500 Hz |
| **MIXVIBES** | MixVibes vinyl | 1,300 Hz |

Choose the setting for the side you are playing. Normal speed means 33⅓ RPM.

**Use REL with Traktor MK2 vinyl.** SLKTR follows its speed but cannot read its position code, so ABS does not work with a real MK2 record.

### Calibrate

1. Open **CAL** in the deck header, or **DVS SCOPE & CALIBRATION** in the menu. Choose the deck.
2. Choose the timecode format, and **LINE** or **RIAA**.
3. Leave the deck on **FILE** and choose **ABS** or **REL**. SLKTR opens the turntable input for you. You cannot calibrate in **INT**.
4. Play the record at normal speed.
5. Press **CALIBRATE** and let the record play. The measurement takes two seconds.
6. Press **APPLY RECOMMENDED** to use the recommended gain and threshold.

If calibration fails, check the needle, the cables and the preamp setting. Other changes in this window apply at once and are saved.

### Read the scope

The scope is a live Lissajous display: the left channel moves the dots across, and the right channel moves them up. A healthy signal draws an even circle.

| What you see | What to do |
| --- | --- |
| An even circle and **PHASE OK** | Nothing. The signal is good. |
| **REVERSED: TRY SWAP L/R** | Press **SWAP L/R**, or swap the left and right cables. |
| A line or a flat oval, with **CHECK NEEDLE AND CABLES** | Clean the needle and check both channels. |
| **NO SIGNAL** | Check the input device, the channel pair and the threshold. |

The scope scales itself to the signal, so its size does not show the level. Use the **LEFT** and **RIGHT** meters for that. The marker on each meter shows the threshold: quieter input counts as no signal.

The window also shows **RPM**, **PITCH**, **TIMECODE**, **DROPPED FRAMES** and **RELOCKS**.

## Deck modes

Each deck has four mode buttons. You can also map them to a controller with MIDI Learn.

Keep the deck on **FILE** for all four modes. When you choose ABS, REL or THRU, SLKTR opens the deck's input without pausing the deck or switching it to **LIVE**. On **LIVE**, the loaded track does not play.

| Mode | What controls the deck |
| --- | --- |
| **INT** (internal) | SLKTR's own play, cue and pitch controls. |
| **ABS** (absolute) | The needle sets both the speed and the place in the track. |
| **REL** (relative) | The record sets the speed only. Lifting the needle does not change the place in the track. |
| **THRU** | The deck plays the record itself, like a normal vinyl channel. |

- **After a restart:** SLKTR remembers each deck's mode and opens the turntable inputs it needs.
- **Waiting for a signal:** after you choose ABS or REL, the deck stays under SLKTR's control until the timecode locks. The button is amber meanwhile.
- **Jumps in ABS:** a cue, hot cue or beat jump switches the deck to REL, so the needle does not undo the jump. Press **ABS** to return to the needle position.
- **Stopping the record:** the deck stops with it. This does not count as a lost signal.
- **Lead-in:** `--lead-in-seconds` (`0` to `120`) sets the timecode position that plays the start of the track.
- **Remote control:** the CLI and MCP refuse play, pause and toggle unless the deck is in INT. They also refuse cue and beat jump in THRU.

### If the signal is lost

When the signal disappears while the record is moving, the deck first keeps its last speed for the hold time (300 ms by default). Then it follows the **SIGNAL LOSS** setting:

| Setting | What the deck does |
| --- | --- |
| **FALLBACK INT** (default) | Keeps playing and glides to the pitch fader's speed. |
| **HOLD** | Stops until the signal returns. |
| **STOP** | Pauses. |

The deck follows the record again when the signal returns. To stop that after a fallback or a pause, use `--auto-relock false`. Set the hold time with `--hold-ms` (`0` to `2000`).

### Play real vinyl with THRU

Leave the deck on **FILE** and choose **THRU**. The record plays through the deck's channel, including the 4-band isolator, FX sends and crossfader. The loaded track keeps its place. The LIVE filter and width settings do not apply. Input gain, **SWAP L/R** and **RIAA** do.

Choose **LINE** if the turntable goes through a phono preamp, or **RIAA** if it does not.

## Control it from a terminal

```powershell
slktr-cli audio devices --refresh
slktr-cli audio set --output "My Interface" --master 1/2 --cue 3/4 --booth 5/6
slktr-cli audio set --deck-a-in-device "My Interface" --deck-a-in 1/2

slktr-cli dvs set a --mode rel --format serato_vinyl_a --riaa true
slktr-cli dvs calibrate a
slktr-cli dvs telemetry a --watch
```

While a deck is playing, `audio set` refuses changes that would interrupt it. Add `--force` to apply them anyway. A change to the booth level alone always applies.

`dvs calibrate` returns at once. Follow it with `slktr-cli dvs status`, and apply the result in the app. See the [CLI and MCP Reference](cli-and-mcp.md) for every option.

## Known limits in 0.2.0

- **Not yet tested on real equipment.** Tests used simulated audio, not physical turntables or multi-channel interfaces. Check every input, output and deck mode on your own equipment first.
- **A lost turntable input does not come back by itself.** After you reconnect it, set DVS to **INT** and back. See [Reconnect a turntable input](#reconnect-a-turntable-input).
- **The engine runs at 48 kHz only.** Your main output device must support it.
- **ABS does not work with Traktor MK2 vinyl.** Use REL.
- **ASIO needs a custom build.** The Windows download uses WASAPI.
- **Linux uses ALSA.** PipeWire works through its compatibility layers.
