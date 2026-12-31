//! P01: transições válidas, inválidas e propriedades sob sequências arbitrárias.

use std::time::Duration;

use kkvm_session::*;
use proptest::prelude::*;

const PEER: PeerId = [7; 32];
const INPUT: Grants = Grants {
    input: true,
    video: false,
};
const BOTH: Grants = Grants {
    input: true,
    video: true,
};
/// Começar com o ponteiro solto, que não depende da imagem.
const ARM: Event = Event::Arm { over_image: false };

fn ms(v: u64) -> Time {
    Duration::from_millis(v)
}

fn epoch(m: &Machine) -> Epoch {
    m.view().session.expect("há sessão").epoch
}

/// Leva uma máquina nova até a etapa pedida pelo caminho normal.
fn at(state: State, role: Role, grants: Grants) -> Machine {
    let mut m = Machine::default();
    if state == State::Local {
        return m;
    }
    m.handle(ms(0), Event::Begin { role, peer: PEER });
    let e = epoch(&m);
    if state == State::Validating {
        return m;
    }
    m.handle(
        ms(1),
        Event::Authorized {
            epoch: e,
            grants,
            lease: None,
        },
    );
    if state == State::Ready {
        return m;
    }
    m.handle(ms(2), Event::TransportUp { epoch: e });
    m.handle(ms(3), Event::ExitProven { epoch: e });
    m.handle(ms(4), ARM);
    if state == State::Armed {
        return m;
    }
    m.handle(
        ms(5),
        Event::DeviceReady {
            epoch: e,
            neutral: true,
        },
    );
    if state == State::Active {
        return m;
    }
    m.handle(ms(6), Event::Stop(Cause::LocalStop));
    m
}

const ALL: [State; 6] = [
    State::Local,
    State::Validating,
    State::Ready,
    State::Armed,
    State::Active,
    State::Leaving,
];

#[test]
fn so_imagem_na_lan_nunca_admite_entrada() {
    let video = Grants {
        input: false,
        video: true,
    };
    for role in [Role::Controller, Role::Receiver] {
        let mut m = at(State::Ready, role, video);
        let e = epoch(&m);
        m.handle(ms(2), Event::TransportUp { epoch: e });
        m.handle(ms(3), Event::VideoStarted { epoch: e });
        assert_eq!(m.next_deadline(), None);
        for step in [
            Event::ExitProven { epoch: e },
            ARM,
            Event::Arm { over_image: true },
            Event::DeviceReady {
                epoch: e,
                neutral: true,
            },
        ] {
            assert!(m.handle(ms(4), step).is_empty());
            assert_eq!(m.state(), State::Ready);
            assert!(!m.admits_input(e, ms(4)));
        }
        assert!(!m.view().session.unwrap().exit_proven);
        m.handle(
            ms(5),
            Event::VideoStopped {
                epoch: e,
                revoked: true,
            },
        );
        assert_eq!(m.state(), State::Leaving);

        let mut failed = at(State::Ready, role, video);
        let e = epoch(&failed);
        failed.handle(ms(2), Event::TransportUp { epoch: e });
        failed.handle(ms(3), Event::VideoFailed { epoch: e });
        assert_eq!(failed.state(), State::Leaving);

        let mut online = at(State::Validating, role, video);
        let e = epoch(&online);
        online.handle(
            ms(2),
            Event::Authorized {
                epoch: e,
                grants: video,
                lease: Some(Lease {
                    until: ms(500),
                    hard_limit: ms(1000),
                }),
            },
        );
        assert_eq!(online.state(), State::Leaving);
    }
}

#[test]
fn caminho_completo_nos_dois_papeis() {
    for role in [Role::Controller, Role::Receiver] {
        for state in ALL {
            assert_eq!(at(state, role, INPUT).state(), state);
        }
        let mut m = at(State::Active, role, INPUT);
        let e = epoch(&m);
        assert!(m.admits_input(e, ms(10)));
        let effects = m.handle(ms(10), Event::Stop(Cause::LocalStop));
        assert_eq!(
            effects,
            vec![
                Effect::CloseAdmission { epoch: e },
                Effect::ReleaseDevice { epoch: e, role },
                Effect::NotifyPeer {
                    epoch: e,
                    cause: Cause::LocalStop
                },
                Effect::CloseTransport { epoch: e },
            ],
            "o que é local vem antes do que depende da rede"
        );
        assert!(!m.admits_input(e, ms(10)));
        let done = m.handle(ms(11), Event::Cleaned { epoch: e });
        assert_eq!(
            done,
            vec![Effect::Ended {
                epoch: e,
                cause: Cause::LocalStop
            }]
        );
        assert_eq!(m.state(), State::Local);
    }
}

#[test]
fn evento_invalido_nao_muda_cada_etapa() {
    let invalid = |state, e| match state {
        State::Local => ARM,
        State::Validating => Event::DeviceReady {
            epoch: e,
            neutral: true,
        },
        State::Ready => Event::DeviceReady {
            epoch: e,
            neutral: true,
        },
        State::Armed => Event::Authorized {
            epoch: e,
            grants: BOTH,
            lease: None,
        },
        State::Active => ARM,
        State::Leaving => Event::DeviceReady {
            epoch: e,
            neutral: true,
        },
    };
    for state in ALL {
        let mut m = at(state, Role::Controller, INPUT);
        let e = m.view().session.map_or_else(
            || epoch(&at(State::Ready, Role::Controller, INPUT)),
            |s| s.epoch,
        );
        let before = m.view();
        assert!(m.handle(ms(7), invalid(state, e)).is_empty(), "{state:?}");
        assert_eq!(m.view(), before, "{state:?}");
    }
}

#[test]
fn parar_funciona_em_todas_as_etapas_com_sessao() {
    for state in [State::Validating, State::Ready, State::Armed, State::Active] {
        let mut m = at(state, Role::Controller, INPUT);
        assert!(!m.handle(ms(9), Event::Stop(Cause::Cancelled)).is_empty());
        assert_eq!(m.state(), State::Leaving, "{state:?}");
    }
}

#[test]
fn parada_simultanea_vence_ativacao_em_qualquer_ordem() {
    for order in [false, true] {
        let mut m = at(State::Armed, Role::Controller, INPUT);
        let e = epoch(&m);
        let ready = Event::DeviceReady {
            epoch: e,
            neutral: true,
        };
        let stop = Event::Stop(Cause::LocalStop);
        let batch = if order { [ready, stop] } else { [stop, ready] };
        let effects = m.handle_batch(ms(9), &batch);
        assert!(!effects.contains(&Effect::AdmitInput { epoch: e }));
        assert_eq!(m.state(), State::Leaving);
    }
}

#[test]
fn armar_exige_transporte_e_saida_comprovada() {
    for (transport, exit) in [(false, false), (true, false), (false, true)] {
        let mut m = at(State::Ready, Role::Controller, INPUT);
        let e = epoch(&m);
        if transport {
            m.handle(ms(2), Event::TransportUp { epoch: e });
        }
        if exit {
            m.handle(ms(2), Event::ExitProven { epoch: e });
        }
        assert!(m.handle(ms(3), ARM).is_empty());
        assert_eq!(m.state(), State::Ready);
    }
}

#[test]
fn tecla_ainda_pressionada_adia_a_ativacao() {
    let mut m = at(State::Armed, Role::Controller, INPUT);
    let e = epoch(&m);
    m.handle(
        ms(6),
        Event::DeviceReady {
            epoch: e,
            neutral: false,
        },
    );
    assert_eq!(m.state(), State::Armed);
    m.handle(
        ms(7),
        Event::DeviceReady {
            epoch: e,
            neutral: true,
        },
    );
    assert_eq!(m.state(), State::Active);
}

#[test]
fn respostas_de_uma_epoca_antiga_sao_ignoradas() {
    let mut m = at(State::Active, Role::Controller, INPUT);
    let old = epoch(&m);
    m.handle(ms(10), Event::Stop(Cause::LocalStop));
    m.handle(ms(11), Event::Cleaned { epoch: old });
    m.handle(
        ms(12),
        Event::Begin {
            role: Role::Receiver,
            peer: PEER,
        },
    );
    let new = epoch(&m);
    assert!(new > old);
    m.handle(
        ms(13),
        Event::Authorized {
            epoch: old,
            grants: BOTH,
            lease: None,
        },
    );
    assert_eq!(m.state(), State::Validating, "autorização antiga não vale");
    assert!(!m.admits_input(old, ms(13)));
}

#[test]
fn segunda_sessao_e_recusada_sem_afetar_a_primeira() {
    let mut m = at(State::Active, Role::Controller, INPUT);
    let before = m.view();
    let effects = m.handle(
        ms(9),
        Event::Begin {
            role: Role::Receiver,
            peer: [9; 32],
        },
    );
    assert_eq!(effects, vec![Effect::Busy { peer: [9; 32] }]);
    assert_eq!(m.view(), before);
}

#[test]
fn prazos_encerram_cada_etapa_de_espera() {
    let l = Limits::default();
    for (state, wait) in [
        (State::Validating, l.validating),
        (State::Ready, l.ready),
        (State::Armed, l.armed),
    ] {
        let mut m = at(state, Role::Controller, INPUT);
        assert!(
            m.handle(m.next_deadline().unwrap() - ms(1), Event::Tick)
                .is_empty()
        );
        m.handle(ms(10) + wait, Event::Tick);
        assert_eq!(m.state(), State::Leaving, "{state:?}");
    }
}

#[test]
fn assistir_na_lan_nao_exige_ativar_a_entrada_e_a_espera_volta_sem_video() {
    for role in [Role::Controller, Role::Receiver] {
        let mut m = at(State::Ready, role, BOTH);
        let e = epoch(&m);
        m.handle(ms(2), Event::TransportUp { epoch: e });
        m.handle(ms(3), Event::VideoStarted { epoch: e });
        let later = Limits::default().ready * 10;
        assert!(m.handle(later, Event::Tick).is_empty());
        assert_eq!(m.state(), State::Ready);
        assert_eq!(m.next_deadline(), None);
        assert!(m.handle(later, ARM).is_empty());
        assert_eq!(m.state(), State::Ready);
        m.handle(
            later,
            Event::VideoStopped {
                epoch: e,
                revoked: true,
            },
        );
        let until = later + Limits::default().ready;
        assert_eq!(m.next_deadline(), Some(until));
        m.handle(until, Event::Tick);
        assert_eq!(m.state(), State::Leaving);
    }
}

#[test]
fn limpeza_atrasada_forca_o_termino_do_agente() {
    let mut m = at(State::Leaving, Role::Receiver, INPUT);
    let e = epoch(&m);
    let effects = m.handle(ms(6) + Limits::default().leaving, Event::Tick);
    assert_eq!(effects[0], Effect::KillAgent { epoch: e });
    assert_eq!(m.state(), State::Local);
}

#[test]
fn concessao_online_vence_e_nao_passa_do_limite_absoluto() {
    let mut m = Machine::default();
    m.handle(
        ms(0),
        Event::Begin {
            role: Role::Controller,
            peer: PEER,
        },
    );
    let e = epoch(&m);
    let lease = Lease {
        until: ms(45_000),
        hard_limit: ms(60_000),
    };
    m.handle(
        ms(1),
        Event::Authorized {
            epoch: e,
            grants: INPUT,
            lease: Some(lease),
        },
    );
    m.handle(ms(2), Event::TransportUp { epoch: e });
    m.handle(ms(3), Event::ExitProven { epoch: e });
    m.handle(ms(4), ARM);
    m.handle(
        ms(5),
        Event::DeviceReady {
            epoch: e,
            neutral: true,
        },
    );
    assert!(m.admits_input(e, ms(44_999)));
    assert!(!m.admits_input(e, ms(45_000)), "vale mesmo antes do Tick");
    m.handle(
        ms(15_000),
        Event::LeaseRenewed {
            epoch: e,
            until: ms(90_000),
        },
    );
    assert!(m.admits_input(e, ms(59_999)));
    m.handle(ms(60_000), Event::Tick);
    assert_eq!(
        m.state(),
        State::Leaving,
        "renovar não estende o limite absoluto"
    );
}

#[test]
fn video_e_independente_da_entrada() {
    let mut m = at(State::Active, Role::Controller, INPUT);
    let e = epoch(&m);
    m.handle(ms(9), Event::VideoStarted { epoch: e });
    assert_eq!(
        m.view().session.unwrap().video,
        Video::Denied,
        "sem concessão não há imagem"
    );

    let mut m = at(State::Active, Role::Controller, BOTH);
    let e = epoch(&m);
    for i in 0..50 {
        m.handle(ms(10 + i), Event::VideoStarted { epoch: e });
        let off = m.handle(
            ms(10 + i),
            Event::VideoStopped {
                epoch: e,
                revoked: false,
            },
        );
        assert_eq!(off, vec![Effect::StopVideo { epoch: e }]);
        assert!(
            m.admits_input(e, ms(10 + i)),
            "desligar a imagem mantém a entrada"
        );
    }
    m.handle(
        ms(90),
        Event::VideoStopped {
            epoch: e,
            revoked: true,
        },
    );
    m.handle(ms(91), Event::VideoStarted { epoch: e });
    assert_eq!(
        m.view().session.unwrap().video,
        Video::Denied,
        "retirada vale até o fim"
    );
}

#[test]
fn perder_a_imagem_sem_pedir_pausa_a_sessao() {
    let mut m = at(State::Active, Role::Controller, BOTH);
    let e = epoch(&m);
    m.handle(ms(9), Event::VideoStarted { epoch: e });
    let effects = m.handle(ms(10), Event::VideoFailed { epoch: e });
    assert_eq!(effects[0], Effect::CloseAdmission { epoch: e });
    assert!(effects.contains(&Effect::StopVideo { epoch: e }));
    assert_eq!(m.state(), State::Leaving);
}

#[test]
fn antes_do_controle_perder_a_imagem_nao_encerra() {
    let mut m = at(State::Ready, Role::Controller, BOTH);
    let e = epoch(&m);
    m.handle(ms(9), Event::VideoStarted { epoch: e });
    let effects = m.handle(ms(10), Event::VideoFailed { epoch: e });
    assert_eq!(effects, vec![Effect::StopVideo { epoch: e }]);
    assert_eq!(m.state(), State::Ready);
    // E ela pode voltar, se a pessoa pedir.
    m.handle(ms(11), Event::VideoStarted { epoch: e });
    assert_eq!(m.view().session.unwrap().video, Video::On);
}

#[test]
fn ponteiro_sobre_a_imagem_vive_enquanto_ela_vive() {
    let over = Event::Arm { over_image: true };
    let mut m = at(State::Ready, Role::Controller, BOTH);
    let e = epoch(&m);
    m.handle(ms(7), Event::TransportUp { epoch: e });
    m.handle(ms(8), Event::ExitProven { epoch: e });
    assert_eq!(m.handle(ms(9), over), vec![], "ainda não há imagem");
    assert_eq!(m.state(), State::Ready);
    m.handle(ms(10), Event::VideoStarted { epoch: e });
    m.handle(ms(11), over);
    assert_eq!(m.state(), State::Armed);
    let stopped = Event::VideoStopped {
        epoch: e,
        revoked: false,
    };
    let effects = m.handle(ms(12), stopped);
    assert_eq!(effects[0], Effect::CloseAdmission { epoch: e });
    assert_eq!(m.state(), State::Leaving);
}

fn any_event() -> impl Strategy<Value = (u8, u8, bool, bool)> {
    (0u8..14, 0u8..4, any::<bool>(), any::<bool>())
}

fn build(code: (u8, u8, bool, bool), epochs: &[Epoch], now: Time) -> Option<Event> {
    let pick = |i: u8| {
        epochs
            .iter()
            .rev()
            .nth(usize::from(i) % epochs.len().max(1))
            .copied()
    };
    let (kind, which, a, b) = code;
    let role = if a { Role::Controller } else { Role::Receiver };
    Some(match kind {
        0 | 1 => Event::Begin {
            role,
            peer: [which; 32],
        },
        2 | 3 => Event::Authorized {
            epoch: pick(which)?,
            grants: Grants { input: a, video: b },
            lease: b.then_some(Lease {
                until: now + ms(300),
                hard_limit: now + ms(900),
            }),
        },
        4 => Event::TransportUp {
            epoch: pick(which)?,
        },
        5 => Event::ExitProven {
            epoch: pick(which)?,
        },
        6 => Event::Arm { over_image: a },
        7 | 8 => Event::DeviceReady {
            epoch: pick(which)?,
            neutral: a,
        },
        9 => Event::Stop(if a { Cause::LocalStop } else { Cause::LinkLost }),
        10 => Event::Cleaned {
            epoch: pick(which)?,
        },
        11 => Event::VideoStarted {
            epoch: pick(which)?,
        },
        12 => Event::VideoFailed {
            epoch: pick(which)?,
        },
        _ => Event::Tick,
    })
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 2_000, ..ProptestConfig::default() })]

    /// Sob qualquer sequência: a admissão só abre depois de autorização, transporte, saída
    /// comprovada e dispositivo neutro da mesma época, e nunca reabre depois de fechada.
    #[test]
    fn admissao_so_abre_uma_vez_e_com_tudo_confirmado(
        steps in prop::collection::vec((any_event(), 0u64..200), 1..120)
    ) {
        let mut m = Machine::default();
        let mut now = ms(0);
        let mut epochs: Vec<Epoch> = Vec::new();
        let mut open: Option<Epoch> = None;
        let mut closed: Vec<Epoch> = Vec::new();
        for (code, dt) in steps {
            now += ms(dt);
            let Some(event) = build(code, &epochs, now) else { continue };
            let before = m.view();
            for effect in m.handle(now, event) {
                match effect {
                    Effect::Validate { epoch, .. } => {
                        prop_assert!(epochs.iter().all(|e| *e < epoch), "época reutilizada");
                        epochs.push(epoch);
                    }
                    Effect::AdmitInput { epoch } => {
                        prop_assert!(open.is_none());
                        prop_assert!(!closed.contains(&epoch), "época reaberta");
                        let s = before.session.unwrap();
                        prop_assert_eq!(s.epoch, epoch);
                        prop_assert!(s.grants.input && s.transport_up && s.exit_proven);
                        open = Some(epoch);
                    }
                    Effect::CloseAdmission { epoch } => {
                        open = None;
                        closed.push(epoch);
                    }
                    _ => {}
                }
            }
            for e in &epochs {
                if m.admits_input(*e, now) {
                    prop_assert_eq!(open, Some(*e));
                    prop_assert_eq!(m.state(), State::Active);
                }
            }
        }
    }

    /// A parada chega ao fim a partir de qualquer situação, em tempo limitado.
    #[test]
    fn parada_sempre_termina_em_local(
        steps in prop::collection::vec((any_event(), 0u64..100), 0..60)
    ) {
        let mut m = Machine::default();
        let mut now = ms(0);
        let mut epochs = Vec::new();
        for (code, dt) in steps {
            now += ms(dt);
            if let Some(event) = build(code, &epochs, now) {
                m.handle(now, event);
            }
            if let Some(s) = m.view().session
                && !epochs.contains(&s.epoch)
            {
                epochs.push(s.epoch);
            }
        }
        m.handle(now, Event::Stop(Cause::LocalStop));
        prop_assert!(matches!(m.state(), State::Local | State::Leaving));
        m.handle(now + Limits::default().leaving, Event::Tick);
        prop_assert_eq!(m.state(), State::Local);
    }
}
