---
title: Audio Setup
description: Choose your speakers and headphones, connect an audio interface, add a booth output and fix delay or crackles.
order: 6
---

# Audio Setup

All audio devices are on one page. Click **SETTINGS** (`≡`) at the top left, or press `Ctrl` + `,`, and choose **Audio Routing**.

Most people only need the first two sections. The rest is for audio interfaces with more than one output.

## Choose your speakers

1. Turn your speakers down.
2. Open **Audio Routing**.
3. Under **Audio Backend & Device**, choose your speakers or audio interface.
4. Click **APPLY**.
5. Play a track and turn the speakers up slowly.

SLKTR runs at 44.1 or 48 kHz. Almost all audio devices support both.

## Set up your headphones

To hear the next track before the crowd does, you need two separate outputs. There are three ways to get them:

| What you have | What to do |
| --- | --- |
| A DJ controller or an interface with four outputs | Under **Cue / Phones**, choose the same device and **Out 3/4**. |
| Two sound devices, such as a USB interface and the computer's headphone socket | Under **Cue / Phones**, choose the second device. |
| One stereo output | Set **Cue / Phones** to **Off** and turn on **Split-Mono**. Your main mix is on the left and the headphones on the right. You need a splitter cable, and both are mono. |

Click **APPLY**. Then see [Listen ahead in your headphones](decks-and-mixing.md#listen-ahead-in-your-headphones).

## The Audio Routing page

![The Audio Routing page with ten numbered controls](images/audio-matrix.webp)

1. **WASAPI and ASIO.** How the main output runs. See [Use an ASIO driver (Windows)](#use-an-asio-driver-windows).
2. **Main device.** Your main output. The badge beside it shows its state.
3. **Rescan Devices.** Look again after you plug something in.
4. **Sample rate.** See [Sample rate](#sample-rate).
5. **Buffer size.** The balance between delay and crackles. See [Buffer size](#buffer-size).
6. **Booth** level. The level of the booth speakers, from -24 to +6 dB. Drag it or turn the wheel. Double-click it for 0 dB.
7. **Split-Mono.** Main mix in one ear and cue in the other. It shares a row with the **Booth** level.
8. **Cue / Phones.** Your headphones.
9. **Booth.** A second pair of speakers for you, with the main mix.
10. **Deck A input.** The device for each input: **Deck A**, **Deck B** and **Mic**.

Each output and input has one row. Under **OUTPUTS** (**Master**, **Cue / Phones** and **Booth**) and **LIVE & MIC INPUTS** (**Deck A**, **Deck B** and **Mic**), you also choose the pair of sockets, such as **Out 1/2** or **In 3/4**. Your own device names will be different. The window scrolls if it does not all fit.

The **Booth** level and **Split-Mono** work at once. Device, pair, rate and buffer changes wait until you press **APPLY**. **REVERT** undoes them. While changes wait, Settings does not close: it shows **Audio Routing** and asks you to press **APPLY** or **REVERT**.

- **Cue / Phones** and **Booth** can use the main device or another Windows audio device.
- Outputs on the same device need different pairs, such as **1/2** and **3/4**.
- All inputs can share one interface.
- If a setting cannot work, **APPLY** is dimmed and a message tells you why.

> **Do not press APPLY during a set.** It works, but the sound can stop for a moment.

### An example for a club

You have an interface with six outputs. The main speakers are in 1 and 2, your headphones in 3 and 4, and the booth speakers in 5 and 6.

1. Choose the interface as the main device.
2. Set **Master** to **Out 1/2**. Set **Cue / Phones** and **Booth** to the interface, with **Out 3/4** and **Out 5/6**.
3. Click **APPLY**.
4. Set the booth level with the **Booth** slider.

## Buffer size

The buffer is a small store of sound. A smaller one reacts faster. A larger one is safer.

| Size | Delay | Use it when |
| --- | --- | --- |
| `64` or `128` | 1 to 3 ms | You play with timecode vinyl or a live input, on a fast computer. |
| `256` | About 5 ms | A good place to start. |
| `512` or `1024` | 11 to 23 ms | You hear crackles. |

The list only shows sizes your device can use. **Auto** means the device chooses the buffer. Your interface and its driver add a little more delay.

On Windows, `slktr-cli audio status` shows the dropout count for your output. It works with ASIO and with normal Windows devices. With **System Default** the count is a minimum, because SLKTR cannot see very short gaps there. The **Diagnostics** page shows the count too.

## Sample rate

Choose **44.1 kHz** or **48 kHz** under **Sample Rate & Buffer**, then click **APPLY**. The default is **48 kHz**.

Choose **44.1 kHz** if your audio interface is set to 44.1 kHz, or if your other music software uses 44.1 kHz. Most music files are 44.1 kHz. Otherwise, keep **48 kHz**. SLKTR does not run at 88.2 or 96 kHz.

The list leaves out a rate your device does not support. If the rate you chose is not one your main device supports, SLKTR runs at the other rate and keeps your choice. A note on the page tells you. If the device supports neither 44.1 nor 48 kHz, **APPLY** is dimmed and a message tells you why.

Some devices list a rate but refuse it. Voicemeeter, for example, keeps the rate set in Voicemeeter itself. SLKTR then runs at the other rate, and a note tells you. To use your choice, change the rate in the device's own settings, then change the rate in SLKTR or restart SLKTR.

Changing the rate restarts the audio, so the sound stops for a moment. The tracks keep their place, speed, loops and sync. Echo tails and playing pads stop. Do not change it during a set. SLKTR does not change the rate while a recording is running.

Tracks already loaded keep playing correctly after the change. Load them again for the best quality.

## Use an ASIO driver (Windows)

ASIO is a type of audio driver that can give a shorter delay than normal Windows audio. ASIO support is built in, new and experimental. SLKTR uses normal Windows audio (**WASAPI**) until you choose otherwise.

1. Install your interface's own ASIO driver. If it has none, you can install **FlexASIO** or **ASIO4ALL** yourself. SLKTR does not install drivers. At the bottom of the page are the ASIO status (such as **ASIO READY**), **RESCAN ASIO** and **DETECTED DRIVERS**, the list of installed drivers. Only when no ASIO driver is installed, the page also shows **FLEXASIO**, **ASIO4ALL** and **ASIO GUIDE**. The first two open the driver's official page. **ASIO GUIDE** opens SLKTR's guide.
2. In **Audio Routing**, click **ASIO**.
3. Open the device list and choose your driver. SLKTR lists installed drivers without loading them, loads only the one you choose and checks it before **APPLY** becomes available.
4. Click **APPLY**.

- **Master** can use ASIO. **Cue / Phones** and **Booth** can use other pairs of the same driver with **Same as Master**, or a normal Windows device.
- Deck, microphone and timecode inputs use normal Windows audio. They cannot use ASIO yet.
- If a driver you just installed is missing, press **RESCAN ASIO**, then **Rescan Devices**.
- If a driver does not work, choose another one or click **WASAPI**. Then click **APPLY**.

### If a driver closes SLKTR

A faulty ASIO driver can close SLKTR while it starts. The next time you open SLKTR, it skips that driver, uses **System Default** and says why. Your ASIO choice is kept.

SLKTR keeps skipping the driver every time you open it, until you choose what to do:

- **Try the driver again.** Update it first if you can. Then open **Audio Routing** and click **APPLY**. If SLKTR closes again, the driver stays skipped.
- **Use something else.** Choose another driver, or click **WASAPI**. Then click **APPLY**.

Changing an audio setting with the command line (anything except the booth level alone) also tries the skipped driver again.

## Connect a turntable or a player

1. Connect it to an input on your interface.
2. In **Audio Routing**, choose the device and pair for **Deck A** or **Deck B**. Click **APPLY**.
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
| A **LIVE** deck's input | The deck stays on **LIVE**, silent, and waits. | Plug it in again. The sound comes back by itself on the same pair. Click **FILE** if you do not want to wait. |
| A turntable on **ABS**, **REL** or **THRU** | Tells you the input is lost, and does what you chose in **Signal Loss** on the **DVS** page. | Plug it in again. SLKTR finds it within a few seconds. Use the same USB port if you can. |
| Microphone | Turns the microphone off. The decks keep playing. | Plug it in and turn the microphone on again. |

If you switch a deck to **LIVE** and its input cannot open, the deck stays on **FILE**. If Windows gives an interface a new ID on another USB port, choose the input again in **Audio Routing**.

SLKTR remembers your choices. The badge beside the main device shows its state:

| Badge | Meaning |
| --- | --- |
| **ACTIVE** | Your chosen output is in use. |
| **FALLBACK** | An output is missing. SLKTR uses another one or leaves it off. |
| **LOST** | No output works. |
| **WAIT** | SLKTR is going back to your chosen output. |
| **STOPPED** or **STALLED** | The audio is not running. |

Each input shows **LIVE** when it is open and **WAIT** while SLKTR waits for it. If a device does not come back, open **Audio Routing** and click **APPLY**.

## Technical details

- **Audio system:** WASAPI on Windows, with ASIO as an option, CoreAudio on macOS and ALSA on Linux. On PipeWire, SLKTR uses the ALSA and PulseAudio layers.
- **Sample rate:** SLKTR runs at 44.1 or 48 kHz. The default is 48 kHz. If the main output device does not support the chosen rate, SLKTR runs at the other rate and keeps the choice. Inputs and separate headphone or booth devices can use another rate, and SLKTR converts them.
- **ASIO:** If a driver does not work with the built-in ASIO support, you can build SLKTR with the older **ASIO SDK** option too. This needs LLVM and the Steinberg ASIO SDK:

  ```powershell
  cargo build -p slktr --release --locked --features asio
  ```
