//! Várias tentativas ao mesmo tempo, sem criar tarefas: quem abandona a espera abandona todas elas.

use std::future::poll_fn;
use std::net::SocketAddr;
use std::pin::Pin;
use std::task::Poll;
use std::time::Duration;

use tokio::net::lookup_host;
use tokio::time::timeout;

use crate::Trouble;

/// Quanto esperar por um nome.
pub(crate) const RESOLVE: Duration = Duration::from_secs(2);

/// Tentativas em andamento.
pub(crate) type Running<'a, T> = Vec<Pin<Box<dyn Future<Output = T> + 'a>>>;

/// A próxima que terminar, que sai da lista. `None` quando não há mais nenhuma.
pub(crate) async fn next<T>(running: &mut Running<'_, T>) -> Option<T> {
    poll_fn(|cx| {
        if running.is_empty() {
            return Poll::Ready(None);
        }
        for i in 0..running.len() {
            if let Poll::Ready(done) = running[i].as_mut().poll(cx) {
                drop(running.swap_remove(i));
                return Poll::Ready(Some(done));
            }
        }
        Poll::Pending
    })
    .await
}

/// Endereços de um servidor.
pub(crate) async fn resolve(host: &str, port: u16) -> Result<Vec<SocketAddr>, Trouble> {
    let found = match timeout(RESOLVE, lookup_host((host, port))).await {
        Ok(Ok(found)) => found.collect(),
        _ => Vec::new(),
    };
    if found.is_empty() {
        return Err(Trouble::Name);
    }
    Ok(found)
}
