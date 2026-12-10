//! Visual tokens for the SLKTR rack.

use rune::{Color, El, TextStyle, col, el, row, text};

pub(crate) const BG: Color = Color {
    r: 0.022,
    g: 0.026,
    b: 0.032,
    a: 1.0,
};
pub(crate) const PANEL: Color = Color {
    r: 0.045,
    g: 0.052,
    b: 0.062,
    a: 1.0,
};
pub(crate) const PANEL_HI: Color = Color {
    r: 0.065,
    g: 0.074,
    b: 0.086,
    a: 1.0,
};
pub(crate) const LINE: Color = Color {
    r: 0.13,
    g: 0.145,
    b: 0.165,
    a: 1.0,
};
pub(crate) const INK: Color = Color {
    r: 0.90,
    g: 0.92,
    b: 0.94,
    a: 1.0,
};
pub(crate) const MUTED: Color = Color {
    r: 0.48,
    g: 0.52,
    b: 0.57,
    a: 1.0,
};
pub(crate) const DIM: Color = Color {
    r: 0.28,
    g: 0.31,
    b: 0.35,
    a: 1.0,
};
pub(crate) const GREEN: Color = Color {
    r: 0.42,
    g: 0.92,
    b: 0.58,
    a: 1.0,
};
pub(crate) const RED: Color = Color {
    r: 0.96,
    g: 0.30,
    b: 0.25,
    a: 1.0,
};
pub(crate) const AMBER: Color = Color {
    r: 0.98,
    g: 0.78,
    b: 0.34,
    a: 1.0,
};
pub(crate) const VIOLET: Color = Color {
    r: 0.72,
    g: 0.52,
    b: 0.96,
    a: 1.0,
};
pub(crate) const BLUE: Color = Color {
    r: 0.45,
    g: 0.72,
    b: 0.98,
    a: 1.0,
};
pub(crate) const LEARN: Color = Color {
    r: 0.30,
    g: 0.92,
    b: 1.0,
    a: 1.0,
};

pub(crate) const BAND_COLORS: [Color; 4] = [
    Color {
        r: 0.98,
        g: 0.38,
        b: 0.30,
        a: 1.0,
    },
    Color {
        r: 0.98,
        g: 0.66,
        b: 0.26,
        a: 1.0,
    },
    Color {
        r: 0.46,
        g: 0.86,
        b: 0.46,
        a: 1.0,
    },
    Color {
        r: 0.34,
        g: 0.72,
        b: 0.98,
        a: 1.0,
    },
];

pub(crate) fn label(value: &str, size: f32, weight: f32, color: Color) -> El {
    text(value.to_owned())
        .font(TextStyle::new(size, weight))
        .color(color)
}

pub(crate) fn mono(value: String, size: f32, weight: f32, color: Color) -> El {
    text(value)
        .font(TextStyle::new(size, weight).mono().features("'tnum' 1"))
        .color(color)
}

pub(crate) fn panel_col() -> El {
    col()
        .fill(PANEL)
        .border(1.0, LINE)
        .radius(12.0)
        .padding(14.0)
}

pub(crate) fn section_title(title: &str, hint: &str) -> El {
    row()
        .w_full()
        .justify_between()
        .items_center()
        .child(label(title, 11.0, 750.0, INK))
        .child(label(hint, 9.0, 600.0, MUTED))
}

pub(crate) fn divider() -> El {
    el().h(1.0).w_full().fill(LINE)
}
