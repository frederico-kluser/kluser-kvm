//! O que entra no pipe sai igual, e lixo não vira mensagem.

use kkvm_ipc::*;
use kkvm_platform::{
    Availability, Backend, DeviceError, Function, Held, KeyUsage, Limitation, Missing, SessionKind,
};
use kkvm_session::Role;
use kkvm_wire::{Body, Format, Lane, PointerMode, Showing, StopReason, VideoStep};

const F8: KeyUsage = KeyUsage::keyboard(0x41);

fn orders() -> Vec<Order> {
    let video = Body::Video(VideoStep::Show(Showing {
        stream: 1,
        format: Format::H264,
        after: u32::MAX,
        area: None,
    }));
    vec![
        Order::Diagnose,
        Order::Request(Function::ShareScreen),
        Order::Release(vec![Held::Key(F8), Held::Button(3)]),
        Order::Open(Opening {
            role: Role::Receiver,
            generation: 7,
            key: F8,
        }),
        Order::OpenVideo(Opening {
            role: Role::Controller,
            generation: 9,
            key: F8,
        }),
        Order::Rehearse,
        Order::Prove,
        Order::Arm(PointerMode::Absolute),
        Order::Admit,
        Order::Packet(Lane::Motion, Bytes(vec![1; 256])),
        Order::Say(video),
        Order::Sight(Sight::Free),
        Order::Sight(Sight::Over(View {
            geometry: 3,
            monitor: 1,
            width: 800,
            height: 600,
        })),
        Order::Sight(Sight::Frozen),
        Order::Alive(Beat {
            interface: 9,
            network: u32::MAX,
        }),
        Order::Stop(StopReason::ProcessLost),
    ]
}

fn events() -> Vec<Event> {
    let capability = |availability, backend| Capability {
        function: Function::Control,
        availability,
        backend,
        limitations: vec![Limitation::SecureInput, Limitation::StopByButton],
        help: Some("Abra os Ajustes e dê a permissão.".into()),
    };
    vec![
        Event::Capabilities(
            SessionKind::Wayland,
            vec![
                capability(
                    Availability::Unavailable(Missing::PortalVersion),
                    Some(Backend::Portal { version: 2 }),
                ),
                capability(Availability::Granted, None),
                capability(Availability::Unverified, Some(Backend::CoreGraphics)),
            ],
        ),
        Event::Prepared(vec![]),
        Event::Rehearsal(Rehearsal::Refused(DeviceError::Permission)),
        Event::Waiting(Waiting::Neutral),
        Event::Asked,
        Event::Active,
        Event::Packet(Lane::Input, Bytes(vec![])),
        Event::Heard(Body::Sync { counter: 4 }),
        Event::Cursor(0, u32::MAX),
        Event::Holding(Held::Button(1), true),
        Event::Alive(1, 850),
        Event::Ended(Ending {
            reason: StopReason::InjectionLost,
            by_peer: false,
            device: Some(DeviceError::Partial),
            released: 2,
            kept: 1,
            failed: 0,
            tally: Tally {
                edges: 100_000,
                moves: u64::MAX,
                unmapped: 3,
            },
        }),
    ]
}

/// Entrega aos pedaços de `size` bytes e devolve o que saiu.
fn through<M: Message>(messages: &[M], size: usize) -> Vec<M> {
    let stream: Vec<u8> = messages.iter().flat_map(frame).collect();
    let mut frames = Frames::default();
    let mut out = Vec::new();
    for chunk in stream.chunks(size) {
        frames.push(chunk);
        while let Some(message) = frames.pop().unwrap() {
            out.push(message);
        }
    }
    out
}

#[test]
fn ida_e_volta_em_qualquer_fatiamento() {
    for size in [1, 2, 3, 7, 64, 100_000] {
        assert_eq!(through(&orders(), size), orders(), "{size}");
        assert_eq!(through(&events(), size), events(), "{size}");
    }
}

#[test]
fn mensagem_cortada_ou_com_sobra_e_recusada() {
    fn check<M: Message + std::fmt::Debug>(messages: Vec<M>) {
        for message in messages {
            let whole = frame(&message);
            let body = &whole[2..];
            for cut in 0..body.len() {
                let mut short = (cut as u16).to_le_bytes().to_vec();
                short.extend_from_slice(&body[..cut]);
                let mut frames = Frames::default();
                frames.push(&short);
                assert!(frames.pop::<M>().is_err(), "{message:?} com {cut} bytes");
            }
            let mut long = (body.len() as u16 + 1).to_le_bytes().to_vec();
            long.extend_from_slice(body);
            long.push(0);
            let mut frames = Frames::default();
            frames.push(&long);
            assert!(frames.pop::<M>().is_err(), "{message:?} com sobra");
        }
    }
    check(orders());
    check(events());
}

#[test]
fn tamanho_absurdo_e_recusado_sem_esperar_o_resto() {
    let mut frames = Frames::default();
    frames.push(&(MAX_FRAME as u16 + 1).to_le_bytes());
    assert_eq!(frames.pop::<Order>(), Err(Malformed));
}

#[test]
fn teclas_e_pacotes_nao_aparecem_em_registros() {
    let secret = Order::Packet(Lane::Input, Bytes(vec![0x41; 9]));
    assert_eq!(format!("{secret:?}"), "Packet(Input, Bytes(9))");
    let held = Event::Holding(Held::Key(F8), true);
    assert_eq!(format!("{held:?}"), "Holding(Key(..), true)");
}
