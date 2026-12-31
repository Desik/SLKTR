//! What is drawn over the console: at most one full modal, and at most one popover.
//!
//! Each is one enum, so opening something closes what it replaces, along with whatever that
//! held.

use super::*;

/// An editor that takes over the window.
#[derive(Clone, Debug)]
pub(crate) enum Editor {
    LibraryCare,
    /// The export of the waiting take. It lives in `State::take_export`.
    Export,
    /// IMPORT AND EXPORT. Its state lives in `State::transfer`.
    Transfer,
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

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Popover {
    Header(HeaderPopover),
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
    /// for an answer, Settings covers the console, or MIDI Learn is choosing a control.
    pub(crate) fn wheel_edits_blocked(&self) -> bool {
        self.modal.is_some() || self.settings_open() || self.learn.active()
    }

    /// Opens an editor in place of any other. Popovers draw beneath editors, so an open one
    /// closes instead of coming back into view later.
    pub(crate) fn open_editor(&mut self, editor: Editor) {
        self.release_mic_ptt_holds();
        self.popover = None;
        match &mut self.modal {
            Some(Modal::Confirm { over, .. }) => *over = Some(editor),
            modal => *modal = Some(Modal::Editor(editor)),
        }
    }

    pub(crate) fn close_editor(&mut self) {
        self.care.clear_review();
        if self.export_window_open() {
            self.export_window_closed();
        }
        if self.transfer_open() {
            self.transfer_window_closed();
        }
        match &mut self.modal {
            Some(Modal::Confirm { over, .. }) => *over = None,
            modal => *modal = None,
        }
    }

    pub(crate) fn editor(&self) -> Option<&Editor> {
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
            _ => None,
        }
    }

    pub(crate) fn smart_crate_editor_mut(&mut self) -> Option<&mut SmartCrateModal> {
        match self.editor_mut()? {
            Editor::SmartCrate(modal) => Some(modal),
            _ => None,
        }
    }

    pub(crate) fn track_tag_editor(&self) -> Option<&TrackTagModal> {
        match self.editor()? {
            Editor::TrackTags(modal) => Some(modal),
            _ => None,
        }
    }

    pub(crate) fn track_tag_editor_mut(&mut self) -> Option<&mut TrackTagModal> {
        match self.editor_mut()? {
            Editor::TrackTags(modal) => Some(modal),
            _ => None,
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
            Some(Popover::Dropdown(id)) => Some(id),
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
        self.popover = Some(Popover::Dropdown(id));
    }

    pub fn close_dropdown(&mut self) {
        if matches!(self.popover, Some(Popover::Dropdown(_))) {
            self.popover = None;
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
    use crate::ui::settings::SettingsTab;

    const FRAME: f64 = 1.0 / 60.0;

    fn press(state: &mut State, key: Key) -> bool {
        let event = KeyEvent {
            key,
            mods: rune::Mods::default(),
        };
        on_key_capture(state, &event, &mut Tx::default())
    }

    #[test]
    fn overlays_stack_close_and_block_input_in_order() {
        // Clear played and reset ask first; Escape keeps everything and leaves Settings open.
        {
            let track = "played.wav".to_owned();
            let mut state = State::new();
            state.open_settings(SettingsTab::Library);
            state.library.played_tracks.insert(track.clone());
            let folder = PathBuf::from("Music");
            state.library.folders.push(folder.clone());
            for ask in [
                PendingModal::ClearPlayed,
                PendingModal::ResetLibrary,
                PendingModal::RemoveFolder(folder.clone()),
            ] {
                state.ask(ask);
                assert!(press(&mut state, Key::Escape));
                assert!(state.confirmation().is_none());
                assert!(state.settings_open());
                assert!(state.library.played_tracks.contains(&track));
                assert_eq!(state.library.folders, std::slice::from_ref(&folder));
            }
            state.ask(PendingModal::RemoveFolder(folder));
            state.resolve_remove_folder(true);
            assert!(state.library.folders.is_empty());
            // An answer counts only for the question that is showing.
            state.resolve_clear_played(true);
            assert_eq!(state.played_count(), 1);
            state.ask(PendingModal::ClearPlayed);
            state.resolve_library_reset(true);
            assert_eq!(state.played_count(), 1);
            state.resolve_clear_played(true);
            assert_eq!(state.played_count(), 0);
        }

        // Runs the real app without a window: its view, key hooks and close hook.
        {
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
                    // Typing no longer reaches the editor, and nothing covers the question.
                    assert!(press(&mut rt.state, Key::Text("x".into())));
                    rt.state.request_stop();
                    assert!(rt.state.show_exit_confirm());
                    rt.key(KeyEvent {
                        key: Key::Escape,
                        mods: rune::Mods::default(),
                    });
                    rt.frame(FRAME);
                    assert_eq!(draft(&rt.state), written, "cancelling keeps the draft");
                }
                assert!(press(&mut rt.state, Key::Escape));
                assert!(
                    rt.state.modal.is_none(),
                    "the next Escape closes the editor"
                );
            }
        }

        // Dvs mode dropdown keeps one popover and closes on escape.
        {
            let mut state = State::new();
            state.toggle_header_popover(HeaderPopover::Auto);
            state.toggle_dropdown(DropdownId::DvsMode(0));
            assert_eq!(
                state.popover,
                Some(Popover::Dropdown(DropdownId::DvsMode(0)))
            );
            assert!(!state.is_header_popover_open(HeaderPopover::Auto));
            state.toggle_header_popover(HeaderPopover::Auto);
            assert_eq!(state.dropdown_open(), None);
            state.toggle_dropdown(DropdownId::DvsMode(1));
            assert_eq!(state.dropdown_open(), Some(DropdownId::DvsMode(1)));
            assert!(!state.is_header_popover_open(HeaderPopover::Auto));
            assert!(press(&mut state, Key::Escape));
            assert_eq!(state.popover, None);
            // Re-tapping the same trigger closes it and leaves no other popover behind.
            state.toggle_dropdown(DropdownId::DvsMode(0));
            state.toggle_dropdown(DropdownId::DvsMode(0));
            assert_eq!(state.popover, None);
        }

        // A question opens above Settings and gives it back, Escape unwinds one layer at a time, and
        // nothing behind the popup takes a key or a wheel.
        {
            let mut rt = app().headless_runtime(MIN_WINDOW_SIZE, rune::Env::default());
            rt.update(|state, _| {
                state.open_settings(SettingsTab::Audio);
                assert!(state.wheel_edits_blocked());
            });
            rt.frame(FRAME);
            rt.frame(FRAME);

            // F1 would open the FX console behind the popup.
            assert!(press(&mut rt.state, Key::Function(1)));

            assert_eq!(rt.request_close(), CloseResponse::Defer);
            rt.frame(FRAME);
            for exit_asked in [true, false] {
                assert_eq!(rt.state.show_exit_confirm(), exit_asked);
                assert!(rt.state.settings_showing(SettingsTab::Audio));
                if exit_asked {
                    rt.key(KeyEvent {
                        key: Key::Escape,
                        mods: rune::Mods::default(),
                    });
                    rt.frame(FRAME);
                }
            }

            rt.try_click("audio-settings-cue-device").unwrap();
            rt.frame(FRAME);
            assert_eq!(
                rt.state.dropdown_open(),
                Some(DropdownId::AudioMatrix(AudioMatrixSlot::Cue))
            );
            let row_key = format!(
                "dropdown-row-{}-1",
                DropdownId::AudioMatrix(AudioMatrixSlot::Cue).index()
            );
            let before = rt
                .state
                .audio_routing_ui
                .device_caption(AudioMatrixSlot::Cue);
            rt.try_click(&row_key).unwrap();
            rt.frame(FRAME);
            assert_ne!(
                rt.state
                    .audio_routing_ui
                    .device_caption(AudioMatrixSlot::Cue),
                before
            );

            rt.try_click("audio-settings-cue-device").unwrap();
            rt.frame(FRAME);
            // First Escape closes the open dropdown; second Escape hits the unapplied-edits guard.
            for list_open in [true, false] {
                assert_eq!(rt.state.dropdown_open().is_some(), list_open);
                assert!(rt.state.settings_open());
                rt.key(KeyEvent {
                    key: Key::Escape,
                    mods: rune::Mods::default(),
                });
                rt.frame(FRAME);
            }
            assert!(rt.state.settings_open());
            // Reverting unapplied audio edits lets Escape close Settings cleanly.
            rt.try_click("audio-settings-cancel").unwrap();
            rt.frame(FRAME);
            rt.key(KeyEvent {
                key: Key::Escape,
                mods: rune::Mods::default(),
            });
            rt.frame(FRAME);
            assert!(!rt.state.settings_open());
        }

        // Turning dvs off leaves settings open.
        {
            let mut state = State::new();
            state.open_settings(SettingsTab::Dvs);
            state.set_dvs_enabled(true);
            state.set_dvs_enabled(false);
            assert!(state.settings_showing(SettingsTab::Dvs));
        }
    }
}
