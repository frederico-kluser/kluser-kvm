//! Rede do sistema: quais interfaces existem, soquetes que só falam por uma delas, e a conexão entre
//! as duas pontas sobre eles.
//!
//! Quatro camadas mantêm uma sessão local dentro da rede escolhida, e cada uma basta sozinha:
//!
//! 1. o soquete é ligado ao endereço e à interface escolhidos, então o sistema não o leva por uma VPN;
//! 2. os pacotes saem com alcance de um salto, e nenhum roteador os encaminha;
//! 3. candidatos do par fora da sub-rede são retirados antes de a pilha os ver;
//! 4. origem e destino de cada pacote são conferidos em [`kkvm_transport::Fence`].
//!
//! Uma sessão pela internet usa as placas de verdade, descobre o endereço público por STUN e reserva outro em
//! um relay TURN. Só o que a pessoa escolheu decide se o par pode ser alcançado diretamente: com
//! [`Reach::RelayOnly`] não existe soquete que fale com ele, e os endereços dele que não são de relay são
//! descartados.

#![forbid(unsafe_code)]

mod interface;
mod online;
mod race;
mod relay;
mod servers;
mod stun;
mod wire;

pub use interface::{Interface, Kind};
pub use kkvm_transport::Subnet;
pub use servers::{Reach, RelayAccess, RelayTransport, RouteKind, Servers, Trouble, Troubles};
pub use wire::{Proposal, Wire, WireError};
