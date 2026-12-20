//! Control glyphs outlined from OpenMono Nerd 1.001 (Pictogrammers Material Design Icons),
//! normalized to a 12 pt square. See `assets/icons/OpenMono-Nerd-Icons-LICENSE.txt`.

use rune::Icon;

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
pub(super) static RESCAN: Icon = Icon {
    name: "slktr-rescan",
    view: 12.0,
    body: r#"<path fill="currentColor" d="M10.24 1.76Q9.4 0.96 8.32 0.48Q7.24 0 6 0Q4.4 0 3.02 0.81Q1.64 1.62 0.82 3Q0 4.38 0 6Q0 7.62 0.82 9Q1.64 10.38 3.02 11.19Q4.4 12 6 12Q8.08 12 9.68 10.74Q11.28 9.48 11.8 7.52H10.24Q9.76 8.82 8.6 9.66Q7.44 10.5 6 10.5Q4.8 10.5 3.76 9.9Q2.72 9.3 2.12 8.26Q1.52 7.22 1.52 6Q1.52 4.78 2.12 3.74Q2.72 2.7 3.76 2.11Q4.8 1.52 6 1.52Q6.92 1.52 7.72 1.87Q8.52 2.22 9.16 2.84L6.72 5.26H12V0Z"/>"#,
};

// Cue uses the waveform's tick; Set Cue adds a plus to the same stroke.
pub(super) static CUE: Icon = Icon {
    name: "slktr-cue",
    view: 12.0,
    body: r#"<path fill="currentColor" d="M5 0h2v12H5z"/>"#,
};

pub(super) static DECK_RECORD_MARK: Icon = Icon {
    name: "slktr-deck-record-mark",
    view: 16.0,
    body: r#"<circle cx="8" cy="8" r="6.6" fill="none" stroke="currentColor" stroke-opacity="0.2" stroke-width="0.35"/><circle cx="8" cy="8" r="0.8" fill="currentColor"/><path d="M11 5l1.8-1.8" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/>"#,
};

pub(super) static MENU: Icon = Icon {
    name: "slktr-menu",
    view: 12.0,
    body: r#"<path fill="currentColor" d="M1 2.25H11V3.65H1ZM1 5.3H11V6.7H1ZM1 8.35H11V9.75H1Z"/>"#,
};

pub(super) static LIBRARY: Icon = Icon {
    name: "slktr-library",
    view: 14.,
    body: r#"<path fill="none" stroke="currentColor" stroke-width="1.4" d="M2 2v10M5 2v10M8 3l4 9"/>"#,
};

pub(super) static CONSOLE: Icon = Icon {
    name: "slktr-console",
    view: 14.,
    body: r#"<path fill="none" stroke="currentColor" stroke-width="1.4" d="M1.5 1.5h11v11h-11zM4 3.5v7M7 3.5v7M10 3.5v7M2.8 8h2.4M5.8 5.5h2.4M8.8 9h2.4"/>"#,
};

pub(super) static SAMPLER: Icon = Icon {
    name: "slktr-sampler",
    view: 14.,
    body: r#"<path fill="none" stroke="currentColor" stroke-width="1.4" d="M2 2h4v4H2zM8 2h4v4H8zM2 8h4v4H2zM8 8h4v4H8z"/>"#,
};

pub(super) static MIDI: Icon = Icon {
    name: "slktr-midi",
    view: 14.,
    body: r#"<path fill="none" stroke="currentColor" stroke-width="1.4" d="M1 3h12v8H1zM4 3v5M7 3v5M10 3v5"/>"#,
};

pub(super) static RESET: Icon = Icon {
    name: "slktr-reset",
    view: 16.,
    body: r#"<path fill="none" stroke="currentColor" stroke-width="1.5" d="M2 8a6 6 0 1 1 1 4M2 3v5h5"/>"#,
};
pub(super) static PRESET: Icon = Icon {
    name: "slktr-preset",
    view: 14.,
    body: r#"<path fill="none" stroke="currentColor" stroke-width="1.4" d="M2 2h8l2 2v8H2zM5 2v4h4V2M5 12V9h4v3"/>"#,
};

pub(super) static FOLDER: Icon = Icon {
    name: "slktr-folder",
    view: 14.,
    body: r#"<path fill="none" stroke="currentColor" stroke-width="1.4" d="M1 11V3h4l2 2h6v6H1M7 6v4M5 8h4"/>"#,
};

pub(super) static IMPORT: Icon = Icon {
    name: "slktr-import",
    view: 14.,
    body: r#"<path fill="none" stroke="currentColor" stroke-width="1.4" d="M7 1v8M4 6l3 3 3-3M2 9v3h10V9"/>"#,
};

pub(super) static ANALYZE: Icon = Icon {
    name: "slktr-analyze",
    view: 14.,
    body: r#"<path fill="none" stroke="currentColor" stroke-width="1.4" d="M1 7h2l2-5 3 10 2-5h3"/>"#,
};

pub(super) static QUEUE: Icon = Icon {
    name: "slktr-queue",
    view: 14.,
    body: r#"<path fill="none" stroke="currentColor" stroke-width="1.4" d="M1 3h12M1 7h12M1 11h7"/>"#,
};
