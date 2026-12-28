---
title: Audio Setup
description: Choose your speakers and headphones, connect an audio interface, add a booth output and fix delay or crackles.
order: 6
---

# Audio Setup

Most people only need the first two sections. The rest is for audio interfaces with more than one output.

## Choose your speakers

1. Turn your speakers down.
2. Open the menu (`☰`) at the top left.
3. Under **MAIN / MASTER OUT**, choose your speakers or audio interface.
4. Play a track and turn the speakers up slowly.

SLKTR runs at 44.1 or 48 kHz. Almost all audio devices support both.

## Set up your headphones

To hear the next track before the crowd does, you need two separate outputs. There are three ways to get them:

| What you have | What to do |
| --- | --- |
| A DJ controller or an interface with four outputs | Open the menu. Under **PHONES OUT**, choose **MAIN CH 3/4**. |
| Two sound devices, such as a USB interface and the computer's headphone socket | Under **PHONES OUT**, choose the second device. |
| One stereo output | Choose **OFF / SPLIT** and turn on **SPLIT** in the mixer. Your main mix is on the left and the headphones on the right. You need a splitter cable, and both are mono. |

Then see [Listen ahead in your headphones](decks-and-mixing.md#listen-ahead-in-your-headphones).

## The audio window

For more outputs and inputs, open the menu and choose **AUDIO I/O & CHANNEL MATRIX**.

![The audio window with ten numbered controls](images/audio-matrix.webp)

1. **OUTPUT.** Your main output device.
2. **WASAPI and ASIO.** How the main output runs. See [Use an ASIO driver (Windows)](#use-an-asio-driver-windows).
3. **RATE.** The sample rate. See [Sample rate](#sample-rate).
4. **BUFFER.** The balance between delay and crackles. See [Buffer size](#buffer-size).
5. **MASTER.** The pair of sockets for your main speakers.
6. **CUE.** Your headphones.
7. **BOOTH.** A second pair of speakers for you, with the main mix.
8. **DECK A, DECK B and MIC.** The device and pair of sockets for each input.
9. **RESCAN DEVICES.** Look again after you plug something in.
10. **APPLY.** Nothing changes until you press this.

Your own device names will be different.

- **CUE** and **BOOTH** can use the main device or another Windows audio device.
- Outputs on the same device need different pairs, such as `1/2` and `3/4`.
- All inputs can share one interface.
- If a setting cannot work, **APPLY** is dimmed and a message tells you why.

> **Do not press APPLY during a set.** It works, but the sound can stop for a moment.

### An example for a club

You have an interface with six outputs. The main speakers are in 1 and 2, your headphones in 3 and 4, and the booth speakers in 5 and 6.

1. Set **OUTPUT** to the interface.
2. Set **MASTER** to `1/2`, **CUE** to `3/4` and **BOOTH** to `5/6`.
3. Press **APPLY**.

The booth level has no control in the window yet. Use the knob on your booth speakers, or the [command line](cli-and-mcp.md#audio-devices-and-routing-requires-slktr-open).

## Buffer size

The buffer is a small store of sound. A smaller one reacts faster. A larger one is safer.

| Size | Delay | Use it when |
| --- | --- | --- |
| `64` or `128` | 1 to 3 ms | You play with timecode vinyl or a live input, on a fast computer. |
| `256` | About 5 ms | A good place to start. |
| `512` or `1024` | 11 to 23 ms | You hear crackles. |

Sizes your device cannot use are dimmed. If none of the sizes is selected, the device chooses the buffer. Your interface and its driver add a little more delay.

On Windows, `slktr-cli audio status` shows the dropout count for your output. It works with ASIO and with normal Windows devices. With **System Default** the count is a minimum, because SLKTR cannot see very short gaps there.

## Sample rate

Open the audio window and choose **44.1 kHz** or **48 kHz** in the **RATE** row. The default is **48 kHz**.

Choose **44.1 kHz** if your audio interface is set to 44.1 kHz, or if your other music software uses 44.1 kHz. Most music files are 44.1 kHz. Otherwise, keep **48 kHz**.

**88.2 kHz** and **96 kHz** are shown but dimmed. SLKTR does not run at these rates.

A rate button that your device does not support is dimmed. If the rate you chose is not one your **OUTPUT** device supports, SLKTR runs at the other rate and keeps your choice. A note in the window tells you this before you press **APPLY**. If the device supports neither 44.1 nor 48 kHz, **APPLY** is dimmed and a message tells you why.

Some devices list a rate but refuse it. Voicemeeter, for example, keeps the rate set in Voicemeeter itself. SLKTR then runs at the other rate, and a note in the window tells you. To use your choice, change the rate in the device's own settings, then change **RATE** in SLKTR or restart SLKTR.

Changing the rate restarts the audio, so the sound stops for a moment. The tracks keep their place, speed, loops and sync. Echo tails and playing pads stop. Do not change it during a set. SLKTR does not change the rate while a recording is running.

Tracks already loaded keep playing correctly after the change. Load them again for the best quality.

## Use an ASIO driver (Windows)

ASIO is a type of audio driver that can give a shorter delay than normal Windows audio. ASIO support is built in, new and experimental. SLKTR uses normal Windows audio (**WASAPI**) until you choose otherwise.

1. Install your interface's own ASIO driver. If it has none, you can install **FlexASIO** or **ASIO4ALL** yourself. SLKTR does not install drivers.
2. Open the audio window. Next to **OUTPUT**, click **ASIO**.
3. Open the **OUTPUT** menu and choose your driver. SLKTR lists installed drivers without loading them, loads only the one you choose and checks it before **APPLY** becomes available.
4. Press **APPLY**.

- **MASTER** can use ASIO. **CUE** and **BOOTH** can use other channel pairs of the same driver with **Same as Master**, or a normal Windows device.
- Deck, microphone and timecode inputs use normal Windows audio. They cannot use ASIO yet.
- If a driver you just installed is missing, press **RESCAN ASIO**, then **RESCAN DEVICES**.
- If a driver does not work, choose another one or click **WASAPI**. Then press **APPLY**.

### If a driver closes SLKTR

A faulty ASIO driver can close SLKTR while it starts. The next time you open SLKTR, it skips that driver, uses **System Default** and says why. Your ASIO choice is kept.

SLKTR keeps skipping the driver every time you open it, until you choose what to do:

- **Try the driver again.** Update it first if you can. Then open the audio window and press **APPLY** (also when you change nothing). If SLKTR closes again, the driver stays skipped.
- **Use something else.** Choose another driver, or click **WASAPI**. Then press **APPLY**.

Choosing an output in the main menu, or changing an audio setting with the command line (anything except the booth level alone), also tries the skipped driver again.

## Connect a turntable or a player

1. Connect it to an input on your interface.
2. In the audio window, choose the device and pair for **DECK A** or **DECK B**. Press **APPLY**.
3. Click **LIVE** on that deck.
4. Set the level on your interface, then **GAIN** on the deck.

### Turntables need a phono preamp

A turntable is much quieter than other equipment, and its sound needs correcting.

| How you connect it | What to choose |
| --- | --- |
| Into a **PHONO** input, or through a phono preamp | Nothing more to do. |
| Straight into a **LINE** input | Turn up the gain on your interface. Then turn on **RIAA** on the **LIVE** deck, between **HPF** and **WIDTH**. **RIAA** is off each time SLKTR starts, and **RESET** turns it off. |

**RIAA** corrects the sound but does not make it much louder. **GAIN** on a **LIVE** deck adds at most 12 dB, so the interface must supply the gain. If the sound stays too quiet, use a phono preamp, or play the record in **THRU**, which has more input gain. See [Timecode Vinyl](timecode-vinyl.md#play-a-normal-record).

Never use both a phono preamp and **RIAA**. The bass would be far too loud.

If you hear a hum, connect the turntable's ground wire.

## If a device is unplugged

| What you unplug | What SLKTR does | What you do |
| --- | --- | --- |
| Main output | Pauses the music and uses your computer's default output. | Plug it in again. SLKTR goes back to it. Then press **PLAY**. |
| Headphones or booth | The main mix keeps playing. | Plug it in again. SLKTR goes back to it. |
| A **LIVE** deck's input | Changes the deck to **FILE** and keeps it there. | Plug it in, then click **LIVE**. |
| A turntable on **ABS**, **REL** or **THRU** | Tells you the input is lost, and does what you chose in **SIGNAL LOSS**. | Plug it in again. SLKTR finds it within a few seconds. Use the same USB port if you can. |
| Microphone | Turns the microphone off. The decks keep playing. | Plug it in and turn the microphone on again. |

If Windows gives an interface a new ID on another USB port, choose the turntable's input device again in the audio window.

SLKTR remembers your choices. A badge in the audio window shows the state:

| Badge | Meaning |
| --- | --- |
| **HOT-PLUG READY** | Your chosen outputs are in use. |
| **HOT-PLUG FALLBACK** | An output is missing. SLKTR uses another one or leaves it off. |
| **HOT-PLUG LOST** | No output works. |
| **HOT-PLUG RESTORING** | SLKTR is going back to your chosen output. |

If a device does not come back, open the audio window and press **APPLY**.

## Technical details

- **Audio system:** WASAPI on Windows, with ASIO as an option, CoreAudio on macOS and ALSA on Linux. On PipeWire, SLKTR uses the ALSA and PulseAudio layers.
- **Sample rate:** SLKTR runs at 44.1 or 48 kHz. The default is 48 kHz. If the main output device does not support the chosen rate, SLKTR runs at the other rate and keeps the choice. Inputs and separate headphone or booth devices can use another rate, and SLKTR converts them.
- **ASIO:** If a driver does not work with the built-in ASIO support, you can build SLKTR with the older **ASIO SDK** option too. This needs LLVM and the Steinberg ASIO SDK:

  ```powershell
  cargo build -p slktr --release --locked --features asio
  ```
