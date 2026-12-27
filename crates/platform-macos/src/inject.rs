//! Aplica o que chega de quem controla. As contas ficam aqui; quem fala com o macOS é [`Desk`].

use crate::clicks::Clicks;
use crate::diagnosis::RECEIVE_LIMITS;
use crate::keys::{CAPS_LOCK, Modifiers, flags, marks};
use crate::pointer::{Point, Rest, Track, confine};
use crate::wheel::{Rollover, Turn};
use kkvm_input_map::{MacKey, button, to_mac};
use kkvm_platform::{
    InjectError, Injector, KeyUsage, Limitation, Monitor, Phase, RepeatOwner, ScrollUnit,
    denormalize,
};
use std::time::Duration;

/// Evento pronto para o sistema.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Output {
    Key {
        code: u16,
        phase: Phase,
        repeat: bool,
    },
    Auxiliary {
        code: u8,
        phase: Phase,
        repeat: bool,
    },
    Pointer {
        at: Point,
        action: Action,
        /// Deslocamento pedido, inclusive contra a borda. Há aplicativos que só leem isso.
        delta: (i64, i64),
        click: i64,
    },
    Scroll {
        at: Point,
        turn: Turn,
    },
}

/// O que o ponteiro fez. Botões na numeração do macOS.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Move,
    Drag(u32),
    Press(u32),
    Release(u32),
}

/// O sistema de quem recebe.
pub(crate) trait Desk: Send {
    /// Entrega um evento marcado como nosso, com exatamente estas flags.
    fn post(&mut self, output: Output, flags: u64) -> Result<(), InjectError>;
    /// Se a trava de Caps Lock está ligada. A leitura demora a acompanhar uma troca.
    fn caps(&mut self) -> Option<bool>;
    fn set_caps(&mut self, on: bool) -> Result<(), InjectError>;
    fn cursor(&mut self) -> Option<Point>;
    fn monitors(&mut self) -> Vec<Monitor>;
    /// Se o código está pressionado no teclado físico.
    fn held(&mut self, code: u16) -> bool;
    /// Se a permissão e a sessão ainda valem.
    fn usable(&mut self) -> bool;
    /// Atraso e intervalo de repetição configurados.
    fn repeat(&mut self) -> (Duration, Duration);
    /// Relógio monotônico.
    fn now(&self) -> Duration;
}

pub(crate) struct Applier<D> {
    desk: D,
    held: Modifiers,
    /// Botões mantidos, um bit por número.
    buttons: u32,
    clicks: Clicks,
    click: i64,
    track: Track,
    travel: (Rest, Rest),
    rollover: Rollover,
    /// A última troca de Caps Lock pedida por nós, e quando.
    lock: Option<(bool, Duration)>,
    monitors: Vec<Monitor>,
    /// Quando telas e permissão foram conferidas.
    checked: Option<Duration>,
    repeat: (Duration, Duration),
}

impl<D: Desk> Applier<D> {
    /// Tempo entre conferências de telas e permissão. Uma pressão nova sempre confere.
    const RECHECK: Duration = Duration::from_millis(250);
    /// Quanto vale a trava que pedimos, antes de voltar a acreditar na leitura do sistema.
    const SETTLE: Duration = Duration::from_millis(250);

    pub(crate) fn new(mut desk: D, double_click: Duration) -> Self {
        let repeat = desk.repeat();
        let monitors = desk.monitors();
        Self {
            desk,
            held: Modifiers::default(),
            buttons: 0,
            clicks: Clicks::new(double_click),
            click: 1,
            track: Track::default(),
            travel: Default::default(),
            rollover: Rollover::default(),
            lock: None,
            monitors,
            checked: None,
            repeat,
        }
    }

    /// Confere se ainda dá para aplicar. Solturas nunca passam por aqui: elas são tentadas sempre.
    fn ready(&mut self, pressing: bool) -> Result<Duration, InjectError> {
        let now = self.desk.now();
        let due = self
            .checked
            .is_none_or(|t| now.saturating_sub(t) >= Self::RECHECK);
        if (due || pressing) && !self.desk.usable() {
            return Err(InjectError::Lost);
        }
        if due {
            self.monitors = self.desk.monitors();
            self.checked = Some(now);
        }
        Ok(now)
    }

    fn post(&mut self, output: Output) -> Result<(), InjectError> {
        let own = match output {
            Output::Key { code, .. } => marks(code),
            _ => 0,
        };
        let caps = match self.caps() {
            Some(true) => flags::CAPS,
            _ => 0,
        };
        self.desk.post(output, own | self.held.flags() | caps)
    }

    /// Se a trava de Caps Lock está ligada. Logo depois de uma troca nossa, a leitura ainda traz o estado
    /// anterior: a letra seguinte sairia errada, e um segundo toque não desfaria o primeiro.
    fn caps(&mut self) -> Option<bool> {
        match self.lock {
            Some((on, when)) if self.desk.now().saturating_sub(when) < Self::SETTLE => Some(on),
            _ => self.desk.caps(),
        }
    }

    fn toggle_caps(&mut self) -> Result<(), InjectError> {
        let on = !self.caps().ok_or(InjectError::Rejected)?;
        self.desk.set_caps(on)?;
        self.lock = Some((on, self.desk.now()));
        Ok(())
    }

    fn place(&mut self, now: Duration, to: Point, delta: Point) -> Result<(), InjectError> {
        self.track.arrive(now, to);
        let action = match self.buttons {
            0 => Action::Move,
            held => Action::Drag(held.trailing_zeros()),
        };
        let delta = (self.travel.0.take(delta.x), self.travel.1.take(delta.y));
        self.post(Output::Pointer {
            at: to,
            action,
            delta,
            click: if self.buttons == 0 { 0 } else { self.click },
        })
    }

    fn locate(&mut self, now: Duration) -> Point {
        self.track.locate(now, || self.desk.cursor())
    }
}

impl<D: Desk> Injector for Applier<D> {
    fn repeat(&self) -> RepeatOwner {
        RepeatOwner::Receiver {
            delay: self.repeat.0,
            interval: self.repeat.1,
        }
    }

    fn key(&mut self, key: KeyUsage, phase: Phase, repeat: bool) -> Result<(), InjectError> {
        let native = to_mac(key).ok_or(InjectError::Unmapped)?;
        if phase == Phase::Down {
            self.ready(!repeat)?;
        }
        if key == CAPS_LOCK {
            // É uma trava: a descida troca o estado e a subida não muda nada.
            return match phase {
                Phase::Down if !repeat => self.toggle_caps(),
                _ => Ok(()),
            };
        }
        if self.held.set(key, phase) && repeat {
            return Ok(());
        }
        self.post(match native {
            MacKey::Virtual(code) => Output::Key {
                code,
                phase,
                repeat,
            },
            MacKey::Auxiliary(code) => Output::Auxiliary {
                code,
                phase,
                repeat,
            },
        })
    }

    fn button(&mut self, button: u8, phase: Phase) -> Result<(), InjectError> {
        let number = button::to_mac(button).ok_or(InjectError::Unmapped)?;
        let now = match phase {
            Phase::Down => self.ready(true)?,
            Phase::Up => self.desk.now(),
        };
        let at = self.locate(now);
        self.click = self.clicks.count(button, phase, at, now);
        let action = match phase {
            Phase::Down => {
                self.buttons |= 1 << number;
                Action::Press(number)
            }
            Phase::Up => {
                self.buttons &= !(1 << number);
                Action::Release(number)
            }
        };
        self.post(Output::Pointer {
            at,
            action,
            delta: (0, 0),
            click: self.click,
        })
    }

    fn move_by(&mut self, dx: i64, dy: i64) -> Result<(), InjectError> {
        let now = self.ready(false)?;
        let from = self.locate(now);
        let delta = Point {
            x: dx as f64 / 256.0,
            y: dy as f64 / 256.0,
        };
        let to = Point {
            x: from.x + delta.x,
            y: from.y + delta.y,
        };
        let to = confine(&self.monitors, from, to);
        self.place(now, to, delta)
    }

    fn move_to(&mut self, monitor: u8, x: u32, y: u32) -> Result<(), InjectError> {
        let now = self.ready(false)?;
        // A geometria pode ter mudado no caminho: só este movimento é descartado.
        let target = self
            .monitors
            .iter()
            .find(|m| m.index == monitor)
            .ok_or(InjectError::Unmapped)?;
        let (x, y) = denormalize(target, x, y);
        let from = self.locate(now);
        let delta = Point {
            x: x - from.x,
            y: y - from.y,
        };
        self.place(now, Point { x, y }, delta)
    }

    fn scroll(&mut self, dx: i32, dy: i32, unit: ScrollUnit) -> Result<(), InjectError> {
        let now = self.ready(false)?;
        let Some(turn) = self.rollover.apply(dx, dy, unit) else {
            return Ok(());
        };
        let at = self.locate(now);
        self.post(Output::Scroll { at, turn })
    }

    fn held_locally(&mut self, key: KeyUsage) -> Option<bool> {
        // A trava ligada aparece como tecla pressionada, e as de mídia não têm estado.
        match to_mac(key)? {
            MacKey::Virtual(code) if key != CAPS_LOCK => Some(self.desk.held(code)),
            _ => None,
        }
    }

    fn monitors(&mut self) -> Vec<Monitor> {
        self.monitors = self.desk.monitors();
        self.monitors.clone()
    }

    fn limitations(&self) -> Vec<Limitation> {
        RECEIVE_LIMITS.to_vec()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kkvm_platform::order_monitors;
    use kkvm_receiver::{Limits, Receiver, Status};
    use kkvm_wire::{Anchor, Body, Lane, Packet, PointerMode, StopReason};
    use std::sync::{Arc, Mutex, MutexGuard};

    /// Sistema simulado. Guarda o que foi pedido, com as flags que cada evento levaria.
    #[derive(Default)]
    struct State {
        posted: Vec<(Output, u64)>,
        /// O que a leitura diz, e a troca que ela ainda não acompanhou.
        caps: bool,
        pending: Option<(Duration, bool)>,
        cursor: Option<Point>,
        monitors: Vec<Monitor>,
        held: Vec<u16>,
        dead: bool,
        now: Duration,
    }

    /// Atraso simulado da leitura da trava.
    const LAG: Duration = Duration::from_millis(50);

    #[derive(Clone, Default)]
    struct Fake(Arc<Mutex<State>>);

    impl Fake {
        fn state(&self) -> MutexGuard<'_, State> {
            self.0.lock().unwrap()
        }

        fn wait(&self, ms: u64) {
            self.state().now += Duration::from_millis(ms);
        }

        fn posted(&self) -> Vec<(Output, u64)> {
            std::mem::take(&mut self.state().posted)
        }

        fn only(&self) -> Output {
            let posted = self.posted();
            assert_eq!(posted.len(), 1, "{posted:?}");
            posted[0].0
        }
    }

    impl Desk for Fake {
        fn post(&mut self, output: Output, flags: u64) -> Result<(), InjectError> {
            self.state().posted.push((output, flags));
            Ok(())
        }
        fn caps(&mut self) -> Option<bool> {
            let mut state = self.state();
            if let Some((when, on)) = state.pending
                && state.now >= when
            {
                (state.caps, state.pending) = (on, None);
            }
            Some(state.caps)
        }
        fn set_caps(&mut self, on: bool) -> Result<(), InjectError> {
            let mut state = self.state();
            state.pending = Some((state.now + LAG, on));
            Ok(())
        }
        fn cursor(&mut self) -> Option<Point> {
            self.state().cursor
        }
        fn monitors(&mut self) -> Vec<Monitor> {
            order_monitors(self.state().monitors.clone())
        }
        fn held(&mut self, code: u16) -> bool {
            self.state().held.contains(&code)
        }
        fn usable(&mut self) -> bool {
            !self.state().dead
        }
        fn repeat(&mut self) -> (Duration, Duration) {
            (Duration::from_millis(500), Duration::from_millis(80))
        }
        fn now(&self) -> Duration {
            self.state().now
        }
    }

    fn screen(x: i32, y: i32, width: u32, height: u32, primary: bool) -> Monitor {
        Monitor {
            index: 0,
            x,
            y,
            width,
            height,
            scale_milli: 2_000,
            primary,
        }
    }

    fn bench() -> (Fake, Applier<Fake>) {
        let fake = Fake::default();
        {
            let mut state = fake.state();
            state.cursor = Some(Point { x: 100.0, y: 100.0 });
            state.monitors = vec![
                screen(-1_280, 0, 1_280, 720, false),
                screen(0, 0, 1_440, 900, true),
            ];
        }
        (fake.clone(), Applier::new(fake, Duration::from_millis(500)))
    }

    const SHIFT: KeyUsage = KeyUsage::keyboard(0xE1);
    const A: KeyUsage = KeyUsage::keyboard(0x04);

    fn key(code: u16, phase: Phase) -> Output {
        Output::Key {
            code,
            phase,
            repeat: false,
        }
    }

    #[test]
    fn a_tecla_leva_so_os_modificadores_que_nos_seguramos() {
        let (fake, mut inject) = bench();
        for (k, phase) in [
            (SHIFT, Phase::Down),
            (A, Phase::Down),
            (SHIFT, Phase::Up),
            (A, Phase::Up),
        ] {
            inject.key(k, phase, false).unwrap();
        }
        let shift = flags::SHIFT | 0x2;
        assert_eq!(
            fake.posted(),
            [
                (key(0x38, Phase::Down), shift),
                (key(0x00, Phase::Down), shift),
                (key(0x38, Phase::Up), 0),
                (key(0x00, Phase::Up), 0),
            ]
        );
    }

    #[test]
    fn a_marca_de_uma_tecla_nao_passa_para_a_seguinte() {
        let (fake, mut inject) = bench();
        for usage in [0x52, 0x41, 0x59, 0x04] {
            inject
                .key(KeyUsage::keyboard(usage), Phase::Down, false)
                .unwrap();
        }
        let flags: Vec<_> = fake.posted().into_iter().map(|(_, f)| f).collect();
        // Seta para cima, F8, 1 do teclado numérico e A.
        let arrow = flags::FN | flags::NUMPAD;
        assert_eq!(flags, [arrow, flags::FN, flags::NUMPAD, 0]);
    }

    #[test]
    fn caps_lock_troca_a_trava_uma_vez_por_toque() {
        let (fake, mut inject) = bench();
        inject.key(CAPS_LOCK, Phase::Down, false).unwrap();
        inject.key(CAPS_LOCK, Phase::Down, true).unwrap();
        inject.key(CAPS_LOCK, Phase::Up, false).unwrap();
        fake.wait(1_000);
        inject.key(A, Phase::Down, false).unwrap();
        assert_eq!(fake.posted(), [(key(0x00, Phase::Down), flags::CAPS)]);
        inject.key(CAPS_LOCK, Phase::Down, false).unwrap();
        fake.wait(1_000);
        inject.key(A, Phase::Up, false).unwrap();
        assert_eq!(fake.posted(), [(key(0x00, Phase::Up), 0)]);
        // Trava ligada não é tecla mantida: não pode parecer conflito com quem está aqui.
        fake.state().held = vec![0x39];
        assert_eq!(inject.held_locally(CAPS_LOCK), None);
    }

    #[test]
    fn caps_lock_vale_na_letra_seguinte_e_dois_toques_se_desfazem() {
        let (fake, mut inject) = bench();
        for k in [CAPS_LOCK, A, CAPS_LOCK, A] {
            inject.key(k, Phase::Down, false).unwrap();
        }
        let a = key(0x00, Phase::Down);
        assert_eq!(fake.posted(), [(a, flags::CAPS), (a, 0)]);
        fake.wait(1_000);
        assert_eq!(inject.desk.caps(), Some(false));
        // Depois do prazo vale a leitura: quem está aqui também usa a trava.
        fake.state().caps = true;
        inject.key(A, Phase::Down, false).unwrap();
        assert_eq!(fake.posted(), [(a, flags::CAPS)]);
    }

    #[test]
    fn repeticao_so_em_tecla_comum_e_marcada() {
        let (fake, mut inject) = bench();
        inject.key(SHIFT, Phase::Down, true).unwrap();
        assert_eq!(fake.posted(), []);
        inject.key(A, Phase::Down, true).unwrap();
        assert_eq!(
            fake.only(),
            Output::Key {
                code: 0,
                phase: Phase::Down,
                repeat: true
            }
        );
        assert_eq!(
            inject.repeat(),
            RepeatOwner::Receiver {
                delay: Duration::from_millis(500),
                interval: Duration::from_millis(80)
            }
        );
    }

    #[test]
    fn midia_vai_como_tecla_auxiliar_e_o_que_nao_existe_e_recusado() {
        let (fake, mut inject) = bench();
        inject
            .key(KeyUsage::consumer(0xCD), Phase::Down, false)
            .unwrap();
        assert_eq!(
            fake.only(),
            Output::Auxiliary {
                code: 16,
                phase: Phase::Down,
                repeat: false
            }
        );
        let unknown = KeyUsage::keyboard(0xA5);
        assert_eq!(
            inject.key(unknown, Phase::Down, false),
            Err(InjectError::Unmapped)
        );
        assert_eq!(inject.held_locally(unknown), None);
        assert_eq!(inject.button(17, Phase::Down), Err(InjectError::Unmapped));
        assert_eq!(fake.posted(), []);
    }

    fn pointer(output: Output) -> (Point, Action, (i64, i64), i64) {
        let Output::Pointer {
            at,
            action,
            delta,
            click,
        } = output
        else {
            panic!("{output:?}");
        };
        (at, action, delta, click)
    }

    #[test]
    fn movimento_acumula_fracao_e_para_na_borda_sem_perder_o_deslocamento() {
        let (fake, mut inject) = bench();
        for _ in 0..8 {
            inject.move_by(64, 0).unwrap();
        }
        let moves: Vec<_> = fake.posted().into_iter().map(|(o, _)| pointer(o)).collect();
        assert_eq!(moves[7].0, Point { x: 102.0, y: 100.0 });
        assert_eq!(moves.iter().map(|m| m.2.0).sum::<i64>(), 2);
        inject.move_by(5_000 * 256, 0).unwrap();
        let (at, action, delta, _) = pointer(fake.only());
        assert!(at.x < 1_440.0 && at.x > 1_439.0, "{at:?}");
        assert_eq!((action, delta), (Action::Move, (5_000, 0)));
    }

    #[test]
    fn arraste_usa_o_botao_mantido_e_o_clique_da_descida() {
        let (fake, mut inject) = bench();
        inject.button(button::RIGHT, Phase::Down).unwrap();
        inject.button(button::RIGHT, Phase::Up).unwrap();
        inject.button(button::RIGHT, Phase::Down).unwrap();
        fake.posted();
        inject.move_by(256, 256).unwrap();
        let (at, action, _, click) = pointer(fake.only());
        assert_eq!(at, Point { x: 101.0, y: 101.0 });
        assert_eq!((action, click), (Action::Drag(1), 2));
        inject.button(button::LEFT, Phase::Down).unwrap();
        fake.posted();
        inject.move_by(256, 0).unwrap();
        assert_eq!(pointer(fake.only()).1, Action::Drag(0));
        inject.button(button::LEFT, Phase::Up).unwrap();
        inject.button(button::RIGHT, Phase::Up).unwrap();
        fake.posted();
        inject.move_by(256, 0).unwrap();
        assert_eq!(pointer(fake.only()).1, Action::Move);
    }

    #[test]
    fn posicao_absoluta_alcanca_os_cantos_de_cada_tela() {
        let (fake, mut inject) = bench();
        for (monitor, x, y, expected) in [
            (0, 0, 0, (0.0, 0.0)),
            (0, u32::MAX, u32::MAX, (1_439.0, 899.0)),
            (1, 0, u32::MAX, (-1_280.0, 719.0)),
        ] {
            inject.move_to(monitor, x, y).unwrap();
            let at = pointer(fake.only()).0;
            assert_eq!((at.x, at.y), expected);
        }
        assert_eq!(inject.move_to(2, 0, 0), Err(InjectError::Unmapped));
    }

    #[test]
    fn tela_ligada_no_meio_passa_a_valer() {
        let (fake, mut inject) = bench();
        inject.move_to(0, u32::MAX, 0).unwrap();
        fake.state()
            .monitors
            .push(screen(1_440, 0, 1_000, 900, false));
        fake.wait(300);
        fake.state().cursor = Some(Point { x: 1_439.0, y: 0.0 });
        fake.posted();
        inject.move_by(100 * 256, 0).unwrap();
        assert_eq!(pointer(fake.only()).0, Point { x: 1_539.0, y: 0.0 });
        assert_eq!(inject.monitors().len(), 3);
    }

    #[test]
    fn sem_permissao_nada_novo_e_aplicado_mas_a_soltura_e_tentada() {
        let (fake, mut inject) = bench();
        inject.key(A, Phase::Down, false).unwrap();
        inject.button(button::LEFT, Phase::Down).unwrap();
        fake.posted();
        fake.state().dead = true;
        assert_eq!(
            inject.key(SHIFT, Phase::Down, false),
            Err(InjectError::Lost)
        );
        assert_eq!(
            inject.button(button::RIGHT, Phase::Down),
            Err(InjectError::Lost)
        );
        fake.wait(300);
        assert_eq!(inject.move_by(256, 0), Err(InjectError::Lost));
        assert_eq!(
            inject.scroll(0, 120, ScrollUnit::Notch120),
            Err(InjectError::Lost)
        );
        assert_eq!(fake.posted(), []);
        inject.key(A, Phase::Up, false).unwrap();
        inject.button(button::LEFT, Phase::Up).unwrap();
        assert_eq!(fake.posted().len(), 2);
    }

    #[test]
    fn rolagem_sai_no_ponteiro_e_com_o_sinal_do_sistema() {
        let (fake, mut inject) = bench();
        inject.scroll(120, -120, ScrollUnit::Notch120).unwrap();
        assert_eq!(
            fake.only(),
            Output::Scroll {
                at: Point { x: 100.0, y: 100.0 },
                turn: Turn {
                    points: false,
                    vertical: -3,
                    horizontal: -3
                }
            }
        );
        inject.scroll(1, 1, ScrollUnit::Subpixel).unwrap();
        assert_eq!(fake.posted(), []);
    }

    #[test]
    fn com_o_receptor_real_o_fim_solta_so_o_que_foi_aplicado() {
        let (fake, inject) = bench();
        let mut receiver = Receiver::open(
            1,
            PointerMode::Relative,
            inject,
            Limits::default(),
            Duration::ZERO,
        );
        for (seq, key) in [(1, SHIFT), (2, A)] {
            let packet = Packet {
                generation: 1,
                seq,
                body: Body::Key {
                    key,
                    phase: Phase::Down,
                    anchor: Anchor::Relative {
                        motion_seq: 0,
                        total_x: 0,
                        total_y: 0,
                    },
                },
            };
            receiver
                .packet(Duration::ZERO, Lane::Input, &packet.encode().unwrap())
                .unwrap();
        }
        fake.posted();
        // Quem está aqui também segura Shift: essa tecla é da pessoa e não é solta.
        fake.state().held = vec![0x38];
        let silence = Limits::default().leash;
        assert_eq!(receiver.tick(silence), Err(StopReason::Timeout));
        assert_eq!(receiver.status(), Status::Closed(StopReason::Timeout));
        let released: Vec<_> = fake.posted().into_iter().map(|(o, _)| o).collect();
        assert_eq!(released, [key(0x00, Phase::Up)]);
    }
}
