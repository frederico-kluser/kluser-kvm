//! P07: soltura garantida e detecção de falha unilateral.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use kkvm_input_flow::{Edge, Outbound, SendPolicy};
use kkvm_platform::{InjectError, Injector, RepeatOwner, ScrollUnit};
use kkvm_receiver::*;
use kkvm_wire::{Body, KeyUsage, Lane, Packet, Phase, PointerMode, StopReason};
use proptest::prelude::*;

const A: KeyUsage = KeyUsage::keyboard(0x04);
const SHIFT: KeyUsage = KeyUsage::keyboard(0xE1);
const MODE: PointerMode = PointerMode::Relative;

fn ms(v: u64) -> Time {
    Duration::from_millis(v)
}

/// Sistema de mentira que guarda o que está pressionado e pode falhar quando mandado.
#[derive(Clone, Default)]
struct Fake(Arc<Mutex<State>>);

#[derive(Default)]
struct State {
    down: HashSet<(u8, u16)>,
    log: Vec<(Phase, u16, bool)>,
    physical: HashSet<u16>,
    fail_next: Option<InjectError>,
    fail_flush: bool,
    system_repeats: bool,
    moves: (i64, i64),
}

impl Fake {
    fn with<R>(&self, f: impl FnOnce(&mut State) -> R) -> R {
        f(&mut self.0.lock().unwrap())
    }

    fn down(&self) -> usize {
        self.with(|s| s.down.len())
    }
}

impl Injector for Fake {
    fn repeat(&self) -> RepeatOwner {
        if self.with(|s| s.system_repeats) {
            RepeatOwner::System
        } else {
            RepeatOwner::Receiver {
                delay: ms(400),
                interval: ms(30),
            }
        }
    }
    fn key(&mut self, key: KeyUsage, phase: Phase, repeat: bool) -> Result<(), InjectError> {
        self.with(|s| {
            if let Some(e) = s.fail_next.take() {
                return Err(e);
            }
            s.log.push((phase, key.usage, repeat));
            match phase {
                Phase::Down => s.down.insert((0, key.usage)),
                Phase::Up => s.down.remove(&(0, key.usage)),
            };
            Ok(())
        })
    }
    fn button(&mut self, button: u8, phase: Phase) -> Result<(), InjectError> {
        self.with(|s| {
            if let Some(e) = s.fail_next.take() {
                return Err(e);
            }
            match phase {
                Phase::Down => s.down.insert((1, button.into())),
                Phase::Up => s.down.remove(&(1, button.into())),
            };
            Ok(())
        })
    }
    fn move_by(&mut self, dx: i64, dy: i64) -> Result<(), InjectError> {
        self.with(|s| s.moves = (s.moves.0 + dx, s.moves.1 + dy));
        Ok(())
    }
    fn move_to(&mut self, _: u8, _: u32, _: u32) -> Result<(), InjectError> {
        Ok(())
    }
    fn scroll(&mut self, _: i32, _: i32, _: ScrollUnit) -> Result<(), InjectError> {
        Ok(())
    }
    fn flush(&mut self) -> Result<(), InjectError> {
        match self.with(|s| s.fail_flush) {
            true => Err(InjectError::Lost),
            false => Ok(()),
        }
    }
    fn held_locally(&mut self, key: KeyUsage) -> Option<bool> {
        Some(self.with(|s| s.physical.contains(&key.usage)))
    }
}

fn open(fake: &Fake) -> (Outbound, Receiver<Fake>) {
    let out = Outbound::new(1, MODE, SendPolicy::default());
    (
        out,
        Receiver::open(1, MODE, fake.clone(), Limits::default(), ms(0)),
    )
}

fn key(key: KeyUsage, phase: Phase) -> Edge {
    Edge::Key { key, phase }
}

fn send(r: &mut Receiver<Fake>, now: Time, p: &Packet) -> Result<Notice, StopReason> {
    r.packet(now, p.body.lane(), &p.encode().unwrap())
}

/// Shift, A e botão esquerdo pressionados.
fn holding(fake: &Fake) -> (Outbound, Receiver<Fake>) {
    let (mut out, mut r) = open(fake);
    for edge in [
        key(SHIFT, Phase::Down),
        key(A, Phase::Down),
        Edge::Button {
            button: 1,
            phase: Phase::Down,
        },
    ] {
        send(&mut r, ms(1), &out.edge(edge)).unwrap();
    }
    assert_eq!((fake.down(), r.held_count()), (3, 3));
    (out, r)
}

#[test]
fn encerrar_solta_tudo_em_ordem_inversa_e_uma_vez() {
    let fake = Fake::default();
    let (_out, mut r) = holding(&fake);
    assert_eq!(r.close(StopReason::ControllerExit).released, 3);
    assert_eq!(fake.down(), 0);
    let ups: Vec<_> = fake.with(|s| {
        s.log
            .iter()
            .filter(|l| l.0 == Phase::Up)
            .map(|l| l.1)
            .collect()
    });
    assert_eq!(ups, [A.usage, SHIFT.usage], "o modificador sai por último");
    assert_eq!(
        r.close(StopReason::Timeout),
        Released::default(),
        "idempotente"
    );
    assert_eq!(
        r.status(),
        Status::Closed(StopReason::ControllerExit),
        "vale a primeira causa"
    );
}

#[test]
fn soltura_recusada_continua_registrada() {
    let fake = Fake::default();
    let (_out, mut r) = holding(&fake);
    let count = |released, failed| Released {
        released,
        kept: 0,
        failed,
    };
    // A primeira soltura é a do botão, a última pressionada.
    fake.with(|s| s.fail_next = Some(InjectError::Rejected));
    assert_eq!(r.close(StopReason::ControllerExit), count(2, 1));
    assert_eq!((fake.down(), r.held_count()), (1, 1));
    assert_eq!(r.close(StopReason::ControllerExit), count(1, 0));
    assert_eq!((fake.down(), r.released()), (0, count(3, 0)));

    // Um lote que o sistema não confirma não conta como solto.
    let fake = Fake::default();
    let (_out, mut r) = holding(&fake);
    fake.with(|s| s.fail_flush = true);
    assert_eq!(r.close(StopReason::ControllerExit), count(0, 3));
    fake.with(|s| s.fail_flush = false);
    assert_eq!(r.close(StopReason::ControllerExit), count(3, 0));
    let last = fake.with(|s| s.log.last().copied());
    assert_eq!(
        last,
        Some((Phase::Up, SHIFT.usage, false)),
        "a ordem não muda"
    );
}

#[test]
fn sem_mensagem_final_o_prazo_solta() {
    let fake = Fake::default();
    let (_out, mut r) = holding(&fake);
    r.alive(ms(100), ms(20));
    assert!(r.tick(ms(579)).is_ok());
    assert_eq!(
        r.tick(ms(580)),
        Err(StopReason::Timeout),
        "500 ms depois do último progresso"
    );
    assert_eq!(fake.down(), 0);
}

#[test]
fn noticia_velha_nao_estende_o_prazo() {
    let fake = Fake::default();
    let (_out, mut r) = holding(&fake);
    for t in (0..500).step_by(50) {
        r.alive(ms(t), ms(t));
    }
    assert_eq!(r.tick(ms(500)), Err(StopReason::Timeout));
}

#[test]
fn parada_repetida_e_dados_tardios_nao_agem() {
    let fake = Fake::default();
    let (mut out, mut r) = holding(&fake);
    let stop = out.reliable(Body::Stop {
        reason: StopReason::ControllerExit,
    });
    let late = out.edge(key(A, Phase::Down));
    assert_eq!(send(&mut r, ms(2), &stop), Err(StopReason::ControllerExit));
    assert_eq!(fake.down(), 0);
    let before = fake.with(|s| s.log.len());
    assert!(send(&mut r, ms(3), &stop).is_err());
    assert!(send(&mut r, ms(4), &late).is_err());
    assert_eq!(
        fake.with(|s| s.log.len()),
        before,
        "zero ações depois de encerrar"
    );
}

#[test]
fn pacote_de_sessao_anterior_encerra_sem_agir() {
    let fake = Fake::default();
    let mut old = Outbound::new(0, MODE, SendPolicy::default());
    let (_out, mut r) = open(&fake);
    assert_eq!(
        send(&mut r, ms(1), &old.edge(key(A, Phase::Down))),
        Err(StopReason::Protocol)
    );
    assert!(fake.with(|s| s.log.is_empty()));
}

#[test]
fn via_errada_lixo_e_versao_encerram() {
    let cases: [(Lane, Vec<u8>, StopReason); 3] = [
        (
            Lane::Motion,
            vec![1, 6, 4, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0],
            StopReason::Protocol,
        ),
        (Lane::Input, vec![0xFF; 7], StopReason::Protocol),
        (
            Lane::Input,
            vec![9, 6, 4, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0],
            StopReason::Incompatible,
        ),
    ];
    for (lane, bytes, reason) in cases {
        let fake = Fake::default();
        let (_out, mut r) = holding(&fake);
        assert_eq!(r.packet(ms(2), lane, &bytes), Err(reason));
        assert_eq!(fake.down(), 0);
    }
}

#[test]
fn extensao_opcional_e_ignorada_e_contada() {
    let fake = Fake::default();
    let (_out, mut r) = holding(&fake);
    let bytes = [1, 0x80, 0, 0, 1, 0, 0, 0, 9, 0, 0, 0];
    assert_eq!(r.packet(ms(2), Lane::Input, &bytes), Ok(Notice::None));
    assert_eq!((r.status(), r.counters().ignored), (Status::Open, 1));
}

#[test]
fn tecla_fisica_igual_devolve_o_controle_sem_soltar_a_dela() {
    let fake = Fake::default();
    let (_out, mut r) = holding(&fake);
    fake.with(|s| s.physical.insert(SHIFT.usage));
    assert_eq!(
        r.local_key(SHIFT, Phase::Down),
        Err(StopReason::LocalConflict)
    );
    let ups: Vec<_> = fake.with(|s| {
        s.log
            .iter()
            .filter(|l| l.0 == Phase::Up)
            .map(|l| l.1)
            .collect()
    });
    assert_eq!(ups, [A.usage], "o Shift da pessoa daqui não recebe soltura");
}

#[test]
fn tecla_remota_sobre_tecla_fisica_nao_e_disputada() {
    let fake = Fake::default();
    let (mut out, mut r) = open(&fake);
    fake.with(|s| s.physical.insert(SHIFT.usage));
    let result = send(&mut r, ms(1), &out.edge(key(SHIFT, Phase::Down)));
    assert_eq!(result, Err(StopReason::LocalConflict));
    assert!(fake.with(|s| s.log.is_empty()));
}

#[test]
fn atividade_local_sem_conflito_nao_atrapalha() {
    let fake = Fake::default();
    let (_out, mut r) = holding(&fake);
    assert!(r.local_key(KeyUsage::keyboard(0x05), Phase::Down).is_ok());
    assert_eq!(r.status(), Status::Open);
}

#[test]
fn falha_parcial_encerra_e_tenta_soltar_o_que_pressionou() {
    for error in [
        InjectError::Partial,
        InjectError::Rejected,
        InjectError::Lost,
    ] {
        let fake = Fake::default();
        let (mut out, mut r) = holding(&fake);
        fake.with(|s| s.fail_next = Some(error));
        let result = send(
            &mut r,
            ms(2),
            &out.edge(key(KeyUsage::keyboard(5), Phase::Down)),
        );
        assert_eq!(result, Err(StopReason::InjectionLost));
        assert_eq!(fake.down(), 0, "{error:?}");
    }
}

#[test]
fn soltura_recusada_e_tentada_de_novo_na_limpeza() {
    let fake = Fake::default();
    let (mut out, mut r) = holding(&fake);
    fake.with(|s| s.fail_next = Some(InjectError::Rejected));
    assert!(send(&mut r, ms(2), &out.edge(key(A, Phase::Up))).is_err());
    assert_eq!(fake.down(), 0);
}

#[test]
fn tecla_sem_equivalente_e_contada_e_a_sessao_segue() {
    let fake = Fake::default();
    let (mut out, mut r) = open(&fake);
    fake.with(|s| s.fail_next = Some(InjectError::Unmapped));
    send(&mut r, ms(1), &out.edge(key(A, Phase::Down))).unwrap();
    assert_eq!((r.counters().unmapped, r.held_count()), (1, 0));
}

#[test]
fn so_um_lado_repete_a_tecla_mantida() {
    for system in [true, false] {
        let fake = Fake::default();
        fake.with(|s| s.system_repeats = system);
        let (mut out, mut r) = open(&fake);
        send(&mut r, ms(0), &out.edge(key(SHIFT, Phase::Down))).unwrap();
        send(&mut r, ms(0), &out.edge(key(A, Phase::Down))).unwrap();
        for t in 1..=1_000 {
            r.alive(ms(t), ms(0));
            r.tick(ms(t)).unwrap();
        }
        send(&mut r, ms(1_000), &out.edge(key(A, Phase::Up))).unwrap();
        for t in 1_001..=2_000 {
            r.alive(ms(t), ms(0));
            r.tick(ms(t)).unwrap();
        }
        let repeats = fake.with(|s| s.log.iter().filter(|l| l.2).copied().collect::<Vec<_>>());
        assert!(
            repeats.iter().all(|l| l.1 == A.usage),
            "modificador não repete"
        );
        assert_eq!(repeats.len(), if system { 0 } else { 21 });
    }
}

#[test]
fn sem_noticia_do_par_a_repeticao_para_antes_do_prazo() {
    let fake = Fake::default();
    let (mut out, mut r) = open(&fake);
    send(&mut r, ms(0), &out.edge(key(A, Phase::Down))).unwrap();
    let mut end = 0;
    for t in 1..=2_000 {
        if t <= 600 {
            r.alive(ms(t), ms(0));
        }
        if r.tick(ms(t)).is_err() {
            end = t;
            break;
        }
    }
    let repeats = fake.with(|s| s.log.iter().filter(|l| l.2).count());
    assert_eq!(end, 1_100);
    assert_eq!(repeats, 15, "de 400 a 849 ms, a cada 30 ms");
}

#[test]
fn descartar_o_receptor_solta_tudo() {
    let fake = Fake::default();
    drop(holding(&fake));
    assert_eq!(fake.down(), 0);
}

#[test]
fn nada_e_aplicado_antes_da_ativacao() {
    for name in ["tecla", "movimento"] {
        let fake = Fake::default();
        let mut out = Outbound::new(1, MODE, SendPolicy::default());
        let mut r = Receiver::waiting(1, fake.clone(), Limits::default(), ms(0));
        // A via confiável já anda, sem prazo nem efeito.
        send(&mut r, ms(5_000), &out.sync()).unwrap();
        assert_eq!(r.progress().2, 1);
        let early = if name == "tecla" {
            out.edge(key(A, Phase::Down))
        } else {
            out.move_by(256, 0);
            out.poll_motion(ms(1)).unwrap()
        };
        assert_eq!(
            send(&mut r, ms(5_000), &early),
            Err(StopReason::Protocol),
            "{name}"
        );
        assert!(fake.with(|s| s.log.is_empty() && s.moves == (0, 0)));
    }
}

#[test]
fn ativar_admite_no_modo_combinado_e_comeca_a_contar_o_prazo() {
    let fake = Fake::default();
    let mut out = Outbound::new(1, MODE, SendPolicy::default());
    let mut r = Receiver::waiting(1, fake.clone(), Limits::default(), ms(0));
    let mode = PointerMode::Absolute;
    let ask = out.reliable(Body::Activate { mode });
    assert_eq!(
        send(&mut r, ms(9_000), &ask),
        Ok(Notice::Control(Body::Activate { mode }))
    );
    r.activate(mode, ms(9_000));
    out.set_mode(mode);
    out.move_to(0, 0, 7, 7);
    send(&mut r, ms(9_001), &out.edge(key(A, Phase::Down))).unwrap();
    assert_eq!(fake.down(), 1);
    assert_eq!(r.tick(ms(9_500)), Err(StopReason::Timeout));
    assert_eq!(fake.down(), 0);
}

/// Enlace simulado com bloqueio por sentido e por via.
struct Link {
    delay: u64,
    a_to_b: bool,
    b_to_a: bool,
    reliable_ab: bool,
    reliable_ba: bool,
}

/// Quando cada lado encerra, contado a partir do corte.
fn expiry_after_cut(delay: u64, cut: impl Fn(&mut Link)) -> (Option<u64>, Option<u64>) {
    const CUT: u64 = 3_000;
    let mut link = Link {
        delay,
        a_to_b: true,
        b_to_a: true,
        reliable_ab: true,
        reliable_ba: true,
    };
    let config = HealthConfig::default();
    let mut sides = [
        Health::new(config, 11, ms(0)),
        Health::new(config, 99, ms(37)),
    ];
    let mut syncs = [0u32; 2];
    enum Msg {
        Pulse(kkvm_wire::Pulse),
        Sync(u32),
    }
    let mut wire: Vec<(u64, usize, Msg)> = Vec::new();
    let mut ends = [None; 2];
    for t in 0..CUT + 3_000 {
        if t == CUT {
            cut(&mut link);
        }
        let now = ms(t);
        for (to, health) in sides.iter_mut().enumerate() {
            wire.retain(|(at, dest, msg)| {
                if *at <= t && *dest == to {
                    match msg {
                        Msg::Pulse(p) => drop(health.on_pulse(now, p)),
                        Msg::Sync(c) => health.on_sync(now, *c),
                    }
                    return false;
                }
                true
            });
        }
        for from in 0..2 {
            if ends[from].is_some() {
                continue;
            }
            if let Some(stall) = sides[from].stalled(now) {
                assert!(t >= CUT, "encerrou sem motivo em {t} ms: {stall:?}");
                ends[from] = Some(t - CUT);
                continue;
            }
            let (open, reliable) = if from == 0 {
                (link.a_to_b, link.reliable_ab)
            } else {
                (link.b_to_a, link.reliable_ba)
            };
            if let Some(p) = sides[from].pulse(now, PeerProgress { edge: 0, motion: 0 })
                && open
            {
                wire.push((t + link.delay, 1 - from, Msg::Pulse(p)));
            }
            if sides[from].sync_due(now) {
                syncs[from] += 1;
                if open && reliable {
                    wire.push((t + link.delay, 1 - from, Msg::Sync(syncs[from])));
                }
            }
        }
    }
    (ends[0], ends[1])
}

#[test]
fn falha_unilateral_encerra_os_dois_lados_no_prazo() {
    type Cut = fn(&mut Link);
    let cuts: [(&str, Cut); 5] = [
        ("só A para B", |l| l.a_to_b = false),
        ("só B para A", |l| l.b_to_a = false),
        ("só a via confiável de A", |l| l.reliable_ab = false),
        ("só a via confiável de B", |l| l.reliable_ba = false),
        ("tudo", |l| (l.a_to_b, l.b_to_a) = (false, false)),
    ];
    for (name, cut) in cuts {
        for delay in [0, 2, 20] {
            let (a, b) = expiry_after_cut(delay, cut);
            let (a, b) = (a.expect(name), b.expect(name));
            println!("{name}, atraso {delay} ms: A em {a} ms, B em {b} ms");
            // Um pulso de defasagem mais a ida e volta, sempre dentro dos 750 ms de B4.
            assert!(
                (390..=750).contains(&a) && (390..=750).contains(&b),
                "{name}: {a} {b}"
            );
        }
    }
}

#[test]
fn enlace_saudavel_nao_encerra_mesmo_com_atraso_alto() {
    for delay in [0, 20, 80, 150] {
        assert_eq!(
            expiry_after_cut(delay, |_| {}),
            (None, None),
            "atraso {delay} ms"
        );
    }
}

#[test]
fn pulso_repetido_ou_antigo_nao_renova() {
    let mut a = Health::new(HealthConfig::default(), 1, ms(0));
    let mut b = Health::new(HealthConfig::default(), 2, ms(0));
    let none = PeerProgress { edge: 0, motion: 0 };
    b.on_pulse(ms(1), &a.pulse(ms(0), none).unwrap());
    let reply = b.pulse(ms(1), none).unwrap();
    assert!(a.on_pulse(ms(2), &reply).is_some());
    for t in 3..502 {
        assert!(
            a.on_pulse(ms(t), &reply).is_none(),
            "o mesmo pulso não conta de novo"
        );
    }
    assert_eq!(a.stalled(ms(502)), Some(Stall::Echo));
}

#[test]
fn ida_e_volta_desconta_a_espera_do_par() {
    let mut a = Health::new(HealthConfig::default(), 1, ms(0));
    let mut b = Health::new(HealthConfig::default(), 2, ms(0));
    let none = PeerProgress { edge: 0, motion: 0 };
    let ping = a.pulse(ms(0), none).unwrap();
    b.on_pulse(ms(10), &ping);
    let reply = b.pulse(ms(70), none).unwrap();
    a.on_pulse(ms(80), &reply);
    assert_eq!(a.rtt(), Some(ms(20)));
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 1_000, ..ProptestConfig::default() })]

    /// Qualquer sequência, interrompida em qualquer ponto por qualquer motivo, termina sem nada
    /// pressionado.
    #[test]
    fn nada_fica_preso(
        ops in prop::collection::vec((0u8..6, 0u8..8, any::<bool>()), 0..80),
        how in 0u8..5,
    ) {
        let fake = Fake::default();
        let (mut out, mut r) = open(&fake);
        let mut now = 1;
        for (kind, which, down) in ops {
            now += 5;
            r.alive(ms(now), ms(0));
            let phase = if down { Phase::Down } else { Phase::Up };
            let packet = match kind {
                0..=2 => out.edge(key(KeyUsage::keyboard(0x04 + u16::from(which)), phase)),
                3 => out.edge(key(KeyUsage::keyboard(0xE0 + u16::from(which)), phase)),
                4 => out.edge(Edge::Button { button: which + 1, phase }),
                _ => out.sync(),
            };
            send(&mut r, ms(now), &packet).unwrap();
        }
        match how {
            0 => { r.close(StopReason::Revoked); }
            1 => { let _ = r.tick(ms(now + 500)); }
            2 => { let _ = r.packet(ms(now), Lane::Input, b"lixo"); }
            3 => { let _ = send(&mut r, ms(now), &out.reliable(Body::Stop { reason: StopReason::Overload })); }
            _ => {}
        }
        drop(r);
        prop_assert_eq!(fake.down(), 0);
    }
}
