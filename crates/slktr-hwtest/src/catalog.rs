//! The tests. This is their only source: the terminal, MCP and the documentation all read it.

use crate::model::{Action, Audience, Check, Group, Need, Step, StepKind, TestDef, YesNo, t};
use slktr_ipc::protocol::{DeckId, DvsMode, IsolatorMode};

pub static TESTS: &[TestDef] = &[
    TestDef {
        id: "A1",
        group: Group::Audio,
        audience: Audience::Windows,
        title: t("Sound dropouts", "Cortes de audio"),
        summary: t(
            "Checks that ten minutes of playback has no new dropouts, then tries a small sound buffer to see the dropout count rise.",
            "Comprueba que diez minutos de reproducción no dan cortes nuevos y luego prueba un búfer de audio pequeño para ver subir el contador de cortes.",
        ),
        added_in: "0.2.2 Phase 1",
        minutes: 14,
        needs: &[Need::AsioOutput],
        steps: &[
            Step {
                text: t(
                    "Choose your ASIO driver in Settings -> Audio Routing.",
                    "Elige tu driver ASIO en Ajustes -> Ruteo de audio.",
                ),
                expected: t("The ASIO driver is chosen.", "El driver ASIO está elegido."),
                kind: StepKind::Do,
                help: &[
                    t(
                        "Open Settings -> Audio Routing.",
                        "Abre Ajustes -> Ruteo de audio.",
                    ),
                    t(
                        "Choose your ASIO driver by its name.",
                        "Elige tu driver ASIO por su nombre.",
                    ),
                    t("Click APPLY.", "Haz clic en APLICAR."),
                ],
            },
            Step {
                text: t(
                    "Play a track on Deck A.",
                    "Reproduce una pista en el plato A.",
                ),
                expected: t("Deck A is playing.", "El plato A está sonando."),
                kind: StepKind::Check(Check::DeckPlaying(DeckId::A)),
                help: &[
                    t(
                        "Load a track on Deck A and press PLAY.",
                        "Carga una pista en el plato A y pulsa PLAY.",
                    ),
                    t(
                        "Check that the track is not paused.",
                        "Comprueba que la pista no está en pausa.",
                    ),
                    t(
                        "Stop waiting if the track does not play.",
                        "Deja de esperar si la pista no suena.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Leave the track playing for ten minutes. Do not use the computer for anything heavy.",
                    "Deja la pista sonando diez minutos. No uses la computadora para nada pesado.",
                ),
                expected: t(
                    "No new dropouts are counted in ten minutes.",
                    "No se cuentan cortes nuevos en diez minutos.",
                ),
                kind: StepKind::Check(Check::NoNewDropouts { minutes: 10 }),
                help: &[
                    t(
                        "Keep Deck A playing the whole time.",
                        "Mantén el plato A sonando todo el tiempo.",
                    ),
                    t(
                        "Start this step again if the deck stops.",
                        "Empieza este paso de nuevo si el plato se para.",
                    ),
                    t(
                        "Stop waiting if you need to change something.",
                        "Deja de esperar si necesitas cambiar algo.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Pause Deck A. SLKTR cannot change the sound buffer while a deck plays.",
                    "Pon en pausa el plato A. SLKTR no puede cambiar el búfer de audio mientras suena un plato.",
                ),
                expected: t("Deck A is paused.", "El plato A está en pausa."),
                kind: StepKind::Do,
                help: &[
                    t(
                        "Click PLAY on Deck A so it stops.",
                        "Haz clic en PLAY en el plato A para que se pare.",
                    ),
                    t(
                        "Set a LIVE deck to FILE.",
                        "Pon en FILE el plato que esté en LIVE.",
                    ),
                ],
            },
            Step {
                text: t(
                    "SLKTR will set the smallest sound buffer your interface supports. It puts your normal buffer back at the end of the test.",
                    "SLKTR pondrá el búfer de audio más pequeño que admita tu interfaz. Al final de la prueba, vuelve a poner tu búfer normal.",
                ),
                expected: t(
                    "SLKTR sets a small sound buffer, with your agreement.",
                    "SLKTR pone un búfer de audio pequeño, con tu permiso.",
                ),
                kind: StepKind::Change(Action::SmallBuffer),
                help: &[
                    t(
                        "Say yes only when nobody else is listening.",
                        "Di que sí solo cuando nadie más esté escuchando.",
                    ),
                    t(
                        "Pause both decks first.",
                        "Primero pon en pausa los dos platos.",
                    ),
                    t(
                        "Check the sound buffer size in Settings -> Audio Routing.",
                        "Comprueba el tamaño del búfer de audio en Ajustes -> Ruteo de audio.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Play Deck A again. Then keep the computer busy until you hear a dropout or a gap. For example, start a video export.",
                    "Reproduce el plato A de nuevo. Luego mantén ocupada la computadora hasta que oigas un corte o un hueco. Por ejemplo, empieza a exportar un vídeo.",
                ),
                expected: t(
                    "The dropout count rises when you hear a dropout.",
                    "El contador de cortes sube cuando oyes un corte.",
                ),
                kind: StepKind::Check(Check::NewDropouts),
                help: &[
                    t("Keep Deck A playing.", "Mantén el plato A sonando."),
                    t(
                        "Start a video export or another heavy program.",
                        "Empieza a exportar un vídeo o abre otro programa pesado.",
                    ),
                    t(
                        "Stop waiting if the count does not rise.",
                        "Deja de esperar si el contador no sube.",
                    ),
                ],
            },
            Step {
                text: t("Think back to the last step.", "Piensa en el último paso."),
                expected: t("You heard a dropout.", "Oíste un corte."),
                kind: StepKind::Ask {
                    question: t("Did you hear a dropout?", "¿Oíste un corte?"),
                    good: YesNo::Yes,
                },
                help: &[
                    t(
                        "Listen on speakers you can hear well.",
                        "Escucha en altavoces que oigas bien.",
                    ),
                    t(
                        "Turn the speakers up a little before you start.",
                        "Sube un poco los altavoces antes de empezar.",
                    ),
                    t(
                        "Try again if you are not sure.",
                        "Vuelve a probar si no estás seguro.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Pause Deck A again. SLKTR cannot change the sound buffer while a deck plays.",
                    "Pon en pausa el plato A otra vez. SLKTR no puede cambiar el búfer de audio mientras suena un plato.",
                ),
                expected: t("Deck A is paused.", "El plato A está en pausa."),
                kind: StepKind::Do,
                help: &[
                    t(
                        "Click PLAY on Deck A so it stops.",
                        "Haz clic en PLAY en el plato A para que se pare.",
                    ),
                    t(
                        "Set a LIVE deck to FILE.",
                        "Pon en FILE el plato que esté en LIVE.",
                    ),
                ],
            },
            Step {
                text: t(
                    "SLKTR will put your normal sound buffer back.",
                    "SLKTR volverá a poner tu búfer de audio normal.",
                ),
                expected: t(
                    "Your normal sound buffer is back.",
                    "Tu búfer de audio normal ha vuelto.",
                ),
                kind: StepKind::Change(Action::NormalBuffer),
                help: &[
                    t(
                        "Say yes so your normal buffer returns.",
                        "Di que sí para que vuelva tu búfer normal.",
                    ),
                    t(
                        "Check the sound buffer size in Settings -> Audio Routing.",
                        "Comprueba el tamaño del búfer de audio en Ajustes -> Ruteo de audio.",
                    ),
                    t(
                        "If it says no, put your buffer back in Settings -> Audio Routing.",
                        "Si dice que no, vuelve a poner tu búfer en Ajustes -> Ruteo de audio.",
                    ),
                ],
            },
        ],
    },
    TestDef {
        id: "A2",
        group: Group::Audio,
        audience: Audience::Everyone,
        title: t(
            "Headphones with the volume down",
            "Auriculares con el volumen bajado",
        ),
        summary: t(
            "Checks that headphones still play a deck whose volume fader is at the bottom, while the speakers stay silent.",
            "Comprueba que los auriculares siguen reproduciendo un plato con el fader de volumen abajo del todo, mientras los altavoces están en silencio.",
        ),
        added_in: "0.2.2 Phase 1",
        minutes: 3,
        needs: &[Need::Headphones],
        steps: &[
            Step {
                text: t(
                    "Turn on Deck A's headphone button (the two headphone signs beside CUE MIX).",
                    "Activa el botón de auriculares del plato A (los dos iconos de auriculares junto a CUE MIX).",
                ),
                expected: t(
                    "Deck A is in the headphones.",
                    "El plato A está en los auriculares.",
                ),
                kind: StepKind::Check(Check::HeadphoneCueOn(DeckId::A)),
                help: &[
                    t(
                        "Click the headphone sign on the left, beside CUE MIX.",
                        "Haz clic en el icono de auriculares de la izquierda, junto a CUE MIX.",
                    ),
                    t(
                        "Turn CUE MIX to the left to hear more of the deck.",
                        "Gira CUE MIX a la izquierda para oír más el plato.",
                    ),
                    t(
                        "Check that your headphone output is chosen in Settings -> Audio Routing.",
                        "Comprueba que tu salida de auriculares está elegida en Ajustes -> Ruteo de audio.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Play a track on Deck A.",
                    "Reproduce una pista en el plato A.",
                ),
                expected: t("Deck A is playing.", "El plato A está sonando."),
                kind: StepKind::Check(Check::DeckPlaying(DeckId::A)),
                help: &[
                    t(
                        "Load a track on Deck A and press PLAY.",
                        "Carga una pista en el plato A y pulsa PLAY.",
                    ),
                    t(
                        "Check that Deck A is not paused.",
                        "Comprueba que el plato A no está en pausa.",
                    ),
                    t(
                        "Stop waiting if the track does not play.",
                        "Deja de esperar si la pista no suena.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Pull A VOL all the way down. It is a tall volume fader. Press Tab to close the library if you do not see it.",
                    "Baja A VOL del todo. Es un fader de volumen largo. Pulsa Tab para cerrar la biblioteca si no lo ves.",
                ),
                expected: t(
                    "A VOL is at the bottom, so Deck A is silent.",
                    "A VOL está abajo del todo, así que el plato A está en silencio.",
                ),
                kind: StepKind::Check(Check::VolumeSilent(DeckId::A)),
                help: &[
                    t(
                        "Press Tab to close the library and show the tall volume faders.",
                        "Pulsa Tab para cerrar la biblioteca y ver los faders de volumen largos.",
                    ),
                    t(
                        "Pull the A VOL fader to the bottom.",
                        "Baja el fader A VOL hasta abajo del todo.",
                    ),
                    t(
                        "Check that GAIN | VOL is not hiding the volume.",
                        "Comprueba que GAIN | VOL no está ocultando el volumen.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Listen to the speakers while Deck A plays with A VOL at the bottom.",
                    "Escucha los altavoces mientras suena el plato A con A VOL abajo del todo.",
                ),
                expected: t(
                    "The speakers are silent.",
                    "Los altavoces están en silencio.",
                ),
                kind: StepKind::Ask {
                    question: t(
                        "Are the speakers silent, with no new echo or reverb from Deck A?",
                        "¿Están en silencio los altavoces, sin eco ni reverb nuevos del plato A?",
                    ),
                    good: YesNo::Yes,
                },
                help: &[
                    t(
                        "Turn the speakers up a little to check for any sound.",
                        "Sube un poco los altavoces para comprobar si se oye algo.",
                    ),
                    t(
                        "Wait for old echo or reverb to fade away.",
                        "Espera a que se apague el eco o la reverb de antes.",
                    ),
                    t(
                        "Check that you pulled the right fader.",
                        "Comprueba que bajaste el fader correcto.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Listen in the headphones while Deck A plays with A VOL at the bottom.",
                    "Escucha en los auriculares mientras suena el plato A con A VOL abajo del todo.",
                ),
                expected: t(
                    "Deck A plays in the headphones.",
                    "El plato A suena en los auriculares.",
                ),
                kind: StepKind::Ask {
                    question: t(
                        "Do the headphones still play Deck A?",
                        "¿Los auriculares siguen reproduciendo el plato A?",
                    ),
                    good: YesNo::Yes,
                },
                help: &[
                    t("Turn PHONES up a little.", "Sube un poco PHONES."),
                    t("Turn CUE MIX to the left.", "Gira CUE MIX a la izquierda."),
                    t(
                        "Check that Deck A's headphone button is on.",
                        "Comprueba que el botón de auriculares del plato A está activado.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Turn the knob at the top right of Deck A. The GAIN | VOL switch under it must be on GAIN.",
                    "Gira la perilla de arriba a la derecha del plato A. El interruptor GAIN | VOL que está debajo debe estar en GAIN.",
                ),
                expected: t(
                    "GAIN moves by at least 3 dB while A VOL stays at the bottom.",
                    "GAIN se mueve al menos 3 dB mientras A VOL sigue abajo del todo.",
                ),
                kind: StepKind::Check(Check::GainMoves(DeckId::A)),
                help: &[
                    t(
                        "Click GAIN | VOL so it shows GAIN.",
                        "Haz clic en GAIN | VOL para que muestre GAIN.",
                    ),
                    t(
                        "Turn the knob slowly to the left or right.",
                        "Gira la perilla despacio a la izquierda o a la derecha.",
                    ),
                    t("Keep A VOL at the bottom.", "Mantén A VOL abajo del todo."),
                ],
            },
            Step {
                text: t(
                    "Listen in the headphones while you move GAIN.",
                    "Escucha en los auriculares mientras mueves GAIN.",
                ),
                expected: t(
                    "The headphones get louder or quieter when GAIN moves.",
                    "Los auriculares suenan más fuerte o más bajo cuando se mueve GAIN.",
                ),
                kind: StepKind::Ask {
                    question: t(
                        "Does the headphone level change when you move GAIN?",
                        "¿Cambia el volumen de los auriculares cuando mueves GAIN?",
                    ),
                    good: YesNo::Yes,
                },
                help: &[
                    t("Turn PHONES up a little.", "Sube un poco PHONES."),
                    t(
                        "Turn the GAIN knob by more than 3 dB.",
                        "Gira la perilla GAIN más de 3 dB.",
                    ),
                    t(
                        "Check that you turned the GAIN knob, not the volume.",
                        "Comprueba que giraste la perilla GAIN, no la del volumen.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Turn on Deck B's headphone button (the same signs beside CUE MIX) and play a track on Deck B.",
                    "Activa el botón de auriculares del plato B (los mismos iconos junto a CUE MIX) y reproduce una pista en el plato B.",
                ),
                expected: t(
                    "Deck B is playing in the headphones.",
                    "El plato B está sonando en los auriculares.",
                ),
                kind: StepKind::Check(Check::DeckPlaying(DeckId::B)),
                help: &[
                    t(
                        "Load a track on Deck B and press PLAY.",
                        "Carga una pista en el plato B y pulsa PLAY.",
                    ),
                    t(
                        "Click the headphone sign on the right, beside CUE MIX.",
                        "Haz clic en el icono de auriculares de la derecha, junto a CUE MIX.",
                    ),
                    t(
                        "Turn CUE MIX towards the middle to hear both decks.",
                        "Gira CUE MIX hacia el centro para oír los dos platos.",
                    ),
                ],
            },
            Step {
                text: t("Pull B VOL all the way down.", "Baja B VOL del todo."),
                expected: t(
                    "B VOL is at the bottom, so Deck B is silent.",
                    "B VOL está abajo del todo, así que el plato B está en silencio.",
                ),
                kind: StepKind::Check(Check::VolumeSilent(DeckId::B)),
                help: &[
                    t(
                        "Press Tab to show the tall volume faders.",
                        "Pulsa Tab para ver los faders de volumen largos.",
                    ),
                    t(
                        "Pull the B VOL fader to the bottom.",
                        "Baja el fader B VOL hasta abajo del todo.",
                    ),
                    t("Keep Deck B playing.", "Mantén el plato B sonando."),
                ],
            },
            Step {
                text: t(
                    "Listen to the speakers and the headphones with B VOL at the bottom.",
                    "Escucha los altavoces y los auriculares con B VOL abajo del todo.",
                ),
                expected: t(
                    "The speakers are silent and Deck B plays in the headphones.",
                    "Los altavoces están en silencio y el plato B suena en los auriculares.",
                ),
                kind: StepKind::Ask {
                    question: t(
                        "Are the speakers silent, and do the headphones still play Deck B?",
                        "¿Están en silencio los altavoces, y los auriculares siguen reproduciendo el plato B?",
                    ),
                    good: YesNo::Yes,
                },
                help: &[
                    t(
                        "Check that B VOL is at the bottom.",
                        "Comprueba que B VOL está abajo del todo.",
                    ),
                    t("Turn PHONES up a little.", "Sube un poco PHONES."),
                    t(
                        "Check that Deck B's headphone button is on.",
                        "Comprueba que el botón de auriculares del plato B está activado.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Double-click A VOL, B VOL and GAIN to put them back to 0 dB.",
                    "Haz doble clic en A VOL, B VOL y GAIN para volver a ponerlos en 0 dB.",
                ),
                expected: t(
                    "The volumes and GAIN are at 0 dB.",
                    "Los volúmenes y GAIN están en 0 dB.",
                ),
                kind: StepKind::Do,
                help: &[
                    t(
                        "Double-click each control once.",
                        "Haz doble clic una vez en cada control.",
                    ),
                    t(
                        "A yellow VOL on a deck means its volume is still down.",
                        "Un VOL amarillo en un plato indica que su volumen sigue bajado.",
                    ),
                ],
            },
        ],
    },
    TestDef {
        id: "A3",
        group: Group::Audio,
        audience: Audience::Everyone,
        title: t("Changing the isolator mode", "Cambio del modo del aislador"),
        summary: t(
            "Changes the isolator mode while a track plays and asks whether you hear a click or a gap.",
            "Cambia el modo del aislador mientras suena una pista y pregunta si oyes un clic o un hueco.",
        ),
        added_in: "0.2.2 Phase 1",
        minutes: 2,
        needs: &[],
        steps: &[
            Step {
                text: t(
                    "Play a track with steady bass on Deck A. Keep the speakers low.",
                    "Reproduce en el plato A una pista con un bajo constante. Mantén los altavoces bajos.",
                ),
                expected: t("Deck A is playing.", "El plato A está sonando."),
                kind: StepKind::Check(Check::DeckPlaying(DeckId::A)),
                help: &[
                    t(
                        "Choose a track with steady bass.",
                        "Elige una pista con un bajo constante.",
                    ),
                    t(
                        "Load it on Deck A and press PLAY.",
                        "Cárgala en el plato A y pulsa PLAY.",
                    ),
                    t(
                        "Turn your speakers down before you start.",
                        "Baja los altavoces antes de empezar.",
                    ),
                ],
            },
            Step {
                text: t(
                    "SLKTR will change the isolator mode three times, two seconds apart. Listen for a click or a gap. Your own mode comes back afterwards.",
                    "SLKTR cambiará el modo del aislador tres veces, cada dos segundos. Escucha si hay un clic o un hueco. Después vuelve tu modo.",
                ),
                expected: t(
                    "The isolator switches between Club, Standard and Sound System, then returns to your mode.",
                    "El aislador cambia entre Club, Standard y Sound System y luego vuelve a tu modo.",
                ),
                kind: StepKind::Change(Action::IsolatorSweep),
                help: &[
                    t(
                        "Say yes so SLKTR can change the mode.",
                        "Di que sí para que SLKTR pueda cambiar el modo.",
                    ),
                    t("Keep the track playing.", "Mantén la pista sonando."),
                    t(
                        "Your own isolator mode comes back at the end.",
                        "Tu propio modo del aislador vuelve al final.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Think of the changes you just heard. Choose again to hear them once more.",
                    "Piensa en los cambios que acabas de oír. Elige de nuevo para oírlos otra vez.",
                ),
                expected: t(
                    "No click or gap is heard.",
                    "No se oye ningún clic ni hueco.",
                ),
                kind: StepKind::Ask {
                    question: t(
                        "Did you hear a click or a gap when it changed?",
                        "¿Oíste un clic o un hueco cuando cambió?",
                    ),
                    good: YesNo::No,
                },
                help: &[
                    t(
                        "Turn the speakers up a little and try again.",
                        "Sube un poco los altavoces y vuelve a probar.",
                    ),
                    t(
                        "Use a track with steady bass, not silence.",
                        "Usa una pista con un bajo constante, no silencio.",
                    ),
                    t(
                        "Check your cables for a loose connection.",
                        "Comprueba que no haya ningún cable flojo.",
                    ),
                ],
            },
        ],
    },
    TestDef {
        id: "A4",
        group: Group::Audio,
        audience: Audience::Everyone,
        title: t("Double-click on VOL", "Doble clic en VOL"),
        summary: t(
            "Checks that a double-click on VOL brings a silent deck back to 0 dB, and asks if the jump is acceptable.",
            "Comprueba que un doble clic en VOL devuelve a 0 dB un plato en silencio, y pregunta si el salto es aceptable.",
        ),
        added_in: "0.2.2 Phase 1",
        minutes: 2,
        needs: &[],
        steps: &[
            Step {
                text: t(
                    "Play a track on Deck A.",
                    "Reproduce una pista en el plato A.",
                ),
                expected: t("Deck A is playing.", "El plato A está sonando."),
                kind: StepKind::Check(Check::DeckPlaying(DeckId::A)),
                help: &[
                    t(
                        "Load a track on Deck A and press PLAY.",
                        "Carga una pista en el plato A y pulsa PLAY.",
                    ),
                    t(
                        "Check that Deck A is not paused.",
                        "Comprueba que el plato A no está en pausa.",
                    ),
                    t(
                        "Stop waiting if the track does not play.",
                        "Deja de esperar si la pista no suena.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Click GAIN | VOL (the switch under the knob at the top right of the deck) so it shows VOL.",
                    "Haz clic en GAIN | VOL (el interruptor bajo la perilla de arriba a la derecha del plato) para que muestre VOL.",
                ),
                expected: t(
                    "The deck shows VOL, not GAIN.",
                    "El plato muestra VOL, no GAIN.",
                ),
                kind: StepKind::Do,
                help: &[
                    t(
                        "Click GAIN | VOL at the top right of Deck A.",
                        "Haz clic en GAIN | VOL, arriba a la derecha del plato A.",
                    ),
                    t("Check that it shows VOL.", "Comprueba que muestra VOL."),
                    t(
                        "Press Tab to see the volume fader if you prefer.",
                        "Si lo prefieres, pulsa Tab para ver el fader de volumen.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Turn the knob at the top right of the deck all the way left.",
                    "Gira del todo a la izquierda la perilla de arriba a la derecha del plato.",
                ),
                expected: t(
                    "The deck volume is at the bottom and silent.",
                    "El volumen del plato está al mínimo y en silencio.",
                ),
                kind: StepKind::Check(Check::VolumeSilent(DeckId::A)),
                help: &[
                    t(
                        "Turn the knob at the top right all the way left.",
                        "Gira del todo a la izquierda la perilla de arriba a la derecha.",
                    ),
                    t(
                        "Check that GAIN | VOL shows VOL.",
                        "Comprueba que GAIN | VOL muestra VOL.",
                    ),
                    t(
                        "Press Tab to see the volume fader if you prefer.",
                        "Si lo prefieres, pulsa Tab para ver el fader de volumen.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Double-click VOL on the deck.",
                    "Haz doble clic en VOL en el plato.",
                ),
                expected: t("The volume returns to 0 dB.", "El volumen vuelve a 0 dB."),
                kind: StepKind::Check(Check::VolumeBackToNormal(DeckId::A)),
                help: &[
                    t(
                        "Double-click the word VOL on the deck.",
                        "Haz doble clic en la palabra VOL del plato.",
                    ),
                    t(
                        "Check that GAIN | VOL shows VOL.",
                        "Comprueba que GAIN | VOL muestra VOL.",
                    ),
                    t(
                        "Try again if the volume does not return.",
                        "Vuelve a probar si el volumen no vuelve.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Listen to the jump in level when the volume returns to 0 dB.",
                    "Escucha el salto de volumen cuando vuelve a 0 dB.",
                ),
                expected: t(
                    "The jump in level is acceptable.",
                    "El salto de volumen es aceptable.",
                ),
                kind: StepKind::Ask {
                    question: t(
                        "Is the jump in level acceptable on your speakers?",
                        "¿Es aceptable el salto de volumen en tus altavoces?",
                    ),
                    good: YesNo::Yes,
                },
                help: &[
                    t(
                        "Keep the speakers low for this test.",
                        "Mantén los altavoces bajos durante esta prueba.",
                    ),
                    t(
                        "Try it again to hear the jump once more.",
                        "Vuelve a probar para oír el salto otra vez.",
                    ),
                    t(
                        "Stop if the jump is too loud for your speakers.",
                        "Para si el salto es demasiado fuerte para tus altavoces.",
                    ),
                ],
            },
        ],
    },
    TestDef {
        id: "A5",
        group: Group::Audio,
        audience: Audience::Everyone,
        title: t("Splitter cable", "Cable divisor"),
        summary: t(
            "Checks that a stereo splitter cable puts the main mix in one ear and the cued deck in the other.",
            "Comprueba que un cable divisor estéreo pone la mezcla principal en un oído y el plato en preescucha en el otro.",
        ),
        added_in: "0.2.0",
        minutes: 2,
        needs: &[Need::SplitterCable],
        steps: &[
            Step {
                text: t(
                    "Connect a splitter cable to one stereo output.",
                    "Conecta un cable divisor a una salida estéreo.",
                ),
                expected: t(
                    "The splitter cable is connected.",
                    "El cable divisor está conectado.",
                ),
                kind: StepKind::Do,
                help: &[
                    t(
                        "Use a stereo splitter cable from one output to two mono plugs.",
                        "Usa un cable divisor estéreo que vaya de una salida a dos clavijas mono.",
                    ),
                    t(
                        "Check that both plugs sit fully in the sockets.",
                        "Comprueba que las dos clavijas están metidas hasta el fondo.",
                    ),
                    t(
                        "Choose that output for your headphones in Settings -> Audio Routing.",
                        "Elige esa salida para tus auriculares en Ajustes -> Ruteo de audio.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Turn on SPLIT (at the bottom of the mixer, under CUE MIX).",
                    "Activa SPLIT (en la parte de abajo del mezclador, bajo CUE MIX).",
                ),
                expected: t("SPLIT is on.", "SPLIT está activado."),
                kind: StepKind::Check(Check::SplitOn),
                help: &[
                    t(
                        "Look at the bottom of the mixer, under CUE MIX.",
                        "Mira la parte de abajo del mezclador, bajo CUE MIX.",
                    ),
                    t(
                        "Click SPLIT so it lights up.",
                        "Haz clic en SPLIT para que se ilumine.",
                    ),
                    t(
                        "Choose OFF / SPLIT for your headphone outputs in Settings -> Audio Routing.",
                        "Elige Desactivado / dividido para tus salidas de auriculares en Ajustes -> Ruteo de audio.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Turn on Deck A's headphone button (the two headphone signs beside CUE MIX).",
                    "Activa el botón de auriculares del plato A (los dos iconos de auriculares junto a CUE MIX).",
                ),
                expected: t(
                    "Deck A is in the headphones.",
                    "El plato A está en los auriculares.",
                ),
                kind: StepKind::Check(Check::HeadphoneCueOn(DeckId::A)),
                help: &[
                    t(
                        "Click the headphone sign on the left, beside CUE MIX.",
                        "Haz clic en el icono de auriculares de la izquierda, junto a CUE MIX.",
                    ),
                    t("Turn CUE MIX to the left.", "Gira CUE MIX a la izquierda."),
                    t(
                        "Check that your headphone output is chosen.",
                        "Comprueba que tu salida de auriculares está elegida.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Play a track on Deck A.",
                    "Reproduce una pista en el plato A.",
                ),
                expected: t("Deck A is playing.", "El plato A está sonando."),
                kind: StepKind::Check(Check::DeckPlaying(DeckId::A)),
                help: &[
                    t(
                        "Load a track on Deck A and press PLAY.",
                        "Carga una pista en el plato A y pulsa PLAY.",
                    ),
                    t("Turn A VOL up on Deck A.", "Sube A VOL en el plato A."),
                    t(
                        "Check that the crossfader is not fully on Deck B.",
                        "Comprueba que el crossfader no está del todo en el plato B.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Play a track on Deck B.",
                    "Reproduce una pista en el plato B.",
                ),
                expected: t("Deck B is playing.", "El plato B está sonando."),
                kind: StepKind::Check(Check::DeckPlaying(DeckId::B)),
                help: &[
                    t(
                        "Load a track on Deck B and press PLAY.",
                        "Carga una pista en el plato B y pulsa PLAY.",
                    ),
                    t("Turn B VOL up on Deck B.", "Sube B VOL en el plato B."),
                    t(
                        "Check that the crossfader is not fully on Deck A.",
                        "Comprueba que el crossfader no está del todo en el plato A.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Listen in the left and right ears.",
                    "Escucha con el oído izquierdo y el derecho.",
                ),
                expected: t(
                    "The main mix is on the left and the cue is on the right.",
                    "La mezcla principal está a la izquierda y la preescucha a la derecha.",
                ),
                kind: StepKind::Ask {
                    question: t(
                        "Is the main mix in the left ear and the cued deck in the right ear?",
                        "¿Suena la mezcla principal en el oído izquierdo y el plato en preescucha en el derecho?",
                    ),
                    good: YesNo::Yes,
                },
                help: &[
                    t(
                        "Check that SPLIT is on.",
                        "Comprueba que SPLIT está activado.",
                    ),
                    t(
                        "Check that only Deck A's headphone button is on.",
                        "Comprueba que solo el botón de auriculares del plato A está activado.",
                    ),
                    t(
                        "Try the plugs the other way round if the sides are swapped.",
                        "Prueba a cambiar las clavijas entre sí si los lados están al revés.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Turn SPLIT off again, unless you always use a splitter cable.",
                    "Vuelve a desactivar SPLIT, salvo que siempre uses un cable divisor.",
                ),
                expected: t(
                    "SPLIT is the way you normally use it.",
                    "SPLIT está como lo usas normalmente.",
                ),
                kind: StepKind::Do,
                help: &[t(
                    "SPLIT is at the bottom of the mixer, under CUE MIX.",
                    "SPLIT está en la parte de abajo del mezclador, bajo CUE MIX.",
                )],
            },
        ],
    },
    TestDef {
        id: "A6",
        group: Group::Audio,
        audience: Audience::Windows,
        title: t(
            "Dropouts on a chosen output",
            "Cortes de audio en una salida elegida",
        ),
        summary: t(
            "Plays a track through a chosen Windows output for ten minutes, then makes the computer busy until the dropout count rises.",
            "Reproduce una pista por una salida de Windows elegida durante diez minutos y luego mantiene ocupada la computadora hasta que suba el contador de cortes.",
        ),
        added_in: "0.2.2 Phase 4",
        minutes: 14,
        needs: &[Need::ChosenOutput],
        steps: &[
            Step {
                text: t(
                    "Choose your normal Windows output by its name in Settings -> Audio Routing, not System Default.",
                    "Elige tu salida normal de Windows por su nombre en Ajustes -> Ruteo de audio, no Predeterminado del sistema.",
                ),
                expected: t(
                    "The chosen output is in use.",
                    "La salida elegida está en uso.",
                ),
                kind: StepKind::Do,
                help: &[
                    t(
                        "Open Settings -> Audio Routing.",
                        "Abre Ajustes -> Ruteo de audio.",
                    ),
                    t(
                        "Choose the output by its name, not System Default.",
                        "Elige la salida por su nombre, no Predeterminado del sistema.",
                    ),
                    t("Click APPLY.", "Haz clic en APLICAR."),
                ],
            },
            Step {
                text: t(
                    "Play a track on Deck A.",
                    "Reproduce una pista en el plato A.",
                ),
                expected: t(
                    "Deck A is playing through the chosen output.",
                    "El plato A está sonando por la salida elegida.",
                ),
                kind: StepKind::Check(Check::DeckPlaying(DeckId::A)),
                help: &[
                    t(
                        "Load a track on Deck A and press PLAY.",
                        "Carga una pista en el plato A y pulsa PLAY.",
                    ),
                    t(
                        "Check that the chosen output is in use.",
                        "Comprueba que la salida elegida está en uso.",
                    ),
                    t(
                        "Listen on speakers you can hear well.",
                        "Escucha en altavoces que oigas bien.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Leave the track playing for ten minutes. Listen on speakers you can hear well.",
                    "Deja la pista sonando diez minutos. Escucha en altavoces que oigas bien.",
                ),
                expected: t(
                    "No new dropouts are counted in ten minutes.",
                    "No se cuentan cortes nuevos en diez minutos.",
                ),
                kind: StepKind::Check(Check::NoNewDropouts { minutes: 10 }),
                help: &[
                    t(
                        "Keep Deck A playing the whole time.",
                        "Mantén el plato A sonando todo el tiempo.",
                    ),
                    t(
                        "Start this step again if the deck stops.",
                        "Empieza este paso de nuevo si el plato se para.",
                    ),
                    t(
                        "Stop waiting if you need to change something.",
                        "Deja de esperar si necesitas cambiar algo.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Make the computer busy until you hear a dropout. For example, start a video export or open many programs.",
                    "Mantén ocupada la computadora hasta que oigas un corte. Por ejemplo, empieza a exportar un vídeo o abre muchos programas.",
                ),
                expected: t(
                    "The dropout count rises when you hear a dropout.",
                    "El contador de cortes sube cuando oyes un corte.",
                ),
                kind: StepKind::Check(Check::NewDropouts),
                help: &[
                    t("Keep Deck A playing.", "Mantén el plato A sonando."),
                    t(
                        "Start a video export or another heavy program.",
                        "Empieza a exportar un vídeo o abre otro programa pesado.",
                    ),
                    t(
                        "Stop waiting if the count does not rise.",
                        "Deja de esperar si el contador no sube.",
                    ),
                ],
            },
            Step {
                text: t("Think back to the last step.", "Piensa en el último paso."),
                expected: t("You heard a dropout.", "Oíste un corte."),
                kind: StepKind::Ask {
                    question: t("Did you hear a dropout?", "¿Oíste un corte?"),
                    good: YesNo::Yes,
                },
                help: &[
                    t(
                        "Listen on speakers you can hear well.",
                        "Escucha en altavoces que oigas bien.",
                    ),
                    t(
                        "Turn the speakers up a little before you start.",
                        "Sube un poco los altavoces antes de empezar.",
                    ),
                    t(
                        "Try again if you are not sure.",
                        "Vuelve a probar si no estás seguro.",
                    ),
                ],
            },
        ],
    },
    TestDef {
        id: "A7",
        group: Group::Audio,
        audience: Audience::Windows,
        title: t(
            "Dropouts on System Default",
            "Cortes en la salida predeterminada",
        ),
        summary: t(
            "Plays a track through System Default for ten minutes while you use the computer normally. The count is a minimum.",
            "Reproduce una pista por la salida predeterminada del sistema durante diez minutos mientras usas la computadora con normalidad. El recuento es un mínimo.",
        ),
        added_in: "0.2.2 Phase 4",
        minutes: 12,
        needs: &[Need::DefaultOutput],
        steps: &[
            Step {
                text: t(
                    "Close builds and other heavy programs first.",
                    "Primero cierra las compilaciones de código y otros programas pesados.",
                ),
                expected: t(
                    "Builds, exports and other heavy programs are closed.",
                    "Las compilaciones de código, las exportaciones y otros programas pesados están cerrados.",
                ),
                kind: StepKind::Do,
                help: &[
                    t(
                        "Close builds and other heavy programs first.",
                        "Primero cierra las compilaciones de código y otros programas pesados.",
                    ),
                    t(
                        "Close video exports and large downloads.",
                        "Cierra las exportaciones de vídeo y las descargas grandes.",
                    ),
                    t(
                        "Leave only the programs you normally use.",
                        "Deja solo los programas que usas normalmente.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Choose System Default as the sound output (MAIN / MASTER OUT in Settings -> Audio Routing).",
                    "Elige Predeterminado del sistema como salida de audio (MAIN / MASTER OUT en Ajustes -> Ruteo de audio).",
                ),
                expected: t(
                    "System Default is the sound output.",
                    "Predeterminado del sistema es la salida de audio.",
                ),
                kind: StepKind::Do,
                help: &[
                    t(
                        "Open Settings -> Audio Routing.",
                        "Abre Ajustes -> Ruteo de audio.",
                    ),
                    t(
                        "Choose System Default.",
                        "Elige Predeterminado del sistema.",
                    ),
                    t("Click APPLY.", "Haz clic en APLICAR."),
                ],
            },
            Step {
                text: t(
                    "Play a track on Deck A.",
                    "Reproduce una pista en el plato A.",
                ),
                expected: t(
                    "Deck A is playing through System Default.",
                    "El plato A está sonando por la salida predeterminada del sistema.",
                ),
                kind: StepKind::Check(Check::DeckPlaying(DeckId::A)),
                help: &[
                    t(
                        "Load a track on Deck A and press PLAY.",
                        "Carga una pista en el plato A y pulsa PLAY.",
                    ),
                    t(
                        "Check that System Default is the sound output.",
                        "Comprueba que Predeterminado del sistema es la salida de audio.",
                    ),
                    t(
                        "Listen on speakers you can hear well.",
                        "Escucha en altavoces que oigas bien.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Use the computer normally for ten minutes while the track plays. Listen closely for clicks or gaps.",
                    "Usa la computadora con normalidad diez minutos mientras suena la pista. Escucha con atención si hay clics o huecos.",
                ),
                expected: t(
                    "No new dropouts are counted in ten minutes. The count here is a minimum.",
                    "No se cuentan cortes nuevos en diez minutos. Aquí el recuento es un mínimo.",
                ),
                kind: StepKind::Check(Check::NoNewDropouts { minutes: 10 }),
                help: &[
                    t(
                        "Close builds and other heavy programs first. The count here is a minimum: one very short gap may not be counted.",
                        "Primero cierra las compilaciones de código y otros programas pesados. Aquí el recuento es un mínimo: puede que un hueco muy breve no se cuente.",
                    ),
                    t(
                        "Keep Deck A playing the whole time.",
                        "Mantén el plato A sonando todo el tiempo.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Think back to the ten minutes.",
                    "Piensa en los diez minutos.",
                ),
                expected: t(
                    "No click or gap is heard.",
                    "No se oye ningún clic ni hueco.",
                ),
                kind: StepKind::Ask {
                    question: t(
                        "Did you hear any click or gap in the ten minutes?",
                        "¿Oíste algún clic o hueco en los diez minutos?",
                    ),
                    good: YesNo::No,
                },
                help: &[
                    t(
                        "Listen on speakers you can hear well.",
                        "Escucha en altavoces que oigas bien.",
                    ),
                    t(
                        "Keep the speakers low and the room quiet.",
                        "Mantén los altavoces bajos y la sala en silencio.",
                    ),
                    t(
                        "Try again if you are not sure.",
                        "Vuelve a probar si no estás seguro.",
                    ),
                ],
            },
        ],
    },
    TestDef {
        id: "M1",
        group: Group::Midi,
        audience: Audience::Everyone,
        title: t("Volume faders", "Faders de volumen"),
        summary: t(
            "Checks that the controller's volume faders move A VOL and B VOL from silent to 0 dB while GAIN stays still.",
            "Comprueba que los faders de volumen del controlador mueven A VOL y B VOL desde silencio hasta 0 dB mientras GAIN no se mueve.",
        ),
        added_in: "0.2.2 Phase 1",
        minutes: 3,
        needs: &[Need::Controller, Need::VolumeFaders],
        steps: &[
            Step {
                text: t(
                    "Choose GAIN on both decks. The GAIN | VOL switch is under the knob at the top right of each deck.",
                    "Elige GAIN en ambos platos. El interruptor GAIN | VOL está debajo de la perilla, arriba a la derecha de cada plato.",
                ),
                expected: t(
                    "GAIN is selected, not VOL.",
                    "Está seleccionado GAIN, no VOL.",
                ),
                kind: StepKind::Do,
                help: &[
                    t(
                        "Click GAIN | VOL on Deck A and on Deck B.",
                        "Haz clic en GAIN | VOL en el plato A y en el plato B.",
                    ),
                    t(
                        "Check that both show GAIN.",
                        "Comprueba que ambos muestran GAIN.",
                    ),
                    t(
                        "Use a track or silence; no music is needed.",
                        "Usa una pista o silencio; no hace falta música.",
                    ),
                ],
            },
            Step {
                text: t(
                    "On your controller, move the volume fader of Deck A from the bottom to the top. A VOL on screen must follow it. Press Tab to close the library if you do not see A VOL.",
                    "En tu controlador, mueve el fader de volumen del plato A de abajo arriba. A VOL en pantalla debe seguirlo. Pulsa Tab para cerrar la biblioteca si no ves A VOL.",
                ),
                expected: t(
                    "A VOL moves from silent to 0 dB and GAIN does not move.",
                    "A VOL pasa de silencio a 0 dB y GAIN no se mueve.",
                ),
                kind: StepKind::Check(Check::VolumeFaderRange(DeckId::A)),
                help: &[
                    t(
                        "Turn PICKUP off if it is on.",
                        "Desactiva PICKUP si está activado.",
                    ),
                    t(
                        "Move the fader slowly from the bottom to the top.",
                        "Mueve el fader despacio de abajo arriba.",
                    ),
                    t(
                        "Check in the MIDI row that the fader is mapped to A VOL.",
                        "Comprueba en la fila MIDI que el fader está asignado a A VOL.",
                    ),
                ],
            },
            Step {
                text: t(
                    "On your controller, move the volume fader of Deck B from the bottom to the top.",
                    "En tu controlador, mueve el fader de volumen del plato B de abajo arriba.",
                ),
                expected: t(
                    "B VOL moves from silent to 0 dB and GAIN does not move.",
                    "B VOL pasa de silencio a 0 dB y GAIN no se mueve.",
                ),
                kind: StepKind::Check(Check::VolumeFaderRange(DeckId::B)),
                help: &[
                    t(
                        "Turn PICKUP off if it is on.",
                        "Desactiva PICKUP si está activado.",
                    ),
                    t(
                        "Move the fader slowly from the bottom to the top.",
                        "Mueve el fader despacio de abajo arriba.",
                    ),
                    t(
                        "Check in the MIDI row that the fader is mapped to B VOL.",
                        "Comprueba en la fila MIDI que el fader está asignado a B VOL.",
                    ),
                ],
            },
        ],
    },
    TestDef {
        id: "M2",
        group: Group::Midi,
        audience: Audience::Everyone,
        title: t("Middle of a band knob", "Centro de una perilla de banda"),
        summary: t(
            "Checks that a sound band knob is silent at the bottom, 0 dB at its middle click, and reaches the top of each isolator mode.",
            "Comprueba que una perilla de banda de sonido da silencio abajo, 0 dB en su muesca central y llega al máximo de cada modo del aislador.",
        ),
        added_in: "0.2.2 Phase 1",
        minutes: 6,
        needs: &[Need::Controller, Need::BandKnob],
        steps: &[
            Step {
                text: t(
                    "SLKTR will set the isolator mode to Club for this test. It puts your own mode back at the end.",
                    "SLKTR pondrá el modo del aislador en Club para esta prueba. Al final vuelve a poner tu modo.",
                ),
                expected: t(
                    "The isolator mode is Club.",
                    "El modo del aislador es Club.",
                ),
                kind: StepKind::Change(Action::SetIsolator(IsolatorMode::Club)),
                help: &[
                    t(
                        "Say yes so SLKTR can change the mode.",
                        "Di que sí para que SLKTR pueda cambiar el modo.",
                    ),
                    t(
                        "Your own isolator mode comes back at the end.",
                        "Tu propio modo del aislador vuelve al final.",
                    ),
                    t(
                        "No music is needed for this test.",
                        "No hace falta música para esta prueba.",
                    ),
                ],
            },
            Step {
                text: t(
                    "On your controller, turn one sound band knob from fully left to fully right. Stop for a moment at the middle click. Do not use the lowest band (SUB). On screen, these knobs are in the mixer when FX / ISO is set to ISO.",
                    "En tu controlador, gira una perilla de banda de sonido de la izquierda del todo a la derecha del todo. Para un momento en la muesca central. No uses la banda más grave (SUB). En pantalla, estas perillas están en el mezclador cuando FX / ISO está en ISO.",
                ),
                expected: t(
                    "Fully left is silent, the middle is 0 dB, and fully right is +6 dB.",
                    "A la izquierda del todo hay silencio, en el centro 0 dB y a la derecha del todo +6 dB.",
                ),
                kind: StepKind::Check(Check::BandKnobRange(IsolatorMode::Club)),
                help: &[
                    t(
                        "Click FX / ISO in the top bar so it shows ISO.",
                        "Haz clic en FX / ISO arriba para ver ISO.",
                    ),
                    t(
                        "Turn the knob slowly through the middle click.",
                        "Gira la perilla despacio pasando por la muesca central.",
                    ),
                    t(
                        "Check in the MIDI row that a sound band knob is mapped.",
                        "Comprueba en la fila MIDI que hay una perilla de banda de sonido asignada.",
                    ),
                ],
            },
            Step {
                text: t(
                    "SLKTR will set the isolator mode to Standard.",
                    "SLKTR pondrá el modo del aislador en Standard.",
                ),
                expected: t(
                    "The isolator mode is Standard.",
                    "El modo del aislador es Standard.",
                ),
                kind: StepKind::Change(Action::SetIsolator(IsolatorMode::Standard)),
                help: &[
                    t(
                        "Say yes so SLKTR can change the mode.",
                        "Di que sí para que SLKTR pueda cambiar el modo.",
                    ),
                    t(
                        "Keep your hands off the knob for a moment.",
                        "No toques la perilla durante un momento.",
                    ),
                    t(
                        "Your own isolator mode comes back at the end.",
                        "Tu propio modo del aislador vuelve al final.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Turn the same sound band knob from fully left to fully right, stopping at the middle click.",
                    "Gira la misma perilla de banda de sonido de la izquierda del todo a la derecha del todo, parando en la muesca central.",
                ),
                expected: t(
                    "Fully left is silent, the middle is 0 dB, and fully right is +6 dB.",
                    "A la izquierda del todo hay silencio, en el centro 0 dB y a la derecha del todo +6 dB.",
                ),
                kind: StepKind::Check(Check::BandKnobRange(IsolatorMode::Standard)),
                help: &[
                    t(
                        "Turn the knob slowly through the middle click.",
                        "Gira la perilla despacio pasando por la muesca central.",
                    ),
                    t(
                        "Use the same knob as before.",
                        "Usa la misma perilla que antes.",
                    ),
                    t(
                        "Check in the MIDI row that a sound band knob is mapped.",
                        "Comprueba en la fila MIDI que hay una perilla de banda de sonido asignada.",
                    ),
                ],
            },
            Step {
                text: t(
                    "SLKTR will set the isolator mode to Sound System.",
                    "SLKTR pondrá el modo del aislador en Sound System.",
                ),
                expected: t(
                    "The isolator mode is Sound System.",
                    "El modo del aislador es Sound System.",
                ),
                kind: StepKind::Change(Action::SetIsolator(IsolatorMode::SoundSystem)),
                help: &[
                    t(
                        "Say yes so SLKTR can change the mode.",
                        "Di que sí para que SLKTR pueda cambiar el modo.",
                    ),
                    t(
                        "Keep your hands off the knob for a moment.",
                        "No toques la perilla durante un momento.",
                    ),
                    t(
                        "Your own isolator mode comes back at the end.",
                        "Tu propio modo del aislador vuelve al final.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Turn the same sound band knob from fully left to fully right, stopping at the middle click.",
                    "Gira la misma perilla de banda de sonido de la izquierda del todo a la derecha del todo, parando en la muesca central.",
                ),
                expected: t(
                    "Fully left is silent, the middle is 0 dB, and fully right is +12 dB.",
                    "A la izquierda del todo hay silencio, en el centro 0 dB y a la derecha del todo +12 dB.",
                ),
                kind: StepKind::Check(Check::BandKnobRange(IsolatorMode::SoundSystem)),
                help: &[
                    t(
                        "Turn the knob slowly through the middle click.",
                        "Gira la perilla despacio pasando por la muesca central.",
                    ),
                    t(
                        "Use the same knob as before.",
                        "Usa la misma perilla que antes.",
                    ),
                    t(
                        "Check in the MIDI row that a sound band knob is mapped.",
                        "Comprueba en la fila MIDI que hay una perilla de banda de sonido asignada.",
                    ),
                ],
            },
        ],
    },
    TestDef {
        id: "M3",
        group: Group::Midi,
        audience: Audience::Everyone,
        title: t(
            "Pickup after a mode change",
            "PICKUP tras un cambio de modo",
        ),
        summary: t(
            "Sets a sound band to about +3 dB, changes the isolator mode, and checks that the band waits for PICKUP and does not jump.",
            "Pone una banda de sonido a unos +3 dB, cambia el modo del aislador y comprueba que la banda espera al PICKUP y no salta.",
        ),
        added_in: "0.2.2 Phase 1",
        minutes: 5,
        needs: &[Need::Controller, Need::BandKnob],
        steps: &[
            Step {
                text: t(
                    "SLKTR will turn on PICKUP (press MIDI at the top right; it is in the bar at the bottom).",
                    "SLKTR activará PICKUP (pulsa MIDI arriba a la derecha; está en la barra de abajo).",
                ),
                expected: t("PICKUP is on.", "PICKUP está activado."),
                kind: StepKind::Change(Action::PickupOn),
                help: &[
                    t(
                        "Say yes so SLKTR can turn PICKUP on.",
                        "Di que sí y SLKTR activa PICKUP.",
                    ),
                    t(
                        "PICKUP is in the MIDI row at the bottom.",
                        "PICKUP está en la fila MIDI de abajo.",
                    ),
                    t(
                        "SLKTR puts your setting back at the end.",
                        "SLKTR vuelve a poner tu ajuste al final.",
                    ),
                ],
            },
            Step {
                text: t(
                    "SLKTR will set the isolator mode to Club.",
                    "SLKTR pondrá el modo del aislador en Club.",
                ),
                expected: t(
                    "The isolator mode is Club.",
                    "El modo del aislador es Club.",
                ),
                kind: StepKind::Change(Action::SetIsolator(IsolatorMode::Club)),
                help: &[
                    t(
                        "Say yes so SLKTR can change the mode.",
                        "Di que sí para que SLKTR pueda cambiar el modo.",
                    ),
                    t(
                        "No music is needed for this test.",
                        "No hace falta música para esta prueba.",
                    ),
                    t(
                        "Your own isolator mode comes back at the end.",
                        "Tu propio modo del aislador vuelve al final.",
                    ),
                ],
            },
            Step {
                text: t(
                    "On your controller, turn one sound band knob to about +3 dB. Do not use the lowest band (SUB). On screen, these knobs are in the mixer when FX / ISO is set to ISO.",
                    "En tu controlador, gira una perilla de banda de sonido hasta unos +3 dB. No uses la banda más grave (SUB). En pantalla, estas perillas están en el mezclador cuando FX / ISO está en ISO.",
                ),
                expected: t(
                    "The sound band is at about +3 dB.",
                    "La banda de sonido está a unos +3 dB.",
                ),
                kind: StepKind::Check(Check::BandAt3Db),
                help: &[
                    t(
                        "Click FX / ISO in the top bar so it shows ISO.",
                        "Haz clic en FX / ISO arriba para ver ISO.",
                    ),
                    t(
                        "Turn the knob slowly until it reads about +3 dB.",
                        "Gira la perilla despacio hasta que marque unos +3 dB.",
                    ),
                    t(
                        "Check in the MIDI row that a sound band knob is mapped.",
                        "Comprueba en la fila MIDI que hay una perilla de banda de sonido asignada.",
                    ),
                ],
            },
            Step {
                text: t(
                    "SLKTR will set the isolator mode to Sound System. Do not touch the band knob.",
                    "SLKTR pondrá el modo del aislador en Sound System. No toques la perilla de banda.",
                ),
                expected: t(
                    "The isolator mode is Sound System.",
                    "El modo del aislador es Sound System.",
                ),
                kind: StepKind::Change(Action::SetIsolator(IsolatorMode::SoundSystem)),
                help: &[
                    t(
                        "Say yes so SLKTR can change the mode.",
                        "Di que sí para que SLKTR pueda cambiar el modo.",
                    ),
                    t(
                        "Leave the sound band knob where it is.",
                        "Deja la perilla de banda de sonido donde está.",
                    ),
                    t(
                        "Your own isolator mode comes back at the end.",
                        "Tu propio modo del aislador vuelve al final.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Turn the same sound band knob slowly.",
                    "Gira despacio la misma perilla de banda de sonido.",
                ),
                expected: t(
                    "The band waits for PICKUP, then moves without a jump.",
                    "La banda espera al PICKUP y luego se mueve sin saltos.",
                ),
                kind: StepKind::Check(Check::BandWaitsForPickup),
                help: &[
                    t(
                        "Turn the knob slowly towards the value on screen.",
                        "Gira la perilla despacio hacia el valor de la pantalla.",
                    ),
                    t(
                        "Do not let go until PICKUP accepts the knob.",
                        "No sueltes la perilla hasta que PICKUP la acepte.",
                    ),
                    t(
                        "Make sure PICKUP is on in the MIDI row.",
                        "Asegúrate de que PICKUP está activado en la fila MIDI.",
                    ),
                ],
            },
            Step {
                text: t("SLKTR will turn PICKUP off.", "SLKTR desactivará PICKUP."),
                expected: t("PICKUP is off.", "PICKUP está desactivado."),
                kind: StepKind::Change(Action::PickupOff),
                help: &[
                    t(
                        "Say yes so SLKTR can put PICKUP back off.",
                        "Di que sí y SLKTR vuelve a desactivar PICKUP.",
                    ),
                    t(
                        "If PICKUP was on before the test, SLKTR restores it.",
                        "Si PICKUP estaba activado antes de la prueba, SLKTR lo restaura.",
                    ),
                    t(
                        "Check PICKUP in the MIDI row.",
                        "Comprueba PICKUP en la fila MIDI.",
                    ),
                ],
            },
        ],
    },
    TestDef {
        id: "M4",
        group: Group::Midi,
        audience: Audience::Everyone,
        title: t("Older mapping", "Asignación antigua"),
        summary: t(
            "Loads a mapping saved in 0.2.1 or earlier and checks that a control that set the deck level now moves A VOL.",
            "Carga una asignación guardada en 0.2.1 o anterior y comprueba que un control que fijaba el nivel del plato ahora mueve A VOL.",
        ),
        added_in: "0.2.2 Phase 1",
        minutes: 5,
        needs: &[Need::Controller, Need::OldMapping],
        steps: &[
            Step {
                text: t(
                    "First save your own mapping, then load your old one. Both buttons are in the MIDI row: press MIDI at the top right.",
                    "Primero guarda tu asignación y luego carga la antigua. Ambos botones están en la fila MIDI: pulsa MIDI arriba a la derecha.",
                ),
                expected: t(
                    "The old mapping is loaded.",
                    "La asignación antigua está cargada.",
                ),
                kind: StepKind::Do,
                help: &[
                    t(
                        "Open the MIDI row at the bottom of the window.",
                        "Abre la fila MIDI en la parte inferior de la ventana.",
                    ),
                    t(
                        "Load the mapping you saved with an older SLKTR.",
                        "Carga la asignación que guardaste con un SLKTR anterior.",
                    ),
                    t(
                        "Keep a copy of your current mapping first.",
                        "Antes, guarda una copia de tu asignación actual.",
                    ),
                ],
            },
            Step {
                text: t(
                    "On your controller, move the control that used to set the level of Deck A, from the bottom to the top. A VOL on screen must follow it. Press Tab to close the library if you do not see A VOL.",
                    "En tu controlador, mueve de abajo arriba el control que antes fijaba el nivel del plato A. A VOL en pantalla debe seguirlo. Pulsa Tab para cerrar la biblioteca si no ves A VOL.",
                ),
                expected: t(
                    "A VOL moves from silent to 0 dB and GAIN does not move.",
                    "A VOL pasa de silencio a 0 dB y GAIN no se mueve.",
                ),
                kind: StepKind::Check(Check::VolumeFaderRange(DeckId::A)),
                help: &[
                    t(
                        "Turn PICKUP off if it is on.",
                        "Desactiva PICKUP si está activado.",
                    ),
                    t(
                        "Move the control slowly from the bottom to the top.",
                        "Mueve el control despacio de abajo arriba.",
                    ),
                    t(
                        "Check that GAIN | VOL shows GAIN.",
                        "Comprueba que GAIN | VOL muestra GAIN.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Try the other controls on your controller the way you normally use them.",
                    "Prueba los demás controles de tu controlador como los usas normalmente.",
                ),
                expected: t(
                    "The other controls work as before and endless encoders move GAIN.",
                    "Los demás controles funcionan como antes y los encoders sin fin mueven GAIN.",
                ),
                kind: StepKind::Ask {
                    question: t(
                        "Do the other controls work as before, and do endless encoders still move GAIN?",
                        "¿Funcionan los demás controles como antes, y los encoders sin fin siguen moviendo GAIN?",
                    ),
                    good: YesNo::Yes,
                },
                help: &[
                    t(
                        "Check a few buttons and knobs on each deck.",
                        "Comprueba algunos botones y perillas de cada plato.",
                    ),
                    t(
                        "Turn an endless encoder and watch GAIN.",
                        "Gira un encoder sin fin y observa GAIN.",
                    ),
                    t(
                        "If one control does not work, map it again.",
                        "Si un control no funciona, asígnalo de nuevo.",
                    ),
                ],
            },
            Step {
                text: t("Close SLKTR.", "Cierra SLKTR."),
                expected: t("SLKTR is closed.", "SLKTR está cerrado."),
                kind: StepKind::Do,
                help: &[
                    t("Close SLKTR.", "Cierra SLKTR."),
                    t(
                        "Keep the old mapping loaded.",
                        "Deja cargada la asignación antigua.",
                    ),
                    t(
                        "Wait until the window is gone.",
                        "Espera hasta que desaparezca la ventana.",
                    ),
                ],
            },
            Step {
                text: t("Start SLKTR again.", "Vuelve a iniciar SLKTR."),
                expected: t("SLKTR is open again.", "SLKTR está abierto de nuevo."),
                kind: StepKind::Do,
                help: &[
                    t("Open SLKTR again.", "Vuelve a abrir SLKTR."),
                    t(
                        "Wait until the decks appear.",
                        "Espera hasta que aparezcan los platos.",
                    ),
                    t(
                        "Keep the old mapping loaded.",
                        "Deja cargada la asignación antigua.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Try the same controls again after the restart.",
                    "Prueba los mismos controles de nuevo tras reiniciar.",
                ),
                expected: t(
                    "The controls work the same after the restart.",
                    "Los controles funcionan igual tras reiniciar.",
                ),
                kind: StepKind::Ask {
                    question: t(
                        "After the restart, do the controls work the same way?",
                        "Tras reiniciar, ¿funcionan los controles de la misma manera?",
                    ),
                    good: YesNo::Yes,
                },
                help: &[
                    t(
                        "Move the control that used to set the deck level.",
                        "Mueve el control que antes fijaba el nivel del plato.",
                    ),
                    t(
                        "Try an endless encoder and watch GAIN.",
                        "Prueba un encoder sin fin y observa GAIN.",
                    ),
                    t(
                        "Check that the old mapping is still loaded.",
                        "Comprueba que la asignación antigua sigue cargada.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Load your own mapping again in the MIDI row.",
                    "Vuelve a cargar tu asignación en la fila MIDI.",
                ),
                expected: t(
                    "Your own mapping is back.",
                    "Tu asignación vuelve a estar cargada.",
                ),
                kind: StepKind::Do,
                help: &[
                    t(
                        "Choose the mapping you saved in the first step.",
                        "Elige la asignación que guardaste en el primer paso.",
                    ),
                    t(
                        "SLKTR also keeps a safety copy of it.",
                        "SLKTR guarda además una copia de seguridad.",
                    ),
                ],
            },
        ],
    },
    TestDef {
        id: "M5",
        group: Group::Midi,
        audience: Audience::Everyone,
        title: t("Load button", "Botón de carga"),
        summary: t(
            "Checks that the controller's load button puts a track on the deck shown in the ENTER heading and does not start it.",
            "Comprueba que el botón de carga del controlador pone una pista en el plato que indica el encabezado ENTER y no la inicia.",
        ),
        added_in: "0.2.2 Phase 2",
        minutes: 3,
        needs: &[Need::Controller, Need::LoadButton],
        steps: &[
            Step {
                text: t(
                    "Open the library with both decks on screen.",
                    "Abre la biblioteca con ambos platos en pantalla.",
                ),
                expected: t("The library is open.", "La biblioteca está abierta."),
                kind: StepKind::Do,
                help: &[
                    t(
                        "Show the library and two decks.",
                        "Muestra la biblioteca y dos platos.",
                    ),
                    t(
                        "Press Tab if the library is hidden.",
                        "Pulsa Tab si la biblioteca está oculta.",
                    ),
                    t(
                        "Choose the two-deck layout if you see one deck.",
                        "Elige la distribución de dos platos si ves uno solo.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Click ENTER (the heading above the load buttons in the library; click it to change the deck) until it shows Deck B.",
                    "Haz clic en ENTER (el encabezado sobre los botones de carga de la biblioteca; haz clic en él para cambiar de plato) hasta que muestre el plato B.",
                ),
                expected: t("ENTER shows Deck B.", "ENTER muestra el plato B."),
                kind: StepKind::Do,
                help: &[
                    t(
                        "Click the ENTER heading above the load buttons.",
                        "Haz clic en el encabezado ENTER sobre los botones de carga.",
                    ),
                    t(
                        "Check that it shows ENTER B.",
                        "Comprueba que muestra ENTER B.",
                    ),
                    t(
                        "Click it again to change back if needed.",
                        "Haz otro clic para volver si hace falta.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Select a track in the library.",
                    "Selecciona una pista en la biblioteca.",
                ),
                expected: t("The track is highlighted.", "La pista está resaltada."),
                kind: StepKind::Do,
                help: &[
                    t(
                        "Click a track in the library.",
                        "Haz clic en una pista de la biblioteca.",
                    ),
                    t(
                        "Check that it is highlighted.",
                        "Comprueba que está resaltada.",
                    ),
                    t("Do not double-click it.", "No hagas doble clic en ella."),
                ],
            },
            Step {
                text: t(
                    "Use the controller's load button.",
                    "Usa el botón de carga del controlador.",
                ),
                expected: t(
                    "The track loads on Deck B and does not start.",
                    "La pista se carga en el plato B y no se inicia.",
                ),
                kind: StepKind::Check(Check::LoadButtonWaits),
                help: &[
                    t(
                        "Press the controller's load button.",
                        "Pulsa el botón de carga del controlador.",
                    ),
                    t(
                        "Check that ENTER still shows Deck B.",
                        "Comprueba que ENTER sigue mostrando el plato B.",
                    ),
                    t(
                        "Check that both decks are paused.",
                        "Comprueba que ambos platos están en pausa.",
                    ),
                ],
            },
        ],
    },
    TestDef {
        id: "M6",
        group: Group::Midi,
        audience: Audience::Everyone,
        title: t(
            "Bumped fader and AutoDJ",
            "Fader movido sin querer y AutoDJ",
        ),
        summary: t(
            "Checks that a held-back fader does not stop AutoDJ with PICKUP on, and that the fader stops AutoDJ once it takes over.",
            "Comprueba que un fader retenido no detiene AutoDJ con PICKUP activado, y que el fader detiene AutoDJ cuando toma el control.",
        ),
        added_in: "0.2.2 Phase 4",
        minutes: 6,
        needs: &[Need::Controller, Need::VolumeFaders],
        steps: &[
            Step {
                text: t(
                    "SLKTR will turn on PICKUP (press MIDI at the top right; it is in the bar at the bottom).",
                    "SLKTR activará PICKUP (pulsa MIDI arriba a la derecha; está en la barra de abajo).",
                ),
                expected: t("PICKUP is on.", "PICKUP está activado."),
                kind: StepKind::Change(Action::PickupOn),
                help: &[
                    t(
                        "Say yes so SLKTR can turn PICKUP on.",
                        "Di que sí y SLKTR activa PICKUP.",
                    ),
                    t(
                        "PICKUP is in the MIDI row at the bottom.",
                        "PICKUP está en la fila MIDI de abajo.",
                    ),
                    t(
                        "No music is needed to start.",
                        "No hace falta música para empezar.",
                    ),
                ],
            },
            Step {
                text: t(
                    "On your controller, put the volume fader of Deck B in the middle. Then, with the mouse, set B VOL on screen to 0 dB, all the way up. Press Tab to close the library if you do not see B VOL.",
                    "En tu controlador, pon el fader de volumen del plato B en el centro. Luego, con el ratón, pon B VOL en pantalla a 0 dB, arriba del todo. Pulsa Tab para cerrar la biblioteca si no ves B VOL.",
                ),
                expected: t(
                    "The fader is in the middle on the controller and B VOL is 0 dB on screen.",
                    "El fader está en el centro en el controlador y B VOL está a 0 dB en pantalla.",
                ),
                kind: StepKind::Do,
                help: &[
                    t(
                        "Press Tab to show the tall volume faders.",
                        "Pulsa Tab para ver los faders de volumen largos.",
                    ),
                    t(
                        "Move the controller fader to its middle.",
                        "Mueve el fader del controlador a su centro.",
                    ),
                    t(
                        "Double-click B VOL to set it to 0 dB.",
                        "Haz doble clic en B VOL para ponerlo a 0 dB.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Turn on AUTO (in the top bar) and let AutoDJ play.",
                    "Activa AUTO (en la barra superior) y deja que AutoDJ reproduzca.",
                ),
                expected: t("AutoDJ is on.", "AutoDJ está activado."),
                kind: StepKind::Check(Check::AutoDjOn),
                help: &[
                    t(
                        "Add at least two tracks to the library.",
                        "Añade al menos dos pistas a la biblioteca.",
                    ),
                    t(
                        "Click AUTO in the top bar.",
                        "Haz clic en AUTO en la barra superior.",
                    ),
                    t(
                        "Wait until a deck starts playing.",
                        "Espera hasta que un plato empiece a sonar.",
                    ),
                ],
            },
            Step {
                text: t(
                    "On your controller, move the volume fader of Deck B a little, without reaching the top.",
                    "En tu controlador, mueve un poco el fader de volumen del plato B, sin llegar arriba del todo.",
                ),
                expected: t(
                    "AutoDJ stays on and B VOL does not move.",
                    "AutoDJ sigue activado y B VOL no se mueve.",
                ),
                kind: StepKind::Check(Check::BumpKeepsAutoDj),
                help: &[
                    t("Keep PICKUP on.", "Deja PICKUP activado."),
                    t(
                        "Move the fader only a little.",
                        "Mueve el fader solo un poco.",
                    ),
                    t(
                        "Keep the fader in the middle or above.",
                        "Mantén el fader en el centro o por encima.",
                    ),
                ],
            },
            Step {
                text: t(
                    "On your controller, move the volume fader of Deck B all the way to the top.",
                    "En tu controlador, mueve el fader de volumen del plato B hasta arriba del todo.",
                ),
                expected: t(
                    "AutoDJ stops and B VOL follows the fader.",
                    "AutoDJ se detiene y B VOL sigue al fader.",
                ),
                kind: StepKind::Check(Check::TakeoverStopsAutoDj),
                help: &[
                    t(
                        "Move the fader to the top.",
                        "Mueve el fader arriba del todo.",
                    ),
                    t("Keep PICKUP on.", "Deja PICKUP activado."),
                    t(
                        "Try again if the fader does not take over.",
                        "Inténtalo de nuevo si el fader no toma el control.",
                    ),
                ],
            },
            Step {
                text: t(
                    "On your controller, put the crossfader fully to the left. Then, with the mouse, set the crossfader on screen to the middle.",
                    "En tu controlador, pon el crossfader a la izquierda del todo. Luego, con el ratón, pon el crossfader en pantalla en el centro.",
                ),
                expected: t(
                    "The crossfader is on the left on the controller and in the middle on screen.",
                    "El crossfader está a la izquierda en el controlador y en el centro en pantalla.",
                ),
                kind: StepKind::Do,
                help: &[
                    t(
                        "Push the controller crossfader fully to the left.",
                        "Empuja el crossfader del controlador a la izquierda del todo.",
                    ),
                    t(
                        "Click the middle of the crossfader on screen.",
                        "Haz clic en el centro del crossfader en pantalla.",
                    ),
                    t("Keep PICKUP on.", "Deja PICKUP activado."),
                ],
            },
            Step {
                text: t(
                    "Turn on AUTO again and let AutoDJ play.",
                    "Activa AUTO otra vez y deja que AutoDJ reproduzca.",
                ),
                expected: t("AutoDJ is on.", "AutoDJ está activado."),
                kind: StepKind::Check(Check::AutoDjOn),
                help: &[
                    t(
                        "Click AUTO in the top bar.",
                        "Haz clic en AUTO en la barra superior.",
                    ),
                    t(
                        "Wait until a deck starts playing.",
                        "Espera hasta que un plato empiece a sonar.",
                    ),
                    t(
                        "Check that your library has more tracks.",
                        "Comprueba que tu biblioteca tiene más pistas.",
                    ),
                ],
            },
            Step {
                text: t(
                    "On your controller, move the crossfader a little, without reaching the value on screen.",
                    "En tu controlador, mueve un poco el crossfader, sin llegar al valor de la pantalla.",
                ),
                expected: t(
                    "AutoDJ stays on and the crossfader does not move.",
                    "AutoDJ sigue activado y el crossfader no se mueve.",
                ),
                kind: StepKind::Check(Check::BumpKeepsAutoDj),
                help: &[
                    t("Keep PICKUP on.", "Deja PICKUP activado."),
                    t(
                        "Move the crossfader only a little.",
                        "Mueve el crossfader solo un poco.",
                    ),
                    t(
                        "Watch the crossfader on screen.",
                        "Observa el crossfader en pantalla.",
                    ),
                ],
            },
            Step {
                text: t(
                    "On your controller, move the crossfader until it reaches the value on screen.",
                    "En tu controlador, mueve el crossfader hasta que llegue al valor de la pantalla.",
                ),
                expected: t(
                    "AutoDJ stops and the crossfader follows the controller.",
                    "AutoDJ se detiene y el crossfader sigue al controlador.",
                ),
                kind: StepKind::Check(Check::TakeoverStopsAutoDj),
                help: &[
                    t(
                        "Move the crossfader until it takes over.",
                        "Mueve el crossfader hasta que tome el control.",
                    ),
                    t("Keep PICKUP on.", "Deja PICKUP activado."),
                    t(
                        "Try again if the crossfader does not take over.",
                        "Inténtalo de nuevo si el crossfader no toma el control.",
                    ),
                ],
            },
            Step {
                text: t("SLKTR will turn PICKUP off.", "SLKTR desactivará PICKUP."),
                expected: t("PICKUP is off.", "PICKUP está desactivado."),
                kind: StepKind::Change(Action::PickupOff),
                help: &[
                    t(
                        "Say yes so SLKTR can put PICKUP back off.",
                        "Di que sí y SLKTR vuelve a desactivar PICKUP.",
                    ),
                    t(
                        "If PICKUP was on before the test, SLKTR restores it.",
                        "Si PICKUP estaba activado antes de la prueba, SLKTR lo restaura.",
                    ),
                    t(
                        "Check PICKUP in the MIDI row.",
                        "Comprueba PICKUP en la fila MIDI.",
                    ),
                ],
            },
        ],
    },
    TestDef {
        id: "M7",
        group: Group::Midi,
        audience: Audience::Everyone,
        title: t(
            "Two controls on one setting",
            "Dos controles en un mismo ajuste",
        ),
        summary: t(
            "Checks that two controls that move the same setting take over one after the other without a jump.",
            "Comprueba que dos controles que mueven el mismo ajuste toman el control uno tras otro sin saltos.",
        ),
        added_in: "0.2.2 Phase 4",
        minutes: 4,
        needs: &[Need::Controller, Need::TwoControls],
        steps: &[
            Step {
                text: t(
                    "In the MIDI row, load a mapping that moves one setting from two controls.",
                    "En la fila MIDI, carga una asignación que mueva un ajuste desde dos controles.",
                ),
                expected: t(
                    "Two controls move the same setting.",
                    "Dos controles mueven el mismo ajuste.",
                ),
                kind: StepKind::Do,
                help: &[
                    t(
                        "The 8-Fader Console preset moves MASTER from three controls.",
                        "El preajuste 8-Fader Console mueve MASTER desde tres controles.",
                    ),
                    t(
                        "Open the MIDI row at the bottom of the window.",
                        "Abre la fila MIDI en la parte inferior de la ventana.",
                    ),
                    t(
                        "Keep a copy of your own mapping first.",
                        "Antes, guarda una copia de tu propia asignación.",
                    ),
                ],
            },
            Step {
                text: t(
                    "SLKTR will turn on PICKUP (press MIDI at the top right; it is in the bar at the bottom).",
                    "SLKTR activará PICKUP (pulsa MIDI arriba a la derecha; está en la barra de abajo).",
                ),
                expected: t("PICKUP is on.", "PICKUP está activado."),
                kind: StepKind::Change(Action::PickupOn),
                help: &[
                    t(
                        "Say yes so SLKTR can turn PICKUP on.",
                        "Di que sí y SLKTR activa PICKUP.",
                    ),
                    t(
                        "PICKUP is in the MIDI row at the bottom.",
                        "PICKUP está en la fila MIDI de abajo.",
                    ),
                    t(
                        "SLKTR puts your setting back at the end.",
                        "SLKTR vuelve a poner tu ajuste al final.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Move the first control that changes the setting, then move the second control.",
                    "Mueve el primer control que cambia el ajuste y luego el segundo.",
                ),
                expected: t(
                    "The setting does not jump when the second control moves.",
                    "El ajuste no salta cuando se mueve el segundo control.",
                ),
                kind: StepKind::Check(Check::TwoControlsNoJump),
                help: &[
                    t("Keep PICKUP on.", "Deja PICKUP activado."),
                    t(
                        "Move the first control, then the other one.",
                        "Mueve el primer control y luego el otro.",
                    ),
                    t(
                        "Move each control slowly to see the value on screen.",
                        "Mueve cada control despacio para ver el valor en pantalla.",
                    ),
                ],
            },
            Step {
                text: t("SLKTR will turn PICKUP off.", "SLKTR desactivará PICKUP."),
                expected: t("PICKUP is off.", "PICKUP está desactivado."),
                kind: StepKind::Change(Action::PickupOff),
                help: &[
                    t(
                        "Say yes so SLKTR can put PICKUP back off.",
                        "Di que sí y SLKTR vuelve a desactivar PICKUP.",
                    ),
                    t(
                        "If PICKUP was on before the test, SLKTR restores it.",
                        "Si PICKUP estaba activado antes de la prueba, SLKTR lo restaura.",
                    ),
                    t(
                        "Check PICKUP in the MIDI row.",
                        "Comprueba PICKUP en la fila MIDI.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Load your own mapping again in the MIDI row.",
                    "Vuelve a cargar tu asignación en la fila MIDI.",
                ),
                expected: t(
                    "Your own mapping is back.",
                    "Tu asignación vuelve a estar cargada.",
                ),
                kind: StepKind::Do,
                help: &[
                    t(
                        "Choose the mapping you saved before the first step.",
                        "Elige la asignación que guardaste antes del primer paso.",
                    ),
                    t(
                        "SLKTR also keeps a safety copy of it.",
                        "SLKTR guarda además una copia de seguridad.",
                    ),
                ],
            },
        ],
    },
    TestDef {
        id: "V1",
        group: Group::Vinyl,
        audience: Audience::Everyone,
        title: t(
            "Real vinyl on LIVE with RIAA",
            "Vinilo real en LIVE con RIAA",
        ),
        summary: t(
            "Plays a normal record on a LIVE deck with RIAA on and off, and asks about the tone, clicks and level.",
            "Reproduce un vinilo normal en un plato LIVE con y sin RIAA, y pregunta por el tono, los chasquidos y el nivel.",
        ),
        added_in: "0.2.2 Phase 3",
        minutes: 5,
        needs: &[Need::LineTurntable],
        steps: &[
            Step {
                text: t(
                    "Set Deck A to LIVE (the FILE / LIVE button at the top of the deck) with your turntable input, with Enable DVS off.",
                    "Pon el plato A en LIVE (botón FILE / LIVE en la parte superior del plato) con la entrada de tu tocadiscos y Activar DVS desactivado.",
                ),
                expected: t(
                    "Deck A is on LIVE with your turntable input.",
                    "El plato A está en LIVE con la entrada de tu tocadiscos.",
                ),
                kind: StepKind::Do,
                help: &[
                    t(
                        "Connect the turntable to a line input.",
                        "Conecta el tocadiscos a una entrada de línea.",
                    ),
                    t(
                        "Keep Enable DVS off for this test.",
                        "Deja Activar DVS desactivado en esta prueba.",
                    ),
                    t(
                        "Choose the input for Deck A in Settings -> Audio Routing.",
                        "Elige la entrada del plato A en Ajustes -> Ruteo de audio.",
                    ),
                ],
            },
            Step {
                text: t("Play the record.", "Reproduce el vinilo."),
                expected: t(
                    "Deck A is playing on LIVE.",
                    "El plato A está reproduciendo en LIVE.",
                ),
                kind: StepKind::Check(Check::LiveRunning(DeckId::A)),
                help: &[
                    t("Start the turntable.", "Pon en marcha el tocadiscos."),
                    t(
                        "Check that Deck A shows LIVE.",
                        "Comprueba que el plato A muestra LIVE.",
                    ),
                    t(
                        "Check the input for Deck A in Settings -> Audio Routing.",
                        "Comprueba la entrada del plato A en Ajustes -> Ruteo de audio.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Turn on RIAA (on a LIVE deck, between HPF and WIDTH).",
                    "Activa RIAA (en un plato LIVE, entre HPF y WIDTH).",
                ),
                expected: t(
                    "Deck A is on LIVE with RIAA on.",
                    "El plato A está en LIVE con RIAA activado.",
                ),
                kind: StepKind::Check(Check::LiveWithRiaa {
                    deck: DeckId::A,
                    riaa: true,
                }),
                help: &[
                    t(
                        "Click RIAA so it lights up.",
                        "Haz clic en RIAA para que se ilumine.",
                    ),
                    t(
                        "Check that Deck A shows LIVE.",
                        "Comprueba que el plato A muestra LIVE.",
                    ),
                    t("Keep the record playing.", "Deja el vinilo sonando."),
                ],
            },
            Step {
                text: t(
                    "Listen to the record while it plays on LIVE with RIAA on.",
                    "Escucha el vinilo mientras suena en LIVE con RIAA activado.",
                ),
                expected: t("The record sounds natural.", "El vinilo suena natural."),
                kind: StepKind::Ask {
                    question: t(
                        "Does the record sound natural, not thin or sharp?",
                        "¿El vinilo suena natural, ni delgado ni estridente?",
                    ),
                    good: YesNo::Yes,
                },
                help: &[
                    t(
                        "Turn the speakers low and listen closely.",
                        "Pon los altavoces bajos y escucha con atención.",
                    ),
                    t(
                        "Check that the needle is clean.",
                        "Comprueba que la aguja esté limpia.",
                    ),
                    t("Check that RIAA is on.", "Mira que RIAA esté activado."),
                ],
            },
            Step {
                text: t(
                    "Turn RIAA off while the record plays.",
                    "Desactiva RIAA mientras suena el vinilo.",
                ),
                expected: t(
                    "Deck A is on LIVE with RIAA off.",
                    "El plato A está en LIVE con RIAA desactivado.",
                ),
                kind: StepKind::Check(Check::LiveWithRiaa {
                    deck: DeckId::A,
                    riaa: false,
                }),
                help: &[
                    t(
                        "Click RIAA so it goes dark.",
                        "Haz clic en RIAA para que se apague.",
                    ),
                    t("Keep the record playing.", "Deja el vinilo sonando."),
                    t(
                        "Check that Deck A still shows LIVE.",
                        "Comprueba que el plato A sigue mostrando LIVE.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Turn RIAA on again while the record plays.",
                    "Vuelve a activar RIAA mientras suena el vinilo.",
                ),
                expected: t(
                    "Deck A is on LIVE with RIAA on.",
                    "El plato A está en LIVE con RIAA activado.",
                ),
                kind: StepKind::Check(Check::LiveWithRiaa {
                    deck: DeckId::A,
                    riaa: true,
                }),
                help: &[
                    t(
                        "Click RIAA so it lights up.",
                        "Haz clic en RIAA para que se ilumine.",
                    ),
                    t("Keep the record playing.", "Deja el vinilo sonando."),
                    t(
                        "Check that Deck A still shows LIVE.",
                        "Comprueba que el plato A sigue mostrando LIVE.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Listen while RIAA changed off and on again.",
                    "Escucha mientras RIAA se desactiva y se vuelve a activar.",
                ),
                expected: t(
                    "No click is heard and the bass changes.",
                    "No se oye ningún chasquido y los graves cambian.",
                ),
                kind: StepKind::Ask {
                    question: t(
                        "Did the bass change clearly, without a click?",
                        "¿Los graves cambiaron claramente, sin ningún chasquido?",
                    ),
                    good: YesNo::Yes,
                },
                help: &[
                    t(
                        "Turn the speakers a little louder.",
                        "Sube un poco los altavoces.",
                    ),
                    t(
                        "Use a record with steady bass.",
                        "Usa un vinilo con graves constantes.",
                    ),
                    t(
                        "Try the step again if you are not sure.",
                        "Repite el paso si no lo tienes claro.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Check the level while the record plays with RIAA on.",
                    "Comprueba el nivel mientras suena el vinilo con RIAA activado.",
                ),
                expected: t(
                    "The level is loud enough with at most 12 dB of GAIN.",
                    "El volumen es suficiente con 12 dB de GAIN como máximo.",
                ),
                kind: StepKind::Ask {
                    question: t(
                        "Is the level loud enough with the interface gain and at most 12 dB of GAIN?",
                        "¿El volumen es suficiente con la ganancia de la interfaz y 12 dB de GAIN como máximo?",
                    ),
                    good: YesNo::Yes,
                },
                help: &[
                    t(
                        "Turn up the interface input gain first.",
                        "Primero sube la ganancia de entrada de la interfaz.",
                    ),
                    t(
                        "Then turn GAIN up, up to +12 dB.",
                        "Después sube GAIN, hasta +12 dB.",
                    ),
                    t(
                        "If the sound is still too quiet, use a phono preamp.",
                        "Si el sonido sigue demasiado bajo, usa un previo phono.",
                    ),
                ],
            },
        ],
    },
    TestDef {
        id: "V2",
        group: Group::Vinyl,
        audience: Audience::Everyone,
        title: t(
            "Turntable unplugged and back",
            "Desconectar y reconectar el tocadiscos",
        ),
        summary: t(
            "Unplugs the timecode interface in ABS and in REL, plugs it back into the same port, and checks that the deck follows the record again.",
            "Desconecta la interfaz de timecode en ABS y en REL, la vuelve a conectar al mismo puerto y comprueba que el plato sigue de nuevo al vinilo.",
        ),
        added_in: "0.2.2 Phase 3",
        minutes: 8,
        needs: &[Need::Turntable, Need::TimecodeRecord],
        steps: &[
            Step {
                text: t(
                    "Load a track on Deck A. Set Deck A to ABS (in the mode list at the top of the deck; first turn on Enable DVS in Settings -> DVS) and play the control record.",
                    "Carga una pista en el plato A. Pon el plato A en ABS (lista de modos en la parte superior del plato; antes activa Activar DVS en Ajustes -> DVS) y reproduce el vinilo de control.",
                ),
                expected: t("Deck A follows the record.", "El plato A sigue al vinilo."),
                kind: StepKind::Check(Check::FollowsRecord {
                    deck: DeckId::A,
                    mode: DvsMode::Abs,
                }),
                help: &[
                    t(
                        "Turn on Enable DVS in Settings -> DVS.",
                        "Activa Activar DVS en Ajustes -> DVS.",
                    ),
                    t(
                        "Choose ABS in the mode list on Deck A.",
                        "Elige ABS en la lista de modos del plato A.",
                    ),
                    t(
                        "Start the control record and check the needle.",
                        "Pon en marcha el vinilo de control y comprueba la aguja.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Unplug the USB cable of your interface.",
                    "Desconecta el cable USB de tu interfaz.",
                ),
                expected: t(
                    "The interface is gone and SLKTR is still running.",
                    "La interfaz ha desaparecido y SLKTR sigue funcionando.",
                ),
                kind: StepKind::Check(Check::InterfaceGone(DeckId::A)),
                help: &[
                    t(
                        "Pull the USB plug out of the computer.",
                        "Saca el conector USB de la computadora.",
                    ),
                    t("Leave the record turning.", "Deja el vinilo girando."),
                    t(
                        "If the interface also plays the main sound, the sound stops.",
                        "Si la interfaz también reproduce el sonido principal, el sonido se corta.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Plug the cable into the same USB port. Leave the record turning.",
                    "Conecta el cable al mismo puerto USB. Deja el vinilo girando.",
                ),
                expected: t("The interface is back.", "La interfaz ha vuelto."),
                kind: StepKind::Check(Check::InterfaceBack(DeckId::A)),
                help: &[
                    t(
                        "Use the same USB port as before.",
                        "Usa el mismo puerto USB que antes.",
                    ),
                    t(
                        "Check that the plug is fully in.",
                        "Comprueba que el conector esté bien metido.",
                    ),
                    t(
                        "Wait a few seconds for SLKTR to find it.",
                        "Espera unos segundos a que SLKTR la encuentre.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Wait while the record takes control again.",
                    "Espera mientras el vinilo vuelve a tomar el control.",
                ),
                expected: t(
                    "Deck A follows the record again within 45 seconds.",
                    "El plato A vuelve a seguir al vinilo en menos de 45 segundos.",
                ),
                kind: StepKind::Check(Check::FollowsRecord {
                    deck: DeckId::A,
                    mode: DvsMode::Abs,
                }),
                help: &[
                    t(
                        "Lift the needle and put it down again.",
                        "Levanta la aguja y vuelve a bajarla.",
                    ),
                    t(
                        "Check that Deck A is still on ABS.",
                        "Comprueba que el plato A siga en ABS.",
                    ),
                    t("Try the step again.", "Repite el paso."),
                ],
            },
            Step {
                text: t(
                    "Switch Deck A to REL and keep the record turning.",
                    "Cambia el plato A a REL y deja el vinilo girando.",
                ),
                expected: t(
                    "Deck A follows the record in REL.",
                    "El plato A sigue al vinilo en REL.",
                ),
                kind: StepKind::Check(Check::FollowsRecord {
                    deck: DeckId::A,
                    mode: DvsMode::Rel,
                }),
                help: &[
                    t(
                        "Choose REL in the mode list on Deck A.",
                        "Elige REL en la lista de modos del plato A.",
                    ),
                    t(
                        "Keep the control record turning.",
                        "Deja el vinilo de control girando.",
                    ),
                    t(
                        "Check the needle and cables.",
                        "Comprueba la aguja y los cables.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Unplug the USB cable again.",
                    "Vuelve a desconectar el cable USB.",
                ),
                expected: t(
                    "The interface is gone and SLKTR is still running.",
                    "La interfaz ha desaparecido y SLKTR sigue funcionando.",
                ),
                kind: StepKind::Check(Check::InterfaceGone(DeckId::A)),
                help: &[
                    t(
                        "Pull the USB plug out of the computer.",
                        "Saca el conector USB de la computadora.",
                    ),
                    t("Leave the record turning.", "Deja el vinilo girando."),
                    t(
                        "SLKTR may show a signal loss message.",
                        "SLKTR puede mostrar un aviso de pérdida de señal.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Plug the cable into the same USB port again. Leave the record turning.",
                    "Vuelve a conectar el cable al mismo puerto USB. Deja el vinilo girando.",
                ),
                expected: t("The interface is back.", "La interfaz ha vuelto."),
                kind: StepKind::Check(Check::InterfaceBack(DeckId::A)),
                help: &[
                    t(
                        "Use the same USB port as before.",
                        "Usa el mismo puerto USB que antes.",
                    ),
                    t(
                        "Check that the plug is fully in.",
                        "Comprueba que el conector esté bien metido.",
                    ),
                    t(
                        "Wait a few seconds for SLKTR to find it.",
                        "Espera unos segundos a que SLKTR la encuentre.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Wait while the record takes control again.",
                    "Espera mientras el vinilo vuelve a tomar el control.",
                ),
                expected: t(
                    "Deck A follows the record again within 45 seconds.",
                    "El plato A vuelve a seguir al vinilo en menos de 45 segundos.",
                ),
                kind: StepKind::Check(Check::FollowsRecord {
                    deck: DeckId::A,
                    mode: DvsMode::Rel,
                }),
                help: &[
                    t(
                        "Lift the needle and put it down again.",
                        "Levanta la aguja y vuelve a bajarla.",
                    ),
                    t(
                        "Check that Deck A is still on REL.",
                        "Comprueba que el plato A siga en REL.",
                    ),
                    t("Try the step again.", "Repite el paso."),
                ],
            },
        ],
    },
    TestDef {
        id: "V3",
        group: Group::Vinyl,
        audience: Audience::Everyone,
        title: t("LIVE unplugged", "LIVE desconectado"),
        summary: t(
            "Unplugs the interface of a LIVE deck and checks that it stays on LIVE, silent, and plays again by itself after you plug it in.",
            "Desconecta la interfaz de un plato LIVE y comprueba que sigue en LIVE, en silencio, y que vuelve a sonar solo cuando la conectas.",
        ),
        added_in: "0.2.2 Phase 3",
        minutes: 4,
        needs: &[Need::Turntable],
        steps: &[
            Step {
                text: t(
                    "Set Deck A to LIVE (the FILE / LIVE button at the top of the deck) and play a record.",
                    "Pon el plato A en LIVE (botón FILE / LIVE en la parte superior del plato) y reproduce un vinilo.",
                ),
                expected: t(
                    "Deck A is playing on LIVE.",
                    "El plato A está reproduciendo en LIVE.",
                ),
                kind: StepKind::Check(Check::LiveRunning(DeckId::A)),
                help: &[
                    t(
                        "Click LIVE at the top of Deck A.",
                        "Haz clic en LIVE, arriba en el plato A.",
                    ),
                    t(
                        "Choose the turntable input in Settings -> Audio Routing.",
                        "Elige la entrada del tocadiscos en Ajustes -> Ruteo de audio.",
                    ),
                    t("Start the turntable.", "Pon en marcha el tocadiscos."),
                ],
            },
            Step {
                text: t(
                    "Unplug the interface. Leave the record playing and Deck A alone.",
                    "Desconecta la interfaz. Deja el vinilo sonando y no toques el plato A.",
                ),
                expected: t(
                    "The input of Deck A stops.",
                    "La entrada del plato A se detiene.",
                ),
                kind: StepKind::Check(Check::InterfaceGone(DeckId::A)),
                help: &[
                    t(
                        "Pull the USB plug out of the computer.",
                        "Saca el conector USB de la computadora.",
                    ),
                    t("Wait a few seconds.", "Espera unos segundos."),
                    t(
                        "If the interface also plays the main sound, the sound stops.",
                        "Si la interfaz también reproduce el sonido principal, el sonido se corta.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Look at Deck A while the interface is unplugged.",
                    "Mira el plato A mientras la interfaz está desconectada.",
                ),
                expected: t(
                    "Deck A stays on LIVE, silent, and waits for the interface.",
                    "El plato A sigue en LIVE, en silencio, y espera a la interfaz.",
                ),
                kind: StepKind::Ask {
                    question: t(
                        "Did Deck A stay on LIVE and stay silent, without going to FILE?",
                        "¿El plato A siguió en LIVE y en silencio, sin pasar a FILE?",
                    ),
                    good: YesNo::Yes,
                },
                help: &[
                    t(
                        "Check that Deck A still shows LIVE.",
                        "Comprueba que el plato A sigue mostrando LIVE.",
                    ),
                    t(
                        "Check that no track started on Deck A.",
                        "Comprueba que no arrancó ninguna pista en el plato A.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Plug the interface in again.",
                    "Vuelve a conectar la interfaz.",
                ),
                expected: t("The interface is back.", "La interfaz ha vuelto."),
                kind: StepKind::Check(Check::InterfaceBack(DeckId::A)),
                help: &[
                    t(
                        "Use the same USB port as before.",
                        "Usa el mismo puerto USB que antes.",
                    ),
                    t(
                        "Wait a few seconds for SLKTR to find it.",
                        "Espera unos segundos a que SLKTR la encuentre.",
                    ),
                    t(
                        "Do not click anything on Deck A.",
                        "No hagas clic en nada del plato A.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Wait for Deck A to resume by itself.",
                    "Espera a que el plato A se reanude solo.",
                ),
                expected: t(
                    "Deck A is running on LIVE again.",
                    "El plato A vuelve a funcionar en LIVE.",
                ),
                kind: StepKind::Check(Check::LiveRunning(DeckId::A)),
                help: &[
                    t(
                        "Check that Deck A still shows LIVE.",
                        "Comprueba que el plato A sigue mostrando LIVE.",
                    ),
                    t(
                        "Check the input in Settings -> Audio Routing.",
                        "Comprueba la entrada en Ajustes -> Ruteo de audio.",
                    ),
                    t(
                        "Start the turntable again if it stopped.",
                        "Vuelve a poner en marcha el tocadiscos si se detuvo.",
                    ),
                ],
            },
            Step {
                text: t("Listen to Deck A.", "Escucha el plato A."),
                expected: t(
                    "The record sounds again, and you did not click anything.",
                    "El vinilo vuelve a sonar y no has hecho clic en nada.",
                ),
                kind: StepKind::Ask {
                    question: t(
                        "Did the record on Deck A come back by itself?",
                        "¿El vinilo del plato A volvió a sonar solo?",
                    ),
                    good: YesNo::Yes,
                },
                help: &[
                    t(
                        "Check that the turntable is still playing.",
                        "Comprueba que el tocadiscos siga reproduciendo.",
                    ),
                    t(
                        "Check the volume fader and GAIN of Deck A.",
                        "Comprueba el fader de volumen y GAIN del plato A.",
                    ),
                ],
            },
        ],
    },
    TestDef {
        id: "V4",
        group: Group::Vinyl,
        audience: Audience::Everyone,
        title: t("Record sticker", "Adhesivo en vinilo"),
        summary: t(
            "Drops the needle at a sticker ten times and checks that the raw record position at each lock is within 0.1 seconds.",
            "Deja caer la aguja en un adhesivo diez veces y comprueba que la posición sin procesar del vinilo en cada enganche varía 0.1 segundos como máximo.",
        ),
        added_in: "0.2.0",
        minutes: 5,
        needs: &[Need::Turntable, Need::TimecodeRecord],
        steps: &[
            Step {
                text: t(
                    "Set Deck A to ABS (in the mode list at the top of the deck; first turn on Enable DVS in Settings -> DVS) and play the control record.",
                    "Pon el plato A en ABS (lista de modos en la parte superior del plato; antes activa Activar DVS en Ajustes -> DVS) y reproduce el vinilo de control.",
                ),
                expected: t("Deck A follows the record.", "El plato A sigue al vinilo."),
                kind: StepKind::Check(Check::FollowsRecord {
                    deck: DeckId::A,
                    mode: DvsMode::Abs,
                }),
                help: &[
                    t(
                        "Turn on Enable DVS in Settings -> DVS.",
                        "Activa Activar DVS en Ajustes -> DVS.",
                    ),
                    t(
                        "Choose ABS in the mode list on Deck A.",
                        "Elige ABS en la lista de modos del plato A.",
                    ),
                    t(
                        "Start the control record and check the needle.",
                        "Pon en marcha el vinilo de control y comprueba la aguja.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Put the needle at your sticker and press MARK beside Sticker Lock. The button is in the deck's timecode window.",
                    "Pon la aguja en tu adhesivo y pulsa FIJAR junto a Sticker Lock. El botón está en la ventana de timecode del plato.",
                ),
                expected: t(
                    "STICKER LOCK is set at your sticker.",
                    "STICKER LOCK está fijado en tu adhesivo.",
                ),
                kind: StepKind::Do,
                help: &[
                    t(
                        "Wait until the ring on the deck is solid.",
                        "Espera hasta que el anillo del plato quede fijo.",
                    ),
                    t(
                        "Put the needle at the place you want.",
                        "Pon la aguja en el punto que quieras.",
                    ),
                    t(
                        "Press MARK beside Sticker Lock in the timecode window.",
                        "Pulsa FIJAR junto a Sticker Lock en la ventana de timecode.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Lift the needle and drop it at the sticker ten times.",
                    "Levanta la aguja y déjala caer en el adhesivo diez veces.",
                ),
                expected: t(
                    "The track starts in the same place each time, within 0.1 seconds.",
                    "La pista empieza en el mismo punto cada vez, con un margen de 0.1 segundos.",
                ),
                kind: StepKind::Check(Check::StickerDrops {
                    deck: DeckId::A,
                    drops: 10,
                }),
                help: &[
                    t(
                        "Drop the needle at the same sticker each time.",
                        "Deja caer la aguja en el mismo adhesivo cada vez.",
                    ),
                    t(
                        "Keep the record turning at normal speed.",
                        "Deja el vinilo girando a velocidad normal.",
                    ),
                    t(
                        "Check the needle for dust if a drop is missed.",
                        "Si falla alguna caída, comprueba que la aguja no tenga polvo.",
                    ),
                ],
            },
        ],
    },
    TestDef {
        id: "V5",
        group: Group::Vinyl,
        audience: Audience::Developer,
        title: t(
            "Control-vinyl recordings",
            "Grabaciones de vinilo de control",
        ),
        summary: t(
            "Records four real control-vinyl files and runs the developer check on them.",
            "Graba cuatro archivos reales de vinilo de control y ejecuta sobre ellos la comprobación para desarrolladores.",
        ),
        added_in: "0.2.0",
        minutes: 10,
        needs: &[],
        steps: &[
            Step {
                text: t(
                    "Record the four control-vinyl files with the recording guide.",
                    "Graba los cuatro archivos de vinilo de control con la guía de grabación.",
                ),
                expected: t(
                    "All four recording files exist.",
                    "Existen los cuatro archivos de grabación.",
                ),
                kind: StepKind::Do,
                help: &[
                    t(
                        "Use real turntables and the listed control records.",
                        "Usa tocadiscos reales y los vinilos de control de la lista.",
                    ),
                    t(
                        "Follow the recording guide exactly.",
                        "Sigue la guía de grabación al pie de la letra.",
                    ),
                    t(
                        "Check the file names and lengths in the guide.",
                        "Comprueba en la guía los nombres y las duraciones de los archivos.",
                    ),
                ],
            },
            Step {
                text: t("Close SLKTR.", "Cierra SLKTR."),
                expected: t("SLKTR is closed.", "SLKTR está cerrado."),
                kind: StepKind::Do,
                help: &[
                    t(
                        "Close SLKTR before the check runs.",
                        "Cierra SLKTR antes de ejecutar la comprobación.",
                    ),
                    t(
                        "Check the status bar for no recording.",
                        "Mira en la barra de estado que no se graba.",
                    ),
                    t(
                        "Wait until the window is gone.",
                        "Espera hasta que desaparezca la ventana.",
                    ),
                ],
            },
            Step {
                text: t(
                    "In the source folder, run: pwsh -NoProfile -File scripts/verify.ps1 -DvsFixtures FOLDER. FOLDER is where the recordings are.",
                    "En la carpeta del código fuente, ejecuta: pwsh -NoProfile -File scripts/verify.ps1 -DvsFixtures FOLDER. FOLDER es donde están las grabaciones.",
                ),
                expected: t(
                    "The command ends with all four files found and passed.",
                    "El comando termina con los cuatro archivos encontrados y superados.",
                ),
                kind: StepKind::Do,
                help: &[
                    t(
                        "Run the command from the App folder.",
                        "Ejecuta el comando desde la carpeta App.",
                    ),
                    t(
                        "Never run cargo test directly.",
                        "Nunca ejecutes cargo test directamente.",
                    ),
                    t(
                        "Read the last lines of the output.",
                        "Lee las últimas líneas de la salida.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Read the result of the developer check.",
                    "Lee el resultado de la comprobación para desarrolladores.",
                ),
                expected: t("All four recordings pass.", "Las cuatro grabaciones pasan."),
                kind: StepKind::Ask {
                    question: t(
                        "Did all four recordings pass?",
                        "¿Pasaron las cuatro grabaciones?",
                    ),
                    good: YesNo::Yes,
                },
                help: &[
                    t(
                        "Look for the line that names each recording.",
                        "Busca la línea que nombra cada grabación.",
                    ),
                    t(
                        "Check that every recording passed.",
                        "Comprueba que pasaron todas las grabaciones.",
                    ),
                    t(
                        "Keep the output for the report.",
                        "Guarda la salida para el informe.",
                    ),
                ],
            },
        ],
    },
    TestDef {
        id: "L1",
        group: Group::Library,
        audience: Audience::Everyone,
        title: t(
            "Load tracks in every way",
            "Cargar pistas de todas las formas",
        ),
        summary: t(
            "Loads a track with each method and checks that the deck loads it without starting, and that a playing deck asks first.",
            "Carga una pista con cada método y comprueba que el plato la carga sin arrancar, y que un plato que está sonando pregunta primero.",
        ),
        added_in: "0.2.2 Phase 2",
        minutes: 6,
        needs: &[],
        steps: &[
            Step {
                text: t(
                    "With both decks paused, load a different track with a double-click in the library.",
                    "Con los dos platos en pausa, carga otra pista con doble clic en la biblioteca.",
                ),
                expected: t(
                    "The track loads and does not play.",
                    "La pista se carga y no suena.",
                ),
                kind: StepKind::Check(Check::LoadedAndWaiting),
                help: &[
                    t(
                        "Pause both decks first.",
                        "Primero pon en pausa los dos platos.",
                    ),
                    t(
                        "Double-click a track in the library.",
                        "Haz doble clic en una pista de la biblioteca.",
                    ),
                    t(
                        "Choose a different track from the one on the deck.",
                        "Elige una pista distinta de la que está en el plato.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Load a different track by dragging it to a deck.",
                    "Carga otra pista arrastrándola a un plato.",
                ),
                expected: t(
                    "The track loads and does not play.",
                    "La pista se carga y no suena.",
                ),
                kind: StepKind::Check(Check::LoadedAndWaiting),
                help: &[
                    t(
                        "Drag a track from the library to a deck.",
                        "Arrastra una pista de la biblioteca a un plato.",
                    ),
                    t("Choose a different track.", "Elige otra pista."),
                    t(
                        "Check that the deck does not start.",
                        "Comprueba que el plato no arranca.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Load a different track with the A button.",
                    "Carga otra pista con el botón A.",
                ),
                expected: t(
                    "The track loads and does not play.",
                    "La pista se carga y no suena.",
                ),
                kind: StepKind::Check(Check::LoadedAndWaiting),
                help: &[
                    t(
                        "Select a track and click A in the library.",
                        "Selecciona una pista y haz clic en A en la biblioteca.",
                    ),
                    t("Choose a different track.", "Elige otra pista."),
                    t(
                        "Check that Deck A does not start.",
                        "Comprueba que el plato A no arranca.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Load a different track with the B button.",
                    "Carga otra pista con el botón B.",
                ),
                expected: t(
                    "The track loads and does not play.",
                    "La pista se carga y no suena.",
                ),
                kind: StepKind::Check(Check::LoadedAndWaiting),
                help: &[
                    t(
                        "Select a track and click B in the library.",
                        "Selecciona una pista y haz clic en B en la biblioteca.",
                    ),
                    t("Choose a different track.", "Elige otra pista."),
                    t(
                        "Check that Deck B does not start.",
                        "Comprueba que el plato B no arranca.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Load a different track with the Enter key on the keyboard.",
                    "Carga otra pista con la tecla Enter del teclado.",
                ),
                expected: t(
                    "The track loads and does not play.",
                    "La pista se carga y no suena.",
                ),
                kind: StepKind::Check(Check::LoadedAndWaiting),
                help: &[
                    t(
                        "Select a track and use the Enter key.",
                        "Selecciona una pista y usa la tecla Enter.",
                    ),
                    t(
                        "Check which deck the ENTER heading shows.",
                        "Comprueba qué plato muestra el encabezado ENTER.",
                    ),
                    t("Choose a different track.", "Elige otra pista."),
                ],
            },
            Step {
                text: t(
                    "Load a different track from the right-click menu.",
                    "Carga otra pista desde el menú del clic derecho.",
                ),
                expected: t(
                    "The track loads and does not play.",
                    "La pista se carga y no suena.",
                ),
                kind: StepKind::Check(Check::LoadedAndWaiting),
                help: &[
                    t(
                        "Right-click a track in the library.",
                        "Haz clic derecho en una pista de la biblioteca.",
                    ),
                    t(
                        "Choose load on Deck A or Deck B.",
                        "Elige cargar en el plato A o en el plato B.",
                    ),
                    t("Choose a different track.", "Elige otra pista."),
                ],
            },
            Step {
                text: t(
                    "Load a different track by dropping a file from the desktop.",
                    "Carga otra pista soltando un archivo desde el escritorio.",
                ),
                expected: t(
                    "The track loads and does not play.",
                    "La pista se carga y no suena.",
                ),
                kind: StepKind::Check(Check::LoadedAndWaiting),
                help: &[
                    t(
                        "Drag a music file from the desktop to a deck.",
                        "Arrastra un archivo de música desde el escritorio a un plato.",
                    ),
                    t(
                        "Choose a file that is not already on the deck.",
                        "Elige un archivo que no esté ya en el plato.",
                    ),
                    t(
                        "Check that the deck does not start.",
                        "Comprueba que el plato no arranca.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Play a track on Deck A.",
                    "Reproduce una pista en el plato A.",
                ),
                expected: t("Deck A is playing.", "El plato A está sonando."),
                kind: StepKind::Check(Check::DeckPlaying(DeckId::A)),
                help: &[
                    t(
                        "Load a track on Deck A and press PLAY.",
                        "Carga una pista en el plato A y pulsa PLAY.",
                    ),
                    t(
                        "Check that Deck A is not paused.",
                        "Comprueba que el plato A no está en pausa.",
                    ),
                    t(
                        "Stop waiting if the track does not play.",
                        "Deja de esperar si la pista no suena.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Load a different track on Deck A and confirm LOAD when SLKTR asks.",
                    "Carga otra pista en el plato A y confirma CARGAR cuando SLKTR pregunte.",
                ),
                expected: t(
                    "Deck A stops and the new track waits.",
                    "El plato A se detiene y la pista nueva espera.",
                ),
                kind: StepKind::Check(Check::LoadedAndWaiting),
                help: &[
                    t(
                        "Use any load method while Deck A plays.",
                        "Usa cualquier método mientras suena el plato A.",
                    ),
                    t(
                        "Click LOAD in the question from SLKTR.",
                        "Haz clic en CARGAR en la pregunta de SLKTR.",
                    ),
                    t(
                        "Check that the new track does not start.",
                        "Comprueba que la pista nueva no arranca.",
                    ),
                ],
            },
        ],
    },
    TestDef {
        id: "L2",
        group: Group::Library,
        audience: Audience::Everyone,
        title: t(
            "RELINK a music folder",
            "Volver a localizar una carpeta de música",
        ),
        summary: t(
            "Adds a small test folder, saves a hot cue on a test track, moves the folder, checks that its tracks show MISSING, and checks that RELINK brings them back with the hot cue.",
            "Añade una carpeta pequeña de prueba, guarda un Hot Cue en una pista de prueba, mueve la carpeta, comprueba que sus pistas muestran AUSENTE y comprueba que BUSCAR ARCHIVOS las recupera con el Hot Cue.",
        ),
        added_in: "0.2.2 Phase 2",
        minutes: 6,
        needs: &[],
        steps: &[
            Step {
                text: t(
                    "SLKTR will add a small folder with short test tracks to your library. It copies your library first.",
                    "SLKTR añadirá a tu biblioteca una carpeta pequeña con pistas cortas de prueba. Antes copia tu biblioteca.",
                ),
                expected: t(
                    "The test tracks are in the library.",
                    "Las pistas de prueba están en la biblioteca.",
                ),
                kind: StepKind::Change(Action::AddTestTracks),
                help: &[
                    t(
                        "Say yes so SLKTR can add its test tracks.",
                        "Di que sí para que SLKTR añada sus pistas de prueba.",
                    ),
                    t(
                        "SLKTR copies your library first.",
                        "SLKTR copia antes tu biblioteca.",
                    ),
                    t(
                        "SLKTR removes its test tracks at the end.",
                        "SLKTR quita sus pistas de prueba al final.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Load a test track on Deck A.",
                    "Carga una pista de prueba en el plato A.",
                ),
                expected: t(
                    "The test track is on Deck A.",
                    "La pista de prueba está en el plato A.",
                ),
                kind: StepKind::Do,
                help: &[
                    t(
                        "Find the test tracks in the library.",
                        "Busca las pistas de prueba en la biblioteca.",
                    ),
                    t("Load one on Deck A.", "Carga una en el plato A."),
                    t("Do not start it.", "No la arranques."),
                ],
            },
            Step {
                text: t(
                    "Click an empty hot cue on Deck A to save hot cue 1.",
                    "Haz clic en un Hot Cue vacío del plato A para guardar el Hot Cue 1.",
                ),
                expected: t(
                    "Hot cue 1 is saved with the test track.",
                    "El Hot Cue 1 queda guardado con la pista de prueba.",
                ),
                kind: StepKind::Do,
                help: &[
                    t(
                        "Move the track to the place you want.",
                        "Mueve la pista al punto que quieras.",
                    ),
                    t(
                        "Click an empty hot cue on Deck A.",
                        "Haz clic en un Hot Cue vacío del plato A.",
                    ),
                    t(
                        "Hot cue 1 is one of the four numbered boxes.",
                        "El Hot Cue 1 es una de las cuatro casillas numeradas.",
                    ),
                ],
            },
            Step {
                text: t(
                    "SLKTR will move its test folder to a new place, so the library loses its test tracks.",
                    "SLKTR moverá su carpeta de prueba a otro sitio, así que la biblioteca perderá sus pistas de prueba.",
                ),
                expected: t(
                    "The test folder is moved.",
                    "La carpeta de prueba está en su nuevo sitio.",
                ),
                kind: StepKind::Change(Action::MoveTestTracks),
                help: &[
                    t(
                        "Say yes so SLKTR can move its test folder.",
                        "Di que sí para que SLKTR mueva su carpeta de prueba.",
                    ),
                    t(
                        "Do not move any of your own files.",
                        "No muevas ningún archivo tuyo.",
                    ),
                    t(
                        "SLKTR removes its test tracks at the end.",
                        "SLKTR quita sus pistas de prueba al final.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Wait while SLKTR checks the library.",
                    "Espera mientras SLKTR comprueba la biblioteca.",
                ),
                expected: t(
                    "The test tracks show MISSING.",
                    "Las pistas de prueba muestran AUSENTE.",
                ),
                kind: StepKind::Check(Check::TestTracksMissing),
                help: &[
                    t(
                        "Look for MISSING beside the test tracks.",
                        "Busca AUSENTE junto a las pistas de prueba.",
                    ),
                    t(
                        "Wait for the library to finish loading.",
                        "Espera a que la biblioteca termine de cargar.",
                    ),
                    t(
                        "Try again if the library is still busy.",
                        "Inténtalo de nuevo si la biblioteca sigue ocupada.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Click RELINK beside a test track that shows MISSING, and choose the moved test folder.",
                    "Haz clic en BUSCAR ARCHIVOS junto a una pista de prueba que muestre AUSENTE y elige la carpeta de prueba que se movió.",
                ),
                expected: t(
                    "The test tracks are found again.",
                    "Las pistas de prueba se encuentran de nuevo.",
                ),
                kind: StepKind::Do,
                help: &[
                    t(
                        "The moved test folder is inside SLKTR's equipment test folder.",
                        "La carpeta movida está en la carpeta de pruebas de equipo de SLKTR.",
                    ),
                    t(
                        "Choose the folder that holds the short test tracks.",
                        "Elige la carpeta que contiene las pistas cortas de prueba.",
                    ),
                    t(
                        "Try again if the wrong folder is chosen.",
                        "Inténtalo de nuevo si se elige la carpeta equivocada.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Wait while SLKTR checks the test tracks.",
                    "Espera mientras SLKTR comprueba las pistas de prueba.",
                ),
                expected: t(
                    "The test tracks are found again with their hot cue.",
                    "Las pistas de prueba se encuentran de nuevo con su Hot Cue.",
                ),
                kind: StepKind::Check(Check::TestTracksRelinked),
                help: &[
                    t(
                        "Check that the test tracks are no longer MISSING.",
                        "Comprueba que las pistas de prueba ya no muestran AUSENTE.",
                    ),
                    t(
                        "Check that hot cue 1 is still saved.",
                        "Comprueba que el Hot Cue 1 sigue guardado.",
                    ),
                    t(
                        "Try RELINK again if the tracks stay missing.",
                        "Repite BUSCAR ARCHIVOS si siguen sin archivo.",
                    ),
                ],
            },
            Step {
                text: t(
                    "SLKTR will remove its test tracks and put your library back.",
                    "SLKTR quitará sus pistas de prueba y dejará tu biblioteca como estaba.",
                ),
                expected: t(
                    "The test tracks are removed.",
                    "Las pistas de prueba ya no están.",
                ),
                kind: StepKind::Change(Action::RemoveTestTracks),
                help: &[
                    t(
                        "Say yes so SLKTR can remove its test tracks.",
                        "Di que sí para que SLKTR quite sus pistas de prueba.",
                    ),
                    t(
                        "Your own tracks and crates stay.",
                        "Tus pistas y tus crates se quedan.",
                    ),
                    t(
                        "Check the library when it finishes.",
                        "Revisa la biblioteca cuando termine.",
                    ),
                ],
            },
        ],
    },
    TestDef {
        id: "P1",
        group: Group::Platform,
        audience: Audience::Mac,
        title: t("First start on a Mac", "Primer inicio en un Mac"),
        summary: t(
            "Installs SLKTR on a clean Mac and checks the microphone question and the Privacy and Security list.",
            "Instala SLKTR en un Mac limpio y comprueba la pregunta del micrófono y la lista de Privacidad y seguridad.",
        ),
        added_in: "0.2.0",
        minutes: 5,
        needs: &[],
        steps: &[
            Step {
                text: t(
                    "On a Mac that has never run SLKTR, download the release and follow the Mac install steps in the manual.",
                    "En un Mac que nunca haya ejecutado SLKTR, descarga la versión y sigue los pasos de instalación para Mac del manual.",
                ),
                expected: t(
                    "SLKTR opens and every step matches the manual.",
                    "SLKTR se abre y todos los pasos coinciden con el manual.",
                ),
                kind: StepKind::Do,
                help: &[
                    t(
                        "Use a Mac that has never run SLKTR.",
                        "Usa un Mac que nunca haya ejecutado SLKTR.",
                    ),
                    t(
                        "Follow the manual's Mac install steps exactly.",
                        "Sigue exactamente los pasos de instalación para Mac del manual.",
                    ),
                    t(
                        "Write down anything that differs.",
                        "Apunta todo lo que sea distinto.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Compare every install step with the manual.",
                    "Compara cada paso de instalación con el manual.",
                ),
                expected: t(
                    "Every install step matches.",
                    "Todos los pasos de instalación coinciden.",
                ),
                kind: StepKind::Ask {
                    question: t(
                        "Did every install step match what you saw?",
                        "¿Coincidieron todos los pasos de instalación con lo que viste?",
                    ),
                    good: YesNo::Yes,
                },
                help: &[
                    t(
                        "Read each install step in the manual again.",
                        "Vuelve a leer cada paso de instalación del manual.",
                    ),
                    t(
                        "Try again on a clean Mac if you can.",
                        "Inténtalo de nuevo en un Mac limpio si puedes.",
                    ),
                    t(
                        "Write down the first step that differed.",
                        "Apunta el primer paso que fue distinto.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Set a deck to LIVE (the FILE / LIVE button at the top of the deck) or turn on MIC.",
                    "Pon un plato en LIVE (el botón FILE / LIVE en la parte superior del plato) o activa MIC.",
                ),
                expected: t("macOS asks for the microphone.", "macOS pide el micrófono."),
                kind: StepKind::Do,
                help: &[
                    t(
                        "Click LIVE at the top of a deck and choose an input.",
                        "Haz clic en LIVE en la parte superior de un plato y elige una entrada.",
                    ),
                    t(
                        "Or turn on MIC in the top bar.",
                        "O activa MIC en la barra superior.",
                    ),
                    t(
                        "Watch for the macOS question.",
                        "Estate atento a la pregunta de macOS.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Look at the macOS question and at Privacy and Security in System Settings.",
                    "Mira la pregunta de macOS y Privacidad y seguridad en Ajustes del Sistema.",
                ),
                expected: t(
                    "macOS asks for the microphone and SLKTR appears in Privacy and Security.",
                    "macOS pide el micrófono y SLKTR aparece en Privacidad y seguridad.",
                ),
                kind: StepKind::Ask {
                    question: t(
                        "Did macOS ask for the microphone, and does SLKTR appear in Privacy and Security?",
                        "¿Pidió macOS el micrófono y aparece SLKTR en Privacidad y seguridad?",
                    ),
                    good: YesNo::Yes,
                },
                help: &[
                    t(
                        "Open System Settings, then Privacy and Security.",
                        "Abre Ajustes del Sistema y después Privacidad y seguridad.",
                    ),
                    t("Look under Microphone.", "Mira en Micrófono."),
                    t(
                        "Check that the SLKTR switch is listed.",
                        "Comprueba que aparece el interruptor de SLKTR.",
                    ),
                ],
            },
        ],
    },
    TestDef {
        id: "P2",
        group: Group::Platform,
        audience: Audience::Linux,
        title: t("First start on Linux", "Primer inicio en Linux"),
        summary: t(
            "Installs SLKTR on a clean Linux computer, plays a track and checks that no extra package is missing from the manual.",
            "Instala SLKTR en una computadora limpia con Linux, reproduce una pista y comprueba que al manual no le falta ningún paquete adicional.",
        ),
        added_in: "0.2.0",
        minutes: 5,
        needs: &[],
        steps: &[
            Step {
                text: t(
                    "On a computer that has never run SLKTR, download the release and follow the Linux install steps in the manual.",
                    "En una computadora que nunca haya ejecutado SLKTR, descarga la versión y sigue los pasos de instalación para Linux del manual.",
                ),
                expected: t(
                    "SLKTR opens and every step matches the manual.",
                    "SLKTR se abre y todos los pasos coinciden con el manual.",
                ),
                kind: StepKind::Do,
                help: &[
                    t(
                        "Use a computer that has never run SLKTR.",
                        "Usa una computadora que nunca haya ejecutado SLKTR.",
                    ),
                    t(
                        "Follow the manual's Linux install steps exactly.",
                        "Sigue exactamente los pasos de instalación para Linux del manual.",
                    ),
                    t(
                        "Write down anything that differs.",
                        "Apunta todo lo que sea distinto.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Compare every install step with the manual.",
                    "Compara cada paso de instalación con el manual.",
                ),
                expected: t(
                    "Every install step matches.",
                    "Todos los pasos de instalación coinciden.",
                ),
                kind: StepKind::Ask {
                    question: t(
                        "Did every install step match what you saw?",
                        "¿Coincidieron todos los pasos de instalación con lo que viste?",
                    ),
                    good: YesNo::Yes,
                },
                help: &[
                    t(
                        "Read each install step in the manual again.",
                        "Vuelve a leer cada paso de instalación del manual.",
                    ),
                    t(
                        "Try again on a clean computer if you can.",
                        "Inténtalo de nuevo en una computadora limpia si puedes.",
                    ),
                    t(
                        "Write down the first step that differed.",
                        "Apunta el primer paso que fue distinto.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Play a track on Deck A.",
                    "Reproduce una pista en el plato A.",
                ),
                expected: t("Deck A plays sound.", "El plato A reproduce sonido."),
                kind: StepKind::Check(Check::DeckPlaying(DeckId::A)),
                help: &[
                    t(
                        "Load a track on Deck A and press PLAY.",
                        "Carga una pista en el plato A y pulsa PLAY.",
                    ),
                    t(
                        "Choose an output in Settings -> Audio Routing.",
                        "Elige una salida en Ajustes -> Ruteo de audio.",
                    ),
                    t(
                        "Check that Deck A is not paused.",
                        "Comprueba que el plato A no está en pausa.",
                    ),
                ],
            },
            Step {
                text: t(
                    "Check whether you had to install any package that the manual does not name.",
                    "Comprueba si tuviste que instalar algún paquete que el manual no nombra.",
                ),
                expected: t(
                    "No extra package was missing from the manual.",
                    "Al manual no le faltaba ningún paquete adicional.",
                ),
                kind: StepKind::Ask {
                    question: t(
                        "Did any package need to be installed that the manual does not name?",
                        "¿Hizo falta instalar algún paquete que el manual no nombra?",
                    ),
                    good: YesNo::No,
                },
                help: &[
                    t(
                        "Read the install steps in the manual again.",
                        "Vuelve a leer los pasos de instalación del manual.",
                    ),
                    t(
                        "Write down the name of any extra package.",
                        "Apunta el nombre de cualquier paquete adicional.",
                    ),
                    t(
                        "Try the install again on a clean computer.",
                        "Prueba de nuevo la instalación en una computadora limpia.",
                    ),
                ],
            },
        ],
    },
];

pub fn find(id: &str) -> Option<&'static TestDef> {
    TESTS.iter().find(|test| test.id.eq_ignore_ascii_case(id))
}

fn audience_text(audience: Audience) -> Option<&'static str> {
    match audience {
        Audience::Everyone => None,
        Audience::Windows => Some("Windows users"),
        Audience::Mac => Some("Mac users"),
        Audience::Linux => Some("Linux users"),
        Audience::Developer => Some("developers only"),
    }
}

fn need_text(need: Need) -> &'static str {
    match need {
        Need::AsioOutput => "an ASIO sound interface",
        Need::ChosenOutput => "a Windows sound output chosen by name, not System Default",
        Need::DefaultOutput => "Windows with System Default as the sound output",
        Need::Headphones => "a headphone output",
        Need::Controller => "a MIDI controller",
        Need::VolumeFaders => "a controller with volume faders",
        Need::BandKnob => "a controller with band knobs",
        Need::LoadButton => "a controller with a load button",
        Need::TwoControls => "two mapped controls that move one setting",
        Need::Turntable => "a turntable",
        Need::LineTurntable => "a turntable on a line input, without a phono preamp",
        Need::TimecodeRecord => "a timecode control record",
        Need::SplitterCable => "a stereo splitter cable",
        Need::OldMapping => "a mapping saved in 0.2.1 or earlier",
    }
}

fn needs_text(test: &TestDef) -> String {
    if test.needs.is_empty() {
        return "nothing extra".into();
    }
    let mut needs: Vec<&str> = test.needs.iter().map(|need| need_text(*need)).collect();
    if needs.iter().any(|need| need.starts_with("a controller")) {
        needs.retain(|need| *need != need_text(Need::Controller));
    }
    needs.join(", ")
}

/// Every test with its steps, as Markdown. The same input always gives the same text.
pub fn markdown() -> String {
    let mut out = String::new();
    for (index, test) in TESTS.iter().enumerate() {
        if index > 0 {
            out.push('\n');
        }
        out.push_str(&format!(
            "### {}. {}\n\n{}\n\n",
            test.id, test.title.en, test.summary.en
        ));
        if let Some(audience) = audience_text(test.audience) {
            out.push_str(&format!("- For: {audience}\n"));
        }
        out.push_str(&format!("- Needs: {}\n", needs_text(test)));
        out.push_str(&format!("- Time: about {} minutes\n\n", test.minutes));
        for (step_index, step) in test.steps.iter().enumerate() {
            let mut line = |text: String| out.push_str(&format!("{text}\n"));
            line(format!("{}. {}", step_index + 1, step.text.en));
            let checked_by = match step.kind {
                StepKind::Ask { question, .. } => {
                    line(format!("   - **Question:** {}", question.en));
                    "you"
                }
                StepKind::Do => "you",
                StepKind::Check(_) => "SLKTR",
                StepKind::Change(_) => "SLKTR, after you say yes",
            };
            let help: Vec<&str> = step.help.iter().map(|line| line.en).collect();
            line(format!("   - **Expected:** {}", step.expected.en));
            line(format!("   - **Checked by:** {checked_by}"));
            line(format!("   - **If not:** {}", help.join(" ")));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn all_text(test: &TestDef) -> Vec<String> {
        let mut texts = vec![test.title.en.to_string(), test.summary.en.to_string()];
        for step in test.steps {
            texts.push(step.text.en.to_string());
            texts.push(step.expected.en.to_string());
            if let StepKind::Ask { question, .. } = step.kind {
                texts.push(question.en.to_string());
            }
            for help in step.help {
                texts.push(help.en.to_string());
            }
        }
        texts
    }

    #[test]
    fn every_test_is_unique_complete_and_puts_changes_back() {
        // Ids are unique and in order.
        {
            let expected = [
                "A1", "A2", "A3", "A4", "A5", "A6", "A7", "M1", "M2", "M3", "M4", "M5", "M6", "M7",
                "V1", "V2", "V3", "V4", "V5", "L1", "L2", "P1", "P2",
            ];
            let actual: Vec<&str> = TESTS.iter().map(|test| test.id).collect();
            assert_eq!(actual, expected);
            let unique: BTreeSet<&str> = actual.iter().copied().collect();
            assert_eq!(unique.len(), actual.len());
        }
        // Every test is plain short and complete.
        {
            for test in TESTS {
                assert!(
                    !test.title.en.is_empty() && test.title.en.len() <= 40,
                    "title of {}",
                    test.id
                );
                assert!(test.summary.en.len() >= 30, "summary of {}", test.id);
                assert!(!test.steps.is_empty(), "steps of {}", test.id);
                assert!(test.steps.len() <= 11, "too many steps in {}", test.id);
                let mut waiting_minutes = 0u16;
                for step in test.steps {
                    assert!(!step.text.en.trim().is_empty(), "text in {}", test.id);
                    assert!(
                        !step.expected.en.trim().is_empty(),
                        "expected in {}",
                        test.id
                    );
                    assert!(
                        (1..=3).contains(&step.help.len()),
                        "help count in {}",
                        test.id
                    );
                    for help in step.help {
                        assert!(!help.en.trim().is_empty(), "empty help in {}", test.id);
                    }
                    if let StepKind::Check(Check::NoNewDropouts { minutes }) = step.kind {
                        waiting_minutes = waiting_minutes.saturating_add(minutes);
                    }
                }
                assert!(
                    test.minutes >= waiting_minutes,
                    "minutes of {} is shorter than its waiting steps",
                    test.id
                );
                for text in all_text(test) {
                    assert!(text.is_ascii(), "non-ASCII text in {}: {text:?}", test.id);
                    let lower = text.to_ascii_lowercase();
                    assert!(
                        !lower.contains("press enter"),
                        "press Enter in {}: {text:?}",
                        test.id
                    );
                    assert!(
                        !lower
                            .split(|c: char| !c.is_ascii_alphanumeric())
                            .any(|word| word == "type"),
                        "type in {}: {text:?}",
                        test.id
                    );
                }
            }
        }
        // Changes are put back.
        {
            for test in TESTS {
                let steps = test.steps;
                let mut buffer_changed = false;
                let mut pickup_on = false;
                let mut added = false;
                let mut moved = false;
                for step in steps {
                    if let StepKind::Change(action) = step.kind {
                        match action {
                            Action::SmallBuffer => {
                                assert!(!buffer_changed, "double small buffer in {}", test.id);
                                buffer_changed = true;
                            }
                            Action::NormalBuffer => {
                                assert!(
                                    buffer_changed,
                                    "normal buffer before small buffer in {}",
                                    test.id
                                );
                                buffer_changed = false;
                            }
                            Action::PickupOn => {
                                pickup_on = true;
                            }
                            Action::PickupOff => {
                                pickup_on = false;
                            }
                            Action::AddTestTracks => added = true,
                            Action::MoveTestTracks => moved = true,
                            Action::RemoveTestTracks => {
                                assert!(added || moved, "remove without add in {}", test.id);
                                added = false;
                                moved = false;
                            }
                            Action::SetIsolator(_) | Action::IsolatorSweep => {}
                        }
                    }
                }
                assert!(!buffer_changed, "small buffer left changed in {}", test.id);
                assert!(!pickup_on, "pickup left on in {}", test.id);
                assert!(!added && !moved, "test tracks left changed in {}", test.id);
            }
        }
    }

    #[test]
    fn every_line_says_the_same_in_spanish() {
        let digits = |text: &str| -> String { text.chars().filter(char::is_ascii_digit).collect() };
        for test in TESTS {
            assert!(
                test.title.es.chars().count() <= 40,
                "Spanish title of {}",
                test.id
            );
            let mut lines = vec![test.title, test.summary];
            for step in test.steps {
                lines.extend([step.text, step.expected]);
                lines.extend(step.help);
                if let StepKind::Ask { question, .. } = step.kind {
                    assert!(
                        question.es.contains('¿') && question.es.ends_with('?'),
                        "{}",
                        question.es
                    );
                    lines.push(question);
                }
            }
            for line in lines {
                assert!(
                    !line.es.trim().is_empty() && line.es != line.en,
                    "{}: no Spanish for {:?}",
                    test.id,
                    line.en
                );
                // A lost number changes a limit or a wait.
                assert_eq!(digits(line.es), digits(line.en), "{}", line.es);
            }
        }
    }

    #[test]
    fn the_manual_lists_every_test() {
        let manual = include_str!("../../../docs/equipment-tests.md");
        let row = |test: &TestDef| {
            format!(
                "| `{}` | {} | {} | {} min |",
                test.id,
                test.title.en,
                needs_text(test),
                test.minutes
            )
        };
        let wanted: Vec<String> = TESTS
            .iter()
            .filter(|test| test.audience != Audience::Developer)
            .map(row)
            .collect();
        let listed: Vec<&str> = manual
            .lines()
            .map(str::trim_end)
            .filter(|line| line.starts_with("| `"))
            .collect();
        assert_eq!(listed, wanted, "Update docs/equipment-tests.md");
    }
}
