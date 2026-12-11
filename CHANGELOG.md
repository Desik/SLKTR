# Changelog

## Unreleased — Phase 2 hardening

- Added seven Dub Siren presets and a triangle waveform, plus Dub Drive and Tremolo master effects.
- Every effects rack module now has an ON/OFF control in both layouts.
- Meters now repaint continuously while the app runs: the poll hook re-arms the next frame, so
  master, band, pad and Dub Siren meters decay and animate without requiring a pointer or key
  event to wake the window. Meter-only polls stay on Live bindings and skip view rebuilds.
- Deck A and Deck B keep independent DJ crates: separate track lists, folder roots, highlighted
  and loaded rows, and Auto-Next state. Both persist in a schema-v2 `crate.json`; a legacy
  single-crate file migrates into Deck A on first load.
- Per-deck **CRATE** buttons on both deck headers, plus clear **DECK A** / **DECK B** tabs in the
  crate drawer. Crate shortcuts, MIDI actions and Auto-Next target the active deck's crate.
- **DUB SIREN** now matches AUX PUNCH's knob size and row baselines: a 2×3 grid
  (PITCH/RATE/DEPTH, DRY/ECHO/VERB), a stacked FIRE/LATCH/waveform action column, and a vertical
  recessed activity meter on the far-right edge.
- Real vector chevron icons replace ASCII `<`, `>` and `v` in preset steppers and dropdowns.
- NUDGE `-` / `+` are now vector minus/plus icons, and the preset edited marker uses a vector
  diamond instead of an asterisk glyph.
- Preset selectors gained a deliberate resting surface, a brighter hover face and hairline token
  in all four palettes, and an accent border while open.
- Output, skin and deck-input dropdowns now share the preset trigger's raised hardware face and
  hover/open states.
- Settings schema v2 resets a legacy saved output device once, so the next launch starts on
  System Default; output choices persist again after that.

## 0.2.0 — Console, Phase 1

- Dual independent decks A and B with separate tracks, background loading, play/pause, seek,
  full-track loop, A/B loop markers, cue markers, dB gain and ±12% varispeed.
- Deck A starts with the generated demo riddim; Deck B starts empty.
- Momentary pitch nudge at ±3.5% on top of varispeed, smoothed in and out per sample.
- Blend/Cut crossfader with per-sample gain smoothing and a double-click centre reset.
- Independent per-deck four-way LR4 isolators, band gains, latching/momentary kills and 8 band
  meters, with Deck A and Deck B isolators cutting and boosting independently.
- Post-isolator per-deck echo/reverb sends, crossfader applied to each deck’s isolator output, and
  a `SINGLE_DECK_MODE` override that smoothly forces full Deck A when the 1-deck layout hides the
  crossfader.
- Live input routing: THRU straight to the music sum, or through Deck A / Deck B’s isolator.
- Headphone cue bus with post-isolator/pre-crossfader per-deck cue taps, CUE MIX, split-mono
  monitoring and a protective monitor ceiling.
- Toggleable 1-deck preamp and 2-deck DJ console layouts at 1600×960 (1360×860 minimum), with a
  horizontal five-module FX rack in 2-deck mode and a flexible vertical rack in 1-deck mode.
- Matte hardware theme engine with Matte, Pitch Black / Rasta, Vintage Preamp and aged Vintage
  Rasta (ROOTS) palettes, sharp 1–2 px geometry, recessed wells and backlit LED states.
- `settings.json` persists the active `Theme` and `LayoutMode` beside presets and mappings.
- New `ParamId` slots for Deck B isolator bands/kills, per-deck sends, `SINGLE_DECK_MODE`,
  `INPUT_ROUTING`, crossfader, nudge and cue, appended after every 0.1.0 index and key.
- Built-in 8-fader + master map: faders 1–4 Deck A bands, 5–8 Deck B bands, 9 master; plus
  crossfader, Deck B pitch, deck sends, nudge and cue toggles.
- Keyboard maps for Deck B transport/kills/cue/nudge, layout toggle and skin cycle.
- Offline harness coverage for both deck crossovers, independent isolators, crossfader laws,
  single-deck override, input routing, nudge return and split-mono cue isolation.

## 0.1.0

- First SLKTR source release, built on Rune with a custom Rust DSP engine.
- Phase 7 release polish: standardized SLKTR naming, Windows icon/version metadata, thin-LTO
  release profile, long-session stress coverage, hot-plug status checks, clean shutdown and
  interrupted-recording recovery, release CI artifact, and expanded platform documentation.
- DJ crate browser: recursive folder and multi-file adding, supported-format filtering,
  non-blocking scan worker, versioned `crate.json`, selected/loaded highlighting, wrapping
  Prev/Next, Auto-Next, keyboard navigation and MIDI crate actions.
- Per-module effect presets for the Dub Siren, Tape Echo, Reverb and Dub Filter, recalled from each
  panel header with batch writes limited to that module and a tweak marker for manual edits.
- Phase 0 architecture: shared `ParamStore`, decoupled engine parameters, `ui/` module split, and
  an offline graph test harness.
- Phase 1 isolator: phase-coherent 4-way LR4 crossover at 90/300/3000 Hz, dB gain staging from
  −∞ to +12 dB, latching/momentary kills with a de-click ramp, and post-gain band metering.
- Phase 2 master: dB master gain, 3 ms lookahead brickwall limiter at −0.3 dBFS, independent L/R
  peak and RMS meters, gain-reduction readout and held clip indicator.
- Phase 3 sources: background deck decode with loading state, ±12% varispeed, cue/A-B loops,
  live input through a lock-free SPSC ring, InputBus summing, device picker and safety-off input.
- Phase 4 aux routing: FX returns bypass band kills, dub-filter music-only/master routing,
  click-free LP/HP/BP filter modes, global sends, punch-in send bandpasses, tap-tempo echo sync and
  selectable spring/room reverb.
- Phase 5 performance sources: band-limited sine/square/sawtooth siren with momentary/latch gate
  and aux sends, plus 8 polyphonic sample pads with per-pad gain/sends, targeted async load/clear,
  direct or through-kills routing and activity metering.
- Phase 6 control and persistence: single MIDI mapping table with the built-in Akai profile,
  MIDI learn with auto-save, relative CC and Note modes, versioned sound presets and mapping
  profiles with stable keys, config-directory files, JSON import/export and a documented
  performance keyboard map.
- Per-band echo and reverb sends.
- Tape echo, spring/room reverb, resonant LP/HP/BP filter and dub siren.
- Eight-slot sample player.
- Master-bus WAV recording.
- Generated demo riddim.
- Akai MIDI Mix default mapping and keyboard controls.
- Headless snapshots, unit tests and a Windows CI workflow.
