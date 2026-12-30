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
[Deck A: FILE / LIVE] -> GAIN Trim -> Isolator + Kills -> Filter -> A VOL----------+
[Deck B: FILE / LIVE] -> GAIN Trim -> Isolator + Kills -> Filter -> B VOL----------+
                                                                                   |
  +--- Pre-Fader Cue Tap (post-isolator, + Sampler Cue) -----> Headphone Cue Bus   |
  |                                                                                v
  |  Crossfader & Deck FX ON/OFF:
  |    * FX OFF -> Clean Bypass (stays audible, no sends/punches) -----------------+---+
  |    * FX ON  -> Processed Dry -------------------------------------+            |   |
  |                                                                   v            |   |
  |  [Sampler (16 pads)] --(DIRECT or THRU Deck A kills)---------> Music Dry Sum   |   |
  |                                                                   |            |   |
  |                                         Talkover Ducking Gain <---+ (from Mic) |   |
  |                                         (ducks Music Dry + Clean Bypass)       |   |
  |                                                                   v            |   |
  |  [Dub Siren] ---------(siren_dry)----------------------------> + Dry Bus       |   |
  |                                                                   |            |   |
  |  ================= SOUND SYSTEM FX RACK (SEND / RETURN) ==========|=========   |   |
  |  Sends: Deck A/B (post-isolator, FX ON), Aux Punch Bandpass,      |            |   |
  |         Sampler per-pad sends, Dub Siren sends, Mic post-mute     |            |   |
  |                                                                   |            |   |
  |    echo_in   -> [Tape Echo (SAT, PP)] ----+-> echo_ret            |            |   |
  |                          | (echo -> verb) |                       |            |   |
  |                          v                |                       |            |   |
  |    reverb_in -> [Pre-Delay -> Spring/Room]+-> reverb_ret          |            |   |
  |                                           v                       |            |   |
  |                             Wet Return HPF -> FX LVL -> FX KILL   |            |   |
  |  =================================================================|=========   |   |
  |                                                                   v            |   |
  |  Dub Filter (Music-only or Master) -> Color Filter (bipolar LP/HP)             |   |
  |                                                                   |            |   |
  |  [Mic Capture] -> Gain -> HPF -> 2-Band EQ -> Mute/PTT Gate       |            |   |
  |    * Envelope Follower -> Talkover Ducking Gain (above)           |            |   |
  |    * Post-mute Echo & Reverb Sends -> FX Rack (above)             |            |   |
  |    * Mic Direct --------------------------------------------------+------------+---+
  |                                                                   v
  |                                   Sum (+ Clean Bypass + Mic Direct) -> Bus Glue
  |                                                                   |
  |                                                                   v
  |                                                Master Gain -> Lookahead Limiter
  |                                                                   |
  |                                                     +-------------+-------------+
  |                                                     v                           v
  |                                            Main Output (Ch 1-2)           WAV Recorder
  +------------------------------------------> Headphone Cue (Ch 3-4 / Separate / Split-Mono)
```

## Decks A/B and LIVE inputs

- Each deck runs either decoded file audio (**FILE**) or a dedicated live capture stream (**LIVE**) through **GAIN** (trim, `-12` to `+12 dB`, 0 dB at 12 o'clock), a 4-way Linkwitz-Riley (LR4) isolator with latching kills and momentary holds, a per-deck filter, and **A VOL** or **B VOL** (silent to `0 dB`). **GAIN** is before the isolator and your headphones. **A VOL** and **B VOL** are after the isolator and your headphones, with the crossfader. A closed volume fader also silences that deck's FX sends and punch taps.
- The isolator follows the [isolator mode](decks-and-mixing.md#choose-the-isolator-mode). **Sound System** splits at 90, 300 and 3000 Hz, **Club** at 250, 1000 and 3500 Hz, and **Standard** at 300 and 3000 Hz. You can set your own splits. Band gain stops at `+12 dB` in **Sound System** and `+6 dB` in **Club** and **Standard**. In **Standard**, **LOW** joins the first two bands (the 90 Hz split stays inside it) and the fourth knob in the mixer is **FILTER**.
- Turning **FX OFF** on a deck routes that deck straight to **Clean Bypass**: it stays audible through the crossfader and still ducks under Mic Talkover, while its echo/reverb sends, punch taps, Dub Filter, and Color Filter are bypassed.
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
| **Mute / PTT** | Latching `MUTE`, momentary `PTT` | Unmuted | Click-free (~5 ms) gate. Holding **PTT** overrides **MUTE** while **Enable** is on. |
| **Talkover** | `OFF` / `ON`, Depth `-24` to `0 dB`, Threshold `-48` to `-6 dB` | `OFF`, `-12 dB`, `-28 dB` | Smooth attack/hold/release ducking driven by post-HPF, post-gate Mic audio. |
| **Echo / Reverb Sends** | `0%` to `100%` | `0%` | Post-fader, post-mute sends into the Sound System FX Rack. |

### Key Mic routing rules

1. **Talkover ducks music only.** Decks A and B (including FX-OFF Clean Bypass) and Sampler dry audio duck under the MC. **Mic Direct**, **Dub Siren**, and **FX Returns** are never ducked, so echo/reverb tails and siren hits ring out naturally over speech.
2. **Mic Direct stays clear of music filters.** Mic Direct rejoins *after* the Dub Filter and Color Filter, and *before* Bus Glue and the Lookahead Limiter. Sweeping the music filters never muffles the MC's voice, and the Mic is always protected by the limiter and captured in master recordings.
3. **Tails decay naturally.** Because Mic FX sends tap post-mute, muting the Mic or releasing **PTT** stops new input cleanly while existing echo and reverb tails fade out naturally.
4. **Live meters.** The strip displays real-time post-EQ/post-gate **Peak** and **RMS** levels plus active **Talkover** attenuation in dB.

## Sound System FX Rack

Decks A and B, Aux Punch (bandpass-filtered), Sampler pads, Dub Siren, and the Mic Channel all feed one stereo **Send/Return FX Rack**.

### Dub Tape Delay / Echo

- **Time & Sync:** Free time from **20 to 2000 ms**, or tempo-synced to **1/4**, **1/8d** (dotted eighth), or **1/8**. Enabling **CLK** locks tempo sync to the active Master deck clock.
- **Feedback & Saturation (`SAT`):** Feedback runs up to **105%** (`0.0..1.05`) for self-oscillating dub throws. Progressive tape saturation (`0%–100%`, default `25%`) and a bounded feedback ceiling keep high-feedback dubs musical and free of runaway clipping or `NaN`/`Inf`.
- **Tone & Send Filter:** Shape repeats with the dark/bright feedback tone filter and the `20–20000 Hz` send bandpass filter.
- **Ping-Pong (`PP`):** Cross-couples left and right delay lines for wide stereo dub repeats.
- **Echo-to-Reverb Cross-Feed (`→VERB`):** Feeds Tape Echo wet output into the Reverb input (`0%–100%`). The cross-feed is strictly one-way (never reverb back into echo) to prevent unstable loops.

### Spring and Room Reverb

- **Models:** Switch between **Spring** (metallic dub tank with allpass/comb dispersion) and **Room**.
- **Controls:** **Decay** (`0%–100%`), **Damping** (`0%–100%`), **Tone** (`0%–100%`), and stereo **Pre-Delay (`PRE`)** from **0 to 120 ms** (default `12 ms`).

### Master FX Return Bus

- **Return HPF (`HPF`):** 12 dB/oct high-pass filter on the summed wet return (`20–600 Hz`, default `80 Hz`) to keep sub-bass clean and tight.
- **Return Level (`FX LVL`):** Master wet return gain (`0%–100%`, default `100%`).
- **Return Kill (`FX KILL`):** Click-free mute/bypass for the entire wet FX return bus.
- **Global Stop (`Shift+Backspace`):** Immediately flushes all Tape Echo, Spring/Room Reverb, pre-delay, and return filter tails in place.

## Dub Filter

- **Start state:** SLKTR starts with **DUB FILTER** on at its neutral setting: **LP** mode, **CUT** at `20 kHz`, **RES** at `0.7` and **MUSIC** routing. It does not change the sound until you turn **CUT**, **DRIVE** or **DEPTH**.
- **Cutoff and resonance:** **CUT** goes from `40 Hz` to `20 kHz`; **RES** goes from `0.2` to `12`.
- **Modes:** **LP** (low-pass), **HP** (high-pass) and **BP** (band-pass).
- **Drive:** **DRIVE** (`0%–100%`, default `0%`) adds warm saturation before the filter.
- **Sweep:** A low-frequency oscillator (LFO) moves the cutoff around **CUT**. **DEPTH** (`0%–100%`, default `0%`) sets how far, up to 2.5 octaves each way. **RATE** goes from `0.05` to `12 Hz` (default `0.5 Hz`). The wave is **SINE** (default), **TRI**, **SAW** or **SQR**.
- **Sync:** With **SYNC** on, **RATE** picks a sweep length of `4`, `2`, `1`, `1/2`, `1/4`, `1/8` or `1/16` beats. The tempo comes from the **MASTER** deck clock. If there is none, SLKTR uses the tapped tempo.
- **Mix:** **MIX** (`0%–100%`, default `100%`) blends the clean sound with the driven and filtered sound.
- **Routing:** **MUSIC** filters the dry music bus (decks with **FX** on, sampler and siren) and leaves the wet FX returns alone. **MASTER** filters the dry music bus and the wet FX returns together. With either routing, Clean Bypass (deck **FX** off) and Mic Direct stay unfiltered.

## Color, glue and the limiter

- **COLOR:** a single filter sweep over the processed music. Left is low-pass, right is high-pass and the center is off. **RES** goes from `0.2` to `12`.
- **GLUE:** a compressor on the whole mix, including the microphone. **THRESH** goes from `-48` to `0 dB` (default `-18 dB`) and **MIX** from `0%` to `100%` (default `50%`).
- **Limiter:** always on at the end of the path, with a ceiling of `-0.3 dBFS`. It protects the speakers and the recording.
