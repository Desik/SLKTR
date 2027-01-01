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
3. Click **SAVE**, choose the files you want and click **EXPORT**. To delete the recording, click **×** and **DELETE**.

A recording is one continuous mix. SLKTR does not split it into songs. The **CUE** and **TXT** tracklists give the start time of each song.

SLKTR records exactly what your main speakers play. The small meter beside the time shows the level, so you can see that sound arrives.

### Choose the files

| Choice | What it does |
| --- | --- |
| **Full quality** | The file to keep or edit: **WAV 16-BIT**, **WAV 24-BIT**, **WAV 32-BIT FLOAT** or **FLAC**. **OFF** saves only MP3 or the tracklist. FLAC is smaller than WAV and sounds the same. |
| **Also save MP3** | A small file to share. **320 KBPS** is the largest. **V0** is smaller and sounds about the same. MP3 needs a recording at 32, 44.1 or 48 kHz. |
| **Trim silence** | Cuts the silence before the first sound and after the last one. The times in the tracklist move with it. |
| **Highest level** | **KEEP** changes the level only to prevent clipping. **-0.3 dB** and **-1.0 dB** set the loudest moment to that level. |
| **Save next to audio** | The tracklist, as **CUE** for players, **TXT** for Mixcloud and YouTube, or **JSON** for other programs. |

SLKTR checks every file after it writes it. The window then shows what changed, such as trimmed silence or a lower level.

If files with the same name exist, the button becomes **REPLACE** with the number of files, and nothing is replaced until you click it.

Click **HIDE** to keep mixing during an export. The bottom line shows **EXPORTING** and the percentage. Click it to open the window again. When it is finished, a green **EXPORTED** button opens the result. You can start a new recording when you have deleted the original.

### Keep or delete the original

The original recording stays until you delete it.

- **DELETE ORIGINAL** deletes it at once. You cannot undo this. SLKTR refuses if one of the exported files is gone or has changed.
- **KEEP** closes the window and leaves the recording waiting.
- **EXPORT MORE** makes other files from the same recording.

An amber line warns you when only the original has full quality, for example after an MP3-only export.

### Tracklist and markers

SLKTR writes down each song that your audience hears for the time in **Add to tracklist after** (12 seconds at first). Songs you hear only in your headphones do not count. In Settings > **Recording**, **Add to tracklist after** offers **10 s**, **12 s** and **15 s**. SLKTR uses the title from your library when the music file has none.

SLKTR cannot name a record or a live input. Press `Shift` + `M`, or click **MARK**, to add a marker at that moment.

Before you export, open **TRACKLIST** to change a name. Write it as *Artist - Title*. Click **×** to leave a line out and **+** to put it back. The audio stays the same.

### Record the music and mic separately

Turn on **Multitrack** in Settings > **Recording**. SLKTR then also records the music and the mic separately. **Master** is still your full mix in one file. In the export window, choose **Master**, **Music Only** and **Mic** beside **Audio to export**. The change counts from the next recording.

**Music Only** is the music without your voice: decks, live inputs, sampler, siren and their effects, with no talkover dip. **Mic** is your voice after **GAIN**, **HPF**, the tone controls, **PITCH**, **VOICE** and **MUTE** / **PTT**, without echo or reverb. Both are taken before Bus Glue, master volume and the limiter, so mixed together they sound different from the Master. If they are too loud for a file, SLKTR turns both down by the same amount, so their balance stays right.

### Quick Save

Turn on **Quick Save** in Settings > **Recording** to skip the export window. **SAVE** then uses your last choices. The line below the setting shows what it makes.

- It always saves full quality. If **Full quality** was **OFF**, it uses WAV 24-bit.
- With **Multitrack**, it saves Master, Music Only and Mic.
- It never replaces a file. If the name exists, it uses a new one.
- It deletes the original only after every file is checked. If anything fails, the original stays.

### Use your own MP3 encoder

SLKTR makes MP3 files with its built-in encoder, and you do not need to install anything. If you prefer LAME or FFmpeg, you can use it instead. SLKTR does not include or download these programs.

1. Install LAME, or an FFmpeg that can make MP3 files.
2. Open Settings > **Recording** and choose **LAME** or **FFmpeg** beside **MP3 encoder**.
3. SLKTR looks for the program and shows where it is. If it says **Not found**, click **CHOOSE FILE** and choose the program yourself.

The program makes only the MP3 files. SLKTR still makes WAV and FLAC files, and still checks every file.

If the program is missing or stops working, SLKTR makes the MP3 with the built-in encoder. The export window tells you before you start and again when the export is finished.

After you choose a file, SLKTR keeps using it until you choose another one. There is no button to go back to the automatic search.

If you import settings from a file or restore a backup, SLKTR can choose LAME or FFmpeg, but it keeps the program files that you chose on this computer.

### How long you can record

A recording can be as long as your drive has room for. One hour needs about 1.4 GB at 48 kHz, or 4.1 GB with **Multitrack**. The **Recording** page in Settings shows the file size while a recording runs or waits, the space left and how long that lasts.

SLKTR writes the recording to the drive while you play. It uses the **Save folder** from Settings > **Recording**, or its own folder if you did not choose one. An export makes new files, so that drive also needs enough room.

SLKTR warns you when there is room for 10, 5 and 1 more minutes. It stops the recording when less than 100 MB is free. The music continues and SLKTR keeps what it recorded.

- **Use a fast drive.** If a drive falls behind for more than about 10 seconds, the missing sound becomes silence, so the timing stays right. SLKTR tells you how much is missing. It stops if 30 seconds are missing in all, or after 20 gaps.
- **Some USB drives stop at 4 GB.** This is a limit of the FAT32 format. At 48 kHz, it is about three hours, or one hour with **Multitrack**. Use a drive with the exFAT or NTFS format for longer sets.
- **Very long recordings use the RF64 format.** A stereo recording starts as a normal WAV and changes to RF64 before it grows past 4 GB. A **Multitrack** recording uses RF64 from the start. Exported WAV files close to or over 4 GB are RF64 too. The name still ends in `.wav`. Some older programs cannot open RF64 files. FLAC exports do not have this limit.

### If the recording stops by itself

The bottom line says why. Click **SAVE** to keep what SLKTR recorded, or **×** and **DELETE** to remove it.

### If you did not export

SLKTR saves a recording to the drive while you play. After a crash or a power cut, it offers what it saved the next time you start. The last seconds before a crash or power cut can be missing, and more if the drive was slow. If you close SLKTR during an export, it removes the unfinished files and keeps the recording.

If several recordings wait, SLKTR offers the oldest first. You cannot start a new recording until every waiting recording is deleted, or exported with **Quick Save**.

## Stop everything

Click **STOP AUDIO** or press `Shift` + `Backspace`, then click **STOP**. This pauses both decks, stops the pads, mutes live inputs and clears the echo and reverb. It does not stop a recording.
