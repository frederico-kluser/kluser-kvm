//! Mantém cliques, teclas e movimento na ordem certa sobre duas vias independentes.
//!
//! As transições (teclas, botões, rolagem) seguem por uma via confiável e ordenada. O movimento
//! segue por outra, sem ordem nem retransmissão, para que um pacote perdido nunca atrase o próximo.
//! Duas referências cruzadas costuram as vias:
//!
//! - cada transição leva uma **âncora**, o total acumulado no instante em que aconteceu;
//! - cada amostra de movimento diz a qual **transição** ela sucede.
//!
//! Quem recebe leva o ponteiro até a âncora antes de aplicar a transição e segura, com limite, as
//! amostras que pertencem a transições que ainda não chegaram. Como os totais são cumulativos,
//! perder ou repetir uma amostra não acumula erro.

#![forbid(unsafe_code)]

mod cadence;
mod inbound;
mod outbound;

pub use inbound::{FlowError, Inbound, InboundLimits, Step};
pub use outbound::{Edge, Outbound, Position, SendPolicy};

use std::time::Duration;

/// Instante monotônico, medido desde uma origem qualquer.
pub type Time = Duration;
