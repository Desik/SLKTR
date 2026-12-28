//! MORPH / GRID tab: responsive module stage, orientation control and slot-grid preview.
//!
//! The stage width presets mirror the app's real unit slots:
//!
//! In `slktr-app`, `effects_rack_horizontal` sits inside the 10 pt content margins (`px(10)`),
//! the rack panel adds 6 pt side padding, and five equal columns are split by four 1 px rules
//! and eight 4 pt row gaps:
//!
//!   column = (window - 20 - 12 - 4 * 1 - 8 * 4) / 5 = (window - 68) / 5
//!
//! At 1360x720:  (1360 - 68) / 5 = 258.4  -> 258 px  (720p SLOT)
//! At 1920x1080: (1920 - 68) / 5 = 370.4  -> 370 px  (1080p SLOT)
//!
//! (`single_master_width` in `ui/mod.rs` computes `round(column + 11).max(272)` for the
//! single-deck master panel matched to that same FX column: 272 px at 1360 and 381 px at 1920.)
//!
//! FULL is the whole stage width: 1360 - 32 root padding - 268 controls - 12 gap - 24 stage
//! panel padding - 10 scrollbar gutter = 1014 px.

use super::mock::ModuleId;
use super::{BODY_H, Gallery};
use rune::{Color, El, ScrollSpec, Tx, col, el, row, spacer};
use slktr_ui::badge::{Badge, badge};
use slktr_ui::layout::{ModuleOrientation, ResolvedOrientation, SlotClass, SlotGrid, slot_grid};
use slktr_ui::popover::popover_segmented_button;
use slktr_ui::scrollbar::with_scroll_bar;
use slktr_ui::theme::{self, HARDWARE_RADIUS, Palette, TYPE_SECTION_TITLE};

pub(crate) const MORPH_CONTROL_W: f32 = 268.0;
pub(crate) const MORPH_GAP: f32 = 12.0;
pub(crate) const MORPH_STAGE_FULL_W: f32 = 1014.0;
pub(crate) const GRID_GAP: f32 = 8.0;
pub(crate) const GRID_MIN_UNIT_W: f32 = 240.0;

/// Stage width choices for the single-module and grid stages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StagePreset {
    W240,
    W360,
    W540,
    Slot720,
    Slot1080,
    Full,
}

impl StagePreset {
    pub(crate) const ALL: [StagePreset; 6] = [
        Self::W240,
        Self::W360,
        Self::W540,
        Self::Slot720,
        Self::Slot1080,
        Self::Full,
    ];

    pub(crate) const fn slug(self) -> &'static str {
        match self {
            Self::W240 => "240",
            Self::W360 => "360",
            Self::W540 => "540",
            Self::Slot720 => "720p",
            Self::Slot1080 => "1080p",
            Self::Full => "full",
        }
    }

    pub(crate) const fn button_label(self) -> &'static str {
        match self {
            Self::W240 => "240",
            Self::W360 => "360",
            Self::W540 => "540",
            Self::Slot720 => "720P SLOT",
            Self::Slot1080 => "1080P SLOT",
            Self::Full => "FULL",
        }
    }

    pub(crate) const fn width(self) -> f32 {
        match self {
            Self::W240 => 240.0,
            Self::W360 => 360.0,
            Self::W540 => 540.0,
            // 1360x720 FX unit slot: (1360 - 68) / 5 = 258.4 -> 258 px.
            Self::Slot720 => 258.0,
            // 1920x1080 FX unit slot: (1920 - 68) / 5 = 370.4 -> 370 px.
            Self::Slot1080 => 370.0,
            Self::Full => MORPH_STAGE_FULL_W,
        }
    }

    pub(crate) const fn is_full(self) -> bool {
        matches!(self, Self::Full)
    }

    pub(crate) fn from_slug(value: &str) -> Option<Self> {
        match value {
            "240" | "240px" => Some(Self::W240),
            "360" | "360px" => Some(Self::W360),
            "540" | "540px" => Some(Self::W540),
            "720p" | "720" | "720p-slot" | "720pslot" | "720p_slot" => Some(Self::Slot720),
            "1080p" | "1080" | "1080p-slot" | "1080pslot" | "1080p_slot" => Some(Self::Slot1080),
            "full" | "max" => Some(Self::Full),
            _ => None,
        }
    }
}

/// Grid preview column choices.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GridPreset {
    Off,
    Two,
    Three,
    Four,
}

impl GridPreset {
    pub(crate) const ALL: [GridPreset; 4] = [Self::Off, Self::Two, Self::Three, Self::Four];

    pub(crate) const fn slug(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Two => "2",
            Self::Three => "3",
            Self::Four => "4",
        }
    }

    pub(crate) const fn button_label(self) -> &'static str {
        match self {
            Self::Off => "OFF",
            Self::Two => "2-COL",
            Self::Three => "3-COL",
            Self::Four => "4-COL",
        }
    }

    pub(crate) const fn columns(self) -> usize {
        match self {
            Self::Off => 0,
            Self::Two => 2,
            Self::Three => 3,
            Self::Four => 4,
        }
    }

    pub(crate) fn slot_grid(self) -> Option<SlotGrid> {
        match self {
            Self::Off => None,
            _ => Some(SlotGrid::new(self.columns(), GRID_GAP, GRID_MIN_UNIT_W)),
        }
    }

    pub(crate) fn from_slug(value: &str) -> Option<Self> {
        match value {
            "off" | "none" | "0" => Some(Self::Off),
            "2" | "2-col" | "2col" | "2_col" => Some(Self::Two),
            "3" | "3-col" | "3col" | "3_col" => Some(Self::Three),
            "4" | "4-col" | "4col" | "4_col" => Some(Self::Four),
            _ => None,
        }
    }
}

/// State of the MORPH / GRID tab.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct MorphState {
    pub stage: StagePreset,
    pub orientation: ModuleOrientation,
    pub module: ModuleId,
    pub grid: GridPreset,
}

impl Default for MorphState {
    fn default() -> Self {
        Self::from_env()
    }
}

impl MorphState {
    pub(crate) fn from_env() -> Self {
        Self {
            stage: env_value("SLKTR_GALLERY_STAGE")
                .and_then(|value| StagePreset::from_slug(&value))
                .unwrap_or(StagePreset::W540),
            orientation: env_value("SLKTR_GALLERY_ORIENTATION")
                .map(|value| parse_orientation(&value))
                .unwrap_or(ModuleOrientation::Auto),
            module: env_value("SLKTR_GALLERY_MODULE")
                .and_then(|value| ModuleId::from_slug(&value))
                .unwrap_or(ModuleId::Echo),
            grid: env_value("SLKTR_GALLERY_GRID")
                .map(|value| GridPreset::from_slug(&value).unwrap_or(GridPreset::Off))
                .unwrap_or(GridPreset::Off),
        }
    }
}

fn env_value(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|value| value.trim().to_ascii_lowercase())
        .filter(|value| !value.is_empty())
}

fn parse_orientation(value: &str) -> ModuleOrientation {
    match value {
        "horizontal" | "horiz" | "h" | "rack" | "strip" => ModuleOrientation::Horizontal,
        "vertical" | "vert" | "v" | "card" | "unit" => ModuleOrientation::Vertical,
        _ => ModuleOrientation::Auto,
    }
}

fn mock_data_badge(p: &Palette) -> El {
    badge(p, Badge::solid("MOCK DATA", p.amber))
}

fn section_label(p: &Palette, caption: &'static str) -> El {
    theme::label(caption, 9.0, 800.0, p.dim)
        .nowrap()
        .shrink_by(0.0)
}

/// Equal-width cells wrapped into rows; a partial last row keeps empty placeholders so
/// its cells stay the same width as every other row.
fn equal_cells(cells: Vec<El>, cols: usize, gap: f32) -> El {
    let cols = cols.max(1);
    let mut grid = col().w_full().min_w(0.0).gap(4.0);
    let mut iter = cells.into_iter();
    loop {
        let mut first = true;
        let mut row_el = row().w_full().min_w(0.0).items_center().gap(gap);
        let mut any = false;
        for _ in 0..cols {
            match iter.next() {
                Some(cell) => {
                    any = true;
                    first = false;
                    row_el = row_el.child(cell);
                }
                None => {
                    if !first {
                        row_el = row_el.child(el().grow(1.0).min_w(0.0));
                    }
                }
            }
        }
        if !any {
            break;
        }
        grid = grid.child(row_el);
    }
    grid
}

fn segment_button(
    p: &Palette,
    key: String,
    caption: &'static str,
    active: bool,
    accent: Color,
    on_press: impl Fn(&mut Gallery) + 'static,
) -> El {
    popover_segmented_button::<Gallery, _>(p, key, caption, active, accent, on_press)
        .grow(1.0)
        .min_w(0.0)
        .px(4.0)
}

fn render_module(
    state: &Gallery,
    id: ModuleId,
    orientation: ResolvedOrientation,
    width: f32,
) -> El {
    let mock = &state.mock;
    match id {
        ModuleId::Echo => state.module_tape_echo(&mock.echo, orientation, width),
        ModuleId::Filter => state.module_dub_filter(&mock.filter, orientation, width),
        ModuleId::Siren => state.module_dub_siren(&mock.siren, orientation, width),
        ModuleId::Isolator => state.module_isolator(&mock.isolator4, orientation, width),
        ModuleId::Isolator3 => state.module_isolator(&mock.isolator3, orientation, width),
        ModuleId::Mixer => state.module_mixer(&mock.mixer, orientation, width),
        ModuleId::Deck => state.module_deck(&mock.deck, orientation, width),
    }
}

fn stage_summary(
    morph: StageView,
    stage_w: f32,
) -> (ResolvedOrientation, usize, f32, ResolvedOrientation) {
    let resolved_row = morph.orientation.resolved(stage_w);
    match morph.grid.slot_grid() {
        Some(grid) => {
            let columns = grid.columns_for(stage_w);
            let unit_w = grid.unit_width(stage_w);
            let resolved = morph.orientation.resolved(unit_w);
            (resolved, columns, unit_w, resolved_row)
        }
        None => (resolved_row, 1, stage_w, resolved_row),
    }
}

/// Shows the resolved orientation, with the choice in brackets only when the picker is AUTO.
fn orientation_readout(resolved: ResolvedOrientation, choice: ModuleOrientation) -> String {
    if choice == ModuleOrientation::Auto {
        format!("{} (AUTO)", resolved.name())
    } else {
        resolved.name().to_owned()
    }
}

/// The slice of [`MorphState`] the summary needs, kept tiny for readability.
#[derive(Clone, Copy)]
struct StageView {
    orientation: ModuleOrientation,
    grid: GridPreset,
}

fn morph_controls(state: &Gallery, p: &Palette, stage_w: f32) -> El {
    let morph = state.morph;
    let view = StageView {
        orientation: morph.orientation,
        grid: morph.grid,
    };
    let (resolved, columns, unit_w, resolved_row) = stage_summary(view, stage_w);

    // Stage width: two equal columns, three rows.
    let stage_cells = StagePreset::ALL.into_iter().map(|preset| {
        segment_button(
            p,
            format!("gallery-morph-stage-{}", preset.slug()),
            preset.button_label(),
            morph.stage == preset,
            p.green,
            move |s: &mut Gallery| s.morph.stage = preset,
        )
    });
    let stage_grid = equal_cells(stage_cells.collect(), 2, 4.0);

    // Orientation: three equal columns.
    let orientation_cells = [
        ModuleOrientation::Auto,
        ModuleOrientation::Horizontal,
        ModuleOrientation::Vertical,
    ]
    .into_iter()
    .map(|orientation| {
        segment_button(
            p,
            format!("gallery-morph-orient-{}", orientation.name()),
            orientation.name(),
            morph.orientation == orientation,
            p.blue,
            move |s: &mut Gallery| s.morph.orientation = orientation,
        )
    });
    let orientation_grid = equal_cells(orientation_cells.collect(), 3, 4.0);

    // Module picker: three equal columns.
    let module_cells = ModuleId::ALL.into_iter().map(|module| {
        segment_button(
            p,
            format!("gallery-morph-module-{}", module.slug()),
            module.button_label(),
            morph.module == module,
            p.amber,
            move |s: &mut Gallery| s.morph.module = module,
        )
    });
    let module_grid = equal_cells(module_cells.collect(), 3, 4.0);

    // Grid preview: four equal columns.
    let grid_cells = GridPreset::ALL.into_iter().map(|preset| {
        segment_button(
            p,
            format!("gallery-morph-grid-{}", preset.slug()),
            preset.button_label(),
            morph.grid == preset,
            p.violet,
            move |s: &mut Gallery| s.morph.grid = preset,
        )
    });
    let grid_choices = equal_cells(grid_cells.collect(), 4, 4.0);

    let readout_row = |caption: &'static str, value: String, accent: Color| {
        row()
            .w_full()
            .min_w(0.0)
            .items_center()
            .gap(6.0)
            .child(
                theme::label(caption, 8.5, 800.0, p.dim)
                    .nowrap()
                    .shrink_by(0.0),
            )
            .child(spacer())
            .child(
                theme::mono(value, 9.0, 600.0, accent)
                    .nowrap()
                    .shrink_by(0.0),
            )
    };

    let stage_value = if morph.stage.is_full() {
        format!("{stage_w:.0} px · FULL")
    } else {
        format!("{stage_w:.0} px")
    };
    let orientation_value = orientation_readout(resolved, morph.orientation);
    let columns_value = match morph.grid.columns() {
        0 => format!("{columns} · single module"),
        requested if requested != columns => format!("{columns} of {requested} requested"),
        _ => format!("{columns}"),
    };
    let mut readout = col()
        .key("gallery-morph-readout")
        .w_full()
        .min_w(0.0)
        .gap(4.0)
        .radius(HARDWARE_RADIUS)
        .fill(p.well)
        .border(1.0, p.line)
        .padding(8.0)
        .child(readout_row("STAGE", stage_value, p.ink))
        .child(readout_row("ORIENTATION", orientation_value, p.blue))
        .child(readout_row("COLUMNS", columns_value, p.green));
    if morph.grid != GridPreset::Off {
        readout = readout
            .child(readout_row(
                "UNIT",
                format!("{unit_w:.0} px · gap {GRID_GAP:.0} px"),
                p.muted,
            ))
            .child(readout_row(
                "FULL ROWS",
                orientation_readout(resolved_row, morph.orientation),
                p.violet,
            ));
    }

    theme::panel_col(p)
        .key("gallery-morph-controls")
        .w(MORPH_CONTROL_W)
        .min_w(MORPH_CONTROL_W)
        .h_full()
        .shrink_by(0.0)
        .padding(12.0)
        .gap(8.0)
        .child(
            row()
                .w_full()
                .items_center()
                .gap(6.0)
                .child(section_label(p, "MORPH / GRID"))
                .child(spacer())
                .child(mock_data_badge(p)),
        )
        .child(theme::divider(p))
        .child(section_label(p, "STAGE WIDTH"))
        .child(stage_grid)
        .child(section_label(p, "ORIENTATION"))
        .child(orientation_grid)
        .child(section_label(p, "MODULE"))
        .child(module_grid)
        .child(section_label(p, "GRID PREVIEW"))
        .child(grid_choices)
        .child(theme::divider(p))
        .child(readout)
        .child(spacer())
        .child(
            theme::label(
                "Drag, wheel or click the mock modules. Tall stages scroll inside the frame.",
                8.5,
                600.0,
                p.dim,
            )
            .wrap()
            .w_full()
            .min_w(0.0),
        )
}

fn grid_slots(
    state: &Gallery,
    stage_w: f32,
    unit_w: f32,
    resolved_unit: ResolvedOrientation,
    resolved_row: ResolvedOrientation,
) -> Vec<(SlotClass, El)> {
    use ModuleId::{Deck, Echo, Filter, Isolator, Isolator3, Mixer, Siren};
    use SlotClass::{FullRow, Unit};
    let slots: [(SlotClass, ModuleId); 7] = [
        (Unit, Echo),
        (Unit, Filter),
        (Unit, Siren),
        (FullRow, Isolator),
        (Unit, Mixer),
        (Unit, Deck),
        (FullRow, Isolator3),
    ];
    slots
        .into_iter()
        .map(|(class, id)| {
            let (orientation, width) = match class {
                Unit => (resolved_unit, unit_w),
                FullRow => (resolved_row, stage_w),
            };
            (class, render_module(state, id, orientation, width))
        })
        .collect()
}

fn morph_stage_panel(state: &Gallery, p: &Palette, stage_w: f32) -> El {
    let morph = state.morph;
    let view = StageView {
        orientation: morph.orientation,
        grid: morph.grid,
    };
    let (resolved, columns, unit_w, resolved_row) = stage_summary(view, stage_w);

    let title = match morph.grid {
        GridPreset::Off => format!("SINGLE MODULE · {}", morph.module.title()),
        preset => format!("SLOT GRID · {}", preset.button_label()),
    };
    let summary = if morph.grid == GridPreset::Off {
        format!(
            "STAGE {stage_w:.0} px · {} · {columns} COL",
            resolved.name()
        )
    } else {
        format!(
            "STAGE {stage_w:.0} px · {} · {columns} COL · ROWS {}",
            resolved.name(),
            resolved_row.name()
        )
    };
    let header = row()
        .w_full()
        .min_w(0.0)
        .items_center()
        .gap(8.0)
        .child(
            theme::label(&title, TYPE_SECTION_TITLE, 800.0, p.ink)
                .nowrap()
                .truncate()
                .min_w(0.0),
        )
        .child(mock_data_badge(p))
        .child(spacer())
        .child(
            theme::mono(summary, 9.5, 600.0, p.muted)
                .nowrap()
                .shrink_by(0.0),
        );

    let stage_content = match morph.grid.slot_grid() {
        Some(grid) => {
            let slots = grid_slots(state, stage_w, unit_w, resolved, resolved_row);
            slot_grid::<Gallery>(&grid, stage_w, slots)
        }
        None => render_module(state, morph.module, resolved, stage_w),
    };

    let content = col()
        .w_full()
        .min_w(0.0)
        .pr(10.0)
        .items_start()
        .child(stage_content);
    let viewport = col()
        .key("gallery-morph-viewport")
        .w_full()
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .items_start()
        .scroll(ScrollSpec::default())
        .on_layout_tx(|state: &mut Gallery, _rect: [f32; 4], tx: &mut Tx| {
            super::modules::apply_initial_scroll(state, tx, "gallery-morph-viewport");
        })
        .child(content);
    let scroller = with_scroll_bar::<Gallery>(
        p,
        &state.morph_scroll,
        "gallery-morph-viewport",
        "Scroll layout stage",
        viewport,
    );

    theme::panel_col(p)
        .key("gallery-morph-stage")
        .padding(12.0)
        .grow(1.0)
        .h_full()
        .min_w(0.0)
        .min_h(0.0)
        .gap(8.0)
        .child(header)
        .child(theme::divider(p))
        .child(scroller)
}

/// Complete MORPH / GRID tab body: controls on the left, scrolling stage on the right.
pub(crate) fn morph_body(state: &Gallery, p: &Palette) -> El {
    let stage_w = state.morph.stage.width();
    row()
        .key("gallery-morph")
        .w_full()
        .h(BODY_H)
        .shrink_by(0.0)
        .gap(MORPH_GAP)
        .child(morph_controls(state, p, stage_w))
        .child(morph_stage_panel(state, p, stage_w))
}
