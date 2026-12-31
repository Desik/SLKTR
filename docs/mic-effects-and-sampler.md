---
title: Effects, Microphone and Sampler
description: Throw a snare into echo, sweep the filter, fire the siren, talk over the music, play samples and record your mix.
order: 5
---

# Effects, Microphone and Sampler

This chapter covers everything you add on top of the music. If you cannot see the panels, click **CONSOLE**, **SAMPLER** or **MIC** in the top bar. To change their order, see [Choose the layout](settings-and-files.md#choose-the-layout).

## How effects work

Your decks, microphone, siren and sample pads all share one echo and one reverb. Each of them has its own amount.

- **FX** at the top of a deck's mixer column sends that deck through the effects. When **FX** is off, you still hear the deck, without effects.
- Hold **HOLD** to switch a deck's effects the other way for a moment.
- Each effect has a power button beside its name. When **TAPE ECHO**, **REVERB**, **DUB FILTER** or **DUB SIREN** is off, its panel is dimmed.
- Double-click a knob to return it to normal.

To set how much echo and reverb each deck gets, switch its mixer column from **ISO** to **FX**.

![Tape echo and reverb with nine numbered controls](images/screen-echo-reverb.webp)

## Effect presets

**TAPE ECHO**, **REVERB**, **DUB FILTER** and **DUB SIREN** each have one preset button. It shows the name of the preset, or **PRESET** when you have not chosen one.

![The list of tape echo presets, with Classic Dub as favorite number 1](images/effect-presets.webp)

- **Choose a preset:** click the button to open the list. **Default** resets the effect.
- **Go to the next one:** right-click the button. Hold `Shift` and right-click for the previous one, or turn the mouse wheel over it.
- **Make a favorite:** click the star beside a preset. A numbered button appears beside the effect's name. Click it to use that preset. You can keep 3 favorites for **TAPE ECHO**, 4 each for **REVERB**, **DUB FILTER** and **DUB SIREN**, and 2 for **MIC**. SLKTR remembers them.
- **Remove a favorite:** click its number in the list.

A small diamond beside the name means you changed the sound after you chose the preset.

| Effect | Presets after **Default** |
| --- | --- |
| **TAPE ECHO** | **Classic Dub**, **Club 3/4**, **Half-Beat Echo Out**, **Tight Roll**, **Space Slap**, **Long Dub Throw**, **Runaway Tape** |
| **REVERB** | **Tubby Spring**, **Dark Tank**, **Tight Splash**, **Yard Room**, **Dub Hall**, **Hall Washout** |
| **DUB FILTER** | **Sub Sweep**, **Radio Skank**, **High-Pass Build**, **LFO Build**, **Club Wobble**, **Driven Crunch**, **Master Tail LP**, **Master Wash HP** |
| **DUB SIREN** | 17 sounds, from **Sweep Riser** to **War Cry** |

**Runaway Tape** sets **FB** to 100%, so its repeats do not die away on their own.

## Tape echo

### Throw one sound into the echo

1. Tap `B` in time with the music. SLKTR works out the tempo.
2. Turn on **SYNC** so the repeats land on the beat.
3. Hold `D` just for the snare. Let go and listen to the repeats.

To follow the **MASTER** deck without tapping, click **CLK** in the column at the right of the echo panel.

| Control | What it does |
| --- | --- |
| **TIME** | The gap between repeats, when **SYNC** is off. |
| **1/4**, **1/8D**, **1/8** | The gap in beats, when **SYNC** is on. Click to change it. |
| **TAPE** / **CLEAN** | What a change of time sounds like. **TAPE** bends the pitch of the repeats. **CLEAN** moves to the new time without bending it. Click to switch. |
| **FB** | How many repeats you hear. Above 100%, the echo builds up by itself. |
| **TONE** | Makes the repeats darker or brighter. |
| **SAT** | Adds the warmth of overloaded tape. |
| **MOD** | Makes the repeats waver, like old tape. |
| **→VERB** | Sends the echo into the reverb. |
| **PP** | Bounces the repeats between left and right. |
| **RET** | How loud the echo is. |

**TAP** is the pad labelled **TEMPO**, to the right of **TONE**. The column at the right edge of the panel holds, from top to bottom, **TAPE** / **CLEAN**, **CLK**, **SYNC**, the beat button and **PP**.

> **If the echo gets too loud:** press **FX KILL** in the reverb panel. The music keeps playing.

## Reverb

Hold `F` to send a sound into the reverb.

| Control | What it does |
| --- | --- |
| **SPRING** / **ROOM** | Switches between a metallic spring and a natural room. |
| **DECAY** | How long the reverb lasts. |
| **TONE** and **DAMP** | Make it darker or softer. Both work on **SPRING** and **ROOM**. |
| **PRE** | A short wait before the reverb starts. It keeps drums clear. |
| **RET** | How loud the reverb is. |

Three controls here change the echo **and** the reverb together:

- **HPF** takes deep bass out of the effects, so your low end stays clean.
- **FX LVL** sets the level of all effects.
- **FX KILL** silences all effects at once.

## Dub filter

**DUB FILTER** starts on, but it does not change the sound until you turn **CUT**, **DRIVE** or **DEPTH**. At the start, **CUT** is at `20 kHz`, **DRIVE** and **DEPTH** are at `0%` and **MIX** is at `100%`.

1. Choose **LP** to keep the low sounds, **HP** to keep the high sounds or **BP** to keep the middle.
2. Turn **CUT** to sweep. Turn **RES** up for a sharper sound.
3. To turn the filter off, click the power button beside **DUB FILTER**.

| Control | What it does |
| --- | --- |
| **DRIVE** | Pushes the sound into the filter for a warm, rough tone. |
| **MIX** | Blends the clean sound with the filtered sound. At `100%`, you hear only the filtered sound. |
| **RATE** | How fast the filter sweeps by itself. |
| **DEPTH** | How far the sweep moves from **CUT**. At `0%`, the filter stays still. |
| **SYNC** | Locks the sweep to the beat. **RATE** then sets its length in beats, from `4B` (4 beats) to `1/16B`. |
| **SINE** / **TRI** / **SAW** / **SQR** | The shape of the sweep: smooth, straight, rising or in jumps. Click to try the next one. |

To make the filter sweep by itself, set **CUT** to the middle of the sweep, then turn up **DEPTH**.

**MUSIC** filters the music and leaves the echoes alone. Click it to change to **MASTER**, which filters the echoes too. Your voice is never filtered.

## Aux punch

The two **PUNCH** buttons do the same as `D` and `F`. The knobs beside them shape what goes in:

- **SEND** sets how much sound goes to the effect.
- Let go of **PUNCH** to stop what goes in. The tail keeps ringing.
- Your voice goes in too while the microphone is open. Hold **PUNCH** to throw a word into the echo.
- **BP** and **Q** choose which part of the sound goes in. For example, you can send only the snare and leave the bass out.

## Dub siren

Hold **FIRE** or `S`. To keep it going without holding, turn on **LATCH**, the small button below **FIRE**. Then press once to start and again to stop.

- **PITCH** sets how high it is. **RATE** and **DEPTH** set how fast and how far it wobbles.
- The wave buttons are in the lower right, under the labels **OSC** and **LFO**. **OSC** changes the basic sound (**SINE**, **SQR**, **SAW**, **TRI** or **REED**). **LFO** changes the wobble (**SINE**, **SQR**, **DOWN**, **UP**, **CHOP** or **CLASH**).
- **DRY**, **ECHO** and **VERB** set how loud it is, and how much goes to the effects.

The **DUB SIREN** list starts with **Default**, then 17 siren sounds, from **Sweep Riser** to **War Cry**. The first three are **Sweep Riser**, **Laser Drop** and **Sub Drop**.

## Color and glue

Close the library with `Tab` to see two more effects beside the big sound band faders.

- **COLOR:** turn **SWEEP** left to remove high sounds, or right to remove low sounds. The center does nothing. **RES** makes the sweep sharper. The power button turns it on or off.
- **GLUE:** evens out the loud and quiet parts of the whole mix. **THRESH** sets when it starts to work and **MIX** sets how much you hear. The power button turns it on or off.

See [the picture of this view](the-screen.md#isolator-view).

## Microphone

### Set it up

1. Open Settings, choose **Audio Routing**, and select your microphone under **Mic**. Click **APPLY**.
2. Click **MIC** in the top bar.
3. Turn the microphone on with the round button beside **MIC**.
4. Speak at your normal level and turn up **GAIN** until the meter moves well.

![The microphone panel with seven numbered setup and tone controls](images/microphone.webp)

1. **On or off.** The badge on the right shows the state of the microphone.
2. **Preset.** Choose one of seven [voice presets](#voice-presets). A preset changes the tone, the effects, **PITCH** and **VOICE**. It does not change your microphone input, gain, mute or talkover settings.
3. **GAIN.** How loud your voice is. The **MIC** knob in the mixer is the same control.
4. **HPF.** Removes rumble and handling noise.
5. **LOW** and **HIGH.** The tone of your voice.
6. **MUTE.** Silences the microphone. Echoes of your voice fade out naturally.
7. **PTT (push to talk).** Hold it to speak while **MUTE** is on.

### Change your voice

| Control | What it does |
| --- | --- |
| **PITCH** | Makes your voice lower or higher, up to 12 semitones each way. Dragging and the mouse wheel move in whole semitones. Double-click for `0 st`, which leaves your voice unchanged. |
| **VOICE** | Adds a megaphone or radio sound. `0%` is off. |

A MIDI controller, the command line and assistants can set **PITCH** between semitones.

A changed pitch delays your voice very slightly. Try it before your set.

### Voice presets

| Preset | Sound |
| --- | --- |
| **Default** | Plain voice, no effects. |
| **Broadcast** | Full and clear, like a radio host. No effects. |
| **Club Hype** | Bright and thin enough to cut through, with some echo and reverb. |
| **Dub MC** | Plenty of echo and a little reverb. |
| **Sonidero Clásico** | 3 semitones lower, with echo and reverb. |
| **Sonidero Profundo** | 5 semitones lower, with long, strong echo and reverb. |
| **Megaphone** | Full **VOICE** effect. |

### Where the controls are

On a wide window, **MIC** is a panel in the effects row. Its knobs are in two rows of five: **GAIN**, **HPF**, **LOW**, **HIGH** and **PITCH** on top, then **ECHO**, **VERB**, **DEPTH**, **THRESH** and **VOICE**. **MUTE**, **PTT**, **TALK** and the level meter are on the right. On a narrower window, **MIC** is a single row above the effects.

In the wide panel:

- The box above **MUTE** shows **IDLE**, or how far the music is turned down while you talk.
- The light above the meter turns red when your voice is too loud, and stays red. Turn down **GAIN**, then click the light to clear it.

> **To avoid a loud whistle,** keep the microphone away from the speakers and turn it up slowly.

| Badge | Meaning |
| --- | --- |
| **LIVE** | The microphone works. |
| **SHARED** | It works, and a deck uses the same device. |
| **FALLBACK** | Your chosen microphone is missing, so SLKTR uses another one. |
| **NO DEV** | SLKTR found no microphone. |
| **LOST** | The microphone was unplugged. |
| **ERR** | SLKTR could not open the microphone. |

### Turn the music down while you talk

![The microphone panel with five numbered talkover and send controls](images/microphone-talkover.webp)

1. **TALK.** Turns talkover on. The music drops when you speak and returns when you stop.
2. **DEPTH.** How far the music drops.
3. **THRESH.** How loud you must speak before it drops.
4. **ECHO** and **VERB.** How much of your voice goes to the effects.
5. **Meter.** The level of your voice.

The siren and the echoes do not drop.

## Sample player

The sample player has sixteen pads. Choose a kit from the list, then click a pad or press its key:

- **Pads 1 to 8:** `Q` `W` `E` `R` `T` `Y` `U` `I`
- **Pads 9 to 16:** hold `Shift` and press the same keys

SLKTR comes with six kits: Reggae, Roots, Steppers, Grime, UK Garage, and Wheels + FX.

![The sample player with seven numbered controls](images/screen-sampler.webp)

### Use your own sounds

Drop a sound file on a pad, or click an empty pad to choose one.

To change a pad without playing it, right-click it. You can also turn on **EDIT PAD** and click pads one after another. Then use the controls in the middle:

- **1-SHOT** plays the sound once. **LOOP** repeats it until you press the pad again.
- Drag on the waveform, or turn **START**, to choose where the sound starts. Double-click the waveform to start from the beginning.
- **GAIN**, **ECHO** and **VERB** set the level and effects.
- **CUE** plays the pad in your headphones only.

Press `Esc` to leave **EDIT PAD**.

### Save your kit

| Button | What it does |
| --- | --- |
| **NEW** | Starts an empty kit. |
| **SAVE** | Saves the pads and their settings as a file. |
| **LOAD** | Opens a kit you saved. |
| **RESET** | Undoes your changes to a built-in kit. On your own kit, it empties the pads. |

A kit remembers where your sound files are. If you move the files, SLKTR cannot find them.

### Where the pads go

- **DIRECT** sends the pads straight to the speakers.
- **THRU KILLS** sends them through Deck A's sound bands, so cutting a band also cuts it from the pads.

**STOP PADS** stops every pad. It does not stop the decks.

## Record your mix

1. Press `M`, or click **REC** at the bottom.
2. Press `M` again, or click **END**, to stop.
3. Click **SAVE** and choose a place. To delete the recording, click **×** and confirm.

SLKTR records exactly what your main speakers play, as a stereo WAV file. The **Recording** page in Settings shows the length and size of the recording, the space left on the drive and the format. It also lets you choose a default save folder (**CHOOSE FOLDER** / **RESET**).

### How long you can record

A recording can be as long as your drive has room for. One hour needs about 1.4 GB at 48 kHz.

SLKTR writes the recording to the drive while you play. It uses your default save folder, or its own folder if you did not choose one. **SAVE** to a different drive makes a copy first, so that drive also needs enough room.

SLKTR warns you when there is room for 10, 5 and 1 more minutes. It stops the recording when less than 100 MB is free. The music continues and SLKTR keeps what it recorded.

- **Use a fast drive.** If a drive falls behind for more than about 10 seconds, the recording has silence in that place, and SLKTR tells you how much is missing. If this happens too often, the recording stops.
- **Some USB drives stop at 4 GB.** This is a limit of the FAT32 format. At 48 kHz, it is about three hours. Use a drive with the exFAT or NTFS format for longer sets.
- **Very long recordings use the RF64 format.** SLKTR changes to it before the file reaches 4 GB. The name still ends in `.wav`. Some older programs cannot open RF64 files.

### If the recording stops by itself

The bottom line says why. Click **SAVE** to keep what SLKTR recorded, or **×** to delete it.

### If you did not save

An unsaved recording stays on the drive, also after a crash or a power cut. SLKTR offers it the next time you start. A power cut can lose about the last 5 seconds.

If several recordings wait, SLKTR offers the oldest first. You cannot start a new recording until you save or delete each one.

## Stop everything

Click **STOP AUDIO** or press `Shift` + `Backspace`, then click **STOP**. This pauses both decks, stops the pads, mutes live inputs and clears the echo and reverb.
