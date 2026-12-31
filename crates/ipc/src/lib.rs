//! Conversa entre o painel e o processo mínimo que opera a entrada.
//!
//! Passa por um par de pipes herdados, que só existem entre os dois processos: nenhum outro programa
//! encontra um endereço para se ligar. Os pacotes de entrada vão já codificados, e o painel os repassa sem
//! abrir.
//!
//! As duas pontas são sempre da mesma versão, instaladas juntas. O formato não é um contrato público.

#![forbid(unsafe_code)]

mod codec;
mod frames;

pub use frames::{Frames, MAX_FRAME, Malformed, frame};

use codec::{Field, codes, message, record};
use kkvm_platform::{
    Availability, Backend, DeviceError, Function, Held, KeyUsage, Limitation, Missing, SessionKind,
};
use kkvm_session::Role;
use kkvm_wire::{Body, Lane, Packet, PointerMode, StopReason};

/// Mensagem que atravessa o pipe.
pub trait Message: Field {}
impl Message for Order {}
impl Message for Event {}

/// Pacote do protocolo, já codificado. Não aparece em registros.
#[derive(Clone, PartialEq, Eq)]
pub struct Bytes(pub Vec<u8>);

impl std::fmt::Debug for Bytes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Bytes({})", self.0.len())
    }
}

/// Abertura de uma sessão.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Opening {
    /// Papel desta instalação.
    pub role: Role,
    /// Geração combinada na negociação assinada.
    pub generation: u32,
    /// Tecla de saída em quem controla, ou de parada em quem recebe.
    pub key: KeyUsage,
}

/// Onde a imagem do outro computador está, para o ponteiro absoluto.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct View {
    /// Geometria a que a imagem pertence.
    pub geometry: u16,
    /// Monitor mostrado.
    pub monitor: u8,
    /// Largura ocupada pela imagem, em 1/256 da unidade do mouse deste computador. Nunca é zero.
    pub width: u32,
    /// Altura ocupada pela imagem.
    pub height: u32,
}

/// O que quem controla vê do outro computador. Ninguém clica nem rola às cegas em uma imagem.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sight {
    /// Nada que diga onde o ponteiro está: sem imagem, ou com uma que não corresponde a um monitor
    /// conhecido. Só o ponteiro relativo funciona.
    #[default]
    Free,
    /// Uma imagem em dia, neste lugar.
    Over(View),
    /// Uma imagem que parou. Nenhum modo clica até ela voltar.
    Frozen,
}

/// Sinais de vida do painel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Beat {
    /// Voltas do laço da interface.
    pub interface: u32,
    /// Voltas do laço de rede.
    pub network: u32,
}

impl Beat {
    /// Intervalo entre duas leituras do contador da interface pelo motor.
    pub const PERIOD: std::time::Duration = std::time::Duration::from_millis(100);
}

/// O que o painel pede.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Order {
    /// Dizer o que esta instalação consegue fazer. Não pede permissão.
    Diagnose,
    /// Pedir ao sistema a permissão de uma função, por ação da pessoa.
    Request(Function),
    /// Soltar o que uma sessão anterior deixou pressionado, insistindo se o sistema recusar, e terminar.
    Release(Vec<Held>),
    /// Conversar com o processo do par, ainda sem capturar nem aplicar entrada.
    Open(Opening),
    /// Conversar apenas sobre a imagem. Esta sessão nunca abre dispositivos de entrada.
    OpenVideo(Opening),
    /// Ensaiar a tecla de saída.
    Rehearse,
    /// A tecla de saída foi vista na janela focada, onde só o compositor captura.
    Prove,
    /// Controlar.
    Arm(PointerMode),
    /// Quem recebe já decidiu tudo o que havia a decidir na tela, e pode admitir entrada quando o par pedir.
    /// Enquanto isto não chega, nenhum diálogo daqui pode ser respondido por quem controla.
    Admit,
    /// Pacote vindo do par.
    Packet(Lane, Bytes),
    /// Mensagem de controle a enviar na ordem da via confiável.
    Say(Body),
    /// O que a pessoa vê da tela do outro computador mudou.
    Sight(Sight),
    /// Sinais de vida.
    Alive(Beat),
    /// Encerrar.
    Stop(StopReason),
}

/// Andamento do ensaio da tecla de saída.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rehearsal {
    /// Aguardando a tecla.
    Listening,
    /// Desceu e falta soltar.
    Pressed,
    /// Comprovada.
    Proven,
    /// Aqui o ensaio precisa ser feito na janela do programa.
    InWindow,
    /// O sistema não deixou observar o teclado.
    Refused(DeviceError),
}

/// O que falta para o controle começar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Waiting {
    /// O sistema ainda não entregou a captura.
    Capture,
    /// Há uma tecla ou um botão pressionado.
    Neutral,
    /// O outro computador ainda não confirmou.
    Peer,
}

/// Situação de uma função, com o texto de ajuda pronto.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Capability {
    /// Função consultada.
    pub function: Function,
    /// Situação atual.
    pub availability: Availability,
    /// Mecanismo que será usado.
    pub backend: Option<Backend>,
    /// Exceções conhecidas.
    pub limitations: Vec<Limitation>,
    /// Como resolver.
    pub help: Option<String>,
}

impl From<kkvm_platform::Capability> for Capability {
    fn from(c: kkvm_platform::Capability) -> Self {
        Self {
            function: c.function,
            availability: c.availability,
            backend: c.backend,
            limitations: c.limitations,
            help: c.help.map(str::to_owned),
        }
    }
}

/// Fim de uma sessão. O uso local já voltou e o que foi aplicado já foi solto.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ending {
    /// Motivo.
    pub reason: StopReason,
    /// Se a decisão veio do par.
    pub by_peer: bool,
    /// Falha do dispositivo que causou o fim.
    pub device: Option<DeviceError>,
    /// Teclas e botões soltos na limpeza.
    pub released: u32,
    /// Teclas mantidas porque a pessoa daqui as segura.
    pub kept: u32,
    /// Solturas que o sistema recusou.
    pub failed: u32,
    /// Contagens da sessão.
    pub tally: Tally,
}

/// Contagens agregadas, sem conteúdo.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tally {
    /// Transições enviadas ou aplicadas.
    pub edges: u64,
    /// Amostras de movimento enviadas ou aplicadas.
    pub moves: u64,
    /// Teclas e botões sem equivalente.
    pub unmapped: u64,
}

/// O que o processo informa.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// Resposta a [`Order::Diagnose`] e [`Order::Request`].
    Capabilities(SessionKind, Vec<Capability>),
    /// Dispositivo pronto, com as exceções a mostrar antes de começar.
    Prepared(Vec<Limitation>),
    /// Andamento do ensaio.
    Rehearsal(Rehearsal),
    /// O que falta para começar.
    Waiting(Waiting),
    /// O par pediu para começar, e falta [`Order::Admit`].
    Asked,
    /// A entrada está admitida.
    Active,
    /// Pacote a enviar ao par.
    Packet(Lane, Bytes),
    /// Mensagem de controle recebida do par.
    Heard(Body),
    /// Ponteiro sobre a imagem, de zero a `u32::MAX` em cada eixo.
    Cursor(u32, u32),
    /// Uma tecla ou um botão vai ser pressionado, ou acaba de ser solto. Se este processo morrer, outro
    /// solta o que ficou.
    Holding(Held, bool),
    /// Sinal de vida, com a última ida e volta até o par em microssegundos, ou zero.
    Alive(u32, u32),
    /// A sessão terminou.
    Ended(Ending),
}

record!(Opening {
    role,
    generation,
    key
});
record!(View {
    geometry,
    monitor,
    width,
    height
});
record!(Beat { interface, network });
record!(Capability {
    function,
    availability,
    backend,
    limitations,
    help
});
record!(Ending {
    reason,
    by_peer,
    device,
    released,
    kept,
    failed,
    tally
});
record!(Tally {
    edges,
    moves,
    unmapped
});
record!(KeyUsage { page, usage });

message!(Order {
    1 => Diagnose,
    2 => Request(function),
    3 => Release(held),
    4 => Open(opening),
    5 => Rehearse,
    6 => Prove,
    7 => Arm(mode),
    8 => Packet(lane, bytes),
    9 => Say(body),
    10 => Sight(sight),
    11 => Alive(beat),
    12 => Stop(reason),
    13 => Admit,
    14 => OpenVideo(opening),
});
message!(Event {
    1 => Capabilities(session, list),
    2 => Prepared(limitations),
    3 => Rehearsal(step),
    4 => Waiting(what),
    5 => Active,
    6 => Packet(lane, bytes),
    7 => Heard(body),
    8 => Cursor(x, y),
    9 => Holding(held, down),
    10 => Alive(beat, rtt),
    11 => Ended(ending),
    12 => Asked,
});
message!(Sight { 1 => Free, 2 => Over(view), 3 => Frozen });
message!(Held { 1 => Key(key), 2 => Button(button) });
message!(Rehearsal {
    1 => Listening,
    2 => Pressed,
    3 => Proven,
    4 => InWindow,
    5 => Refused(error),
});
message!(Availability {
    1 => Unavailable(missing),
    2 => NotRequested,
    3 => Denied,
    4 => Revoked,
    5 => Granted,
    6 => Unverified,
});

codes!(Waiting {
    Capture = 1,
    Neutral = 2,
    Peer = 3
});
codes!(Role {
    Controller = 1,
    Receiver = 2
});
codes!(Lane {
    Input = 0,
    Motion = 1,
    Health = 2
});
codes!(PointerMode {
    Relative = 0,
    Absolute = 1
});
codes!(Function {
    Control = 1,
    Receive = 2,
    ShareScreen = 3,
    Discover = 4
});
codes!(SessionKind {
    MacAqua = 1,
    WindowsDesktop = 2,
    Wayland = 3,
    X11 = 4,
    None = 5
});
codes!(Missing {
    GraphicalSession = 1,
    PortalInterface = 2,
    PortalVersion = 3,
    X11Extension = 4,
    SystemVersion = 5,
    NotBuilt = 6
});
codes!(DeviceError {
    Permission = 1,
    Unsupported = 2,
    Busy = 3,
    Declined = 4,
    Lost = 5,
    Partial = 6,
    SessionChanged = 7
});
codes!(Limitation {
    SecureSequences = 1,
    SystemShortcuts = 2,
    HigherPrivilege = 3,
    SecureInput = 4,
    CrossEdge = 5,
    LocalStateUnknown = 6,
    RelativeOnly = 7,
    SharedX11Trust = 8,
    MediaKeys = 9,
    StopByButton = 10
});
codes!(StopReason {
    ControllerExit = 1,
    ReceiverStop = 2,
    Revoked = 3,
    Timeout = 4,
    CaptureLost = 5,
    InjectionLost = 6,
    Overload = 7,
    Protocol = 8,
    SessionChanged = 9,
    Incompatible = 10,
    LocalConflict = 11,
    ProcessLost = 12,
    ImageLost = 13
});

impl Field for Backend {
    fn put(&self, out: &mut Vec<u8>) {
        let (code, version) = match *self {
            Self::CoreGraphics => (1, 0),
            Self::Win32 => (2, 0),
            Self::Portal { version } => (3, version),
            Self::X11 => (4, 0),
            Self::Mdns => (5, 0),
            Self::ScreenCaptureKit => (6, 0),
            Self::GraphicsCapture => (7, 0),
            Self::Simulated => (8, 0),
        };
        out.push(code);
        version.put(out);
    }

    fn take(input: &mut &[u8]) -> Option<Self> {
        let (code, version) = (u8::take(input)?, u32::take(input)?);
        Some(match code {
            1 => Self::CoreGraphics,
            2 => Self::Win32,
            3 => Self::Portal { version },
            4 => Self::X11,
            5 => Self::Mdns,
            6 => Self::ScreenCaptureKit,
            7 => Self::GraphicsCapture,
            8 => Self::Simulated,
            _ => return None,
        })
    }
}

impl Field for Bytes {
    fn put(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&(self.0.len() as u16).to_le_bytes());
        out.extend_from_slice(&self.0);
    }

    fn take(input: &mut &[u8]) -> Option<Self> {
        let len = usize::from(u16::take(input)?);
        let (bytes, rest) = input.split_at_checked(len)?;
        *input = rest;
        Some(Self(bytes.to_vec()))
    }
}

/// O corpo usa a própria codificação do protocolo. Um corpo fora do contrato vira vazio, que o outro lado
/// recusa.
impl Field for Body {
    fn put(&self, out: &mut Vec<u8>) {
        let packet = Packet {
            generation: 0,
            seq: 0,
            body: *self,
        };
        let bytes = packet.encode().map(|e| e.to_vec()).unwrap_or_default();
        Bytes(bytes).put(out);
    }

    fn take(input: &mut &[u8]) -> Option<Self> {
        let Bytes(bytes) = Bytes::take(input)?;
        Packet::decode(&bytes).ok().map(|p| p.body)
    }
}
