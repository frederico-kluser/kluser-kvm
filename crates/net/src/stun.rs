//! Que endereço este computador tem, visto da internet.

use std::net::SocketAddr;
use std::time::Duration;

use socket2::SockRef;
use tokio::net::UdpSocket;
use tokio::time::{Instant, timeout, timeout_at};
use turn_client_proto::types::stun::attribute::XorMappedAddress;
use turn_client_proto::types::stun::message::{
    BINDING, Message, MessageClass, MessageWriteVec, Method, TransactionId,
};
use turn_client_proto::types::stun::prelude::{MessageWrite, MessageWriteExt};

use crate::Trouble;
use crate::race::{self, Running};
use crate::servers::stun_target;

/// Espera depois de cada envio. A soma é o prazo de tudo.
const WAITS: [Duration; 4] = [
    Duration::from_millis(150),
    Duration::from_millis(200),
    Duration::from_millis(300),
    Duration::from_millis(350),
];

/// Depois da primeira resposta, quanto esperar pelas outras.
const OTHERS: Duration = Duration::from_millis(300);

/// Servidores consultados, no máximo.
const SERVERS: usize = 3;

/// Um pedido que não leva credencial.
pub(crate) struct Question {
    id: TransactionId,
    /// O que enviar.
    pub bytes: Vec<u8>,
}

/// O que um servidor respondeu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Answer {
    /// O endereço de quem perguntou.
    Seen(SocketAddr),
    Refused,
}

impl Question {
    pub fn new(method: Method) -> Self {
        let mut message = Message::builder_request(method, MessageWriteVec::new());
        let id = message.transaction_id();
        // Só falharia se a mensagem já tivesse uma.
        let _ = message.add_fingerprint();
        Self {
            id,
            bytes: message.finish(),
        }
    }

    /// A resposta a este pedido, se for uma.
    pub fn answer(&self, bytes: &[u8]) -> Option<Answer> {
        let message = Message::from_bytes(bytes).ok()?;
        if message.transaction_id() != self.id || !message.is_response() {
            return None;
        }
        let seen = message.attribute::<XorMappedAddress>().ok();
        Some(match seen {
            Some(seen) if message.has_class(MessageClass::Success) => {
                Answer::Seen(seen.addr(self.id))
            }
            _ => Answer::Refused,
        })
    }
}

/// Um endereço deste computador e o soquete a que ele corresponde.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Mapping {
    pub public: SocketAddr,
    pub base: SocketAddr,
}

impl Mapping {
    /// Se vale a pena contar ao par. Sem NAT os dois são iguais, e portas baixas o par recusa.
    pub fn is_useful(&self) -> bool {
        self.public != self.base && self.public.port() >= 1024
    }
}

/// Pergunta por cada soquete IPv4 que endereço ele tem visto de fora. São os próprios soquetes da conexão,
/// porque um NAT dá um endereço a cada um.
pub(crate) async fn discover(
    sockets: &[(SocketAddr, UdpSocket)],
    urls: &[String],
) -> Result<Vec<Mapping>, Trouble> {
    if urls.is_empty() {
        return Err(Trouble::Absent);
    }
    let (servers, trouble) = find(urls).await;
    let mut trouble = trouble.unwrap_or(Trouble::Silent);
    if servers.is_empty() {
        return Err(trouble);
    }
    let servers = &servers;
    let mut asking: Running<_> = Vec::new();
    for (base, socket) in sockets.iter().filter(|(base, _)| base.is_ipv4()) {
        asking.push(Box::pin(async move {
            let public = ask(socket, servers).await?;
            Ok(Mapping {
                public,
                base: *base,
            })
        }));
    }
    let mut until = Instant::now() + WAITS.iter().sum::<Duration>();
    let mut found = Vec::new();
    while let Ok(Some(answer)) = timeout_at(until, race::next(&mut asking)).await {
        match answer {
            Ok(mapping) => {
                if found.is_empty() {
                    until = until.min(Instant::now() + OTHERS);
                }
                found.push(mapping);
            }
            Err(e) => trouble = trouble.max(e),
        }
    }
    if found.is_empty() {
        return Err(trouble);
    }
    Ok(found)
}

/// Endereços IPv4 dos servidores, e o que deu errado ao procurá-los.
async fn find(urls: &[String]) -> (Vec<SocketAddr>, Option<Trouble>) {
    let mut trouble = None;
    let mut searching: Running<_> = Vec::new();
    for url in urls {
        match stun_target(url) {
            Some((host, port)) => {
                searching.push(Box::pin(async move { race::resolve(&host, port).await }));
            }
            None => trouble = trouble.max(Some(Trouble::Unusable)),
        }
    }
    let mut servers = Vec::new();
    // Um nome que demora não segura os outros.
    let mut patience = race::RESOLVE;
    while let Ok(Some(found)) = timeout(patience, race::next(&mut searching)).await {
        match found {
            Ok(found) => servers.extend(found.into_iter().find(SocketAddr::is_ipv4)),
            Err(e) => trouble = trouble.max(Some(e)),
        }
        if !servers.is_empty() {
            patience = OTHERS;
        }
    }
    servers.truncate(SERVERS);
    (servers, trouble)
}

async fn ask(socket: &UdpSocket, servers: &[SocketAddr]) -> Result<SocketAddr, Trouble> {
    let question = Question::new(BINDING);
    let mut trouble = Trouble::Silent;
    let mut buffer = [0; 1024];
    for wait in WAITS {
        for server in servers {
            // Sem rota, o prazo cuida do resto.
            let _ = SockRef::from(socket).send_to(&question.bytes, &(*server).into());
        }
        let until = Instant::now() + wait;
        while let Ok(received) = timeout_at(until, socket.recv_from(&mut buffer)).await {
            // Um erro aqui é o aviso de que um envio anterior não chegou.
            let Ok((size, from)) = received else {
                continue;
            };
            let answer = question.answer(&buffer[..size]);
            match answer.filter(|_| servers.contains(&from)) {
                Some(Answer::Seen(public)) => return Ok(public),
                Some(Answer::Refused) => trouble = Trouble::Refused,
                None => {}
            }
        }
    }
    Err(trouble)
}

#[cfg(test)]
mod tests {
    use super::*;
    use turn_client_proto::types::stun::attribute::ErrorCode;

    fn at(text: &str) -> SocketAddr {
        text.parse().expect("endereço")
    }

    fn reply(to: &[u8], seen: SocketAddr) -> Vec<u8> {
        let request = Message::from_bytes(to).expect("pedido");
        let mut reply = Message::builder_success(&request, MessageWriteVec::new());
        let seen = XorMappedAddress::new(seen, request.transaction_id());
        reply.add_attribute(&seen).expect("cabe");
        reply.finish()
    }

    #[test]
    fn so_a_resposta_ao_proprio_pedido_vale() {
        let (one, other) = (Question::new(BINDING), Question::new(BINDING));
        let seen = at("198.51.100.7:40000");
        let bytes = reply(&one.bytes, seen);
        assert_eq!(one.answer(&bytes), Some(Answer::Seen(seen)));
        assert_eq!(other.answer(&bytes), None);
        // O próprio pedido, de volta, não é resposta.
        assert_eq!(one.answer(&one.bytes), None);
        for size in 0..bytes.len() {
            assert_eq!(one.answer(&bytes[..size]), None, "{size}");
        }

        let request = Message::from_bytes(&one.bytes).expect("pedido");
        let mut refusal = Message::builder_error(&request, MessageWriteVec::new());
        let code = ErrorCode::new(ErrorCode::BAD_REQUEST, "").expect("código");
        refusal.add_attribute(&code).expect("cabe");
        assert_eq!(one.answer(&refusal.finish()), Some(Answer::Refused));
    }
}
