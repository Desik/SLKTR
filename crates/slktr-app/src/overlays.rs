//! What is drawn over the console: at most one full modal, and at most one popover.
//!
//! Each is one enum, so opening something closes what it replaces, along with whatever that
//! held.

use super::*;

/// An editor that takes over the window.
#[derive(Clone, Debug)]
pub(crate) enum Editor {
    SmartCrate(Box<SmartCrateModal>),
    TrackTags(Box<TrackTagModal>),
}

/// The full modal in front. A confirmation keeps the editor it interrupted, drawn beneath it, and
/// gives it back when cancelled.
#[derive(Clone, Debug)]
pub(crate) enum Modal {
    Editor(Editor),
    Confirm {
        ask: PendingModal,
        over: Option<Editor>,
    },
}

/// The hamburger menu's inner state. Leaving the menu forgets it, so RESET LIBRARY cannot stay
/// armed behind a closed menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HamburgerPane {
    Main,
    /// RESET LIBRARY was pressed and asks for confirmation.
    ResetArmed,
    /// One of the menu's device lists is open on top of it.
    Dropdown(DropdownId),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Popover {
    Header(HeaderPopover),
    Hamburger(HamburgerPane),
    Dropdown(DropdownId),
    /// A context menu and where it was opened.
    Library {
        menu: LibraryMenu,
        x: f32,
        y: f32,
    },
}

// ── Modals ───────────────────────────────────────────────────────────────────────────────

impl State {
    /// Shows a confirmation in front of everything. Nothing replaces the exit question.
    pub(crate) fn ask(&mut self, ask: PendingModal) {
        if self.show_exit_confirm() {
            return;
        }
        self.release_mic_ptt_holds();
        let over = match self.modal.take() {
            Some(Modal::Editor(editor)) => Some(editor),
            Some(Modal::Confirm { over, .. }) => over,
            None => None,
        };
        self.modal = Some(Modal::Confirm { ask, over });
    }

    pub(crate) fn confirmation(&self) -> Option<&PendingModal> {
        match &self.modal {
            Some(Modal::Confirm { ask, .. }) => Some(ask),
            _ => None,
        }
    }

    /// Takes down the confirmation if it is the `wanted` one, bringing back the editor it
    /// interrupted.
    pub(crate) fn take_confirmation(
        &mut self,
        wanted: impl Fn(&PendingModal) -> bool,
    ) -> Option<PendingModal> {
        if !self.confirmation().is_some_and(wanted) {
            return None;
        }
        match self.modal.take() {
            Some(Modal::Confirm { ask, over }) => {
                self.modal = over.map(Modal::Editor);
                Some(ask)
            }
            other => {
                self.modal = other;
                None
            }
        }
    }

    /// Whether a mouse wheel over a knob or fader must leave its value alone: something is asking
    /// for an answer, or MIDI Learn is choosing a control.
    pub(crate) fn wheel_edits_blocked(&self) -> bool {
        self.modal.is_some()
            || self.hamburger_pane() == Some(HamburgerPane::ResetArmed)
            || self.learn.active()
    }

    pub(crate) fn open_editor(&mut self, editor: Editor) {
        self.release_mic_ptt_holds();
        self.close_library_menu();
        match &mut self.modal {
            Some(Modal::Confirm { over, .. }) => *over = Some(editor),
            modal => *modal = Some(Modal::Editor(editor)),
        }
    }

    pub(crate) fn close_editor(&mut self) {
        match &mut self.modal {
            Some(Modal::Confirm { over, .. }) => *over = None,
            modal => *modal = None,
        }
    }

    fn editor(&self) -> Option<&Editor> {
        match self.modal.as_ref()? {
            Modal::Editor(editor) => Some(editor),
            Modal::Confirm { over, .. } => over.as_ref(),
        }
    }

    fn editor_mut(&mut self) -> Option<&mut Editor> {
        match self.modal.as_mut()? {
            Modal::Editor(editor) => Some(editor),
            Modal::Confirm { over, .. } => over.as_mut(),
        }
    }

    pub(crate) fn smart_crate_editor(&self) -> Option<&SmartCrateModal> {
        match self.editor()? {
            Editor::SmartCrate(modal) => Some(modal),
            Editor::TrackTags(_) => None,
        }
    }

    pub(crate) fn smart_crate_editor_mut(&mut self) -> Option<&mut SmartCrateModal> {
        match self.editor_mut()? {
            Editor::SmartCrate(modal) => Some(modal),
            Editor::TrackTags(_) => None,
        }
    }

    pub(crate) fn track_tag_editor(&self) -> Option<&TrackTagModal> {
        match self.editor()? {
            Editor::TrackTags(modal) => Some(modal),
            Editor::SmartCrate(_) => None,
        }
    }

    pub(crate) fn track_tag_editor_mut(&mut self) -> Option<&mut TrackTagModal> {
        match self.editor_mut()? {
            Editor::TrackTags(modal) => Some(modal),
            Editor::SmartCrate(_) => None,
        }
    }
}

// ── Popovers ─────────────────────────────────────────────────────────────────────────────

impl State {
    pub fn toggle_header_popover(&mut self, target: HeaderPopover) {
        let opening = !self.is_header_popover_open(target);
        if opening {
            self.release_mic_ptt_holds();
        }
        self.popover = opening.then_some(Popover::Header(target));
    }

    pub fn close_header_popover(&mut self) {
        if matches!(self.popover, Some(Popover::Header(_))) {
            self.popover = None;
        }
    }

    pub fn is_header_popover_open(&self, target: HeaderPopover) -> bool {
        self.popover == Some(Popover::Header(target))
    }

    pub fn dropdown_open(&self) -> Option<DropdownId> {
        match self.popover {
            Some(Popover::Dropdown(id) | Popover::Hamburger(HamburgerPane::Dropdown(id))) => {
                Some(id)
            }
            _ => None,
        }
    }

    pub fn dropdown_is_open(&self, id: DropdownId) -> bool {
        self.dropdown_open() == Some(id)
    }

    pub fn toggle_dropdown(&mut self, id: DropdownId) {
        if self.dropdown_is_open(id) {
            self.close_dropdown();
            return;
        }
        self.release_mic_ptt_holds();
        match id {
            DropdownId::Output => self.output_devices = self.engine.output_devices(),
            DropdownId::PhonesOutput => {
                self.phones_output_devices = self.engine.phones_output_devices();
                self.main_ch34_available = self.engine.main_supports_ch34();
            }
            DropdownId::DeckInput(_) | DropdownId::MicInput => {
                self.input_devices = self.engine.live_input_devices();
            }
            _ => {}
        }
        let in_hamburger = self.hamburger_pane().is_some()
            && matches!(
                id,
                DropdownId::Output
                    | DropdownId::PhonesOutput
                    | DropdownId::DeckInput(_)
                    | DropdownId::MicInput
            );
        self.popover = Some(if in_hamburger {
            Popover::Hamburger(HamburgerPane::Dropdown(id))
        } else {
            Popover::Dropdown(id)
        });
    }

    /// Closes the open list. One opened from the hamburger menu returns to it.
    pub fn close_dropdown(&mut self) {
        match self.popover {
            Some(Popover::Dropdown(_)) => self.popover = None,
            Some(Popover::Hamburger(HamburgerPane::Dropdown(_))) => {
                self.popover = Some(Popover::Hamburger(HamburgerPane::Main));
            }
            _ => {}
        }
    }

    pub(crate) fn hamburger_pane(&self) -> Option<HamburgerPane> {
        match self.popover {
            Some(Popover::Hamburger(pane)) => Some(pane),
            _ => None,
        }
    }

    pub fn toggle_hamburger(&mut self) {
        if self.hamburger_pane().is_some() {
            self.popover = None;
            return;
        }
        self.release_mic_ptt_holds();
        self.output_devices = self.engine.output_devices();
        self.phones_output_devices = self.engine.phones_output_devices();
        self.main_ch34_available = self.engine.main_supports_ch34();
        self.input_devices = self.engine.live_input_devices();
        self.popover = Some(Popover::Hamburger(HamburgerPane::Main));
    }

    pub fn close_hamburger(&mut self) {
        if self.hamburger_pane().is_some() {
            self.popover = None;
        }
    }

    /// Arms RESET LIBRARY, or backs out of it. Only the open menu can do either.
    pub(crate) fn arm_library_reset(&mut self, armed: bool) {
        if let Some(Popover::Hamburger(pane)) = &mut self.popover {
            *pane = if armed {
                HamburgerPane::ResetArmed
            } else {
                HamburgerPane::Main
            };
        }
    }

    pub(crate) fn open_library_menu(&mut self, menu: LibraryMenu, x: f32, y: f32) {
        self.release_mic_ptt_holds();
        self.popover = Some(Popover::Library { menu, x, y });
    }

    pub(crate) fn library_menu(&self) -> Option<(&LibraryMenu, f32, f32)> {
        match &self.popover {
            Some(Popover::Library { menu, x, y }) => Some((menu, *x, *y)),
            _ => None,
        }
    }

    pub(crate) fn close_library_menu(&mut self) {
        if matches!(self.popover, Some(Popover::Library { .. })) {
            self.popover = None;
        }
    }

    /// Escape: closes the innermost popover. False when none is open.
    pub(crate) fn close_top_popover(&mut self) -> bool {
        if self.dropdown_open().is_some() {
            self.close_dropdown();
            return true;
        }
        self.popover.take().is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(state: &mut State, key: Key) -> bool {
        let event = KeyEvent {
            key,
            mods: rune::Mods::default(),
        };
        on_key_capture(state, &event, &mut Tx::default())
    }

    #[test]
    fn p09_reset_confirm_survives_f11() {
        type Leave = fn(&mut State);
        let ways_out: [Leave; 5] = [
            |state| assert!(press(state, Key::Function(11))),
            |state| assert!(press(state, Key::Escape)),
            State::toggle_hamburger,
            |state| state.toggle_header_popover(HeaderPopover::Auto),
            |state| state.open_library_menu(LibraryMenu::Crate("Set".into()), 0.0, 0.0),
        ];
        let mut state = State::new();
        for leave in ways_out {
            state.popover = None;
            state.toggle_hamburger();
            state.arm_library_reset(true);
            assert_eq!(state.hamburger_pane(), Some(HamburgerPane::ResetArmed));
            leave(&mut state);
            assert_eq!(state.hamburger_pane(), None, "menu closed");
            state.popover = None;
            state.toggle_hamburger();
            assert_eq!(state.hamburger_pane(), Some(HamburgerPane::Main));
        }

        // The menu stays open behind its own device list, but disarmed.
        state.arm_library_reset(true);
        state.toggle_dropdown(DropdownId::Output);
        assert!(state.dropdown_is_open(DropdownId::Output));
        assert!(press(&mut state, Key::Escape));
        assert_eq!(state.hamburger_pane(), Some(HamburgerPane::Main));
        state.close_hamburger();
        state.arm_library_reset(true);
        assert_eq!(state.popover, None, "a closed menu cannot be armed");
    }

    #[test]
    fn exit_opens_above_an_editor_and_takes_escape_first() {
        let mut state = State::new();
        for tags in [false, true] {
            state.modal = None;
            if tags {
                state.open_track_tag_modal(PathBuf::from("staged://track.wav"));
                state.track_tag_editor_mut().unwrap().genre = TextEdit::new("Steppers");
            } else {
                state.open_smart_crate_modal_create();
                state.smart_crate_editor_mut().unwrap().name = TextEdit::new("Dubs");
            }
            let draft = |state: &State| {
                state
                    .track_tag_editor()
                    .map(|modal| modal.genre.text.clone())
                    .or_else(|| {
                        let modal = state.smart_crate_editor()?;
                        Some(modal.name.text.clone())
                    })
            };
            let written = draft(&state);
            assert!(written.is_some());

            assert_eq!(
                on_close_request(&mut state, &mut Tx::default()),
                CloseResponse::Defer
            );
            assert!(state.show_exit_confirm());
            // Typing no longer reaches the editor, and nothing covers the question.
            assert!(press(&mut state, Key::Text("x".into())));
            state.request_stop();
            assert!(state.show_exit_confirm());

            assert!(press(&mut state, Key::Escape));
            assert!(!state.show_exit_confirm());
            assert_eq!(draft(&state), written, "cancelling keeps the draft");
            assert!(press(&mut state, Key::Escape));
            assert!(state.modal.is_none(), "the second Escape closes the editor");
        }
    }

    /// Runs the real app without a window: its view, key hooks and close hook.
    #[test]
    fn the_window_can_be_closed_from_inside_an_editor() {
        const FRAME: f64 = 1.0 / 60.0;
        let close_chord = KeyEvent {
            key: Key::Function(4),
            mods: rune::Mods {
                alt: true,
                ..Default::default()
            },
        };
        for (tags, layout, size) in [
            (false, LayoutMode::DualDeck, (1600.0, 960.0)),
            (true, LayoutMode::SingleDeck, MIN_WINDOW_SIZE),
        ] {
            let mut rt = app().headless_runtime(size, rune::Env::default());
            rt.update(|state, _| {
                state.settings.layout = layout;
                if tags {
                    state.open_track_tag_modal(PathBuf::from("staged://track.wav"));
                    state.track_tag_editor_mut().unwrap().genre = TextEdit::new("Steppers");
                } else {
                    state.open_smart_crate_modal_create();
                    state.smart_crate_editor_mut().unwrap().name = TextEdit::new("Dubs");
                }
            });
            rt.frame(FRAME);
            let draft = |state: &State| match state.modal.as_ref() {
                Some(Modal::Editor(Editor::TrackTags(modal))) => modal.genre.text.clone(),
                Some(Modal::Editor(Editor::SmartCrate(modal))) => modal.name.text.clone(),
                other => panic!("no editor in front: {other:?}"),
            };
            let written = draft(&rt.state);

            // Rune turns Alt+F4 into a close request only when both key hooks pass on it.
            let mut tx = Tx::default();
            assert!(!on_key_capture(&mut rt.state, &close_chord, &mut tx));
            assert!(!on_key(&mut rt.state, &close_chord, &mut tx));
            // F4 alone would load a track behind the editor.
            assert!(press(&mut rt.state, Key::Function(4)));

            let close_buttons: Vec<[f32; 4]> = rt
                .elements()
                .iter()
                .filter(|element| element.key.as_deref() == Some("slktr-close"))
                .map(|element| element.rect)
                .collect();
            assert_eq!(close_buttons.len(), 2);
            assert_eq!(close_buttons[0], close_buttons[1], "covers the header's");
            let [x, y, w, h] = close_buttons[0];

            for by_button in [true, false] {
                if by_button {
                    rt.pointer_down(x + w / 2.0, y + h / 2.0);
                    rt.pointer_up(x + w / 2.0, y + h / 2.0);
                } else {
                    assert_eq!(rt.request_close(), CloseResponse::Defer);
                }
                rt.frame(FRAME);
                assert!(
                    matches!(
                        &rt.state.modal,
                        Some(Modal::Confirm {
                            ask: PendingModal::Exit,
                            over: Some(_)
                        })
                    ),
                    "by_button: {by_button}"
                );
                rt.key(KeyEvent {
                    key: Key::Escape,
                    mods: rune::Mods::default(),
                });
                rt.frame(FRAME);
                assert_eq!(draft(&rt.state), written);
            }
        }
    }
}
