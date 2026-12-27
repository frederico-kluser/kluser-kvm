//! O que esta instalação consegue fazer agora, e por que não consegue o resto.

/// Função que a pessoa pode escolher. Cada uma tem diagnóstico próprio.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Function {
    /// Controlar outro computador.
    Control,
    /// Receber comandos.
    Receive,
    /// Compartilhar um monitor.
    ShareScreen,
    /// Aparecer e procurar na rede local.
    Discover,
}

impl Function {
    /// Todas as funções.
    pub const ALL: [Function; 4] = [
        Function::Control,
        Function::Receive,
        Function::ShareScreen,
        Function::Discover,
    ];
}

/// Sessão gráfica em que o programa roda.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SessionKind {
    /// Sessão gráfica do macOS.
    MacAqua,
    /// Área de trabalho interativa do Windows.
    WindowsDesktop,
    /// Compositor Wayland. XWayland dentro dele não muda esta resposta.
    Wayland,
    /// Servidor X11 de verdade.
    X11,
    /// Nenhuma sessão gráfica acessível.
    None,
}

/// Mecanismo efetivamente disponível.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Backend {
    /// CoreGraphics.
    CoreGraphics,
    /// Hooks de baixo nível e `SendInput`.
    Win32,
    /// Portal do desktop, com a versão anunciada pela interface.
    Portal { version: u32 },
    /// Extensões do servidor X11.
    X11,
    /// DNS-SD sobre multicast.
    Mdns,
    /// ScreenCaptureKit.
    ScreenCaptureKit,
    /// Windows.Graphics.Capture.
    GraphicsCapture,
    /// Dispositivos simulados de laboratório.
    Simulated,
}

/// O que falta para uma função existir.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Missing {
    /// Não há sessão gráfica.
    GraphicalSession,
    /// O portal do desktop não oferece a interface.
    PortalInterface,
    /// O portal existe em versão que não serve.
    PortalVersion,
    /// Falta uma extensão do servidor X11.
    X11Extension,
    /// Versão do sistema sem o recurso.
    SystemVersion,
    /// O programa foi compilado sem este adaptador.
    NotBuilt,
}

/// Situação de uma permissão ou recurso.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Availability {
    /// Não existe aqui.
    Unavailable(Missing),
    /// Existe, e o sistema ainda não perguntou à pessoa.
    NotRequested,
    /// A pessoa recusou.
    Denied,
    /// Já esteve concedida e foi retirada.
    Revoked,
    /// O sistema não informa se está completa. Dá para tentar, e só o uso confirma.
    Unverified,
    /// Pronta para uso.
    Granted,
}

impl Availability {
    /// `true` quando a função pode ser usada já. Inclui [`Availability::Unverified`], em que só o uso
    /// responde: mostre [`Capability::help`] junto.
    pub const fn is_ready(self) -> bool {
        matches!(self, Availability::Granted | Availability::Unverified)
    }

    /// `true` quando pedir de novo faz sentido.
    pub const fn can_request(self) -> bool {
        matches!(
            self,
            Availability::NotRequested
                | Availability::Denied
                | Availability::Revoked
                | Availability::Unverified
        )
    }
}

/// Exceção conhecida de um adaptador, dita à pessoa antes de armar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Limitation {
    /// Sequências protegidas do sistema não são capturadas nem aplicadas.
    SecureSequences,
    /// Alguns atalhos do sistema ou do compositor escapam da captura.
    SystemShortcuts,
    /// Programas com mais privilégio não recebem os comandos.
    HigherPrivilege,
    /// Campos de senha podem suspender a captura.
    SecureInput,
    /// A pessoa precisa cruzar a borda da tela para começar.
    CrossEdge,
    /// Não dá para saber se uma tecla está pressionada localmente.
    LocalStateUnknown,
    /// Sem posição absoluta: só movimento relativo.
    RelativeOnly,
    /// O servidor X11 deixa outros programas observarem a entrada.
    SharedX11Trust,
    /// Teclas de mídia dependem do teclado e da camada Fn.
    MediaKeys,
    /// Quem recebe pode não ver a tecla de parada. Só o botão da janela encerra com certeza.
    StopByButton,
}

impl Limitation {
    /// Explicação curta para a interface.
    pub const fn describe(self) -> &'static str {
        match self {
            Self::SecureSequences => {
                "Sequências protegidas (como Ctrl+Alt+Del) ficam sempre neste computador."
            }
            Self::SystemShortcuts => {
                "Alguns atalhos do sistema podem agir aqui em vez de ir para o outro computador."
            }
            Self::HigherPrivilege => "Janelas abertas como administrador não recebem os comandos.",
            Self::SecureInput => {
                "Com um campo de senha em foco, o controle pode parar e a tecla de saída pode não chegar. \
                 O botão da janela sempre funciona."
            }
            Self::CrossEdge => "Leve o ponteiro até a borda indicada para começar.",
            Self::LocalStateUnknown => {
                "O sistema não informa quais teclas estão pressionadas no teclado local."
            }
            Self::RelativeOnly => "O ponteiro se move de forma relativa, sem clicar na imagem.",
            Self::SharedX11Trust => {
                "No X11, outros programas abertos podem observar o teclado e o mouse."
            }
            Self::MediaKeys => "Teclas de mídia dependem do modelo do teclado e da tecla Fn.",
            Self::StopByButton => {
                "Aqui a tecla de parada pode não chegar ao programa. Para encerrar, use o botão da \
                 janela."
            }
        }
    }
}

/// Resposta sobre uma função.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Capability {
    /// Função consultada.
    pub function: Function,
    /// Situação atual.
    pub availability: Availability,
    /// Mecanismo que será usado, quando existe.
    pub backend: Option<Backend>,
    /// Exceções conhecidas.
    pub limitations: Vec<Limitation>,
    /// Como resolver, quando a função não está pronta ou não dá para confirmar.
    pub help: Option<&'static str>,
}

/// Diagnóstico por função. Consultar uma função nunca pede permissão nem toca nas outras.
pub trait Diagnosis {
    /// Sessão gráfica real.
    fn session(&self) -> SessionKind;
    /// Situação de uma função, sem efeitos colaterais.
    fn check(&self, function: Function) -> Capability;
    /// Pede a permissão desta função. Só pode ser chamada por ação explícita da pessoa.
    fn request(&self, function: Function) -> Capability;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nao_sei_deixa_tentar_sem_dizer_que_esta_concedida() {
        assert!(Availability::Unverified.is_ready() && Availability::Unverified.can_request());
        assert!(Availability::Granted.is_ready() && !Availability::Granted.can_request());
        for missing in [
            Availability::NotRequested,
            Availability::Denied,
            Availability::Revoked,
        ] {
            assert!(!missing.is_ready() && missing.can_request());
        }
        assert!(!Availability::Unavailable(Missing::NotBuilt).can_request());
    }
}
