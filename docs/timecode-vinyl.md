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

Connect them to your interface. In [Audio Routing](audio-setup.md#the-audio-routing-page), choose the input for each deck and click **APPLY**. See [Connect a turntable or a player](audio-setup.md#connect-a-turntable-or-a-player).

### 2. Turn it on

Click **SETTINGS** (`≡`), choose **DVS** and turn on **Enable DVS**. Timecode turns on for each deck that is not on **LIVE**. Settings stays open.

On each deck, a mode list now takes the place of **FILE / LIVE**.

### 3. Set up each deck

![The DVS page with eleven numbered controls](images/timecode-scope.webp)

The page shows one deck at a time and fits without scrolling. The scope and the deck's main settings are at the top. **TRACKING & RECOVERY** and **CALIBRATION & INPUT** are side by side below.

1. **Enable DVS.** Turns timecode on or off.
2. **ON / OFF** beside the deck's name. Turns timecode on or off for this deck. Turning off the last deck turns DVS off.
3. **Deck A | Deck B.** Choose which deck the page shows. A colored dot means timecode is on for that deck.
4. **XY SCOPE.** A clean signal draws an even circle. The **L** and **R** meters below it show the input level.
5. **Timecode.** The side of the record you are playing.
6. **RIAA Phono EQ.** Turn it on if the turntable goes straight into a line input. Leave it off with a phono input or preamp.
7. **Lead-in.** How many seconds at the start of the record to skip, so the track starts later on the record.
8. **Sticker Lock.** **MARK** sets it and **×** removes it. See [Match a sticker on your record](#match-a-sticker-on-your-record).
9. **Hold Time.** How long the deck keeps its speed when the signal stops.
10. **Auto Re-Lock.** Lets the record take control again by itself when the signal comes back.
11. **Routing ↗.** Goes to **Audio Routing** to choose the input pairs.

The top of the page also shows the speed (**RPM** and **PITCH**), the place on the record (**TC**) and lost signal counts (**DROP/REL**). **TRACKING & RECOVERY** also has **Signal Loss**. **CALIBRATION & INPUT** has **Swap L/R**, **Input Gain**, **Threshold**, the input level and **Auto-Calibrate Input**.

Changes on this page work at once.

### 4. Calibrate each deck

1. Choose **ABS** in the deck's mode list. For Traktor MK2, choose **REL**.
2. In **DVS**, choose that deck under **Deck A | Deck B**. Choose your **Timecode** and set **RIAA Phono EQ**. You can also click the five bars on the deck to open this page.
3. Play the record at normal speed.
4. Press **Auto-Calibrate Input** and keep the record playing until it finishes. Changing the deck to **INT** cancels it.
5. Press **Apply Recommended**, if it is shown.
6. Choose the other deck and do the same.

### If calibration does not work

| What you see | What to do |
| --- | --- |
| **No signal** | Check the needle, the cables, and the deck's input in **Audio Routing**. |
| **Try Swap L/R** | Press **Swap L/R**. |
| **Check needle**, with a line or flat oval | One side may be missing. Clean the needle and check both cables. |
| An uneven or fuzzy circle | Clean the record and the needle. Check the ground wire. |
| **No steady signal** | Check the needle, cables and preamp. Then calibrate again. SLKTR shows this after 5 seconds without a signal. |

If the signal is weak, turn up the interface first and **Input Gain** second.

## Play

Load a track, start the record and drop the needle.

![A deck with timecode on and five numbered parts](images/timecode-deck.webp)

1. **Platter.** Turns with the record. The ring shows the state of the signal.
2. **Mode.**
3. **Signal.** More bars mean a cleaner signal. Click it to open the **DVS** page.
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

Choose **THRU**. The record goes through the deck's sound bands, effects and crossfader. The digital track stays where it was. Set **RIAA Phono EQ** to match your turntable.

You can also play normal records without DVS, on a **LIVE** deck. The **RIAA** button between **HPF** and **WIDTH** corrects the sound for a turntable on a line input. It is off each time SLKTR starts, and **RESET** turns it off. See [Turntables need a phono preamp](audio-setup.md#turntables-need-a-phono-preamp).

### Match a sticker on your record

Sticker Lock puts the start of the track where you want it on the record, for example at your sticker. It works in **ABS** only.

1. Play the record in **ABS** and wait until the ring is solid.
2. Put the needle at the place you want.
3. In **DVS**, press **MARK** beside **Sticker Lock**.

The number shows the new start in seconds. Press **×** to go back to the normal start of the record.

## If the signal stops

A dirty needle, a scratch or a loose cable can stop the signal. The deck keeps its last speed for the time in **Hold Time**. Then it does what you chose in **Signal Loss**:

| Setting | What happens |
| --- | --- |
| **INT** | The track keeps playing, at the speed of the pitch fader on screen. This is the safest choice for a set. |
| **HOLD** | The track waits until the signal comes back. |
| **STOP** | The track pauses. |

The same happens if your interface is unplugged. Plug it in again, into the same USB port if you can, and SLKTR finds it within a few seconds. SLKTR never uses a different device in its place.

With **Auto Re-Lock** on, the record takes control again by itself when the signal comes back.

The ring on the platter shows what is going on:

| Ring | Meaning |
| --- | --- |
| Deck color | The signal is good. |
| Dimmed | The record is not turning. |
| Red and pulsing | The signal is lost. Press **CAL** under the waveform to open the **DVS** page. |
| Amber | The deck plays by itself in **FALLBACK INT**. Press **RE-LOCK** to follow the record again, or **INT** to stay in SLKTR. |

## Known limits

- **Sticker Lock is not tested on a real turntable yet.** We tested it with simulated sound only.
- **ABS does not work with Traktor MK2 records.** Use **REL**.
- **Unplugging is tested with simulated devices only.** After you plug a turntable back in, SLKTR finds it within a few seconds. It waits for the same input device. If Windows gives the interface a new ID on another USB port, choose its input again in **Audio Routing**.
- **A LIVE deck whose input is unplugged waits in silence.** It stays on **LIVE** and plays again when the input returns.
- **GAIN on a LIVE deck adds at most 12 dB.** **RIAA** corrects the sound but not the level, so a quiet cartridge needs gain from the interface or a phono preamp.
