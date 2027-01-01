---
title: Signal Flow
description: The exact path of the sound through SLKTR, with the range and default of each effect and microphone control.
order: 12
---

# Signal Flow

This chapter is for people who want the technical details. To learn how to use the effects, see [Effects, Microphone and Sampler](mic-effects-and-sampler.md).

SLKTR smooths every change you make to a control, so nothing clicks. When you change audio devices, the sound fades out and in again over 8 ms.

## Full signal path

```text
[Deck A: FILE / LIVE] -> GAIN Trim -> Isolator + Kills -> Filter -> A VOL ----+
[Deck B: FILE / LIVE] -> GAIN Trim -> Isolator + Kills -> Filter -> B VOL ----+
                                                                              |
  Headphone Cue tap: after the isolator, plus sampler CUE                     v
                                                   Crossfader and deck FX on/off
                                                     FX ON  -> Music Dry Sum
                                                     FX OFF -> Clean Bypass

  Sampler (16 pads): DIRECT, or THRU Deck A kills ------------> Music Dry Sum
  Dub Siren dry ----------------------------------------------> Music Dry Sum
  Talkover (from the Mic) ducks the decks, Clean Bypass and sampler

  FX sends: decks (FX ON), sampler pads, Dub Siren, Mic, Aux Punch
    echo in   -> Tape Echo ----------------------------------> echo return ---+
                    |  (one way, ->VERB)                                      |
                    v                                                         |
    reverb in -> Pre-Delay -> Spring / Room -> 170 Hz HPF ---> reverb return -+
                                                                              |
                                      Wet return HPF -> FX LVL -> FX KILL <---+

  Music Dry Sum + FX return -> Dub Filter (MUSIC or MASTER) -> COLOR
    + Clean Bypass + Mic Direct
    -> GLUE -> MASTER volume -> 10 Hz DC blocker -> Limiter
                                                      |
        +------------------+---------------------+----+-------------------+
        v                  v                     v                        v
   Main output        Master meters         WAV recorder     Booth and headphone mix

  Mic: input -> Gain -> HPF -> LOW/HIGH EQ -> PITCH -> VOICE -> Mute/PTT
       -> Mic Direct, Echo and Reverb sends, Aux Punch
```

## Headroom

SLKTR mixes with room to spare. A boost or a loud sum inside the mixer can go above full scale without clipping. The limiter at the end brings the peaks back under its ceiling.

The isolator mode sets how far you can boost a band:

| Isolator mode | Largest band boost |
| --- | --- |
| **Sound System** | `+12 dB` |
| **Club** | `+6 dB` |
| **Standard** | `+6 dB` |

A big boost makes the limiter work harder. If the **LIM** / **GR** bar beside **MASTER** lights all the time, turn down **GAIN** or the boost.

## Decks A/B and LIVE inputs

- Each deck runs either decoded file audio (**FILE**) or a dedicated live capture stream (**LIVE**) through **GAIN** (trim, `-12` to `+12 dB`, 0 dB at 12 o'clock), a 4-way Linkwitz-Riley (LR4) isolator with latching kills and momentary holds, a per-deck filter, and **A VOL** or **B VOL** (silent to `0 dB`). **GAIN** is before the isolator and your headphones. **A VOL** and **B VOL** are after the isolator and your headphones, with the crossfader. A closed volume fader also silences that deck's FX sends and punch taps.
- The isolator follows the [isolator mode](decks-and-mixing.md#choose-the-isolator-mode). **Sound System** splits at 90, 300 and 3000 Hz, **Club** at 250, 1000 and 3500 Hz, and **Standard** at 300 and 3000 Hz. You can set your own splits. Band gain stops at `+12 dB` in **Sound System** and `+6 dB` in **Club** and **Standard**. In **Standard**, **LOW** joins the first two bands (the 90 Hz split stays inside it) and the fourth knob in the mixer is **FILTER**.
- Turning **FX OFF** on a deck routes that deck straight to **Clean Bypass**: it stays audible through the crossfader and still ducks under Mic Talkover, while its echo/reverb sends, punch taps, Dub Filter, and Color Filter are bypassed.
- **Aux Punch** has its own tap before the band kills. You can cut a band from the mix and still punch a slice of it into the effects. The tap follows the channel fader and the crossfader.
- **Headphone Cue** taps each deck post-isolator, before the deck filter, channel fader, crossfader and FX gate, mixed with headphone-only sampler pad cue audition.

## Mic Channel

The Mic Channel uses its own capture slot (`CaptureState`), isolated from Deck A and Deck B LIVE inputs, and processes audio through a dedicated vocal strip:

| Control | Range / Options | Default | Notes |
| --- | --- | --- | --- |
| **Enable** | `OFF` / `ON` | `OFF` | Master channel gate for dry audio and FX sends. |
| **Gain / Trim** | `-60.0` to `+12.0 dB` | `0.0 dB` | Linked with the center Master **MIC** knob. `-60 dB` is hard mute. |
| **HPF** | `OFF` or `20` to `300 Hz` | `90 Hz` | 12 dB/oct Butterworth high-pass filter with click-free engage. |
| **Low EQ** | `-12.0` to `+12.0 dB` | `0.0 dB` | 180 Hz low shelf for vocal body or proximity cut. |
| **High EQ** | `-12.0` to `+12.0 dB` | `0.0 dB` | 4.5 kHz high shelf for MC presence and clarity. |
| **PITCH** | `-12` to `+12 st` | `0 st` | Shifts your voice. At `0 st` your voice passes through unchanged. A shifted voice arrives about 20 ms later. |
| **VOICE** | `0%` to `100%` | `0%` | Megaphone sound: a `400 Hz` to `3.2 kHz` band with drive. Blends with your normal voice. |
| **Mute / PTT** | Latching `MUTE`, momentary `PTT` | Unmuted | Click-free (~5 ms) gate. Holding **PTT** overrides **MUTE** while **Enable** is on. |
| **Talkover** | `OFF` / `ON`, Depth `-24` to `0 dB`, Threshold `-48` to `-6 dB` | `OFF`, `-12 dB`, `-28 dB` | The music dips in about 20 ms, stays down for 300 ms after you stop and returns over about 350 ms. **PITCH** and **VOICE** do not change what triggers it. |
| **Echo / Reverb Sends** | `0%` to `100%` | `0%` | Post-fader, post-mute sends into the Sound System FX Rack. |

### Key Mic routing rules

1. **Talkover ducks music only.** Decks A and B (including FX-OFF Clean Bypass) and Sampler dry audio duck under the MC. **Mic Direct**, **Dub Siren**, and **FX Returns** are never ducked, so echo/reverb tails and siren hits ring out naturally over speech.
2. **Mic Direct stays clear of music filters.** Mic Direct rejoins *after* the Dub Filter and Color Filter, and *before* Bus Glue and the Lookahead Limiter. Sweeping the music filters never muffles the MC's voice, and the Mic is always protected by the limiter and captured in master recordings.
3. **PITCH and VOICE come before the mute gate and the sends.** The echo and reverb repeat your changed voice.
4. **Aux Punch takes the Mic too.** The punch tap picks up your voice after **MUTE** / **PTT**, so you can throw a word into the echo. A muted Mic adds nothing.
5. **Tails decay naturally.** Because Mic FX sends tap post-mute, muting the Mic or releasing **PTT** stops new input cleanly while existing echo and reverb tails fade out naturally.
6. **Live meters.** The Mic panel shows the **Peak** and **RMS** levels after all Mic processing, plus active **Talkover** attenuation in dB.

## Sound System FX Rack

Decks A and B, Aux Punch (bandpass-filtered), Sampler pads, Dub Siren, and the Mic Channel all feed one stereo **Send/Return FX Rack**.

### Aux Punch

- Each **PUNCH** button opens its own send into the echo or reverb. The send fades in and out over 8 ms, so it does not click.
- Letting go stops only what goes in. The music keeps playing and the echo or reverb tail rings out.
- Turning **AUX PUNCH** off disables the two buttons. It does not change how much of the decks, pads, siren or Mic goes to the effects.

### Dub Tape Delay / Echo

- **Time & Sync:** Free time from **20 to 2000 ms**, or tempo-synced to **1/4**, **1/8D** (dotted eighth), or **1/8**. Enabling **CLK** locks tempo sync to the active Master deck clock.
- **Time change (`TAPE` / `CLEAN`):** **TAPE** (default) bends the pitch of the repeats as the time changes, like a tape machine. **CLEAN** crossfades to the new time over 30 ms, with no pitch change.
- **Feedback:** Up to **105%** for repeats that build by themselves. The loop has its own ceiling, so it settles at a steady level.
- **Saturation (`SAT`):** Uneven (asymmetric) soft clipping adds tape warmth (`0%–100%`, default `25%`).
- **Tone:** The repeats pass a band from **135 Hz** to a top that **TONE** sets between **750 Hz** and **5.5 kHz**. Each repeat loses deep bass and sharp highs.
- **Send filter:** The `20–20000 Hz` send bandpass chooses what goes into the echo.
- **Wobble (`MOD`):** Three slow and fast movements waver the repeats, like worn tape.
- **Ping-Pong (`PP`):** Cross-couples left and right delay lines for wide stereo dub repeats.
- **Echo-to-Reverb Cross-Feed (`→VERB`):** Feeds Tape Echo wet output into the Reverb input (`0%–100%`). The cross-feed is strictly one-way (never reverb back into echo) to prevent unstable loops.
- **Power off:** Turning **TAPE ECHO** off drains the loop. A runaway echo does not keep building while you cannot hear it. Turning it back on straight away can still play the last repeat.

### Spring and Room Reverb

- **Models:** Switch between **Spring** (metallic dub tank with allpass/comb dispersion) and **Room**.
- **Controls:** **Decay** (`0%–100%`), **Damping** (`0%–100%`), **Tone** (`0%–100%`), and stereo **Pre-Delay (`PRE`)** from **0 to 120 ms** (default `12 ms`). **Tone** works on both models.
- **Low cut:** A fixed **170 Hz** high-pass on the reverb return keeps the kick and bass clear. It is separate from **HPF** below.
- **Washouts:** A long **Room** reverb can wash out the whole mix and stays under control.
- **Switching:** When you change model, the old tail is cleared and does not come back later.

### Master FX Return Bus

- **Return HPF (`HPF`):** 12 dB/oct high-pass filter on the summed wet return (`20–600 Hz`, default `80 Hz`) to keep sub-bass clean and tight.
- **Return Level (`FX LVL`):** Master wet return gain (`0%–100%`, default `100%`).
- **Return Kill (`FX KILL`):** Click-free mute/bypass for the entire wet FX return bus.
- **Global Stop (`Shift+Backspace`):** Immediately flushes all Tape Echo, Spring/Room Reverb, pre-delay, and return filter tails in place.

## Dub Filter

- **Start state:** SLKTR starts with **DUB FILTER** on at its neutral setting: **LP** mode, **CUT** at `20 kHz`, **RES** at `0.7` and **MUSIC** routing. It does not change the sound until you turn **CUT**, **DRIVE** or **DEPTH**.
- **Cutoff and resonance:** **CUT** goes from `40 Hz` to `20 kHz`; **RES** goes from `0.2` to `12`.
- **Level at high resonance:** Above `0.7`, SLKTR turns the filtered sound down a little as you raise **RES**, and holds back the sharpest peaks. The deck filters do the same.


- **Modes:** **LP** (low-pass), **HP** (high-pass) and **BP** (band-pass).
- **Drive:** **DRIVE** (`0%–100%`, default `0%`) adds warm saturation before the filter.
- **Sweep:** A low-frequency oscillator (LFO) moves the cutoff around **CUT**. **DEPTH** (`0%–100%`, default `0%`) sets how far, up to 2.5 octaves each way. **RATE** goes from `0.05` to `12 Hz` (default `0.5 Hz`). The wave is **SINE** (default), **TRI**, **SAW** or **SQR**.
- **Sync:** With **SYNC** on, **RATE** picks a sweep length of `4`, `2`, `1`, `1/2`, `1/4`, `1/8` or `1/16` beats. The tempo comes from the **MASTER** deck clock. If there is none, SLKTR uses the tapped tempo.
- **Mix:** **MIX** (`0%–100%`, default `100%`) blends the clean sound with the driven and filtered sound.
- **Routing:** **MUSIC** filters the dry music bus (decks with **FX** on, sampler and siren) and leaves the wet FX returns alone. **MASTER** filters the dry music bus and the wet FX returns together. With either routing, Clean Bypass (deck **FX** off) and Mic Direct stay unfiltered.

## Dub Siren

- **Waves:** **SINE**, **SQR**, **SAW**, **TRI** and **REED**. Their levels are matched, so changing the wave does not jump in volume.
- **Live changes:** A new wave fades in over 6 ms. **PITCH**, **RATE** and **DEPTH** glide.
- **Range:** **DEPTH** moves the pitch up to 1.5 octaves each way.

## Color, glue and the limiter

- **COLOR:** a single filter sweep over the processed music. Left is low-pass, right is high-pass and the center is off. **RES** goes from `0.2` to `12`.
- **GLUE:** a compressor on the whole mix, including the microphone. **THRESH** goes from `-48` to `0 dB` (default `-18 dB`) and **MIX** from `0%` to `100%` (default `50%`).
- **DC blocker:** a `10 Hz` high-pass filter removes any constant offset before the limiter.
- **Limiter:** always on, with a ceiling of `-1.0 dBFS`. It adds no delay. It catches a peak at once and lets go over about 150 ms. Above about `-2.4 dBFS` it also rounds the peaks softly. Quieter sound passes unchanged.

## Recording

The recorder taps the master after the limiter. A normal stereo take is the same limited **Master** signal as the main output.

With **Multitrack** on, a take holds three stereo pairs:

- **Master:** the same full mix, after the limiter.
- **Music Only:** decks, live inputs, sampler and siren with their effects and punch, without the microphone and without talkover ducking. It ends before Bus Glue, master volume, the DC blocker and the limiter. Its effect memories start empty, so echo and reverb tails from before the take are not in it.
- **Mic:** the voice after gain, HPF, EQ, **PITCH**, **VOICE** and **MUTE** / **PTT**, without the echo and reverb sends and without talkover.

Music Only and Mic do not pass through Bus Glue, master volume, the DC blocker or the limiter. When export lowers them to prevent clipping, it lowers both by the same amount.

## Outputs after the limiter

The main output, the master meters, the Master recording and the master side of the headphone mix all take the same limited signal.

**Booth** has its own volume, up to `+6 dB`. Because a boost there comes after the limiter, the booth output has a soft ceiling: sound below `-0.45 dBFS` passes unchanged, and louder peaks are rounded off below `-0.1 dBFS`.
