# Changelog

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
