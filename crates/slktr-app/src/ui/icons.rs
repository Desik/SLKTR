//! Control glyphs based on OpenMono Nerd 1.001 (Pictogrammers Material Design Icons),
//! snapped to exact integer pixel grids matching their rendered sizes (`12`, `14`, `16` pt)
//! so every vertical and horizontal edge renders crisp at 100% desktop DPI.
//! See `assets/icons/OpenMono-Nerd-Icons-LICENSE.txt`.

use rune::Icon;

// ── Power & transport (MDI filled outlines, 12 pt grid for ICON_SM = 12) ────

pub(super) static POWER_ON: Icon = Icon {
    name: "slktr-power-on",
    view: 12.0,
    body: r#"<path fill="currentColor" d="M9.21 1.74 8.19 2.75Q9.13 3.32 9.68 4.28Q10.23 5.25 10.23 6.38Q10.23 7.51 9.68 8.49Q9.13 9.47 8.15 10.04Q7.17 10.6 6.02 10.6Q4.87 10.6 3.89 10.04Q2.91 9.47 2.34 8.49Q1.77 7.51 1.77 6.38Q1.77 5.25 2.32 4.26Q2.87 3.28 3.77 2.75L2.79 1.74Q1.7 2.53 1.02 3.74Q0.34 4.94 0.34 6.34Q0.34 7.89 1.11 9.19Q1.89 10.49 3.19 11.25Q4.49 12 6 12Q7.51 12 8.83 11.25Q10.15 10.49 10.91 9.19Q11.66 7.89 11.66 6.34Q11.66 4.94 10.98 3.74Q10.3 2.53 9.21 1.74ZM6.68 0H5.32V7.06H6.68Z"/>"#,
};

pub(super) static POWER_OFF: Icon = Icon {
    name: "slktr-power-off",
    view: 12.0,
    body: r#"<path fill="currentColor" d="M6 0Q4.36 0 3 0.82Q1.64 1.64 0.82 3Q0 4.36 0 6Q0 7.64 0.82 9Q1.64 10.36 3 11.18Q4.36 12 6 12Q7.64 12 9 11.18Q10.36 10.36 11.18 9Q12 7.64 12 6Q12 4.36 11.18 3Q10.36 1.64 9 0.82Q7.64 0 6 0ZM6 10.66Q4.72 10.66 3.66 10.03Q2.6 9.4 1.98 8.34Q1.36 7.28 1.36 6Q1.36 4.72 1.98 3.66Q2.6 2.6 3.66 1.97Q4.72 1.34 6 1.34Q7.28 1.34 8.34 1.97Q9.4 2.6 10.02 3.66Q10.64 4.72 10.64 6Q10.64 7.28 10.02 8.34Q9.4 9.4 8.34 10.03Q7.28 10.66 6 10.66Z"/>"#,
};

pub(super) static PLAY: Icon = Icon {
    name: "slktr-play",
    view: 12.0,
    body: r#"<path fill="currentColor" d="M1.29 0V12L10.71 6Z"/>"#,
};

pub(super) static PAUSE: Icon = Icon {
    name: "slktr-pause",
    view: 12.0,
    body: r#"<path fill="currentColor" d="M7.72 12H11.16V0H7.72ZM0.84 12H4.28V0H0.84Z"/>"#,
};

pub(super) static PREVIOUS_TRACK: Icon = Icon {
    name: "slktr-previous-track",
    view: 12.0,
    body: r#"<path fill="currentColor" d="M0 12V0H2V12ZM3.52 6 12 0V12Z"/>"#,
};

pub(super) static NEXT_TRACK: Icon = Icon {
    name: "slktr-next-track",
    view: 12.0,
    body: r#"<path fill="currentColor" d="M10 12V0H12V12ZM8.48 6 0 0V12Z"/>"#,
};

pub(super) static REWIND: Icon = Icon {
    name: "slktr-rewind",
    view: 12.0,
    body: r#"<path fill="currentColor" d="M5.5 0.5V11.5L0 6ZM11.5 0.5V11.5L6 6Z"/>"#,
};

pub(super) static LOOP: Icon = Icon {
    name: "slktr-loop",
    view: 12.0,
    body: r#"<path fill="currentColor" d="M9.03 9.01H3.01V7.21L0.59 9.6L3.01 12V10.2H10.18V6.59H9.03ZM3.01 2.99H9.03V4.79L11.41 2.4L9.03 0V1.8H1.82V5.41H3.01Z"/>"#,
};

pub(super) static RECORD: Icon = Icon {
    name: "slktr-record",
    view: 12.0,
    body: r#"<path fill="currentColor" d="M12 6Q12 7.6 11.19 9Q10.38 10.4 8.99 11.2Q7.6 12 6 12Q4.4 12 3.01 11.2Q1.62 10.4 0.81 9.01Q0 7.62 0 6.01Q0 4.4 0.81 3.01Q1.62 1.62 3.01 0.81Q4.4 0 6 0Q7.6 0 8.99 0.81Q10.38 1.62 11.19 3.01Q12 4.4 12 6Z"/>"#,
};

pub(super) static STOP: Icon = Icon {
    name: "slktr-stop",
    view: 12.0,
    body: r#"<path fill="currentColor" d="M12 12H0V0H12Z"/>"#,
};

// ── Navigation, sort & dismiss glyphs (12 pt integer grid for ICON_SM = 12) ─

pub(super) static CHEVRON_LEFT: Icon = Icon {
    name: "slktr-chevron-left",
    view: 12.0,
    body: r#"<path fill="currentColor" d="M8 2L3 6L8 10L9 9L5 6L9 3Z"/>"#,
};

pub(super) static CHEVRON_RIGHT: Icon = Icon {
    name: "slktr-chevron-right",
    view: 12.0,
    body: r#"<path fill="currentColor" d="M4 2L9 6L4 10L3 9L7 6L3 3Z"/>"#,
};

pub(super) static CHEVRON_DOWN: Icon = Icon {
    name: "slktr-chevron-down",
    view: 12.0,
    body: r#"<path fill="currentColor" d="M2 4L6 9L10 4L9 3L6 7L3 3Z"/>"#,
};

pub(super) static MENU_UP: Icon = Icon {
    name: "slktr-menu-up",
    view: 12.0,
    body: r#"<path fill="currentColor" d="M2 8L6 4L10 8Z"/>"#,
};

pub(super) static MENU_DOWN: Icon = Icon {
    name: "slktr-menu-down",
    view: 12.0,
    body: r#"<path fill="currentColor" d="M2 4L6 8L10 4Z"/>"#,
};

pub(super) static MODIFIED_MARKER: Icon = Icon {
    name: "slktr-modified",
    view: 10.0,
    body: r#"<path fill="currentColor" d="M5 1L9 5L5 9L1 5Z"/>"#,
};

// ── Standard 14 pt integer-aligned glyphs (ICON_MD = 14) ────────────────────

pub(super) static MENU: Icon = Icon {
    name: "slktr-menu",
    view: 14.0,
    body: r#"<path fill="currentColor" d="M1 2H13V4H1ZM1 6H13V8H1ZM1 10H13V12H1Z"/>"#,
};

pub(super) static PLUS: Icon = Icon {
    name: "slktr-plus",
    view: 14.0,
    body: r#"<path fill="currentColor" d="M6 2H8V6H12V8H8V12H6V8H2V6H6Z"/>"#,
};

pub(super) static MINUS: Icon = Icon {
    name: "slktr-minus",
    view: 14.0,
    body: r#"<path fill="currentColor" d="M2 6H12V8H2Z"/>"#,
};

pub(super) static CLOSE: Icon = Icon {
    name: "slktr-close",
    view: 14.0,
    body: r#"<path fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="square" d="M3 3L11 11M11 3L3 11"/>"#,
};

pub(super) static WINDOW_MINIMIZE: Icon = Icon {
    name: "slktr-window-min",
    view: 14.0,
    body: r#"<path fill="currentColor" d="M2 10H12V11H2Z"/>"#,
};

pub(super) static WINDOW_MAXIMIZE: Icon = Icon {
    name: "slktr-window-max",
    view: 14.0,
    body: r#"<path fill="currentColor" fill-rule="evenodd" d="M2 2H12V12H2ZM3 3V11H11V3Z"/>"#,
};

pub(super) static WINDOW_RESTORE: Icon = Icon {
    name: "slktr-window-restore",
    view: 14.0,
    body: r#"<path fill="currentColor" fill-rule="evenodd" d="M2 4H10V12H2ZM3 5V11H9V5ZM4 2H12V10H11V3H4Z"/>"#,
};

pub(super) static FOLDER: Icon = Icon {
    name: "slktr-folder",
    view: 14.0,
    body: r#"<path fill="currentColor" d="M1 2H6L7 4H13V12H1Z"/>"#,
};

pub(super) static NEW_CRATE: Icon = Icon {
    name: "slktr-new-crate",
    view: 14.0,
    body: r#"<path fill="currentColor" d="M1 2H8V4H1ZM1 6H8V8H1ZM1 10H6V12H1ZM10 6H12V8H14V10H12V12H10V10H8V8H10Z"/>"#,
};

/// OpenMono Nerd 1.001 / Pictogrammers MDI `nf-md-album` (`U+F0025`): vinyl disc with label ring and spindle.
pub(super) static ALBUM_DISC: Icon = Icon {
    name: "slktr-album-disc",
    view: 24.0,
    body: r#"<path fill="currentColor" d="M12,2A10,10 0 0,0 2,12A10,10 0 0,0 12,22A10,10 0 0,0 22,12A10,10 0 0,0 12,2M12,16.5A4.5,4.5 0 0,1 7.5,12A4.5,4.5 0 0,1 12,7.5A4.5,4.5 0 0,1 16.5,12A4.5,4.5 0 0,1 12,16.5M12,11A1,1 0 0,0 11,12A1,1 0 0,0 12,13A1,1 0 0,0 13,12A1,1 0 0,0 12,11Z"/>"#,
};

/// OpenMono Nerd 1.001 / Pictogrammers MDI `nf-md-arrow-right-bold` (`U+F0734`).
pub(super) static ARROW_RIGHT_BOLD: Icon = Icon {
    name: "slktr-arrow-right-bold",
    view: 24.0,
    body: r#"<path fill="currentColor" d="M4,15V9H12V4.16L19.84,12L12,19.84V15H4Z"/>"#,
};

/// OpenMono Nerd 1.001 / Pictogrammers MDI `nf-md-arrow-left-bold` (`U+F0731`).
pub(super) static ARROW_LEFT_BOLD: Icon = Icon {
    name: "slktr-arrow-left-bold",
    view: 24.0,
    body: r#"<path fill="currentColor" d="M20,9V15H12V19.84L4.16,12L12,4.16V9H20Z"/>"#,
};

/// Vinyl disc wrapped by a clockwise MDI-style refresh arrow (`nf-md-refresh` + `nf-md-disc`).
pub(super) static SWAP_DISC: Icon = Icon {
    name: "slktr-swap-disc",
    view: 24.0,
    body: r#"<path fill="currentColor" fill-rule="evenodd" d="M21.87,15.59 A10.5,10.5 0 1,1 19.42,4.58 L21.6,2.4 V9.2 H14.8 L17.80,6.20 A8.2,8.2 0 1,0 19.71,14.80 Z M12,6.8 A5.2,5.2 0 1,0 12,17.2 A5.2,5.2 0 1,0 12,6.8 Z M12,10.2 A1.8,1.8 0 1,1 12,13.8 A1.8,1.8 0 1,1 12,10.2 Z"/>"#,
};

// ── Prominent 16 pt integer-aligned glyphs (ICON_LG = 16) ───────────────────

// Kept as custom vinyl-crate spines silhouette per Manager review.
pub(super) static LIBRARY: Icon = Icon {
    name: "slktr-library",
    view: 16.0,
    body: r#"<path fill="none" stroke="currentColor" stroke-width="1.6" d="M2 2V14M6 2V14M10 3L14 14"/>"#,
};

pub(super) static CONSOLE: Icon = Icon {
    name: "slktr-console",
    view: 16.0,
    body: r#"<path fill="currentColor" d="M2 1H4V8H5V10H4V15H2V10H1V8H2ZM7 1H9V4H10V6H9V15H7V6H6V4H7ZM12 1H14V9H15V11H14V15H12V11H11V9H12Z"/>"#,
};

pub(super) static SAMPLER: Icon = Icon {
    name: "slktr-sampler",
    view: 16.0,
    body: r#"<path fill="currentColor" d="M1 1H15V4H1ZM1 6H5V10H1ZM6 6H10V10H6ZM11 6H15V10H11ZM1 11H5V15H1ZM6 11H10V15H6ZM11 11H15V15H11Z"/>"#,
};

pub(super) static MIDI: Icon = Icon {
    name: "slktr-midi",
    view: 16.0,
    body: r#"<path fill="currentColor" fill-rule="evenodd" d="M1 2H15V14H1ZM2 3H4V9H5V13H2ZM7 3H9V9H10V13H6V9H7ZM12 3H14V13H11V9H12Z"/>"#,
};

pub(super) static PRESET: Icon = Icon {
    name: "slktr-preset",
    view: 16.0,
    body: r#"<path fill="currentColor" fill-rule="evenodd" d="M2 2H11L14 5V14H2ZM4 3V7H10V3ZM6 9V13H10V9Z"/>"#,
};

pub(super) static RESET: Icon = Icon {
    name: "slktr-reset",
    view: 16.0,
    body: r#"<path fill="currentColor" d="M8 2A6 6 0 0 0 2 8H0L3 11L6 8H4A4 4 0 1 1 5.5 11.1L4.1 12.5A6 6 0 1 0 8 2Z"/>"#,
};

pub(super) static HEADPHONES: Icon = Icon {
    name: "slktr-headphones",
    view: 16.0,
    body: r#"<path fill="currentColor" d="M8 1A7 7 0 0 0 1 8V13A2 2 0 0 0 3 15H5V9H3V8A5 5 0 0 1 13 8V9H11V15H13A2 2 0 0 0 15 13V8A7 7 0 0 0 8 1Z"/>"#,
};

pub(super) static MIC: Icon = Icon {
    name: "slktr-mic",
    view: 16.0,
    body: r#"<path fill="currentColor" d="M8 1A3 3 0 0 0 5 4V8A3 3 0 0 0 11 8V4A3 3 0 0 0 8 1ZM3 7H4.5V8A3.5 3.5 0 0 0 11.5 8V7H13V8A5 5 0 0 1 8.75 12.94V14.5H11V16H5V14.5H7.25V12.94A5 5 0 0 1 3 8Z"/>"#,
};

pub(super) static FOLDER_PLUS: Icon = Icon {
    name: "slktr-folder-plus",
    view: 16.0,
    body: r#"<path fill="currentColor" fill-rule="evenodd" d="M1 2H7L8 4H15V14H1ZM7 6H9V8H11V10H9V12H7V10H5V8H7Z"/>"#,
};

pub(super) static IMPORT: Icon = Icon {
    name: "slktr-import",
    view: 16.0,
    body: r#"<path fill="currentColor" d="M7 1H9V7H12L8 11L4 7H7ZM2 12H14V14H2Z"/>"#,
};

pub(super) static ANALYZE: Icon = Icon {
    name: "slktr-analyze",
    view: 16.0,
    body: r#"<path fill="currentColor" d="M1 6H3V10H1ZM4 3H6V13H4ZM7 5H9V11H7ZM10 1H12V15H10ZM13 4H15V12H13Z"/>"#,
};

pub(super) static QUEUE: Icon = Icon {
    name: "slktr-queue",
    view: 16.0,
    body: r#"<path fill="currentColor" d="M1 2H10V4H1ZM1 7H10V9H1ZM1 12H7V14H1ZM12 2H15V4H13V11A2 2 0 1 1 11 9H12Z"/>"#,
};

/// Rule-based Smart Crate: a slatted crate body with a crisp filter/sparkle star above.
pub(super) static SMART_CRATE: Icon = Icon {
    name: "slktr-smart-crate",
    view: 16.0,
    body: r#"<path fill="currentColor" fill-rule="evenodd" d="M1 6H15V15H1ZM2 7V14H14V7ZM3 9H13V10H3ZM3 12H8V13H3Z"/><path fill="currentColor" d="M12 1L12.6 2.4L14 3L12.6 3.6L12 5L11.4 3.6L10 3L11.4 2.4Z"/>"#,
};

// ── Custom domain marks ─────────────────────────────────────────────────────

// Cue uses the waveform's tick.
pub(super) static CUE: Icon = Icon {
    name: "slktr-cue",
    view: 12.0,
    body: r#"<path fill="currentColor" d="M5 0h2v12H5z"/>"#,
};

/// Two overlapping vinyl platters on one horizontal centerline (`cy = 19`) in a `38×38`
/// viewBox: solid rear left disc centered at `(11, 19)` (no hole) and front right disc at
/// `(27, 19)` (`d = 16`, `R = 10`) with a closed `r = 4` label cutout and `r = 1` spindle dot
/// matching `ALBUM_DISC`. The right disc clears the left disc with a `Rc = 11` cutout arc.
pub(super) static DOUBLE_DISCS: Icon = Icon {
    name: "slktr-double-discs",
    view: 38.0,
    body: r#"<path fill="currentColor" fill-rule="evenodd" d="M18.344,12.213 A10,10 0 1,0 18.344,25.787 A11,11 0 0,1 18.344,12.213 Z M27,9 A10,10 0 1,0 27,29 A10,10 0 1,0 27,9 Z M27,15 A4,4 0 1,0 27,23 A4,4 0 1,0 27,15 Z M27,18 A1,1 0 1,0 27,20 A1,1 0 1,0 27,18 Z"/>"#,
};

pub(super) static DECK_RECORD_MARK: Icon = Icon {
    name: "slktr-deck-record-mark",
    view: 16.0,
    body: r#"<circle cx="8" cy="8" r="6.7" fill="none" stroke="currentColor" stroke-opacity="0.28" stroke-width="0.45"/><circle cx="8" cy="8" r="1.4" fill="currentColor"/><path d="M10.5 5.5 13.2 2.8" fill="none" stroke="currentColor" stroke-width="2.1" stroke-linecap="round"/>"#,
};
