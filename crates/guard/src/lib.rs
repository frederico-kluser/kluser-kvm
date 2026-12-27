//! Saída física e supervisão local.
//!
//! A tecla de saída é decidida aqui, no contexto da captura, antes de qualquer serialização. Ela
//! não depende de interface, rede, sinalizador ou fila: um único acesso atômico muda o estado e o
//! uso local volta no mesmo evento.

#![forbid(unsafe_code)]

mod gate;
mod supervisor;

pub use gate::{Captured, ExitCause, Gate, GateReader, Mode, QUEUE, Rehearsal, Totals};
pub use supervisor::{Source, Supervisor};
