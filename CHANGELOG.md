# Changelog

## 0.2.0 — 2026-12-11

- SLKTR now ships as a **1-Deck preamp** or **2-Deck DJ console**, toggleable from the header
  and persisted with the active skin in `settings.json`; 1-Deck mode smoothly forces the hidden
  crossfader to full Deck A.
- Two independent decks A and B with separate tracks, background loading, play/pause, seek,
  full-track loop, A/B loop markers, cue markers, dB gain and ±12% varispeed.
- Interactive 384-bucket deck waveforms rendered as 128 hardware columns, with played shading, a
  live playhead, cue and A/B loop markers, and click/drag seeking across the full track.
- Deck A starts with the generated demo riddim; Deck B starts empty.
- Momentary pitch nudge at ±3.5% on top of varispeed, smoothed in and out per sample.
- Blend/Cut crossfader with per-sample gain smoothing, a double-click centre reset and 1.5 s
  auto-crossfade A/B buttons.
- Independent per-deck four-way LR4 isolators, band gains, latching **KILL** and momentary
  **HOLD** buttons and 8 band meters, with Deck A and Deck B isolators cutting and boosting
  independently.
- Renamed the eight isolator momentary buttons from **MOM** to **HOLD** in both layouts; the
  underlying momentary-kill parameters, stable keys and MIDI behaviour are unchanged.
- Post-isolator per-deck echo/reverb sends, crossfader applied to each deck’s isolator output, and
  a `SINGLE_DECK_MODE` override for the 1-deck layout.
- **Option 2 Master**: deck FX/send flanks, tall segmented stereo meters above the MASTER dial, a
  shared VERB A / MASTER / VERB B control row in 2-deck, a bordered master-inserts tray, a
  headphone cue tray, the master-bus limiter anchor, and the hardware crossfader on one vertical
  axis in 2-deck mode. The ECHO dials are centred exactly between the FX buttons and the VERB
  dials.
- **Colour Filter** master insert: bipolar sweep from a resonant low-pass at 80 Hz through an exact
  neutral centre to a resonant high-pass at 4 kHz, with resonance and a click-free wet ramp.
- **Bus Glue** master insert: stereo-linked 4:1 peak compressor with threshold and parallel mix,
  placed on the full mix after the per-deck FX bypass; the master limiter still follows.
- **`DECK_A_FX_ENABLED` / `DECK_B_FX_ENABLED`** split each deck’s universal FX path. FX OFF keeps
  deck level, isolator, kills, crossfader and cue; it removes that deck’s sends and punch taps and
  rejoins through a clean dry bypass while echo/reverb tails ring out naturally.
- **Per-deck FX HOLD paddles** sit in a flat 32×18 well centred in the FX→ECHO gap in the master
  bridge, with the `[FX]` button centred on the same paddle/ECHO axis and the ECHO/VERB dials
  unmoved. HOLD XORs the stored FX switch: FX OFF + HOLD punches that deck wet into Echo, Reverb,
  Dub Filter and Colour Filter; FX ON + HOLD punches the clean dry bypass. Release closes the deck’s
  send input while echo/reverb tails ring out. `fx_hold_active` is runtime-only — no `ParamId`,
  `ParamId::COUNT` stays 149 and preset schema v1 is unchanged.
- FX HOLD is a pair of MIDI **actions**, not parameters. Deck A/B FX HOLD bind as momentary actions
  (Note On/Off or CC ≥64/<64), persist in mapping profiles and do not appear in preset JSON.
  Active feedback drops the cap 1–2 px and shows the deck accent for a wet punch or neutral ink for
  a dry punch; 1-Deck renders only Deck A’s paddle.
- Harness and MIDI coverage adds
  `deck_fx_hold_xor_punches_wet_and_dry_with_tails_after_release` and
  `deck_fx_hold_actions_are_momentary_and_round_trip`.
- Master L/R, gain reduction, isolator band and aux-return meters now use three-zone segmented LED
  ladders with held peaks; live metering repaints at the poll rate without rebuilding the view.
- Lead, band, pad and siren meters re-arm their next frame, so the console animates and decays
  without requiring a pointer or key event to wake the window.
- Dub Siren upgraded to a five-shape octave LFO: Sine, Square, Ramp Down, Ramp Up and Chopper,
  with an exponential ±1.5-octave sweep, per-sample pitch/VCA slews and a safe 25–14,000 Hz clamp.
- Dub Siren live LFO shape changes now glide through the existing slews instead of re-seeding the
  slew state mid-note; the rising trigger edge remains the only phase reset, so every FIRE starts
  at the top of its cycle.
- **37 factory presets**: 5 global recalls (Default, Heavy Dub, Siren / FX Ready, Sound System,
  Steppers / Club) plus 14 Dub Siren, 6 Tape Echo, 6 Reverb and 6 Dub Filter module presets.
- All five global presets pin the Colour Filter neutral and both deck FX paths live; factory recall
  preserves the current `PHONES_LEVEL`.
- Folder-tree crate browser: per-deck CRATE buttons and DECK A / DECK B tabs, expand/collapse
  chevrons, nested indentation, recursive per-folder track counts, reveal-after-collapse, and
  independent Deck A/B crates in a schema-v2 `crate.json`.
- Empty and non-audio folders are pruned from the tree, and dropping one reports a clear footer
  status instead of adding a dead `0 TRK` root.
- OS drag-and-drop for decks, the crate drawer and sample pads, with target hover highlighting,
  folder scanning, unsupported-file status text and explicit one-file-per-pad handling.
- Fast decode and async loading: a 48 kHz zero-interpolation path, fixed-point resampling for other
  rates, one output allocation, a fused 384-bucket overview pass and a single publish per load.
  The release-mode 4-minute WAV benchmark measured about 152 ms on the local test machine.
- Per-deck **FILE / LIVE** source selection with independent capture streams, same-device fan-out,
  UR/OR counters and separate capture devices; a LIVE deck feeds the same gain, isolator, sends,
  cue and crossfader strip as a file deck.
- Named master output with hot-swap between System Default and a real interface; switching output
  keeps parameters, FX and playheads intact and falls back to System Default with a footer note.
- Vinyl backspin / pull-up on `P` / `Shift`+`P` (MIDI Notes 41/42), with a fixed brake–reverse–coast
  envelope, cue-point landing and PLAY cancel.
- Headphone cue bus with per-deck cue toggles, CUE MIX, split-mono monitoring and a dedicated
  `PHONES_LEVEL` trim.
- Live input routing for THRU / Deck A / Deck B is retained only as preset-compatible parameter
  data; live audio now enters through each deck’s FILE / LIVE source switch.
- Ten new 0.2.0 parameters at indices 139–148 — Colour Filter enable/sweep/resonance, Bus Glue
  enable/threshold/mix, Deck A/B FX enable, phones level and siren LFO shape — are persisted by
  stable key and available to MIDI Learn.
- Legacy `DUB_DRIVE_*` and `TREMOLO_*` slots keep their indices, keys and preset values for old
  files, but have no DSP or UI and are excluded from the active MIDI Learn surface.
- Settings schema v2 resets a legacy saved output device once, so the next launch starts on
  System Default; output choices persist again after that.
- Preset selectors gained vector chevrons, a deliberate resting surface, brighter hover/open faces
  and an accent border in all four palettes; NUDGE uses vector minus/plus icons and the edited
  preset marker is a vector diamond.
- Matte, Rasta, Vintage Preamp and aged Vintage Rasta (ROOTS) palettes with sharp 1–2 px geometry,
  recessed wells and backlit LED states; output, skin and deck-input dropdowns share the preset
  trigger’s raised hardware face.
- Final release hardening passed on 2026-12-11: `cargo fmt --all -- --check` (exit 0),
  `cargo clippy --all-targets --locked -- -D warnings` (zero warnings), `cargo test --locked`
  (**251 passed, 0 failed, 3 ignored**, 254 total) and `cargo build --release --locked` (3m 45s;
  artifact `ProductName = SLKTR`, FileVersion/ProductVersion `0.2.0`). The six Phase 5
  snapshots and tree audits are recorded in `docs/RELEASE-0.2.0.md`.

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
