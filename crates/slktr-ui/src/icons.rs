//! Control glyphs based on OpenMono Nerd 1.001 (Pictogrammers Material Design Icons),
//! snapped to exact integer pixel grids matching their rendered sizes (`12`, `14`, `16` pt)
//! so every vertical and horizontal edge renders crisp at 100% desktop DPI.
//! See `assets/icons/OpenMono-Nerd-Icons-LICENSE.txt`.

use rune::Icon;

// ── Power & transport (MDI filled outlines, 12 pt grid for ICON_SM = 12) ────

pub static POWER_ON: Icon = Icon {
    name: "slktr-power-on",
    view: 12.0,
    body: r#"<path fill="currentColor" d="M9.21 1.74 8.19 2.75Q9.13 3.32 9.68 4.28Q10.23 5.25 10.23 6.38Q10.23 7.51 9.68 8.49Q9.13 9.47 8.15 10.04Q7.17 10.6 6.02 10.6Q4.87 10.6 3.89 10.04Q2.91 9.47 2.34 8.49Q1.77 7.51 1.77 6.38Q1.77 5.25 2.32 4.26Q2.87 3.28 3.77 2.75L2.79 1.74Q1.7 2.53 1.02 3.74Q0.34 4.94 0.34 6.34Q0.34 7.89 1.11 9.19Q1.89 10.49 3.19 11.25Q4.49 12 6 12Q7.51 12 8.83 11.25Q10.15 10.49 10.91 9.19Q11.66 7.89 11.66 6.34Q11.66 4.94 10.98 3.74Q10.3 2.53 9.21 1.74ZM6.68 0H5.32V7.06H6.68Z"/>"#,
};

pub static POWER_OFF: Icon = Icon {
    name: "slktr-power-off",
    view: 12.0,
    body: r#"<path fill="currentColor" d="M6 0Q4.36 0 3 0.82Q1.64 1.64 0.82 3Q0 4.36 0 6Q0 7.64 0.82 9Q1.64 10.36 3 11.18Q4.36 12 6 12Q7.64 12 9 11.18Q10.36 10.36 11.18 9Q12 7.64 12 6Q12 4.36 11.18 3Q10.36 1.64 9 0.82Q7.64 0 6 0ZM6 10.66Q4.72 10.66 3.66 10.03Q2.6 9.4 1.98 8.34Q1.36 7.28 1.36 6Q1.36 4.72 1.98 3.66Q2.6 2.6 3.66 1.97Q4.72 1.34 6 1.34Q7.28 1.34 8.34 1.97Q9.4 2.6 10.02 3.66Q10.64 4.72 10.64 6Q10.64 7.28 10.02 8.34Q9.4 9.4 8.34 10.03Q7.28 10.66 6 10.66Z"/>"#,
};

pub static PLAY: Icon = Icon {
    name: "slktr-play",
    view: 12.0,
    body: r#"<path fill="currentColor" d="M1.29 0V12L10.71 6Z"/>"#,
};

pub static PAUSE: Icon = Icon {
    name: "slktr-pause",
    view: 12.0,
    body: r#"<path fill="currentColor" d="M7.72 12H11.16V0H7.72ZM0.84 12H4.28V0H0.84Z"/>"#,
};

pub static PREVIOUS_TRACK: Icon = Icon {
    name: "slktr-previous-track",
    view: 12.0,
    body: r#"<path fill="currentColor" d="M0 12V0H2V12ZM3.52 6 12 0V12Z"/>"#,
};

pub static NEXT_TRACK: Icon = Icon {
    name: "slktr-next-track",
    view: 12.0,
    body: r#"<path fill="currentColor" d="M10 12V0H12V12ZM8.48 6 0 0V12Z"/>"#,
};

pub static REWIND: Icon = Icon {
    name: "slktr-rewind",
    view: 12.0,
    body: r#"<path fill="currentColor" d="M5.5 0.5V11.5L0 6ZM11.5 0.5V11.5L6 6Z"/>"#,
};

pub static LOOP: Icon = Icon {
    name: "slktr-loop",
    view: 12.0,
    body: r#"<path fill="currentColor" d="M9.03 9.01H3.01V7.21L0.59 9.6L3.01 12V10.2H10.18V6.59H9.03ZM3.01 2.99H9.03V4.79L11.41 2.4L9.03 0V1.8H1.82V5.41H3.01Z"/>"#,
};

pub static RECORD: Icon = Icon {
    name: "slktr-record",
    view: 12.0,
    body: r#"<path fill="currentColor" d="M12 6Q12 7.6 11.19 9Q10.38 10.4 8.99 11.2Q7.6 12 6 12Q4.4 12 3.01 11.2Q1.62 10.4 0.81 9.01Q0 7.62 0 6.01Q0 4.4 0.81 3.01Q1.62 1.62 3.01 0.81Q4.4 0 6 0Q7.6 0 8.99 0.81Q10.38 1.62 11.19 3.01Q12 4.4 12 6Z"/>"#,
};

pub static STOP: Icon = Icon {
    name: "slktr-stop",
    view: 12.0,
    body: r#"<path fill="currentColor" d="M12 12H0V0H12Z"/>"#,
};

// ── Navigation, sort & dismiss glyphs (12 pt integer grid for ICON_SM = 12) ─

pub static CHEVRON_LEFT: Icon = Icon {
    name: "slktr-chevron-left",
    view: 12.0,
    body: r#"<path fill="currentColor" d="M8 2L3 6L8 10L9 9L5 6L9 3Z"/>"#,
};

pub static CHEVRON_RIGHT: Icon = Icon {
    name: "slktr-chevron-right",
    view: 12.0,
    body: r#"<path fill="currentColor" d="M4 2L9 6L4 10L3 9L7 6L3 3Z"/>"#,
};

pub static CHEVRON_DOWN: Icon = Icon {
    name: "slktr-chevron-down",
    view: 12.0,
    body: r#"<path fill="currentColor" d="M2 4L6 9L10 4L9 3L6 7L3 3Z"/>"#,
};

pub static MENU_UP: Icon = Icon {
    name: "slktr-menu-up",
    view: 12.0,
    body: r#"<path fill="currentColor" d="M2 8L6 4L10 8Z"/>"#,
};

pub static MENU_DOWN: Icon = Icon {
    name: "slktr-menu-down",
    view: 12.0,
    body: r#"<path fill="currentColor" d="M2 4L6 8L10 4Z"/>"#,
};

pub static MODIFIED_MARKER: Icon = Icon {
    name: "slktr-modified",
    view: 10.0,
    body: r#"<path fill="currentColor" d="M5 1L9 5L5 9L1 5Z"/>"#,
};

// ── Standard 14 pt integer-aligned glyphs (ICON_MD = 14) ────────────────────

pub static MENU: Icon = Icon {
    name: "slktr-menu",
    view: 14.0,
    body: r#"<path fill="currentColor" d="M1 2H13V4H1ZM1 6H13V8H1ZM1 10H13V12H1Z"/>"#,
};

pub static PLUS: Icon = Icon {
    name: "slktr-plus",
    view: 14.0,
    body: r#"<path fill="currentColor" d="M6 2H8V6H12V8H8V12H6V8H2V6H6Z"/>"#,
};

pub static MINUS: Icon = Icon {
    name: "slktr-minus",
    view: 14.0,
    body: r#"<path fill="currentColor" d="M2 6H12V8H2Z"/>"#,
};

pub static CLOSE: Icon = Icon {
    name: "slktr-close",
    view: 14.0,
    body: r#"<path fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="square" d="M3 3L11 11M11 3L3 11"/>"#,
};

pub static WINDOW_MINIMIZE: Icon = Icon {
    name: "slktr-window-min",
    view: 14.0,
    body: r#"<path fill="currentColor" d="M2 10H12V11H2Z"/>"#,
};

pub static WINDOW_MAXIMIZE: Icon = Icon {
    name: "slktr-window-max",
    view: 14.0,
    body: r#"<path fill="currentColor" fill-rule="evenodd" d="M2 2H12V12H2ZM3 3V11H11V3Z"/>"#,
};

pub static WINDOW_RESTORE: Icon = Icon {
    name: "slktr-window-restore",
    view: 14.0,
    body: r#"<path fill="currentColor" fill-rule="evenodd" d="M2 4H10V12H2ZM3 5V11H9V5ZM4 2H12V10H11V3H4Z"/>"#,
};

pub static FOLDER: Icon = Icon {
    name: "slktr-folder",
    view: 14.0,
    body: r#"<path fill="currentColor" d="M1 2H6L7 4H13V12H1Z"/>"#,
};

pub static NEW_CRATE: Icon = Icon {
    name: "slktr-new-crate",
    view: 14.0,
    body: r#"<path fill="currentColor" d="M1 2H8V4H1ZM1 6H8V8H1ZM1 10H6V12H1ZM10 6H12V8H14V10H12V12H10V10H8V8H10Z"/>"#,
};

/// OpenMono Nerd 1.001 / Pictogrammers MDI `nf-md-album` (`U+F0025`): vinyl disc with label ring and spindle.
pub static ALBUM_DISC: Icon = Icon {
    name: "slktr-album-disc",
    view: 24.0,
    body: r#"<path fill="currentColor" d="M12,2A10,10 0 0,0 2,12A10,10 0 0,0 12,22A10,10 0 0,0 22,12A10,10 0 0,0 12,2M12,16.5A4.5,4.5 0 0,1 7.5,12A4.5,4.5 0 0,1 12,7.5A4.5,4.5 0 0,1 16.5,12A4.5,4.5 0 0,1 12,16.5M12,11A1,1 0 0,0 11,12A1,1 0 0,0 12,13A1,1 0 0,0 13,12A1,1 0 0,0 12,11Z"/>"#,
};

/// OpenMono Nerd 1.001 / Pictogrammers MDI `nf-md-arrow-right-bold` (`U+F0734`).
pub static ARROW_RIGHT_BOLD: Icon = Icon {
    name: "slktr-arrow-right-bold",
    view: 24.0,
    body: r#"<path fill="currentColor" d="M4,15V9H12V4.16L19.84,12L12,19.84V15H4Z"/>"#,
};

/// OpenMono Nerd 1.001 / Pictogrammers MDI `nf-md-arrow-left-bold` (`U+F0731`).
pub static ARROW_LEFT_BOLD: Icon = Icon {
    name: "slktr-arrow-left-bold",
    view: 24.0,
    body: r#"<path fill="currentColor" d="M20,9V15H12V19.84L4.16,12L12,4.16V9H20Z"/>"#,
};

/// Vinyl record between opposing chevrons for replacing the standby track.
pub static SWAP_DISC: Icon = Icon {
    name: "slktr-swap-disc",
    view: 22.0,
    body: r#"<path fill="currentColor" fill-rule="evenodd" d="M5 6L0 11L5 16L6.3 14.7L2.6 11L6.3 7.3ZM17 6L22 11L17 16L15.7 14.7L19.4 11L15.7 7.3ZM11 6A5 5 0 1 0 11 16A5 5 0 1 0 11 6ZM11 9.3A1.7 1.7 0 1 0 11 12.7A1.7 1.7 0 1 0 11 9.3Z"/>"#,
};

// ── Prominent 16 pt integer-aligned glyphs (ICON_LG = 16) ───────────────────

// Kept as custom vinyl-crate spines silhouette per Manager review.
pub static LIBRARY: Icon = Icon {
    name: "slktr-library",
    view: 16.0,
    body: r#"<path fill="currentColor" fill-rule="evenodd" d="M1 2H3V14H1ZM5 2H7V14H5ZM9 3L11 2L15 13L13 14Z"/>"#,
};

pub static CONSOLE: Icon = Icon {
    name: "slktr-console",
    view: 16.0,
    body: r#"<path fill="currentColor" d="M2 1H4V8H5V10H4V15H2V10H1V8H2ZM7 1H9V4H10V6H9V15H7V6H6V4H7ZM12 1H14V9H15V11H14V15H12V11H11V9H12Z"/>"#,
};

pub static SAMPLER: Icon = Icon {
    name: "slktr-sampler",
    view: 16.0,
    body: r#"<path fill="currentColor" d="M1 1H15V4H1ZM1 6H5V10H1ZM6 6H10V10H6ZM11 6H15V10H11ZM1 11H5V15H1ZM6 11H10V15H6ZM11 11H15V15H11Z"/>"#,
};

pub static MIDI: Icon = Icon {
    name: "slktr-midi",
    view: 16.0,
    body: r#"<path fill="currentColor" fill-rule="evenodd" d="M0 1H16V15H0ZM3 2H6V9H5V14H4V9H3ZM10 2H13V9H12V14H11V9H10Z"/>"#,
};

pub static PRESET_MENU: Icon = Icon {
    name: "slktr-preset-menu",
    view: 16.0,
    body: r#"<path fill="currentColor" fill-rule="evenodd" d="M3 1H13V15L8 12L3 15ZM5 4H11V6H5ZM5 7H9V9H5Z"/>"#,
};

pub static PRESET: Icon = Icon {
    name: "slktr-preset",
    view: 16.0,
    body: r#"<path fill="currentColor" fill-rule="evenodd" d="M2 2H11L14 5V14H2ZM4 3V7H10V3ZM6 9V13H10V9Z"/>"#,
};

pub static RESET: Icon = Icon {
    name: "slktr-reset",
    view: 16.0,
    body: r#"<path fill="currentColor" d="M8 2A6 6 0 0 0 2 8H0L3 11L6 8H4A4 4 0 1 1 5.5 11.1L4.1 12.5A6 6 0 1 0 8 2Z"/>"#,
};

pub static HEADPHONES: Icon = Icon {
    name: "slktr-headphones",
    view: 16.0,
    body: r#"<path fill="currentColor" d="M8 1A7 7 0 0 0 1 8V13A2 2 0 0 0 3 15H5V9H3V8A5 5 0 0 1 13 8V9H11V15H13A2 2 0 0 0 15 13V8A7 7 0 0 0 8 1Z"/>"#,
};

pub static MIC: Icon = Icon {
    name: "slktr-mic",
    view: 16.0,
    body: r#"<path fill="currentColor" fill-rule="evenodd" d="M7.1 4.8A4 4 0 1 1 11.2 8.9ZM6.5 5.9L10.1 9.5L3.5 14.5L1.5 12.5Z"/>"#,
};

pub static FOLDER_PLUS: Icon = Icon {
    name: "slktr-folder-plus",
    view: 16.0,
    body: r#"<path fill="currentColor" fill-rule="evenodd" d="M0 3H6L8 5H16V14H0ZM7 6V8H5V10H7V12H9V10H11V8H9V6Z"/>"#,
};

pub static IMPORT: Icon = Icon {
    name: "slktr-import",
    view: 16.0,
    body: r#"<path fill="currentColor" d="M0 6H3V8H2V13H14V8H13V6H16V15H0ZM7 0H9V6H12L8 11L4 6H7Z"/>"#,
};

pub static ANALYZE: Icon = Icon {
    name: "slktr-analyze",
    view: 16.0,
    body: r#"<path fill="currentColor" d="M1 6H3V10H1ZM4 3H6V13H4ZM7 5H9V11H7ZM10 1H12V15H10ZM13 4H15V12H13Z"/>"#,
};

pub static QUEUE: Icon = Icon {
    name: "slktr-queue",
    view: 16.0,
    body: r#"<path fill="currentColor" d="M1 2H10V4H1ZM1 7H10V9H1ZM1 12H7V14H1ZM12 2H15V4H13V11A2 2 0 1 1 11 9H12Z"/>"#,
};

/// Rule-based Smart Crate: a slatted crate body with a crisp filter/sparkle star above.
pub static SMART_CRATE: Icon = Icon {
    name: "slktr-smart-crate",
    view: 16.0,
    body: r#"<path fill="currentColor" fill-rule="evenodd" d="M1 6H15V15H1ZM2 7V14H14V7ZM3 9H13V10H3ZM3 12H8V13H3Z"/><path fill="currentColor" d="M12 1L12.6 2.4L14 3L12.6 3.6L12 5L11.4 3.6L10 3L11.4 2.4Z"/>"#,
};

// ── Header letter keys and keyboard marks (OpenMono Kinky Bold, baked paths) ─

/// Framed K for the keyboard mapping mode.
pub static KEY_LEARN: Icon = Icon {
    name: "slktr-key-learn",
    view: 16.0,
    body: r#"<path fill="currentColor" fill-rule="evenodd" d="M1 1H15V15H1ZM3 3V13H13V3ZM5 4H7V7L10 4H12L8.5 8L12 12H9.5L7 9V12H5Z"/>"#,
};

/// Framed 10 px `K` for the Keybinds entry in the Settings sidebar.
pub static KEYBINDS_SIDEBAR: Icon = Icon {
    name: "slktr-keybinds-sidebar",
    view: 16.0,
    body: r#"<path fill="currentColor" fill-rule="evenodd" d="M1 1H15V15H1ZM2 2V14H14V2Z"/><path fill="currentColor" d="M4.877 13V3H6.587V7.101L9.181 3H11.123L7.848 8L11.123 13H9.181L6.587 8.899V13Z"/>"#,
};

/// `1`: the 1-deck layout key.
pub static DECK_ONE: Icon = Icon {
    name: "slktr-deck-one",
    view: 16.0,
    body: r#"<path fill="currentColor" d="M8.399 13.5V4.445L6.772 5.943L5.72 4.971L8.399 2.5H10.28V13.5Z"/>"#,
};

/// `2`: the 2-deck layout key.
pub static DECK_TWO: Icon = Icon {
    name: "slktr-deck-two",
    view: 16.0,
    body: r#"<path fill="currentColor" d="M4.557 13.5V11.89L8.367 7.841Q8.59 7.601 8.813 7.354Q9.036 7.107 9.212 6.828Q9.387 6.549 9.483 6.238Q9.578 5.928 9.578 5.593Q9.578 5.274 9.491 4.955Q9.403 4.636 9.18 4.405Q8.957 4.174 8.638 4.078Q8.319 3.983 8 3.983Q7.697 3.983 7.394 4.062Q7.091 4.142 6.868 4.349Q6.645 4.557 6.533 4.851Q6.422 5.146 6.422 5.449V5.513H4.525V5.386Q4.525 4.955 4.636 4.533Q4.748 4.11 4.987 3.743Q5.226 3.377 5.569 3.098Q5.912 2.819 6.31 2.659Q6.709 2.5 7.139 2.436Q7.57 2.372 8 2.372Q8.446 2.372 8.893 2.444Q9.339 2.516 9.754 2.691Q10.168 2.867 10.511 3.17Q10.854 3.472 11.077 3.863Q11.3 4.254 11.388 4.7Q11.475 5.146 11.475 5.593Q11.475 6.071 11.348 6.541Q11.22 7.012 10.973 7.426Q10.726 7.841 10.407 8.207Q10.088 8.574 9.754 8.925V8.941L6.964 11.89H11.412V13.5Z"/>"#,
};

/// `SL`: the Selector console key. Draw it at 26 pt so the letters stay 11 pt tall.
pub static MODE_SL: Icon = Icon {
    name: "slktr-mode-sl",
    view: 26.0,
    body: r#"<path fill="currentColor" d="M5.496 15.63V15.487H7.393V15.551Q7.393 15.87 7.521 16.164Q7.649 16.459 7.888 16.659Q8.127 16.858 8.438 16.938Q8.749 17.017 9.067 17.017Q9.37 17.017 9.673 16.954Q9.976 16.89 10.223 16.722Q10.47 16.555 10.614 16.276Q10.757 15.997 10.757 15.694Q10.757 15.296 10.534 14.945Q10.311 14.594 9.992 14.363Q9.673 14.132 9.299 13.98Q8.924 13.829 8.557 13.678Q8.191 13.526 7.84 13.351Q7.489 13.175 7.162 12.944Q6.836 12.713 6.557 12.426Q6.278 12.139 6.07 11.796Q5.863 11.454 5.759 11.071Q5.656 10.688 5.656 10.29Q5.656 9.859 5.775 9.445Q5.895 9.03 6.126 8.68Q6.357 8.329 6.7 8.066Q7.043 7.803 7.433 7.643Q7.824 7.484 8.246 7.428Q8.669 7.372 9.099 7.372Q9.53 7.372 9.96 7.436Q10.391 7.5 10.781 7.659Q11.172 7.819 11.514 8.098Q11.857 8.377 12.088 8.736Q12.32 9.094 12.431 9.517Q12.543 9.939 12.543 10.37V10.513H10.646V10.449Q10.646 10.146 10.542 9.851Q10.438 9.557 10.215 9.357Q9.992 9.158 9.697 9.07Q9.402 8.983 9.099 8.983Q8.812 8.983 8.525 9.046Q8.238 9.11 8.015 9.293Q7.792 9.477 7.664 9.748Q7.537 10.019 7.537 10.306Q7.537 10.704 7.752 11.055Q7.967 11.406 8.294 11.637Q8.621 11.868 8.988 12.02Q9.354 12.171 9.721 12.322Q10.088 12.474 10.446 12.649Q10.805 12.825 11.132 13.056Q11.459 13.287 11.738 13.574Q12.017 13.861 12.216 14.196Q12.415 14.53 12.527 14.921Q12.638 15.312 12.638 15.71Q12.638 16.141 12.511 16.563Q12.383 16.986 12.136 17.336Q11.889 17.687 11.53 17.95Q11.172 18.213 10.765 18.364Q10.359 18.516 9.928 18.572Q9.498 18.628 9.067 18.628Q8.637 18.628 8.199 18.572Q7.76 18.516 7.354 18.357Q6.947 18.197 6.588 17.926Q6.23 17.655 5.983 17.288Q5.736 16.922 5.616 16.499Q5.496 16.077 5.496 15.63ZM14.238 18.5V7.5H16.12V16.89H20.504V18.5Z"/>"#,
};

/// `DJ`: the DJ console key. Draw it at 26 pt so the letters stay 11 pt tall.
pub static MODE_DJ: Icon = Icon {
    name: "slktr-mode-dj",
    view: 26.0,
    body: r#"<path fill="currentColor" d="M9.554 18.5H5.361V7.5H9.554Q9.92 7.5 10.279 7.556Q10.638 7.612 10.972 7.771Q11.307 7.93 11.578 8.178Q11.849 8.425 12.025 8.751Q12.2 9.078 12.272 9.437Q12.343 9.796 12.343 10.162V15.838Q12.343 16.204 12.272 16.563Q12.2 16.922 12.025 17.249Q11.849 17.575 11.578 17.822Q11.307 18.07 10.972 18.229Q10.638 18.388 10.279 18.444Q9.92 18.5 9.554 18.5ZM7.258 16.89H9.554Q9.745 16.89 9.936 16.81Q10.128 16.73 10.247 16.579Q10.367 16.428 10.407 16.228Q10.446 16.029 10.446 15.838V10.162Q10.446 9.971 10.407 9.772Q10.367 9.572 10.247 9.421Q10.128 9.27 9.936 9.19Q9.745 9.11 9.554 9.11H7.258ZM17.291 18.628Q16.877 18.628 16.454 18.564Q16.032 18.5 15.641 18.333Q15.251 18.165 14.924 17.886Q14.597 17.607 14.374 17.249Q14.151 16.89 14.047 16.475Q13.943 16.061 13.943 15.63V15.487H15.825V15.551Q15.825 15.854 15.92 16.133Q16.016 16.412 16.223 16.627Q16.43 16.842 16.717 16.93Q17.004 17.017 17.291 17.017Q17.53 17.017 17.778 16.986Q18.025 16.954 18.24 16.842Q18.455 16.73 18.599 16.523Q18.742 16.316 18.742 16.077V7.5H20.639V16.077Q20.639 16.475 20.528 16.858Q20.416 17.241 20.169 17.551Q19.922 17.862 19.579 18.078Q19.236 18.293 18.862 18.412Q18.487 18.532 18.088 18.58Q17.69 18.628 17.291 18.628Z"/>"#,
};

// ── Custom domain marks ─────────────────────────────────────────────────────

// Cue uses the waveform's tick.
pub static CUE: Icon = Icon {
    name: "slktr-cue",
    view: 12.0,
    body: r#"<path fill="currentColor" d="M5 0h2v12H5z"/>"#,
};

/// Two offset records with a gap around the front disc.
pub static DOUBLE_DISCS: Icon = Icon {
    name: "slktr-double-discs",
    view: 20.0,
    body: r#"<path transform="translate(0 4)" fill="currentColor" fill-rule="evenodd" d="M9.5 2.25A5.5 5.5 0 1 0 9.5 9.75A6.5 6.5 0 0 1 9.5 2.25ZM14.5.5A5.5 5.5 0 1 0 14.5 11.5A5.5 5.5 0 1 0 14.5.5ZM14.5 4A2 2 0 1 0 14.5 8A2 2 0 1 0 14.5 4Z"/>"#,
};

pub static DECK_RECORD_MARK: Icon = Icon {
    name: "slktr-deck-record-mark",
    view: 16.0,
    body: r#"<circle cx="8" cy="8" r="6.7" fill="none" stroke="currentColor" stroke-opacity="0.28" stroke-width="0.45"/><circle cx="8" cy="8" r="1.4" fill="currentColor"/><path d="M10.5 5.5 13.2 2.8" fill="none" stroke="currentColor" stroke-width="2.1" stroke-linecap="round"/>"#,
};
