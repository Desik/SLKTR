//! Smart Crate Rule Builder and minimal Track Tag Editor modals.

use super::icons::{CHEVRON_DOWN, SMART_CRATE};
use super::theme::{
    HARDWARE_RADIUS, ICON_MD, ICON_SM, Palette, TYPE_BUTTON, TYPE_BUTTON_SMALL, TYPE_META,
    TYPE_PANEL_TITLE, label, mono, palette,
};
use super::tooltip::TooltipExt;
use crate::smart_crate::{MatchMode, TextMatchOp, evaluate_smart_crate};
use crate::{SmartCrateRuleDraft, SmartCrateRuleField, State};
use rune::{Color, Cursor, El, ScrollSpec, TextEdit, TextStyle, col, el, icon, row, text_input};
use slktr_core::tooltips::TooltipId;

pub(crate) const SMART_CRATE_NAME_KEY: &str = "smart-crate-name-input";
pub(crate) const TRACK_TAG_GENRE_KEY: &str = "track-tag-genre-input";

const SMART_CRATE_MODAL_WIDTH: f32 = 560.0;
const TRACK_TAG_MODAL_WIDTH: f32 = 420.0;
const MODAL_BUTTON_H: f32 = 30.0;
const FIELD_H: f32 = 24.0;
const RULE_ROW_H: f32 = 38.0;
const RULE_GAP: f32 = 4.0;
const VISIBLE_RULES: usize = 4;

#[derive(Clone, Copy)]
enum ModalButtonKind {
    Neutral,
    Primary,
    Danger,
}

fn modal_button(
    p: &Palette,
    key: &'static str,
    caption: &'static str,
    kind: ModalButtonKind,
    on_press: impl Fn(&mut State) + 'static,
) -> El {
    let (fill, border, hover_fill, hover_border, press_fill, ink) = match kind {
        ModalButtonKind::Neutral => (p.panel_hi, p.line, p.control_hover, p.muted, p.well, p.ink),
        ModalButtonKind::Primary => (
            p.deck_a,
            p.deck_a,
            p.deck_a.alpha(0.86),
            p.deck_a,
            p.deck_a.alpha(0.82),
            p.bg,
        ),
        ModalButtonKind::Danger => (
            p.red,
            p.red,
            p.red.alpha(0.86),
            p.red,
            p.red.alpha(0.82),
            p.bg,
        ),
    };
    el().key(key)
        .role("button")
        .label(caption)
        .focusable(true)
        .press_on_return()
        .h(MODAL_BUTTON_H)
        .min_h(MODAL_BUTTON_H)
        .px(14.0)
        .shrink_by(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(fill)
        .border(1.0, border)
        .hover_fill(hover_fill)
        .hover_border(hover_border)
        .press_fill(press_fill)
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| on_press(state))
        .child(label(caption, TYPE_BUTTON, 800.0, ink))
}

fn toggle_chip(
    p: &Palette,
    key: String,
    caption: &'static str,
    accessible: String,
    active: bool,
    accent: Color,
    on_press: impl Fn(&mut State) + 'static,
) -> El {
    el().key(key)
        .role("button")
        .label(accessible)
        .checked(active)
        .focusable(true)
        .press_on_return()
        .h(FIELD_H)
        .min_h(FIELD_H)
        .px(8.0)
        .shrink_by(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(if active { accent } else { p.panel_hi })
        .border(1.0, if active { accent } else { p.line })
        .hover_fill(if active { accent } else { p.control_hover })
        .hover_border(if active { accent } else { p.control_hover_line })
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| on_press(state))
        .child(label(
            caption,
            TYPE_META,
            750.0,
            if active { p.bg } else { p.muted },
        ))
}

fn cycle_button(
    p: &Palette,
    key: String,
    caption: &str,
    accessible: String,
    width: f32,
    accent: Color,
    on_press: impl Fn(&mut State) + 'static,
) -> El {
    row()
        .key(key)
        .role("button")
        .label(accessible)
        .focusable(true)
        .press_on_return()
        .h(26.0)
        .min_h(26.0)
        .w(width)
        .min_w(width)
        .shrink_by(0.0)
        .items_center()
        .justify_center()
        .gap(3.0)
        .px(6.0)
        .radius(HARDWARE_RADIUS)
        .fill(p.panel_hi)
        .border(1.0, p.line)
        .hover_fill(p.control_hover)
        .hover_border(p.control_hover_line)
        .press_fill(p.well)
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| on_press(state))
        .child(
            label(caption, TYPE_META, 750.0, accent)
                .truncate()
                .min_w(0.0),
        )
        .child(icon(&CHEVRON_DOWN, ICON_SM).color(p.dim).shrink_by(0.0))
}

fn text_field(
    p: &Palette,
    edit: &TextEdit,
    key: impl Into<String>,
    label_text: impl Into<String>,
    placeholder: impl Into<String>,
) -> El {
    text_input(edit, TextStyle::new(TYPE_BUTTON_SMALL, 600.0).mono())
        .key(key)
        .label(label_text)
        .single_line()
        .select_all_on_focus(true)
        .placeholder(placeholder, p.dim)
        .color(p.ink)
        .caret_color(p.deck_a)
        .selection_color(p.deck_a.alpha(0.30))
        .h(FIELD_H)
        .min_h(FIELD_H)
        .px(6.0)
        .py(4.0)
        .fill(p.well)
        .border(1.0, p.line)
        .radius(HARDWARE_RADIUS)
}

fn text_match_op_label(op: TextMatchOp) -> &'static str {
    match op {
        TextMatchOp::Contains => "Contains",
        TextMatchOp::Equals => "Equals",
        TextMatchOp::NotContains => "Not Contains",
        TextMatchOp::NotEquals => "Not Equals",
    }
}

fn next_text_match_op(op: TextMatchOp) -> TextMatchOp {
    match op {
        TextMatchOp::Contains => TextMatchOp::Equals,
        TextMatchOp::Equals => TextMatchOp::NotContains,
        TextMatchOp::NotContains => TextMatchOp::NotEquals,
        TextMatchOp::NotEquals => TextMatchOp::Contains,
    }
}

fn rule_controls(p: &Palette, index: usize, rule: &SmartCrateRuleDraft) -> El {
    match rule.field {
        SmartCrateRuleField::Bpm => {
            let min = text_field(
                p,
                &rule.bpm_min,
                format!("smart-crate-rule-{index}-bpm-min"),
                format!("Rule {} minimum BPM", index + 1),
                "Min",
            )
            .w(64.0)
            .min_w(64.0)
            .on_edit(move |state: &mut State| -> &mut TextEdit {
                &mut state
                    .smart_crate_editor_mut()
                    .expect("smart crate modal open")
                    .rules[index]
                    .bpm_min
            });
            let max = text_field(
                p,
                &rule.bpm_max,
                format!("smart-crate-rule-{index}-bpm-max"),
                format!("Rule {} maximum BPM", index + 1),
                "Max",
            )
            .w(64.0)
            .min_w(64.0)
            .on_edit(move |state: &mut State| -> &mut TextEdit {
                &mut state
                    .smart_crate_editor_mut()
                    .expect("smart crate modal open")
                    .rules[index]
                    .bpm_max
            });
            let half_double = toggle_chip(
                p,
                format!("smart-crate-rule-{index}-half-double"),
                "½×/2×",
                "Toggle half and double time BPM matching".to_owned(),
                rule.half_double,
                p.amber,
                move |state: &mut State| {
                    if let Some(modal) = state.smart_crate_editor_mut()
                        && let Some(draft) = modal.rules.get_mut(index)
                    {
                        draft.half_double = !draft.half_double;
                        modal.error = None;
                    }
                },
            );
            row()
                .items_center()
                .gap(4.0)
                .grow(1.0)
                .min_w(0.0)
                .child(min)
                .child(label("to", TYPE_META, 600.0, p.dim))
                .child(max)
                .child(half_double)
        }
        SmartCrateRuleField::Key => {
            let key = text_field(
                p,
                &rule.key,
                format!("smart-crate-rule-{index}-key"),
                format!("Rule {} key (for example 8A or Am)", index + 1),
                "8A or Am",
            )
            .w(74.0)
            .min_w(74.0)
            .on_edit(move |state: &mut State| -> &mut TextEdit {
                &mut state
                    .smart_crate_editor_mut()
                    .expect("smart crate modal open")
                    .rules[index]
                    .key
            });
            let harmonic = toggle_chip(
                p,
                format!("smart-crate-rule-{index}-harmonic"),
                "HARMONIC",
                "Toggle harmonic key matching".to_owned(),
                rule.harmonic,
                p.green,
                move |state: &mut State| {
                    if let Some(modal) = state.smart_crate_editor_mut()
                        && let Some(draft) = modal.rules.get_mut(index)
                    {
                        draft.harmonic = !draft.harmonic;
                        modal.error = None;
                    }
                },
            );
            row()
                .items_center()
                .gap(5.0)
                .grow(1.0)
                .min_w(0.0)
                .child(key)
                .child(harmonic)
        }
        SmartCrateRuleField::Genre | SmartCrateRuleField::RiddimTag => {
            let operator_label = text_match_op_label(rule.op);
            let op_button = cycle_button(
                p,
                format!("smart-crate-rule-{index}-operator"),
                operator_label,
                format!(
                    "Rule {} text operator: {operator_label}, click to cycle",
                    index + 1
                ),
                116.0,
                p.amber,
                move |state: &mut State| {
                    if let Some(modal) = state.smart_crate_editor_mut()
                        && let Some(draft) = modal.rules.get_mut(index)
                    {
                        draft.op = next_text_match_op(draft.op);
                        modal.error = None;
                    }
                },
            );
            let placeholder = if rule.field == SmartCrateRuleField::Genre {
                "Genre value (e.g. dub)"
            } else {
                "Riddim or tag value (e.g. steppers)"
            };
            let value = text_field(
                p,
                &rule.value,
                format!("smart-crate-rule-{index}-value"),
                format!("Rule {} text value", index + 1),
                placeholder,
            )
            .grow(1.0)
            .min_w(0.0)
            .on_edit(move |state: &mut State| -> &mut TextEdit {
                &mut state
                    .smart_crate_editor_mut()
                    .expect("smart crate modal open")
                    .rules[index]
                    .value
            });
            row()
                .items_center()
                .gap(5.0)
                .grow(1.0)
                .min_w(0.0)
                .child(op_button)
                .child(value)
        }
    }
}

fn rule_row(p: &Palette, index: usize, rule: &SmartCrateRuleDraft) -> El {
    let field = rule.field;
    let field_button = cycle_button(
        p,
        format!("smart-crate-rule-{index}-field"),
        field.label(),
        format!(
            "Rule {} field: {}, click to cycle",
            index + 1,
            field.label()
        ),
        132.0,
        p.ink,
        move |state: &mut State| {
            if let Some(modal) = state.smart_crate_editor_mut()
                && let Some(draft) = modal.rules.get_mut(index)
            {
                draft.field = draft.field.next();
                modal.error = None;
            }
        },
    );
    let remove = el()
        .key(format!("smart-crate-rule-{index}-remove"))
        .role("button")
        .label("Remove rule")
        .focusable(true)
        .press_on_return()
        .size(24.0, 24.0)
        .min_w(24.0)
        .shrink_by(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(Color::TRANSPARENT)
        .hover_fill(p.red.alpha(0.14))
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| {
            if let Some(modal) = state.smart_crate_editor_mut()
                && index < modal.rules.len()
            {
                modal.rules.remove(index);
                modal.error = None;
            }
        })
        .child(label("×", 15.0, 800.0, p.red))
        .tooltip(TooltipId::SmartCrateRemoveRule);

    row()
        .key(format!("smart-crate-rule-{index}"))
        .w_full()
        .h(RULE_ROW_H)
        .min_h(RULE_ROW_H)
        .shrink_by(0.0)
        .items_center()
        .gap(5.0)
        .px(6.0)
        .radius(HARDWARE_RADIUS)
        .fill(p.panel_hi)
        .border(1.0, p.line)
        .child(field_button)
        .child(rule_controls(p, index, rule))
        .child(remove)
}

/// The backdrop is the modal, not the card, so the window buttons can sit inside it. They cover
/// the ones in the header and stay usable while the editor blocks everything else.
fn editor_overlay(key: &'static str, title: &'static str, card: El, window_controls: El) -> El {
    el().key(key)
        .role("dialog")
        .label(title)
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .w_full()
        .h_full()
        .center()
        .px(24.0)
        .py(24.0)
        .fill(Color::BLACK.alpha(0.72))
        .modal(false, |state: &mut State| state.close_editor())
        .on_background_press(|_: &mut State| {})
        .child(card)
        .child(window_controls.pin(
            None,
            Some(super::WINDOW_CONTROLS_TOP),
            Some(super::WINDOW_CONTROLS_RIGHT),
            None,
        ))
}

pub(crate) fn smart_crate_modal(state: &State, window_controls: El) -> Option<El> {
    let p = palette(state.settings.theme);
    let modal = state.smart_crate_editor()?;
    let preview_crate = modal.to_smart_crate();
    let match_count =
        evaluate_smart_crate(&state.library, &state.analysis_cache, &preview_crate).len();
    let preview_text = if match_count == 1 {
        "1 track matches".to_owned()
    } else {
        format!("{match_count} tracks match")
    };
    let editing = modal.id.is_some();
    let title = if editing {
        "EDIT SMART CRATE"
    } else {
        "NEW SMART CRATE"
    };

    let header = row()
        .w_full()
        .items_center()
        .gap(8.0)
        .child(icon(&SMART_CRATE, ICON_MD).color(p.deck_a).shrink_by(0.0))
        .child(label(title, TYPE_PANEL_TITLE, 800.0, p.ink));

    let name_input = text_field(
        p,
        &modal.name,
        SMART_CRATE_NAME_KEY,
        "Smart Crate name",
        "Crate name...",
    )
    .autofocus()
    .grow(1.0)
    .min_w(0.0)
    .on_edit(|state: &mut State| -> &mut TextEdit {
        &mut state
            .smart_crate_editor_mut()
            .expect("smart crate modal open")
            .name
    })
    .on_input_change(|state: &mut State, _| {
        if let Some(modal) = state.smart_crate_editor_mut() {
            modal.error = None;
        }
    });
    let name_row = row()
        .w_full()
        .items_center()
        .gap(8.0)
        .child(
            label("NAME", TYPE_META, 750.0, p.muted)
                .w(74.0)
                .shrink_by(0.0),
        )
        .child(name_input);

    let all_active = modal.match_mode == MatchMode::All;
    let match_toggle = row()
        .key("smart-crate-match-mode")
        .items_center()
        .gap(2.0)
        .padding(2.0)
        .radius(HARDWARE_RADIUS)
        .fill(p.well)
        .border(1.0, p.line)
        .child(toggle_chip(
            p,
            "smart-crate-match-all".to_owned(),
            "ALL",
            "Match all rules".to_owned(),
            all_active,
            p.deck_a,
            |state: &mut State| {
                if let Some(modal) = state.smart_crate_editor_mut() {
                    modal.match_mode = MatchMode::All;
                    modal.error = None;
                }
            },
        ))
        .child(toggle_chip(
            p,
            "smart-crate-match-any".to_owned(),
            "ANY",
            "Match any rule".to_owned(),
            !all_active,
            p.amber,
            |state: &mut State| {
                if let Some(modal) = state.smart_crate_editor_mut() {
                    modal.match_mode = MatchMode::Any;
                    modal.error = None;
                }
            },
        ));
    let match_row = row()
        .w_full()
        .items_center()
        .gap(8.0)
        .child(
            label("MATCH", TYPE_META, 750.0, p.muted)
                .w(74.0)
                .shrink_by(0.0),
        )
        .child(match_toggle)
        .child(label(
            if all_active {
                "All rules must match"
            } else {
                "Any rule can match"
            },
            TYPE_META,
            550.0,
            p.dim,
        ));

    let rules_count = format!(
        "{} rule{}",
        modal.rules.len(),
        if modal.rules.len() == 1 { "" } else { "s" }
    );
    let rules_header = row()
        .w_full()
        .items_center()
        .justify_between()
        .gap(6.0)
        .child(label("RULES", TYPE_META, 750.0, p.muted))
        .child(label(&rules_count, TYPE_META, 550.0, p.dim));

    let visible_rules = modal.rules.len().min(VISIBLE_RULES);
    let rules_height = if modal.rules.is_empty() {
        42.0
    } else {
        visible_rules as f32 * RULE_ROW_H + visible_rules.saturating_sub(1) as f32 * RULE_GAP
    };
    let rules_list = if modal.rules.is_empty() {
        row()
            .key("smart-crate-rules-empty")
            .w_full()
            .h(42.0)
            .min_h(42.0)
            .items_center()
            .justify_center()
            .child(label(
                "No rules yet — add a rule to start matching tracks.",
                TYPE_BUTTON_SMALL,
                550.0,
                p.dim,
            ))
    } else {
        col()
            .key("smart-crate-rules")
            .w_full()
            .gap(RULE_GAP)
            .children(
                modal
                    .rules
                    .iter()
                    .enumerate()
                    .map(|(index, rule)| rule_row(p, index, rule)),
            )
    };
    let rules_scroll = col()
        .key("smart-crate-rules-scroll")
        .w_full()
        .h(rules_height)
        .max_h(rules_height)
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .child(rules_list);

    let add_rule = row()
        .key("smart-crate-add-rule")
        .tooltip(TooltipId::SmartCrateAddRule)
        .role("button")
        .label("Add rule")
        .focusable(true)
        .press_on_return()
        .h(26.0)
        .min_h(26.0)
        .px(10.0)
        .shrink_by(0.0)
        .items_center()
        .justify_center()
        .radius(HARDWARE_RADIUS)
        .fill(p.panel_hi)
        .border(1.0, p.line)
        .hover_fill(p.control_hover)
        .hover_border(p.control_hover_line)
        .cursor(Cursor::Pointer)
        .on_press(|state: &mut State| {
            if let Some(modal) = state.smart_crate_editor_mut() {
                modal.rules.push(SmartCrateRuleDraft::default());
                modal.error = None;
            }
        })
        .child(label("+ Add Rule", TYPE_BUTTON_SMALL, 750.0, p.deck_a));

    let preview = row()
        .key("smart-crate-match-preview")
        .w_full()
        .items_center()
        .gap(6.0)
        .child(label("LIVE MATCH", TYPE_META, 750.0, p.dim))
        .child(mono(preview_text, TYPE_BUTTON_SMALL, 750.0, p.deck_a));

    let mut footer = row().w_full().items_center().gap(8.0);
    if editing {
        footer = footer.child(modal_button(
            p,
            "smart-crate-delete",
            "DELETE",
            ModalButtonKind::Danger,
            State::delete_smart_crate_from_modal,
        ));
    }
    footer = footer
        .child(el().grow(1.0).min_w(0.0))
        .child(
            modal_button(
                p,
                "smart-crate-cancel",
                "CANCEL",
                ModalButtonKind::Neutral,
                State::close_editor,
            )
            .tooltip(TooltipId::SmartCrateCancel),
        )
        .child(
            modal_button(
                p,
                "smart-crate-save",
                "SAVE",
                ModalButtonKind::Primary,
                State::save_smart_crate_modal,
            )
            .tooltip(TooltipId::SmartCrateSave),
        );

    let mut card = col()
        .key("smart-crate-card")
        .w(SMART_CRATE_MODAL_WIDTH)
        .min_w(SMART_CRATE_MODAL_WIDTH)
        .px(20.0)
        .py(16.0)
        .gap(10.0)
        .items_start()
        .radius(HARDWARE_RADIUS)
        .fill(p.panel)
        .border(1.0, p.line)
        .shadow(6.0, 24.0, Color::BLACK.alpha(0.55))
        .child(header)
        .child(name_row)
        .child(match_row)
        .child(rules_header)
        .child(rules_scroll)
        .child(add_rule)
        .child(preview);
    if let Some(error) = &modal.error {
        card = card.child(
            label(error, TYPE_BUTTON_SMALL, 600.0, p.red)
                .wrap()
                .w_full(),
        );
    }
    let card = card
        .child(el().w_full().h(1.0).shrink_by(0.0).fill(p.line))
        .child(footer);

    Some(editor_overlay(
        "smart-crate-overlay",
        title,
        card,
        window_controls,
    ))
}

fn tag_field_row(p: &Palette, caption: &'static str, input: El) -> El {
    row()
        .w_full()
        .items_center()
        .gap(8.0)
        .child(
            label(caption, TYPE_META, 750.0, p.muted)
                .w(148.0)
                .shrink_by(0.0),
        )
        .child(input)
}

pub(crate) fn track_tag_modal(state: &State, window_controls: El) -> Option<El> {
    let p = palette(state.settings.theme);
    let modal = state.track_tag_editor()?;
    let title = "EDIT TAGS / RIDDIM";

    let header = row()
        .w_full()
        .items_center()
        .gap(8.0)
        .child(el().size(8.0, 8.0).shrink_by(0.0).radius(1.0).fill(p.amber))
        .child(label(title, TYPE_PANEL_TITLE, 800.0, p.ink));
    let subtitle = label(&modal.title, TYPE_BUTTON_SMALL, 650.0, p.muted)
        .dynamic_tooltip(modal.title.clone(), None)
        .truncate()
        .w_full();

    let genre = text_field(
        p,
        &modal.genre,
        TRACK_TAG_GENRE_KEY,
        "Genre",
        "Dub / Steppers",
    )
    .autofocus()
    .grow(1.0)
    .min_w(0.0)
    .on_edit(|state: &mut State| -> &mut TextEdit {
        &mut state
            .track_tag_editor_mut()
            .expect("track tag modal open")
            .genre
    })
    .on_input_change(|state: &mut State, _| {
        if let Some(modal) = state.track_tag_editor_mut() {
            modal.error = None;
        }
    });
    let riddim = text_field(
        p,
        &modal.riddim,
        "track-tag-riddim-input",
        "Riddim",
        "Sleng Teng",
    )
    .grow(1.0)
    .min_w(0.0)
    .on_edit(|state: &mut State| -> &mut TextEdit {
        &mut state
            .track_tag_editor_mut()
            .expect("track tag modal open")
            .riddim
    })
    .on_input_change(|state: &mut State, _| {
        if let Some(modal) = state.track_tag_editor_mut() {
            modal.error = None;
        }
    });
    let tags = text_field(
        p,
        &modal.tags,
        "track-tag-tags-input",
        "Tags, comma separated",
        "Roots, Steppers, Dub",
    )
    .grow(1.0)
    .min_w(0.0)
    .on_edit(|state: &mut State| -> &mut TextEdit {
        &mut state
            .track_tag_editor_mut()
            .expect("track tag modal open")
            .tags
    })
    .on_input_change(|state: &mut State, _| {
        if let Some(modal) = state.track_tag_editor_mut() {
            modal.error = None;
        }
    });

    let footer = row()
        .w_full()
        .items_center()
        .justify_end()
        .gap(8.0)
        .child(modal_button(
            p,
            "track-tag-cancel",
            "CANCEL",
            ModalButtonKind::Neutral,
            State::close_editor,
        ))
        .child(modal_button(
            p,
            "track-tag-save",
            "SAVE",
            ModalButtonKind::Primary,
            State::save_track_tag_modal,
        ));

    let mut card = col()
        .key("track-tag-card")
        .w(TRACK_TAG_MODAL_WIDTH)
        .min_w(TRACK_TAG_MODAL_WIDTH)
        .px(20.0)
        .py(18.0)
        .gap(10.0)
        .items_start()
        .radius(HARDWARE_RADIUS)
        .fill(p.panel)
        .border(1.0, p.line)
        .shadow(6.0, 24.0, Color::BLACK.alpha(0.55))
        .child(header)
        .child(subtitle)
        .child(tag_field_row(p, "GENRE", genre))
        .child(tag_field_row(p, "RIDDIM", riddim))
        .child(tag_field_row(p, "TAGS (COMMA-SEPARATED)", tags));
    if let Some(error) = &modal.error {
        card = card.child(
            label(error, TYPE_BUTTON_SMALL, 600.0, p.red)
                .wrap()
                .w_full(),
        );
    }
    let card = card
        .child(el().w_full().h(1.0).shrink_by(0.0).fill(p.line))
        .child(footer);

    Some(editor_overlay(
        "track-tag-overlay",
        title,
        card,
        window_controls,
    ))
}
