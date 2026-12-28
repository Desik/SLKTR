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
    AudioSettings(Box<ui::audio_settings::AudioSettingsModal>),
    DvsCalibration(Box<ui::dvs_scope::DvsCalibrationModal>),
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
        if self
            .dropdown_open()
            .is_some_and(DropdownId::is_audio_matrix)
        {
            self.close_dropdown();
        }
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

    pub(crate) fn audio_settings_editor(&self) -> Option<&ui::audio_settings::AudioSettingsModal> {
        match self.editor()? {
            Editor::AudioSettings(modal) => Some(modal),
            _ => None,
        }
    }

    pub(crate) fn audio_settings_editor_mut(
        &mut self,
    ) -> Option<&mut ui::audio_settings::AudioSettingsModal> {
        match self.editor_mut()? {
            Editor::AudioSettings(modal) => Some(modal),
            _ => None,
        }
    }

    pub(crate) fn dvs_calibration_editor(&self) -> Option<&ui::dvs_scope::DvsCalibrationModal> {
        match self.editor()? {
            Editor::DvsCalibration(modal) => Some(modal),
            _ => None,
        }
    }

    pub(crate) fn dvs_calibration_editor_mut(
        &mut self,
    ) -> Option<&mut ui::dvs_scope::DvsCalibrationModal> {
        match self.editor_mut()? {
            Editor::DvsCalibration(modal) => Some(modal),
            _ => None,
        }
    }

    pub(crate) fn open_audio_settings_modal(&mut self) {
        if self.asio_probe().is_none() && !self.asio_probing() {
            self.trigger_asio_rescan();
        }
        let modal = ui::audio_settings::AudioSettingsModal::from_state(self, false);
        self.open_editor(Editor::AudioSettings(Box::new(modal)));
    }

    /// Does nothing while DVS is turned off.
    pub(crate) fn open_dvs_calibration_modal(&mut self, deck: usize) {
        if !self.settings.dvs_enabled {
            return;
        }
        let modal = ui::dvs_scope::DvsCalibrationModal::new(deck);
        self.open_editor(Editor::DvsCalibration(Box::new(modal)));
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

    const FRAME: f64 = 1.0 / 60.0;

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

    /// Runs the real app without a window: its view, key hooks and close hook.
    #[test]
    fn the_window_can_be_closed_from_inside_an_editor() {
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

    #[test]
    fn dvs_mode_dropdown_keeps_one_popover_and_closes_on_escape() {
        let mut state = State::new();
        state.toggle_header_popover(HeaderPopover::Auto);
        state.toggle_dropdown(DropdownId::DvsMode(0));
        assert_eq!(
            state.popover,
            Some(Popover::Dropdown(DropdownId::DvsMode(0)))
        );
        assert!(!state.is_header_popover_open(HeaderPopover::Auto));
        state.toggle_hamburger();
        assert!(state.hamburger_pane().is_some());
        assert_eq!(state.dropdown_open(), None);
        state.toggle_dropdown(DropdownId::DvsMode(1));
        assert_eq!(state.dropdown_open(), Some(DropdownId::DvsMode(1)));
        assert_eq!(state.hamburger_pane(), None);
        assert!(press(&mut state, Key::Escape));
        assert_eq!(state.popover, None);
        // Re-tapping the same trigger closes it and leaves no other popover behind.
        state.toggle_dropdown(DropdownId::DvsMode(0));
        state.toggle_dropdown(DropdownId::DvsMode(0));
        assert_eq!(state.popover, None);
    }

    /// The group once had zero width in single-deck mode, so none of its buttons showed.
    #[test]
    fn header_buttons_are_reachable_in_both_layouts() {
        for width in [MIN_WINDOW_SIZE.0, 1600.0, 1920.0] {
            let mut rt = app().headless_runtime((width, 720.0), rune::Env::default());
            for (layout, learning) in [
                (LayoutMode::DualDeck, true),
                (LayoutMode::SingleDeck, false),
            ] {
                rt.update(|state, _| state.settings.layout = layout);
                rt.frame(FRAME);
                let library = rt.state.library_visible;
                rt.try_click("dj-library-toggle").unwrap();
                assert_ne!(rt.state.library_visible, library, "{layout:?} at {width}");
                rt.try_click("midi-learn").unwrap();
                assert_eq!(rt.state.learn.active(), learning, "{layout:?} at {width}");
            }
        }
    }

    /// One editor at a time, never behind a popover, inside 1360x720, and closed by the backdrop
    /// or Escape unless that would lose unapplied audio edits.
    #[test]
    fn audio_and_dvs_editors_replace_each_other_fit_the_window_and_close_safely() {
        fn click(rt: &mut rune::Runtime<State>, x: f32, y: f32) {
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(FRAME);
        }
        /// Checks the card fits, clicks its blank edge, then returns a point on the backdrop.
        fn check_card(rt: &mut rune::Runtime<State>, key: &str) -> (f32, f32) {
            rt.frame(FRAME);
            let [x, y, w, h] = rt
                .elements()
                .iter()
                .find(|element| element.key.as_deref() == Some(key))
                .map(|element| element.rect)
                .unwrap_or_else(|| panic!("{key} is not drawn"));
            let (win_w, win_h) = MIN_WINDOW_SIZE;
            assert!(
                x >= 0.0 && y >= 0.0 && x + w <= win_w + 0.5 && y + h <= win_h + 0.5,
                "{key} must fit 1360x720: {:?}",
                [x, y, w, h]
            );
            click(rt, x + 4.0, y + 4.0);
            assert!(rt.state.modal.is_some(), "{key}: its blank edge is inert");
            (x - 20.0, y + 40.0)
        }

        let mut rt = app().headless_runtime(MIN_WINDOW_SIZE, rune::Env::default());
        rt.state.settings.dvs_enabled = true;
        let editors: [fn(&mut State); 4] = [
            State::open_audio_settings_modal,
            |state| state.open_dvs_calibration_modal(0),
            State::open_smart_crate_modal_create,
            |state| state.open_track_tag_modal(PathBuf::from("staged://track.wav")),
        ];
        for open in editors {
            rt.state.modal = None;
            rt.state.toggle_header_popover(HeaderPopover::Auto);
            open(&mut rt.state);
            assert_eq!(rt.state.popover, None);
        }

        for edit in [false, true] {
            rt.update(|state, _| {
                state.modal = None;
                state.toggle_hamburger();
                assert!(state.hamburger_pane().is_some());
                state.open_audio_settings_modal();
                assert!(state.hamburger_pane().is_none());
            });
            rt.frame(FRAME);
            if edit {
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
                rt.try_click(&row_key).unwrap();
                rt.frame(FRAME);
                assert_eq!(rt.state.dropdown_open(), None);
            }
            let (x, y) = check_card(&mut rt, "audio-settings-card");
            click(&mut rt, x, y);
            assert_eq!(rt.state.audio_settings_editor().is_some(), edit);
        }

        rt.update(|state, _| {
            state.open_dvs_calibration_modal(1);
            assert!(state.audio_settings_editor().is_none(), "replaced");
            assert_eq!(state.dvs_calibration_editor().map(|m| m.deck), Some(1));
        });
        let (x, y) = check_card(&mut rt, "dvs-scope-card");

        // The exit question opens above, and Escape unwinds one layer at a time.
        assert_eq!(rt.request_close(), CloseResponse::Defer);
        rt.frame(FRAME);
        for exit_asked in [true, false] {
            assert_eq!(rt.state.show_exit_confirm(), exit_asked);
            assert!(rt.state.dvs_calibration_editor().is_some());
            rt.key(KeyEvent {
                key: Key::Escape,
                mods: rune::Mods::default(),
            });
            rt.frame(FRAME);
        }
        assert!(rt.state.modal.is_none());

        rt.update(|state, _| state.open_dvs_calibration_modal(0));
        rt.frame(FRAME);
        click(&mut rt, x, y);
        assert!(rt.state.modal.is_none(), "the backdrop closes calibration");
    }

    #[test]
    fn audio_matrix_dropdown_opens_above_modal_selects_and_closes_on_escape() {
        let mut rt = app().headless_runtime(MIN_WINDOW_SIZE, rune::Env::default());
        rt.update(|state, _| state.open_audio_settings_modal());
        rt.frame(FRAME);
        rt.frame(FRAME);

        // Clicking a matrix device selector opens its dropdown popover instead of cycling.
        let before_caption = rt
            .state
            .audio_settings_editor()
            .unwrap()
            .device_caption(AudioMatrixSlot::Cue);
        rt.try_click("audio-settings-cue-device").unwrap();
        rt.frame(FRAME);
        assert_eq!(
            rt.state.dropdown_open(),
            Some(DropdownId::AudioMatrix(AudioMatrixSlot::Cue))
        );
        assert_eq!(
            rt.state
                .audio_settings_editor()
                .unwrap()
                .device_caption(AudioMatrixSlot::Cue),
            before_caption,
            "opening the popover must not blindly cycle the device"
        );
        assert!(
            rt.elements()
                .iter()
                .any(|el| el.key.as_deref() == Some("audio-matrix-dropdown-overlay")),
            "audio matrix dropdown must render in the modal overlay"
        );

        // Escape closes only the dropdown, keeping the Audio Matrix modal open.
        rt.key(KeyEvent {
            key: Key::Escape,
            mods: rune::Mods::default(),
        });
        rt.frame(FRAME);
        assert_eq!(rt.state.dropdown_open(), None);
        assert!(rt.state.audio_settings_editor().is_some());

        // Reopen, click a row to select it, and verify the draft updates while the modal stays open.
        rt.try_click("audio-settings-cue-device").unwrap();
        rt.frame(FRAME);
        let row_key = format!(
            "dropdown-row-{}-1",
            DropdownId::AudioMatrix(AudioMatrixSlot::Cue).index()
        );
        rt.try_click(&row_key).unwrap();
        rt.frame(FRAME);
        assert_eq!(rt.state.dropdown_open(), None);
        assert!(rt.state.audio_settings_editor().is_some());
        assert_ne!(
            rt.state
                .audio_settings_editor()
                .unwrap()
                .device_caption(AudioMatrixSlot::Cue),
            before_caption,
            "selecting a dropdown row must update the draft selection"
        );
    }

    /// Both banners show at once and the DETECTED DRIVERS box must not be sliced by the body's
    /// scroll edge, even at 1360x720 or 1360x680.
    #[test]
    fn detected_drivers_stay_unclipped_with_both_banners() {
        const DRIVERS: [&str; 8] = [
            "Ableton Move",
            "Ableton Push",
            "Realtek ASIO",
            "Voicemeeter AUX Virtual ASIO",
            "Voicemeeter Insert Virtual ASIO",
            "Voicemeeter Potato Insert Virtual ASIO",
            "Voicemeeter VAIO3 Virtual ASIO",
            "Voicemeeter Virtual ASIO",
        ];

        fn element(rt: &rune::Runtime<State>, key: &str) -> rune::ElementInfo {
            rt.elements()
                .into_iter()
                .find(|element| element.key.as_deref() == Some(key))
                .unwrap_or_else(|| panic!("{key} is not drawn"))
        }

        fn inside(inner: [f32; 4], outer: [f32; 4]) -> bool {
            inner[0] >= outer[0] - 0.5
                && inner[1] >= outer[1] - 0.5
                && inner[0] + inner[2] <= outer[0] + outer[2] + 0.5
                && inner[1] + inner[3] <= outer[1] + outer[3] + 0.5
        }

        fn overlaps(a: [f32; 4], b: [f32; 4]) -> bool {
            a[0] < b[0] + b[2] && a[0] + a[2] > b[0] && a[1] < b[1] + b[3] && a[1] + a[3] > b[1]
        }

        for (size, allow_scroll) in [((1360.0, 720.0), false), ((1360.0, 680.0), true)] {
            let mut rt = app().headless_runtime(size, rune::Env::default());
            rt.update(|state, _| {
                state.stage_asio_probe_for_test(&DRIVERS);
                state.open_audio_settings_modal();
                state
                    .audio_settings_editor_mut()
                    .expect("audio settings modal")
                    .stage_banners_for_test();
            });
            rt.frame(FRAME);
            rt.frame(FRAME);

            let banner = element(&rt, "audio-settings-banner");
            let warning = element(&rt, "audio-settings-warning");
            assert!(
                banner.rect[2] > 0.0 && banner.rect[3] > 0.0 && banner.visible[3] > 0.0,
                "the notice banner is not drawn at {size:?}: {:?}",
                banner.rect
            );
            assert!(
                warning.rect[2] > 0.0 && warning.rect[3] > 0.0 && warning.visible[3] > 0.0,
                "the channel warning is not drawn at {size:?}: {:?}",
                warning.rect
            );

            if !inside(
                element(&rt, "audio-settings-asio-drivers").rect,
                element(&rt, "audio-settings-body").rect,
            ) {
                assert!(allow_scroll, "the drivers box needs scrolling at {size:?}");
                let [bx, by, bw, bh] = element(&rt, "audio-settings-body").rect;
                let (x, y) = (bx + bw * 0.5, by + bh * 0.5);
                rt.pointer_move(x, y);
                for _ in 0..8 {
                    rt.wheel_began();
                    rt.wheel_event(rune::WheelEvent::new(0.0, -600.0).precise(true).at(x, y));
                    for _ in 0..30 {
                        rt.frame(FRAME);
                    }
                    if inside(
                        element(&rt, "audio-settings-asio-drivers").rect,
                        element(&rt, "audio-settings-body").rect,
                    ) {
                        break;
                    }
                }
            }

            let body = element(&rt, "audio-settings-body");
            let drivers = element(&rt, "audio-settings-asio-drivers");
            let heading = element(&rt, "audio-settings-asio-drivers-title");
            let list = element(&rt, "audio-settings-asio-drivers-list");
            let warning = element(&rt, "audio-settings-warning");
            let apply = element(&rt, "audio-settings-apply");

            assert!(
                inside(drivers.rect, body.rect),
                "the drivers box {:?} lies outside the body {:?} at {size:?}",
                drivers.rect,
                body.rect
            );
            for (name, part) in [("heading", &heading), ("list", &list)] {
                let text_h = part.text_size.expect("the driver text has a measured size")[1];
                assert!(text_h > 0.0, "{name} has no text height at {size:?}");
                assert!(
                    !part.text_cut,
                    "{name} is truncated at {size:?}: {:?}",
                    part.rect
                );
                assert!(
                    part.rect[3] + 0.5 >= text_h,
                    "{name} rect {:?} is shorter than its text ({text_h}) at {size:?}",
                    part.rect
                );
                assert!(
                    part.visible[2] > 0.0 && part.visible[3] + 0.5 >= text_h,
                    "{name} is clipped at {size:?}: visible={:?} rect={:?}",
                    part.visible,
                    part.rect
                );
                assert!(
                    inside(part.rect, drivers.rect),
                    "{name} {:?} lies outside the drivers box {:?} at {size:?}",
                    part.rect,
                    drivers.rect
                );
            }
            assert!(
                !overlaps(drivers.rect, warning.rect),
                "the drivers box {:?} overlaps the warning {:?} at {size:?}",
                drivers.rect,
                warning.rect
            );
            assert!(
                !overlaps(drivers.rect, apply.rect),
                "the drivers box {:?} overlaps APPLY {:?} at {size:?}",
                drivers.rect,
                apply.rect
            );
        }
    }
}
