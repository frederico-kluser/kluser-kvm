//! Cliente do sinalizador, para a aplicação de mesa.
//!
//! Leva uma instalação do modo local até poder trocar envelopes com um par pela internet, e nada além
//! disso: não decide quem controla, não mostra formulário e não lê envelope. Cada passo tem o seu
//! tipo, e um não serve no lugar do outro:
//!
//! | Tipo | O que está provado |
//! |---|---|
//! | [`Server`] | Nada. É configuração, com os cookies da borda em memória. |
//! | [`OpenEdge`] | A borda deixa passar. Quem tem um cookie ainda não é ninguém. |
//! | [`Installation`] | Esta instalação provou ter a própria chave. |
//! | [`KnownPeer`] | Um par aceito aqui está disponível, ou escreveu. |
//!
//! A aprovação do controle fica de fora de propósito. Ela é um envelope assinado pela outra ponta, e
//! quem o confere é `kkvm-signaling-protocol`.
//!
//! ```no_run
//! # use std::sync::Arc;
//! # use kkvm_identity::{Identity, PeerId};
//! # use kkvm_online::{OnlineError, Server, ServerProfile};
//! # async fn exemplo(
//! #     perfil: ServerProfile,
//! #     digitado: &str,
//! #     eu: Arc<Identity>,
//! #     pareados: &[PeerId],
//! # ) -> Result<(), OnlineError> {
//! let servidor = Server::new(perfil)?;
//! let borda = match servidor.knock().await {
//!     // Aqui o programa mostra o formulário e espera a pessoa digitar.
//!     Err(OnlineError::CodeNeeded) => servidor.enter(digitado).await?,
//!     resposta => resposta?,
//! };
//! let instalacao = borda.authenticate(eu).await?;
//! instalacao.announce(pareados, false).await?;
//! for par in instalacao.peers().await? {
//!     // Mostrar à pessoa quem está disponível.
//! }
//! # Ok(()) }
//! ```
//!
//! Pular um passo não compila. Passar pela borda não mostra ninguém:
//!
//! ```compile_fail,E0599
//! # async fn exemplo(borda: kkvm_online::OpenEdge) {
//! let pares = borda.peers().await;
//! # }
//! ```
//!
//! E uma chave qualquer não é um par:
//!
//! ```compile_fail,E0308
//! # async fn exemplo(aqui: kkvm_online::Installation, chave: kkvm_identity::PeerId) {
//! let sessao = kkvm_signaling_protocol::SessionId([0; 16]);
//! let resultado = aqui.send(chave, sessao, Vec::new()).await;
//! # }
//! ```
//!
//! # Cancelar e chamar de novo
//!
//! Toda operação pode ser cancelada em qualquer ponto e repetida quantas vezes for preciso, inclusive
//! dentro de um `select!` que gira a cada tecla. Quem cancela só para de esperar: o pedido segue em
//! uma tarefa própria, e a próxima chamada igual o encontra em andamento ou recém-terminado.
//! [`Installation::next`] só dá por recebida a mensagem que entregou, e [`Installation::send`] não
//! entrega a mesma duas vezes. Uma espera guardada e esquecida não trava as outras. Soltar a
//! [`Installation`] cancela tudo.
//!
//! Basta um runtime Tokio de uma só thread, com tempo e E/S ligados. Quem chama não precisa entregar
//! nada que seja `Send`.
//!
//! # Quando a borda vence
//!
//! Um cookie de borda pode vencer no meio do uso. A página de entrada nunca é lida como resposta: as
//! operações devolvem [`OnlineError::EdgeExpired`]. Enquanto existir uma [`Installation`],
//! [`Server::enter`] recusa qualquer código. Assim, quem usa este crate precisa encerrar o que estava
//! em curso e voltar ao modo local antes de pedir um código à pessoa.

#![forbid(unsafe_code)]

mod edge;
mod error;
mod installation;
mod jar;
mod outbox;
mod profile;
mod server;
mod work;

pub use error::{ClockSkew, OnlineError};
pub use installation::{Incoming, Installation, KnownPeer, Lease};
pub use kkvm_signal_api::{RENEW_EVERY, Relay, RelayStatus, Servers, VISIBILITY};
pub use profile::{GateProfile, ProfileError, ReasonCookie, ServerProfile};
pub use server::{OpenEdge, Server};

use std::sync::{Mutex, MutexGuard, PoisonError};

/// Trava curta, que nunca atravessa uma espera.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
