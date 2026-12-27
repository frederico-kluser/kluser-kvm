//! O que quem recebe observa do próprio teclado. Sem chamadas ao sistema.

use crate::keys::{CAPS_LOCK, Key, KeyEvent};
use kkvm_platform::{KeyUsage, LocalSink, Phase, Verdict};
use std::sync::Arc;

/// Leva as teclas físicas ao [`LocalSink`].
pub(crate) struct Observer {
    sink: Arc<dyn LocalSink>,
    /// Teclas cuja descida foi consumida e que ainda não subiram.
    swallowed: Vec<KeyUsage>,
}

impl Observer {
    pub(crate) fn new(sink: Arc<dyn LocalSink>) -> Self {
        Self {
            sink,
            // Mais do que uma pessoa segura: assim nada é alocado no caminho da tecla.
            swallowed: Vec::with_capacity(16),
        }
    }

    /// Entrega uma tecla e diz se ela deve ser consumida. A repetição e a subida seguem a descida,
    /// para nenhum aplicativo ver metade de um toque.
    pub(crate) fn key(&mut self, event: KeyEvent) -> Verdict {
        match event.decode() {
            Key::Edge {
                key, repeat: true, ..
            } => self.verdict(key),
            Key::Edge {
                key,
                phase: Phase::Down,
                ..
            } => {
                let verdict = self.sink.key(key, Phase::Down);
                self.swallowed.retain(|k| *k != key);
                if verdict == Verdict::Swallow && self.swallowed.len() < self.swallowed.capacity() {
                    self.swallowed.push(key);
                }
                verdict
            }
            Key::Edge { key, .. } => {
                let verdict = self.verdict(key);
                self.sink.key(key, Phase::Up);
                self.swallowed.retain(|k| *k != key);
                verdict
            }
            Key::Toggle => {
                let verdict = self.sink.key(CAPS_LOCK, Phase::Down);
                self.sink.key(CAPS_LOCK, Phase::Up);
                verdict
            }
            Key::Unmapped => Verdict::Pass,
        }
    }

    pub(crate) fn session_changed(&self) {
        self.sink.session_changed();
    }

    fn verdict(&self, key: KeyUsage) -> Verdict {
        if self.swallowed.contains(&key) {
            Verdict::Swallow
        } else {
            Verdict::Pass
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::{CAPS_CODE, flags};
    use std::sync::Mutex;

    const F9: KeyUsage = KeyUsage::keyboard(0x42);
    const F9_CODE: u16 = 0x65;

    /// Consome só a tecla de parada, e só na descida.
    #[derive(Default)]
    struct Stop(Mutex<Vec<(KeyUsage, Phase)>>);

    impl LocalSink for Stop {
        fn key(&self, key: KeyUsage, phase: Phase) -> Verdict {
            self.0.lock().unwrap().push((key, phase));
            if key == F9 && phase == Phase::Down {
                Verdict::Swallow
            } else {
                Verdict::Pass
            }
        }
        fn stop(&self) {
            unreachable!("o macOS sempre diz a tecla");
        }
        fn session_changed(&self) {}
    }

    fn down(code: u16, repeat: bool) -> KeyEvent {
        KeyEvent::Down { code, repeat }
    }

    #[test]
    fn a_tecla_de_parada_some_inteira_e_o_resto_passa() {
        let sink = Arc::new(Stop::default());
        let mut observer = Observer::new(Arc::clone(&sink) as _);
        let up = |code| KeyEvent::Up { code };
        for (event, expected) in [
            (down(0x00, false), Verdict::Pass),
            (down(0x00, true), Verdict::Pass),
            (down(F9_CODE, false), Verdict::Swallow),
            (down(F9_CODE, true), Verdict::Swallow),
            (up(0x00), Verdict::Pass),
            (up(F9_CODE), Verdict::Swallow),
            // Solta de novo, sem descida: não é nossa.
            (up(F9_CODE), Verdict::Pass),
        ] {
            assert_eq!(observer.key(event), expected, "{event:?}");
        }
        let a = KeyUsage::keyboard(0x04);
        assert_eq!(
            *sink.0.lock().unwrap(),
            [
                (a, Phase::Down),
                (F9, Phase::Down),
                (a, Phase::Up),
                (F9, Phase::Up),
                (F9, Phase::Up)
            ],
            "a repetição não é atividade nova"
        );
    }

    #[test]
    fn caps_lock_conta_como_um_toque() {
        let sink = Arc::new(Stop::default());
        let mut observer = Observer::new(Arc::clone(&sink) as _);
        let caps = KeyEvent::Flags {
            code: CAPS_CODE,
            flags: flags::CAPS,
        };
        assert_eq!(observer.key(caps), Verdict::Pass);
        assert_eq!(
            *sink.0.lock().unwrap(),
            [(CAPS_LOCK, Phase::Down), (CAPS_LOCK, Phase::Up)]
        );
    }
}
