//! Contrato da imagem da tela.
//!
//! Aqui não há captura, codificador nem janela. Há o que os liga: um [`Studio`] por sistema mostra ou
//! assiste, e o motor decide quando. Entre um e outro ficam duas filas curtas:
//!
//! - [`Outlet`], de quem mostra para a conexão. A captura só comprime um quadro quando recebe a vez, então
//!   uma rede lenta descarta imagens ainda não comprimidas em vez de acumular atraso.
//! - [`Reel`], da conexão para quem assiste. Se o decodificador fica para trás ou falta um quadro, os
//!   seguintes são descartados até o próximo que se decodifica sozinho.
//!
//! O que a pessoa vê fica em um [`Screen`], com uma única imagem. Encerrado, ele a apaga e não aceita outra.
//!
//! Quanto pedir ao codificador é decidido por [`Adaptation`], a partir do que se mede na rede e na saída.

#![forbid(unsafe_code)]

mod adaptation;
mod frame;
mod picture;
mod share;
mod watch;

pub use adaptation::{Adaptation, Choice};
pub use frame::{Coded, Quality, fit};
pub use kkvm_wire::{Area, Format, Formats};
pub use picture::{Colors, Layout, Matrix, Picture, Plane, Planes};
pub use share::{End, Outlet, STILL, Shared, Sharing, Turn};
pub use watch::{Reel, Screen, Shown, Watched, Watching};

/// Captura, codificador e decodificador de um sistema.
pub trait Studio: Send + Sync {
    /// Formatos que este computador comprime, do preferido ao último. Perguntar pode demorar, mas não abre
    /// nada, não pede permissão e não mostra janela.
    fn encodes(&self) -> Vec<Format>;

    /// Formatos que este computador decodifica. Vale o mesmo que para [`Self::encodes`].
    fn decodes(&self) -> Vec<Format>;

    /// Abre o seletor do sistema, onde a pessoa escolhe o que mostrar, e depois a captura. Só é chamado
    /// quando ela já autorizou. Volta logo: o resto acontece em outra thread, pelo [`Outlet`].
    ///
    /// Descartar o que volta fecha o seletor ou a captura.
    fn share(&self, format: Format, outlet: Outlet) -> Closer;

    /// Se este sistema pode guardar a escolha de um monitor. Não consulta permissões.
    fn supports_direct_display(&self) -> bool {
        false
    }

    /// Identificador local do monitor principal. Só uma ação explícita da pessoa
    /// neste computador pode passar `true` para pedir a permissão do sistema.
    /// A consulta não captura nada. Não anuncie nem envie o identificador.
    fn primary_display(&self, _request_permission: bool) -> Result<[u8; 16], End> {
        Err(End::Unsupported)
    }

    /// Mostra apenas o monitor principal já autorizado para este par, sem
    /// pedir permissões, abrir o seletor ou substituir a escolha em caso de falha.
    fn share_display(&self, _format: Format, outlet: Outlet, _display: [u8; 16]) -> Closer {
        outlet.end(End::Unsupported);
        Closer::new(|| ())
    }

    /// Decodifica em outra thread, até [`Reel::next`] devolver `None`.
    fn watch(&self, format: Format, reel: Reel);
}

/// Encerra algo ao ser descartado.
#[must_use = "descartar encerra na hora"]
pub struct Closer(Option<Box<dyn FnOnce() + Send>>);

impl Closer {
    /// `close` roda uma única vez, na thread que descartar.
    pub fn new(close: impl FnOnce() + Send + 'static) -> Self {
        Self(Some(Box::new(close)))
    }
}

impl Drop for Closer {
    fn drop(&mut self) {
        if let Some(close) = self.0.take() {
            close();
        }
    }
}

impl std::fmt::Debug for Closer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Closer")
    }
}
