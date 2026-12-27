//! Contagens, o único registro do sinalizador.
//!
//! Quem conta não tem como passar um texto: só o nome fixo de uma contagem. Assim nenhuma chave,
//! acesso, envelope ou endereço chega ao registro por descuido.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

macro_rules! counts {
    ($($(#[$doc:meta])* $variant:ident = $name:literal,)*) => {
        /// O que se conta.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Count { $($(#[$doc])* $variant,)* }

        const NAMES: &[&str] = &[$($name,)*];
    };
}

counts! {
    /// Pedidos atendidos.
    Served = "atendidos",
    /// Pedidos recusados, exceto por excesso.
    Refused = "recusados",
    /// Pedidos recusados por excesso.
    Limited = "excesso",
    /// Entradas aceitas.
    LoginAccepted = "entradas",
    /// Entradas recusadas.
    LoginRefused = "entradas_recusadas",
    /// Envelopes aceitos.
    Posted = "envelopes",
    /// Renovações concedidas.
    Renewed = "renovacoes",
    /// Credenciais de relay emitidas.
    RelayIssued = "relay_emitidas",
    /// Pedidos ao provedor de relay que falharam.
    RelayFailed = "relay_falhas",
    /// Falhas em que o provedor recusou a chave de serviço.
    RelayKeyRefused = "relay_chave_recusada",
    /// Credenciais de relay invalidadas antes do prazo.
    RelayRevoked = "relay_revogadas",
    /// Conexões recusadas por excesso.
    ConnectionsRefused = "conexoes_recusadas",
    /// Falhas internas, com o pedido encerrado.
    Crashed = "falhas_internas",
}

/// Contagens desde o início do programa.
#[derive(Debug)]
pub struct Counters([AtomicU64; NAMES.len()]);

impl Default for Counters {
    fn default() -> Self {
        Self([const { AtomicU64::new(0) }; NAMES.len()])
    }
}

impl Counters {
    /// Soma um.
    pub fn add(&self, count: Count) {
        self.0[count as usize].fetch_add(1, Relaxed);
    }

    /// Valor atual.
    pub fn get(&self, count: Count) -> u64 {
        self.0[count as usize].load(Relaxed)
    }

    /// Linha para o registro, só com nomes fixos e números. Omite o que está em zero.
    pub fn line(&self) -> String {
        let values = NAMES.iter().zip(&self.0);
        let shown = values.map(|(name, value)| (name, value.load(Relaxed)));
        let shown = shown.filter(|(_, value)| *value > 0);
        let shown: Vec<_> = shown
            .map(|(name, value)| format!("{name}={value}"))
            .collect();
        shown.join(" ")
    }
}
