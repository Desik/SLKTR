---
title: Timecode Vinyl
description: Control your digital tracks with Serato, Traktor or MixVibes control records, set up the signal and use Sticker Lock.
order: 7
---

# Timecode Vinyl

A timecode record plays a special tone instead of music. SLKTR listens to that tone and moves your digital track with the record. This is also called DVS, or Digital Vinyl System.

> **Test your setup before you play to an audience.** We tested timecode on real equipment, but every turntable and interface is different. See [Known limits](#known-limits).

## What you need

- One or two turntables, or CD players
- An audio interface with a stereo input for each one
- Control records or CDs from this list:

| Choose this | For this record or CD |
| --- | --- |
| **SERATO A**, **SERATO B** | Serato vinyl, side A or B |
| **SERATO CD** | Serato CD |
| **TRAKTOR A**, **TRAKTOR B** | Traktor vinyl, the first version |
| **TRAKTOR MK2** | Traktor MK2 vinyl. Use **REL** only. |
| **MIXVIBES** | MixVibes vinyl |

## Set it up

### 1. Connect the turntables

Connect them to your interface. In the audio window, choose the input for each deck and press **APPLY**. See [Connect a turntable or a player](audio-setup.md#connect-a-turntable-or-a-player).

### 2. Turn it on

Open the menu (`☰`) and turn on **ENABLE DVS**. On each deck, a mode list now takes the place of **FILE / LIVE**.

### 3. Calibrate each deck

1. Choose **ABS** in the deck's mode list. For Traktor MK2, choose **REL**.
2. Open the menu and choose **DVS SCOPE & CALIBRATION**. You can also click the five bars on the deck.
3. Choose the deck and the type of record.
4. Choose **LINE** if you use a phono input or preamp. Choose **RIAA** if the turntable goes straight into a line input.
5. Play the record at normal speed.
6. Press **CALIBRATE** and let it play for two seconds.
7. Press **APPLY RECOMMENDED**.
8. Do the same for the other deck.

![The calibration window with ten numbered controls](images/timecode-scope.webp)

1. **Deck.**
2. **Scope.** A clean signal draws an even circle.
3. **SWAP L/R.** Press it if you see **REVERSED: TRY SWAP L/R**.
4. **Record type.** Choose the side you are playing.
5. **PREAMP.** **LINE** or **RIAA**.
6. **INPUT GAIN.** The level of the signal.
7. **THRESHOLD.** SLKTR ignores anything quieter than this.
8. **SIGNAL LOSS.** What the deck does if the signal stops. See [If the signal stops](#if-the-signal-stops).
9. **STICKER LOCK.** See [Match a sticker on your record](#match-a-sticker-on-your-record).
10. **CALIBRATE.** Measures the signal for you.

Changes in this window apply at once.

### If calibration does not work

| What you see | What to do |
| --- | --- |
| **NO SIGNAL** | Check the needle, the cables, and the deck's input in the audio window. |
| **REVERSED: TRY SWAP L/R** | Press **SWAP L/R**. |
| A line or flat oval, and **CHECK NEEDLE AND CABLES** | One side is missing. Clean the needle and check both cables. |
| An uneven or fuzzy circle | Clean the record and the needle. Check the ground wire. |

If the signal is weak, turn up the interface first and **INPUT GAIN** second.

## Play

Load a track, start the record and drop the needle.

![A deck with timecode on and five numbered parts](images/timecode-deck.webp)

1. **Platter.** Turns with the record. The ring shows the state of the signal.
2. **Mode.**
3. **Signal.** More bars mean a cleaner signal. Click it to open the calibration window.
4. **PLAY** is dimmed, because the record starts and stops the deck.
5. **Pitch** is dimmed, because the turntable sets the speed.

### Modes

| Mode | What it does | Good for |
| --- | --- | --- |
| **ABS** | The needle sets the speed and the place in the track. Lift the needle and drop it somewhere else to jump. | Playing as if it were a real record |
| **REL** | The record sets the speed only. A skipping needle does not move the track. | Scratching, loud stages and worn records |
| **THRU** | Plays the record itself. | Normal vinyl |
| **INT** | SLKTR controls the deck, without the record. | Playing without a turntable |

If you use a cue, hot cue or beat jump in **ABS**, SLKTR changes to **REL**, so the needle does not undo the jump. Choose **ABS** again when you want the needle to set the place.

SLKTR remembers each deck's mode when you close it.

### Play a normal record

Choose **THRU**. The record goes through the deck's sound bands, effects and crossfader. The digital track stays where it was.

Remember to choose **LINE** or **RIAA** in the calibration window.

You can also play normal records without **ENABLE DVS**, on a **LIVE** deck. The **RIAA** button between **HPF** and **WIDTH** corrects the sound for a turntable on a line input. It is off each time SLKTR starts, and **RESET** turns it off. See [Turntables need a phono preamp](audio-setup.md#turntables-need-a-phono-preamp).

### Match a sticker on your record

Sticker Lock puts the start of the track where you want it on the record, for example at your sticker. It works in **ABS** only.

1. Play the record in **ABS** and wait until the ring is solid.
2. Put the needle at the place you want.
3. Press **SET STICKER LOCK**.

Press **RESET** to go back to the normal start of the record.

## If the signal stops

A dirty needle, a scratch or a loose cable can stop the signal. The deck carries on at its last speed for a moment. Then it does what you chose in **SIGNAL LOSS**:

| Setting | What happens |
| --- | --- |
| **FALLBACK INT** | The track keeps playing, at the speed of the pitch fader on screen. This is the safest choice for a set. |
| **HOLD** | The track waits until the signal comes back. |
| **STOP** | The track pauses. |

The same happens if your interface is unplugged. Plug it in again, into the same USB port if you can, and SLKTR finds it within a few seconds. SLKTR never uses a different device in its place.

When the signal comes back, the record takes control again.

The ring on the platter shows what is going on:

| Ring | Meaning |
| --- | --- |
| Deck color | The signal is good. |
| Dimmed | The record is not turning. |
| Red and pulsing | The signal is lost. Press **CAL** under the waveform to check it. |
| Amber | The deck plays by itself in **FALLBACK INT**. Press **RE-LOCK** to follow the record again, or **INT** to stay in SLKTR. |

## Known limits

- **Sticker Lock is not tested on a real turntable yet.** We tested it with simulated sound only.
- **ABS does not work with Traktor MK2 records.** Use **REL**.
- **Unplugging is tested with simulated devices only.** After you plug a turntable back in, SLKTR finds it within a few seconds. It waits for the same input device. If Windows gives the interface a new ID on another USB port, choose its input again in the audio window.
- **A LIVE deck whose input is lost goes to FILE.** It stays on **FILE**. Plug the device in and click **LIVE** again.
- **GAIN on a LIVE deck adds at most 12 dB.** **RIAA** corrects the sound but not the level, so a quiet cartridge needs gain from the interface or a phono preamp.
- **Some settings have no button yet:** the lead-in, the hold time and automatic re-lock. Set them from the [command line](cli-and-mcp.md#dvs-timecode-requires-slktr-open).
