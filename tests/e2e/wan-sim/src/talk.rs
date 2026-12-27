//! O que o laboratório e cada computador dizem um ao outro: uma mensagem JSON por linha.

use serde::{Deserialize, Serialize};

/// O que um computador recebe do sinalizador e da pessoa.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Order {
    pub stun: Vec<String>,
    pub relay: Option<Relay>,
    pub only_relay: bool,
    /// A proposta do outro lado. Sem ela, este é o lado que propõe.
    pub offer: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Relay {
    pub urls: Vec<String>,
    pub username: String,
    pub credential: String,
    /// Certificado da autoridade do laboratório.
    pub authority: Vec<u8>,
}

#[derive(Debug, Serialize, Deserialize)]
pub enum Command {
    /// A resposta do outro lado.
    Answer(String),
    /// Para de mandar, espera o que falta chegar e conta.
    Rest,
    /// Encerra a conexão.
    Close,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Event {
    /// O processo começou.
    Ready,
    /// A descrição deste lado.
    Description(String),
    /// Não há como conectar. O texto que a pessoa leria.
    Failed(String),
    Up,
    Traffic(Traffic),
    Down(End),
}

/// Mensagens que foram e voltaram. Cada uma volta pela mesma via.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Traffic {
    pub kind: String,
    /// Se as duas pontas do caminho são endereços da rede deste computador.
    pub local: bool,
    /// Motivos guardados de um servidor não ter ajudado.
    pub stun: Option<String>,
    pub relay: Option<String>,
    /// Entrada, movimento e saúde.
    pub sent: [u32; 3],
    pub back: [u32; 3],
    /// Ida e volta pela via das teclas, em microssegundos: mediana, percentil 95 e maior.
    pub trip: [f64; 3],
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct End {
    pub why: String,
    pub stun: Option<String>,
    pub relay: Option<String>,
    pub moved: bool,
    /// O texto que a pessoa leria.
    pub text: String,
}
