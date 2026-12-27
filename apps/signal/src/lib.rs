//! Sinalizador privado do Kluser KVM.
//!
//! Ajuda dois computadores **já pareados** a se encontrarem pela internet. Ele sabe quem está
//! presente e entrega envelopes assinados que não consegue alterar. Não vê teclas nem imagem, não
//! aceita cadastro público e só escuta em loopback: quem o publica é um túnel, fora daqui.
//!
//! - [`hub`]: as regras, sem relógio nem rede;
//! - [`service`]: o núcleo ligado ao relógio, aos arquivos e ao provedor de relay;
//! - [`http`]: as rotas descritas em `docs/api-signal.md`;
//! - [`files`]: o registro que a pessoa administra pela linha de comando;
//! - [`relay`]: credenciais temporárias de relay;
//! - [`counters`]: o único registro que existe.

#![forbid(unsafe_code)]

pub mod counters;
pub mod files;
pub mod http;
pub mod hub;
pub mod relay;
pub mod service;

use std::net::Ipv4Addr;
use std::pin::pin;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use hyper::server::conn::http1;
use hyper_util::rt::{TokioIo, TokioTimer};
use hyper_util::service::TowerToHyperService;
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinSet;
use tokio::time::{interval, sleep, timeout};

use counters::Count;
use service::Service;

/// Porta padrão.
pub const DEFAULT_PORT: u16 = 19445;

/// Intervalo entre leituras do registro. Uma revogação vale em, no máximo, este tempo.
const TICK: Duration = Duration::from_millis(500);
/// Conexões ao mesmo tempo. Quem fala com o sinalizador é o túnel, que as reaproveita.
const MAX_CONNECTIONS: usize = 256;
/// Tempo para um pedido chegar, contado também entre pedidos. Maior que o dos túneis, para que eles
/// não escolham uma conexão que está sendo fechada.
const IDLE_TIMEOUT: Duration = Duration::from_secs(120);
/// Tempo para revogar credenciais ao encerrar.
const CLOSING: Duration = Duration::from_secs(3);
/// Tempo para as respostas em curso saírem.
const DRAIN: Duration = Duration::from_millis(500);

/// Escuta em 127.0.0.1. Não existe opção para outro endereço.
pub struct Listener(TcpListener);

impl Listener {
    /// Abre a porta. Zero escolhe uma livre.
    pub async fn bind(port: u16) -> std::io::Result<Self> {
        TcpListener::bind((Ipv4Addr::LOCALHOST, port))
            .await
            .map(Self)
    }

    /// Porta em uso.
    pub fn port(&self) -> std::io::Result<u16> {
        Ok(self.0.local_addr()?.port())
    }
}

/// Atende até `stop` terminar. Ao sair, nada resta: sessões, acessos e mensagens só existiam em
/// memória.
pub async fn serve(listener: Listener, service: Arc<Service>, stop: impl Future<Output = ()>) {
    let app = http::router(service.clone());
    let mut connections = JoinSet::new();
    let mut tick = interval(TICK);
    let mut stop = pin!(stop);
    loop {
        tokio::select! {
            () = &mut stop => break,
            _ = tick.tick() => service.tick(),
            Some(done) = connections.join_next() => {
                if done.is_err() {
                    service.counters.add(Count::Crashed);
                }
            }
            accepted = listener.0.accept() => match accepted {
                Ok((stream, _)) if connections.len() < MAX_CONNECTIONS => {
                    connections.spawn(attend(stream, app.clone()));
                }
                Ok(_) => service.counters.add(Count::ConnectionsRefused),
                // Falta de descritores, por exemplo. Tentar de novo sem pausa ocuparia a CPU.
                Err(_) => sleep(Duration::from_millis(100)).await,
            },
        }
    }
    drop(listener);
    let _ = timeout(CLOSING, service.close()).await;
    // Uma conexão parada à espera de outro pedido não termina sozinha, e é derrubada ao sair daqui.
    let _ = timeout(DRAIN, async {
        while connections.join_next().await.is_some() {}
    })
    .await;
}

async fn attend(stream: TcpStream, app: Router) {
    let connection = http1::Builder::new()
        .timer(TokioTimer::new())
        .header_read_timeout(IDLE_TIMEOUT)
        .max_buf_size(32 * 1024)
        .serve_connection(TokioIo::new(stream), TowerToHyperService::new(app));
    // Uma conexão desfeita não é notícia.
    let _ = connection.await;
}
