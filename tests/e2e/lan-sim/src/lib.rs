//! O modo somente LAN com cada parte em um processo, como no programa instalado.
//!
//! Cada computador tem o processo da janela, com o motor e as telas de verdade, e um processo de entrada por
//! sessão, sobre um computador simulado. A bancada faz o papel das pessoas: lê as telas, aperta os botões pelo
//! nome, digita, e no fim confere o que os aplicativos receberam. Cada conversa é uma mensagem JSON por linha.

#![forbid(unsafe_code)]

use std::io::{self, BufRead, Write};

use kkvm_lab::{Action, Load, Profile, Seen};
use kkvm_platform::{Held, KeyUsage, Phase};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

/// Variável de ambiente com o endereço em que a bancada espera os processos de entrada.
pub const BENCH: &str = "KKVM_BANCADA";

/// Pedido a uma janela.
#[derive(Debug, Serialize, Deserialize)]
pub enum ToWindow {
    /// Espera um texto aparecer.
    See(String),
    /// Espera um texto sumir.
    Miss(String),
    /// Espera o controle ligar e clica nele.
    Click(String),
    /// Troca o que está escrito em um campo.
    Write(String, String),
    /// Devolve tudo o que está escrito.
    Read,
    /// Conecta ou desconecta o computador da rede.
    Network(bool),
    /// Espera o seletor do sistema abrir e escolhe um monitor.
    Choose,
}

/// Resposta de uma janela.
#[derive(Debug, Serialize, Deserialize)]
pub enum FromWindow {
    /// Feito.
    Done,
    /// O que está escrito.
    Texts(Vec<String>),
    /// Não aconteceu a tempo. O que estava escrito.
    Late(Vec<String>),
}

/// Pedido às mãos de quem usa o computador simulado.
#[derive(Debug, Serialize, Deserialize)]
pub enum ToHands {
    /// Aperta e solta uma tecla.
    Tap(u16),
    /// Aperta ou solta um botão do mouse.
    Button(u8, bool),
    /// Digita e usa o mouse: veja [`script`].
    Play { seed: u64, edges: usize },
    /// Espera os aplicativos receberem ao todo esta quantidade de descidas e subidas.
    Await(usize),
}

/// O que os olhos veem.
#[derive(Debug, Serialize, Deserialize)]
pub enum FromHands {
    /// Feito.
    Done,
    /// O processo de entrada terminou.
    Over {
        /// Descidas e subidas que os aplicativos receberam, na ordem.
        edges: Vec<Edge>,
        /// Quantas teclas e botões eles ainda veem pressionados.
        pressed: usize,
    },
}

/// Uma tecla ou um botão que desceu (`true`) ou subiu.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Edge {
    /// Tecla, pelo uso HID.
    Key(u16, bool),
    /// Botão do mouse.
    Button(u8, bool),
}

impl Edge {
    fn new(held: Held, phase: Phase) -> Self {
        let down = phase == Phase::Down;
        match held {
            Held::Key(key) => Self::Key(key.usage, down),
            Held::Button(button) => Self::Button(button, down),
        }
    }

    /// Descidas e subidas entre o que os aplicativos receberam.
    pub fn seen(seen: Vec<Seen>) -> Vec<Self> {
        let edges = seen.into_iter().filter_map(|s| match s {
            Seen::Held(held, phase) => Some(Self::new(held, phase)),
            _ => None,
        });
        edges.collect()
    }

    /// Descidas e subidas entre as ações de uma pessoa.
    pub fn done(actions: &[Action]) -> Vec<Self> {
        let edges = actions.iter().filter_map(|a| match *a {
            Action::Key(key, phase) => Some(Self::new(Held::Key(key), phase)),
            Action::Button(button, phase) => Some(Self::new(Held::Button(button), phase)),
            _ => None,
        });
        edges.collect()
    }
}

/// Teclas, cliques, arrastes e rolagem ao mesmo tempo, com pelo menos `edges` descidas e subidas. A mesma semente
/// dá as mesmas ações, e no fim nada fica pressionado.
pub fn script(seed: u64, edges: usize) -> Vec<Action> {
    let mut load = Load::new(Profile::Mixed, seed);
    let mut actions = Vec::new();
    let (mut done, mut moves) = (0, 0);
    while done < edges {
        let Some((_, action)) = load.next() else {
            break;
        };
        match action {
            Action::Key(..) | Action::Button(..) => done += 1,
            // A carga move o mouse mil vezes por segundo, e aqui o tempo é comprimido.
            Action::Move(..) => {
                moves += 1;
                if moves % 20 != 0 {
                    continue;
                }
            }
            Action::Scroll(_) => {}
        }
        actions.push(action);
    }
    actions.extend(load.finish().into_iter().map(|(_, action)| action));
    actions
}

/// Tecla do teclado, pelo uso HID.
pub fn key(usage: u16) -> KeyUsage {
    KeyUsage::keyboard(usage)
}

/// Escreve uma mensagem.
pub fn say(mut out: impl Write, message: &impl Serialize) -> io::Result<()> {
    let mut line = serde_json::to_vec(message)?;
    line.push(b'\n');
    out.write_all(&line)?;
    out.flush()
}

/// Espera uma mensagem. `None` quando o outro lado fecha.
pub fn hear<M: DeserializeOwned>(input: &mut impl BufRead) -> io::Result<Option<M>> {
    let mut line = String::new();
    match input.read_line(&mut line)? {
        0 => Ok(None),
        _ => Ok(Some(serde_json::from_str(&line)?)),
    }
}
