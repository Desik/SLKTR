//! Module orientation and slot grids shared by the app and the gallery.
//!
//! These helpers are pure presentation: no app state, no audio and no platform calls.
//! The 0.2.3 anchored-console layouts and the gallery's MORPH / GRID tab both build on
//! [`ModuleOrientation`] and [`SlotGrid`]. Unit-sized modules keep their slot width and
//! never stretch across a full row, except when only one column fits.

use rune::{El, col, row};

/// Width at which [`ModuleOrientation::Auto`] switches from a vertical unit card to a
/// horizontal rack strip.
pub const MORPH_WIDTH: f32 = 480.0;

/// Smallest and largest preferred unit columns a [`SlotGrid`] can ask for.
pub const SLOT_MIN_COLUMNS: usize = 2;
/// Largest preferred unit columns a [`SlotGrid`] can ask for.
pub const SLOT_MAX_COLUMNS: usize = 4;

/// How a module chooses its form: automatically by width, or forced one way.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ModuleOrientation {
    /// Horizontal at [`MORPH_WIDTH`] and above, vertical below it.
    #[default]
    Auto,
    /// A rack strip. Wraps onto more rows when the width cannot hold one strip.
    Horizontal,
    /// A unit card.
    Vertical,
}

impl ModuleOrientation {
    /// Human-readable mode name, matching the gallery controls.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Auto => "AUTO",
            Self::Horizontal => "HORIZONTAL",
            Self::Vertical => "VERTICAL",
        }
    }

    /// Resolves this choice at `width`. `Auto` is horizontal at [`MORPH_WIDTH`] (480)
    /// and above and vertical below it. A non-finite or non-positive width counts as narrow.
    pub fn resolved(self, width: f32) -> ResolvedOrientation {
        match self {
            Self::Horizontal => ResolvedOrientation::Horizontal,
            Self::Vertical => ResolvedOrientation::Vertical,
            Self::Auto => {
                if width.is_finite() && width >= MORPH_WIDTH {
                    ResolvedOrientation::Horizontal
                } else {
                    ResolvedOrientation::Vertical
                }
            }
        }
    }
}

/// The orientation a module actually draws in. There is no `Auto` here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ResolvedOrientation {
    Horizontal,
    Vertical,
}

impl ResolvedOrientation {
    pub const fn is_horizontal(self) -> bool {
        matches!(self, Self::Horizontal)
    }

    pub const fn is_vertical(self) -> bool {
        matches!(self, Self::Vertical)
    }

    /// Human-readable form name, matching the gallery readout.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Horizontal => "HORIZONTAL",
            Self::Vertical => "VERTICAL",
        }
    }
}

/// Which slot-size class a module occupies in the anchored console layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SlotClass {
    /// Unit-sized module (FX unit, mic): reorders within unit slots, never stretches.
    Unit,
    /// Full-width row module (FX rack, sampler, library): takes its own row.
    FullRow,
}

/// Geometry of a slot grid: preferred unit columns (clamped to 2..=4), gap between
/// slots and the minimum width a unit slot may shrink to before columns are dropped.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SlotGrid {
    /// Preferred unit columns. Clamped to [`SLOT_MIN_COLUMNS`]..=[`SLOT_MAX_COLUMNS`] by
    /// [`SlotGrid::new`] and again by [`SlotGrid::columns_for`].
    pub columns: usize,
    /// Gap between columns and between rows, in points.
    pub gap: f32,
    /// Smallest acceptable unit width before [`SlotGrid::columns_for`] drops a column.
    pub min_unit_width: f32,
}

impl SlotGrid {
    /// Builds a grid with clamped columns (2..=4) and non-negative finite gap and minimum
    /// unit width (invalid values fall back to zero).
    pub fn new(columns: usize, gap: f32, min_unit_width: f32) -> Self {
        Self {
            columns: columns.clamp(SLOT_MIN_COLUMNS, SLOT_MAX_COLUMNS),
            gap: safe_non_negative(gap),
            min_unit_width: safe_non_negative(min_unit_width),
        }
    }

    fn clamped_columns(&self) -> usize {
        self.columns.clamp(SLOT_MIN_COLUMNS, SLOT_MAX_COLUMNS)
    }

    fn safe_gap(&self) -> f32 {
        safe_non_negative(self.gap)
    }

    fn safe_min_unit_width(&self) -> f32 {
        safe_non_negative(self.min_unit_width)
    }

    /// Effective unit columns at `width`: starts from the clamped preferred columns and
    /// drops columns until every unit is at least `min_unit_width`, never below 1.
    /// A non-finite or non-positive width yields 1.
    pub fn columns_for(&self, width: f32) -> usize {
        if !width.is_finite() || width <= 0.0 {
            return 1;
        }
        let gap = self.safe_gap();
        let min_unit_width = self.safe_min_unit_width();
        let mut columns = self.clamped_columns();
        while columns > 1 {
            let unit = (width - gap * (columns - 1) as f32) / columns as f32;
            if unit >= min_unit_width {
                break;
            }
            columns -= 1;
        }
        columns
    }

    /// Width of one unit slot at `width` for the effective column count. Gaps are removed
    /// before the split. When only one column fits the unit fills the row; a non-finite or
    /// non-positive width yields 0.
    pub fn unit_width(&self, width: f32) -> f32 {
        if !width.is_finite() || width <= 0.0 {
            return 0.0;
        }
        let columns = self.columns_for(width);
        if columns <= 1 {
            return width;
        }
        let gap = self.safe_gap();
        ((width - gap * (columns - 1) as f32) / columns as f32).max(0.0)
    }
}

fn safe_non_negative(value: f32) -> f32 {
    if value.is_finite() {
        value.max(0.0)
    } else {
        0.0
    }
}

/// Groups slot classes into rows of slot indices. `Unit` slots fill a row up to
/// `columns` (clamped to at least 1); a `FullRow` slot closes the current row and takes a
/// row of its own. Empty input gives no rows.
pub fn slot_rows(classes: &[SlotClass], columns: usize) -> Vec<Vec<usize>> {
    let columns = columns.max(1);
    let mut rows = Vec::new();
    let mut current = Vec::new();
    for (index, class) in classes.iter().enumerate() {
        match class {
            SlotClass::Unit => {
                current.push(index);
                if current.len() == columns {
                    rows.push(std::mem::take(&mut current));
                }
            }
            SlotClass::FullRow => {
                if !current.is_empty() {
                    rows.push(std::mem::take(&mut current));
                }
                rows.push(vec![index]);
            }
        }
    }
    if !current.is_empty() {
        rows.push(current);
    }
    rows
}

/// Lays slots out as a grid of `width` points: every unit cell has the same effective
/// unit width, full-row slots span the whole row and cells in one row share the row's
/// height. A row that is not full keeps its empty space; a unit never stretches across a
/// full row unless only one column fits. Wrap the result in a keyed parent when two grids
/// can be siblings.
pub fn slot_grid<S: 'static>(
    grid: &SlotGrid,
    width: f32,
    slots: impl IntoIterator<Item = (SlotClass, El)>,
) -> El {
    let slots: Vec<(SlotClass, El)> = slots.into_iter().collect();
    let classes: Vec<SlotClass> = slots.iter().map(|(class, _)| *class).collect();
    let valid_width = width.is_finite() && width > 0.0;
    let width = if valid_width { width } else { 0.0 };
    let gap = grid.safe_gap();
    let columns = grid.columns_for(width);
    let unit_width = grid.unit_width(width);
    let rows = slot_rows(&classes, columns);
    let mut cells: Vec<Option<El>> = slots.into_iter().map(|(_, slot)| Some(slot)).collect();
    let mut row_els = Vec::with_capacity(rows.len());
    for (row_index, indices) in rows.iter().enumerate() {
        let mut row_el = row()
            .key(format!("slot-row-{row_index}"))
            .w_full()
            .items_stretch()
            .gap(gap);
        for &index in indices {
            let Some(slot) = cells.get_mut(index).and_then(Option::take) else {
                continue;
            };
            let full = classes[index] == SlotClass::FullRow || columns == 1;
            let cell = col()
                .key(format!("slot-cell-{index}"))
                .shrink_by(0.0)
                .items_stretch();
            let cell = if !valid_width {
                cell.w_full()
            } else if full {
                cell.w(width).min_w(width)
            } else {
                cell.w(unit_width).min_w(unit_width)
            };
            row_el = row_el.child(cell.child(slot.grow(1.0).min_h(0.0)));
        }
        row_els.push(row_el);
    }
    let root = if valid_width {
        col().w(width).items_start()
    } else {
        col().w_full().items_start()
    };
    root.gap(gap).children(row_els)
}

/// Builds a module body: a row for horizontal rack strips or a column for vertical unit
/// cards, from the resolved orientation.
pub fn module_body(orientation: ResolvedOrientation) -> El {
    match orientation {
        ResolvedOrientation::Horizontal => row(),
        ResolvedOrientation::Vertical => col(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orientation_resolves_and_treats_bad_widths_as_narrow() {
        {
            // Auto resolves at the morph threshold.
            assert_eq!(MORPH_WIDTH, 480.0);
            assert_eq!(
                ModuleOrientation::Auto.resolved(479.99),
                ResolvedOrientation::Vertical
            );
            assert_eq!(
                ModuleOrientation::Auto.resolved(480.0),
                ResolvedOrientation::Horizontal
            );
            assert_eq!(
                ModuleOrientation::Auto.resolved(1024.0),
                ResolvedOrientation::Horizontal
            );
            assert_eq!(
                ModuleOrientation::Horizontal.resolved(120.0),
                ResolvedOrientation::Horizontal
            );
            assert_eq!(
                ModuleOrientation::Vertical.resolved(2000.0),
                ResolvedOrientation::Vertical
            );
            assert!(ResolvedOrientation::Horizontal.is_horizontal());
            assert!(ResolvedOrientation::Vertical.is_vertical());
        }
        {
            // Non finite and zero widths count as narrow.
            for width in [
                0.0,
                -0.0,
                -1.0,
                -480.0,
                f32::NAN,
                f32::INFINITY,
                f32::NEG_INFINITY,
            ] {
                assert_eq!(
                    ModuleOrientation::Auto.resolved(width),
                    ResolvedOrientation::Vertical,
                    "width {width}"
                );
            }
        }
    }

    #[test]
    fn slot_grid_sanitises_geometry_and_drops_columns() {
        {
            // Slot grid clamps columns and sanitises geometry.
            assert_eq!(
                SlotGrid::new(0, -4.0, -1.0),
                SlotGrid {
                    columns: 2,
                    gap: 0.0,
                    min_unit_width: 0.0,
                }
            );
            assert_eq!(SlotGrid::new(1, 8.0, 240.0).columns, 2);
            assert_eq!(SlotGrid::new(4, 8.0, 240.0).columns, 4);
            assert_eq!(SlotGrid::new(9, 8.0, 240.0).columns, 4);
            assert_eq!(
                SlotGrid::new(3, f32::NAN, f32::NAN),
                SlotGrid {
                    columns: 3,
                    gap: 0.0,
                    min_unit_width: 0.0,
                }
            );
            assert_eq!(SlotGrid::new(3, f32::INFINITY, 240.0).gap, 0.0);
            assert_eq!(SlotGrid::new(3, 8.0, f32::NEG_INFINITY).min_unit_width, 0.0);

            // Fields are public: methods still clamp them.
            let high = SlotGrid {
                columns: 99,
                gap: -2.0,
                min_unit_width: 0.0,
            };
            assert_eq!(high.columns_for(1000.0), 4);
            let low = SlotGrid {
                columns: 1,
                gap: 8.0,
                min_unit_width: 0.0,
            };
            assert_eq!(low.columns_for(1000.0), 2);
        }
        {
            // Columns drop until every unit reaches min width.
            let grid = SlotGrid::new(4, 8.0, 240.0);
            // 4 columns need 4 * 240 + 3 * 8 = 984 points.
            assert_eq!(grid.columns_for(1024.0), 4);
            assert_eq!(grid.columns_for(984.0), 4);
            assert_eq!(grid.columns_for(983.9), 3);
            // 3 columns need 3 * 240 + 2 * 8 = 736 points.
            assert_eq!(grid.columns_for(736.0), 3);
            assert_eq!(grid.columns_for(735.9), 2);
            // 2 columns need 2 * 240 + 8 = 488 points.
            assert_eq!(grid.columns_for(488.0), 2);
            assert_eq!(grid.columns_for(487.9), 1);
            // Never below one column.
            assert_eq!(grid.columns_for(240.0), 1);
            assert_eq!(grid.columns_for(1.0), 1);
            assert_eq!(grid.columns_for(0.0), 1);
            assert_eq!(grid.columns_for(-50.0), 1);
            assert_eq!(grid.columns_for(f32::NAN), 1);
            assert_eq!(grid.columns_for(f32::INFINITY), 1);

            assert!((grid.unit_width(1024.0) - 250.0).abs() < 1.0e-4);
            assert!((grid.unit_width(736.0) - 240.0).abs() < 1.0e-4);
            assert!((grid.unit_width(540.0) - 266.0).abs() < 1.0e-4);
            // One column fills the whole row.
            assert_eq!(grid.unit_width(487.0), 487.0);
            assert_eq!(grid.unit_width(240.0), 240.0);
            assert_eq!(grid.unit_width(0.0), 0.0);
            assert_eq!(grid.unit_width(-20.0), 0.0);
            assert_eq!(grid.unit_width(f32::NAN), 0.0);
            assert_eq!(grid.unit_width(f32::INFINITY), 0.0);

            // A huge minimum width ultimately leaves one full-width column.
            let wide = SlotGrid::new(4, 8.0, 10_000.0);
            assert_eq!(wide.columns_for(800.0), 1);
            assert_eq!(wide.unit_width(800.0), 800.0);
        }
    }

    #[test]
    fn slot_rows_place_every_slot() {
        {
            // Full row slots close the current row and take their own.
            use SlotClass::{FullRow, Unit};
            assert_eq!(
                slot_rows(
                    &[
                        Unit, Unit, FullRow, Unit, Unit, Unit, FullRow, FullRow, Unit
                    ],
                    3
                ),
                vec![
                    vec![0, 1],
                    vec![2],
                    vec![3, 4, 5],
                    vec![6],
                    vec![7],
                    vec![8],
                ]
            );
            // A full row at the start and at the end.
            assert_eq!(
                slot_rows(&[FullRow, Unit, Unit, FullRow], 2),
                vec![vec![0], vec![1, 2], vec![3]]
            );
            // Exactly filled rows and a trailing partial row.
            assert_eq!(
                slot_rows(&[Unit, Unit, Unit, Unit, Unit], 2),
                vec![vec![0, 1], vec![2, 3], vec![4]]
            );
            // Full rows alone each take a row.
            assert_eq!(
                slot_rows(&[FullRow, FullRow, FullRow], 4),
                vec![vec![0], vec![1], vec![2]]
            );
        }
        {
            // Empty input and degenerate column counts.
            use SlotClass::{FullRow, Unit};
            assert_eq!(slot_rows(&[], 3), Vec::<Vec<usize>>::new());
            // Zero columns behave as one column so slots never vanish.
            assert_eq!(
                slot_rows(&[Unit, Unit, FullRow, Unit], 0),
                vec![vec![0], vec![1], vec![2], vec![3]]
            );
        }
    }
}
