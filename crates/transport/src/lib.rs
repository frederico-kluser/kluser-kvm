//! Conexão entre as duas pontas.
//!
//! [`Link`] junta ICE, DTLS 1.3 e SCTP sobre UDP, com as três vias do protocolo e, enquanto alguém mostra a
//! tela, uma trilha de imagem de B para A. Ele não abre soquete, não lê relógio e não cria thread: quem o usa
//! entrega datagramas e instantes, e recebe datagramas e eventos. Por isso uma sessão inteira roda em
//! tempo virtual nos testes, e todo pacote passa por um só ponto, onde [`Fence`] decide se ele pode
//! existir.
//!
//! A escolha da pilha está em `docs/adr/rtc.md`.

#![forbid(unsafe_code)]

mod arq;
mod fence;
mod link;

pub use fence::{Fence, Subnet};
pub use link::{
    Counters, Datagram, Down, Link, LinkError, LinkEvent, Measure, Offered, Pace, Path, Peer,
    SendError, Sent, Settings, TrackError,
};
