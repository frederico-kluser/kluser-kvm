//! O que esta instalação envia em uma sessão, na ordem e uma vez só.

use kkvm_identity::PeerId;
use kkvm_signal_api::{Blob, Done, Outgoing, route};
use kkvm_signaling_protocol::SessionId;

use crate::error::OnlineError;
use crate::installation::Core;
use crate::server::Ask;

/// Destino e envelope.
pub type Message = (PeerId, Vec<u8>);

/// Saída de uma sessão. O servidor ordena por número, e uma resposta perdida no caminho não diz se a
/// mensagem chegou: por isso ela só sai daqui quando é confirmada, sempre com o mesmo número.
#[derive(Default)]
pub struct Outbox {
    confirmed: u32,
    last: Option<Message>,
    pending: Option<Message>,
    /// A sessão foi encerrada aqui. Nada mais sai.
    over: bool,
}

impl Outbox {
    /// Entrega `message` e, antes dela, a que tiver ficado sem confirmação. Repetir a última não envia de
    /// novo.
    pub async fn deliver(
        &mut self,
        core: &Core,
        session: SessionId,
        message: &Message,
    ) -> Result<(), OnlineError> {
        loop {
            if self.over {
                return Err(OnlineError::NotAvailable);
            }
            let (to, envelope) = match &self.pending {
                Some(pending) => pending.clone(),
                None if self.last.as_ref() == Some(message) => return Ok(()),
                None => self.pending.insert(message.clone()).clone(),
            };
            let request = Outgoing {
                session: session.0,
                to,
                sequence: self.confirmed + 1,
                envelope: Blob(envelope),
            };
            match core.call(Ask::post(route::MESSAGES, &request)).await? {
                Ok(Done {}) => {
                    self.confirmed += 1;
                    self.last = self.pending.take();
                }
                Err(problem) => {
                    let error = OnlineError::from(problem);
                    // Recusada de vez, ela não ocupa o lugar da próxima.
                    if !error.is_temporary() {
                        self.pending = None;
                    }
                    return Err(error);
                }
            }
        }
    }

    /// Nada mais sai desta sessão.
    pub fn close(&mut self) {
        self.over = true;
    }
}
