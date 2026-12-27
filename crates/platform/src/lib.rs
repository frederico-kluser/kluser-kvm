//! Contratos entre o núcleo e cada sistema.
//!
//! O núcleo conhece só estes tipos. Os adaptadores de macOS, Windows, Wayland e X11 os implementam
//! nas bordas, e os testes usam versões simuladas. Nada aqui abre dispositivo ou pede permissão.

#![forbid(unsafe_code)]

mod capability;

pub use capability::{
    Availability, Backend, Capability, Diagnosis, Function, Limitation, Missing, SessionKind,
};
pub use kkvm_wire::{KeyUsage, Monitor, Phase, ScrollUnit};

use std::sync::Arc;
use std::time::Duration;

/// O que o sistema deve fazer com um evento físico capturado.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Consumir. Os aplicativos deste computador não veem o evento.
    Swallow,
    /// Entregar normalmente.
    Pass,
}

/// Por que um dispositivo deixou de servir.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DeviceError {
    /// Falta permissão do sistema.
    Permission,
    /// O sistema não oferece o recurso nesta sessão.
    Unsupported,
    /// Outro programa detém o recurso.
    Busy,
    /// A pessoa recusou ou cancelou o pedido do sistema.
    Declined,
    /// O recurso caiu durante o uso.
    Lost,
    /// Só parte do que foi pedido pôde ser obtida.
    Partial,
    /// Sessão bloqueada, trocada ou suspensa.
    SessionChanged,
}

impl std::fmt::Display for DeviceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Permission => "falta permissão do sistema",
            Self::Unsupported => "recurso indisponível nesta sessão gráfica",
            Self::Busy => "outro programa está usando o recurso",
            Self::Declined => "pedido recusado",
            Self::Lost => "recurso perdido durante o uso",
            Self::Partial => "só parte do recurso foi concedida",
            Self::SessionChanged => "a sessão gráfica foi bloqueada ou trocada",
        })
    }
}

impl std::error::Error for DeviceError {}

/// Mudança na captura, informada pelo adaptador.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TapState {
    /// Os eventos cobertos estão chegando e sendo consumidos.
    Engaged,
    /// O sistema devolveu a entrada, por decisão dele ou da pessoa.
    Disengaged,
    /// A captura caiu.
    Lost(DeviceError),
}

/// Destino dos eventos físicos. É chamado no contexto que o sistema exige, então nenhuma
/// implementação pode esperar, alocar por evento ou fazer E/S.
///
/// Todas as chamadas de uma captura vêm de uma única thread.
pub trait Tap: Send + Sync {
    /// Tecla. `repeat` diz se é repetição automática, ou `None` quando o sistema não informa.
    fn key(&self, key: KeyUsage, phase: Phase, repeat: Option<bool>) -> Verdict;
    /// Botão do mouse, na numeração HID.
    fn button(&self, button: u8, phase: Phase) -> Verdict;
    /// Deslocamento em 1/256 de pixel.
    fn motion(&self, dx: i32, dy: i32) -> Verdict;
    /// Rolagem, positiva para cima e para a direita.
    fn scroll(&self, dx: i32, dy: i32, unit: ScrollUnit) -> Verdict;
    /// Tecla sem equivalente no mapa comum.
    fn unmapped(&self) -> Verdict;
    /// Mudança na captura.
    fn state(&self, state: TapState);
}

/// Para que a captura está sendo aberta.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose {
    /// Ensaio da tecla de saída. O adaptador não prende ponteiro nem cursor: só observa e consome o
    /// que [`Tap`] mandar. Onde só o compositor captura, devolve [`DeviceError::Unsupported`] e o
    /// ensaio acontece na janela focada.
    Rehearsal,
    /// Controle. O ponteiro local fica parado e os deslocamentos continuam chegando nas bordas.
    Control,
}

/// Opções de uma captura.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CaptureOptions {
    /// Finalidade.
    pub purpose: Purpose,
    /// Tecla de saída. O adaptador deve registrá-la também por um segundo caminho do sistema quando
    /// houver um, e entregá-la pelo mesmo [`Tap::key`], para que a perda silenciosa da captura não
    /// tire a saída da pessoa.
    pub exit_key: KeyUsage,
}

/// Captura de teclado e mouse de quem controla.
///
/// Encerrar tem dois tempos. [`Capture::release`] devolve ponteiro, cursor e foco na hora.
/// [`Capture::stop`] desinstala de vez, o que pode esperar a soltura de uma tecla que ainda está
/// fisicamente pressionada, sempre com limite.
pub trait Capture: Send {
    /// Começa a entregar eventos a `tap`. O retorno não significa captura ativa: isso só vale
    /// depois de [`TapState::Engaged`].
    fn start(&mut self, options: CaptureOptions, tap: Arc<dyn Tap>) -> Result<(), DeviceError>;
    /// Se nenhuma tecla ou botão físico está pressionado. O controle só começa quando for verdade.
    fn is_neutral(&mut self) -> bool;
    /// Devolve o uso local imediatamente. Pode ser chamada mais de uma vez.
    fn release(&mut self);
    /// Desinstala. Pode ser chamada mais de uma vez.
    fn stop(&mut self);
    /// Limitações do adaptador, mostradas antes de armar.
    fn limitations(&self) -> Vec<Limitation> {
        Vec::new()
    }
}

/// Tecla ou botão mantido em quem recebe. O conteúdo não aparece em registros.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Held {
    /// Tecla.
    Key(KeyUsage),
    /// Botão do mouse, na numeração HID.
    Button(u8),
}

impl std::fmt::Debug for Held {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Key(_) => "Key(..)",
            Self::Button(_) => "Button(..)",
        })
    }
}

/// Falha ao aplicar um evento.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InjectError {
    /// Tecla ou botão sem equivalente. Só este evento é descartado.
    Unmapped,
    /// O sistema recusou. A sessão termina.
    Rejected,
    /// O sistema aceitou só parte de um evento composto. A sessão termina.
    Partial,
    /// O recurso caiu. A sessão termina.
    Lost,
}

/// Quem repete uma tecla mantida.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RepeatOwner {
    /// O sistema já repete teclas aplicadas.
    System,
    /// O sistema não repete: quem recebe reenvia nesta cadência.
    Receiver { delay: Duration, interval: Duration },
}

/// Aplicação de teclado e mouse em quem recebe.
pub trait Injector: Send {
    /// Quem repete teclas mantidas.
    fn repeat(&self) -> RepeatOwner;
    /// Tecla. `repeat` só é verdadeiro em [`RepeatOwner::Receiver`].
    fn key(&mut self, key: KeyUsage, phase: Phase, repeat: bool) -> Result<(), InjectError>;
    /// Botão, na numeração HID.
    fn button(&mut self, button: u8, phase: Phase) -> Result<(), InjectError>;
    /// Tecla ou botão, sem repetição.
    fn hold(&mut self, held: Held, phase: Phase) -> Result<(), InjectError> {
        match held {
            Held::Key(key) => self.key(key, phase, false),
            Held::Button(button) => self.button(button, phase),
        }
    }
    /// Deslocamento em 1/256 de pixel. A fração que o sistema não aplica fica acumulada.
    fn move_by(&mut self, dx: i64, dy: i64) -> Result<(), InjectError>;
    /// Posição normalizada de zero a `u32::MAX` sobre um monitor.
    fn move_to(&mut self, monitor: u8, x: u32, y: u32) -> Result<(), InjectError>;
    /// Rolagem.
    fn scroll(&mut self, dx: i32, dy: i32, unit: ScrollUnit) -> Result<(), InjectError>;
    /// Fecha um grupo de ações que aconteceram juntas.
    fn flush(&mut self) -> Result<(), InjectError> {
        Ok(())
    }
    /// Se a tecla está pressionada no teclado físico deste computador. `None` quando o sistema não
    /// permite saber.
    fn held_locally(&mut self, key: KeyUsage) -> Option<bool> {
        let _ = key;
        None
    }
    /// Monitores no espaço lógico, já na ordem de [`order_monitors`]. Vazio quando não há posição
    /// absoluta segura. É consultado de tempos em tempos para perceber mudanças.
    fn monitors(&mut self) -> Vec<Monitor> {
        Vec::new()
    }
    /// Limitações do adaptador, mostradas antes de armar.
    fn limitations(&self) -> Vec<Limitation> {
        Vec::new()
    }
}

/// Observa, em quem recebe, apenas a parada física e a atividade local que conflita com a remota.
pub trait LocalWatch: Send {
    /// Começa a observar.
    fn start(&mut self, sink: Arc<dyn LocalSink>) -> Result<(), DeviceError>;
    /// Para de observar. Pode ser chamada mais de uma vez.
    fn stop(&mut self);
}

/// Destino do que [`LocalWatch`] observa. Só eventos físicos chegam aqui, nunca os aplicados pelo
/// próprio programa.
pub trait LocalSink: Send + Sync {
    /// Tecla física. O retorno só é respeitado quando o sistema permite consumir.
    fn key(&self, key: KeyUsage, phase: Phase) -> Verdict;
    /// Parada pedida por um caminho do sistema que não diz a tecla, como um atalho global. Encerra o
    /// controle, seja qual for a tecla de saída.
    fn stop(&self);
    /// A sessão gráfica foi bloqueada, trocada ou vai suspender. Encerra o controle.
    fn session_changed(&self);
}

/// Porta de entrada de um sistema. Vive no processo mínimo que opera a entrada.
///
/// Abrir um dispositivo pode exigir a decisão da pessoa em um diálogo do sistema, então estas
/// chamadas podem demorar. Quem chama usa uma thread própria e desiste marcando `cancel`.
pub trait Platform: Send {
    /// Diagnóstico por função.
    fn diagnosis(&self) -> Box<dyn Diagnosis>;
    /// Prepara a captura, sem começar.
    fn capture(&self) -> Result<Box<dyn Capture>, DeviceError>;
    /// Prepara a aplicação de entrada, pedindo o consentimento do sistema se ele existir.
    fn injector(&self, cancel: &Cancel) -> Result<Box<dyn Injector>, DeviceError>;
    /// Prepara a observação local de quem recebe.
    fn local_watch(&self) -> Result<Box<dyn LocalWatch>, DeviceError>;
}

/// Pedido de desistência, compartilhado entre threads.
#[derive(Clone, Debug, Default)]
pub struct Cancel(Arc<std::sync::atomic::AtomicBool>);

impl Cancel {
    /// Desiste. Não tem volta.
    pub fn cancel(&self) {
        self.0.store(true, std::sync::atomic::Ordering::Release);
    }

    /// Se alguém desistiu.
    pub fn is_cancelled(&self) -> bool {
        self.0.load(std::sync::atomic::Ordering::Acquire)
    }
}

/// Ordena e numera monitores do mesmo jeito em qualquer processo: o principal primeiro, depois da
/// esquerda para a direita e de cima para baixo. Descarta os que não cabem no protocolo.
pub fn order_monitors(mut monitors: Vec<Monitor>) -> Vec<Monitor> {
    monitors.retain(|m| m.width > 0 && m.height > 0);
    monitors.sort_by_key(|m| (!m.primary, m.x, m.y, m.width, m.height));
    monitors.truncate(usize::from(kkvm_wire::MAX_MONITORS));
    for (index, monitor) in (0u8..).zip(&mut monitors) {
        monitor.index = index;
    }
    monitors
}

/// Ponto do espaço lógico correspondente a uma posição normalizada sobre um monitor.
pub fn denormalize(monitor: &Monitor, x: u32, y: u32) -> (f64, f64) {
    let along = |origin: i32, size: u32, value: u32| {
        let last = f64::from(size.saturating_sub(1));
        f64::from(origin) + last * f64::from(value) / f64::from(u32::MAX)
    };
    (
        along(monitor.x, monitor.width, x),
        along(monitor.y, monitor.height, y),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor(x: i32, y: i32, primary: bool) -> Monitor {
        Monitor {
            index: 9,
            x,
            y,
            width: 1_920,
            height: 1_080,
            scale_milli: 1_000,
            primary,
        }
    }

    #[test]
    fn ordem_nao_depende_da_enumeracao() {
        let (a, b, c) = (
            monitor(-1_920, 0, false),
            monitor(0, 0, true),
            monitor(1_920, -200, false),
        );
        let expected = order_monitors(vec![a, b, c]);
        assert_eq!(
            expected.iter().map(|m| (m.index, m.x)).collect::<Vec<_>>(),
            [(0, 0), (1, -1_920), (2, 1_920)]
        );
        for list in [vec![c, b, a], vec![b, c, a], vec![a, c, b]] {
            assert_eq!(order_monitors(list), expected);
        }
        assert!(order_monitors(vec![Monitor { width: 0, ..a }]).is_empty());
    }

    #[test]
    fn posicao_normalizada_cobre_de_canto_a_canto() {
        let m = monitor(-1_920, -200, false);
        assert_eq!(denormalize(&m, 0, 0), (-1_920.0, -200.0));
        assert_eq!(denormalize(&m, u32::MAX, u32::MAX), (-1.0, 879.0));
        let (x, y) = denormalize(&m, u32::MAX / 2, u32::MAX / 2);
        assert!(
            (x + 960.5).abs() < 0.01 && (y - 339.5).abs() < 0.01,
            "{x} {y}"
        );
    }
}
