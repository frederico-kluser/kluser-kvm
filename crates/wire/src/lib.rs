//! Protocolo binário de entrada, versão 1.
//!
//! Cada pacote tem um cabeçalho fixo de 12 bytes e um corpo cujo tamanho é determinado pelo tipo.
//! Tudo é little-endian. A decodificação não aloca, não entra em pânico e recusa bytes a mais, a
//! menos ou com campos reservados diferentes de zero. O contrato completo está em
//! `docs/protocolo-v1.md`.
//!
//! | bytes  | campo                                   |
//! |--------|-----------------------------------------|
//! | 0      | versão                                  |
//! | 1      | tipo                                    |
//! | 2..4   | tamanho do corpo                        |
//! | 4..8   | geração do controle                     |
//! | 8..12  | sequência, com contagem própria por via |

#![forbid(unsafe_code)]

mod codec;

use codec::{Reader, Writer};

/// Versão do protocolo emitida e aceita por este codec.
pub const VERSION: u8 = 1;
/// Tamanho do cabeçalho comum.
pub const HEADER_LEN: usize = 12;
/// Limite de qualquer pacote de entrada, cabeçalho incluído.
pub const MAX_PACKET: usize = 256;
/// Limite de monitores num instantâneo de geometria, que viaja em uma parte por monitor.
pub const MAX_MONITORS: u8 = 16;
/// Subdivisões de um pixel nos deslocamentos relativos.
pub const SUBPIXEL: i64 = 256;
/// Uma volta de entalhe da roda, na mesma unidade de alta resolução usada pelos sistemas.
pub const WHEEL_NOTCH: i32 = 120;
/// Deslocamento máximo aceito em um único evento de rolagem.
pub const MAX_SCROLL: i32 = 120 * 1_000;
/// Botões de mouse representáveis, a partir de 1.
pub const MAX_BUTTON: u8 = 16;
/// Limite de cada eixo do total acumulado. Longe do estouro mesmo em sessões muito longas.
pub const MAX_TOTAL: i64 = 1 << 52;

/// Tipos a partir deste valor são extensões opcionais. Quem não conhece ignora e conta.
pub const OPTIONAL_KIND: u8 = 0x80;

/// Via lógica em que um pacote pode trafegar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Lane {
    /// `input.v1`, confiável e ordenada.
    Input,
    /// `motion.v1`, sem ordem e sem retransmissão.
    Motion,
    /// `health.v1`, sem ordem e sem retransmissão, nos dois sentidos.
    Health,
}

impl Lane {
    /// Todas as vias, na ordem dos identificadores de canal negociados.
    pub const ALL: [Lane; 3] = [Lane::Input, Lane::Motion, Lane::Health];

    /// Rótulo do canal de dados.
    pub const fn label(self) -> &'static str {
        match self {
            Lane::Input => "input.v1",
            Lane::Motion => "motion.v1",
            Lane::Health => "health.v1",
        }
    }
}

/// Fase de uma tecla ou de um botão.
///
/// A repetição não trafega: quem recebe é o único responsável por repetir uma tecla mantida.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Phase {
    /// Pressionado.
    Down,
    /// Solto.
    Up,
}

/// Unidade de um evento de rolagem.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ScrollUnit {
    /// 120 avos de entalhe de roda.
    Notch120,
    /// Subpixels (1/256), usados por trackpads.
    Subpixel,
}

/// Onde o ponteiro estava quando uma transição aconteceu.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Anchor {
    /// Totais acumulados desde o início da geração, em 1/256 de pixel.
    Relative {
        motion_seq: u32,
        total_x: i64,
        total_y: i64,
    },
    /// Posição normalizada sobre um monitor de uma geração de geometria conhecida.
    Absolute {
        motion_seq: u32,
        geometry: u16,
        monitor: u8,
        x: u32,
        y: u32,
    },
}

impl Anchor {
    /// Última amostra de movimento já contida na âncora.
    pub const fn motion_seq(&self) -> u32 {
        match *self {
            Anchor::Relative { motion_seq, .. } | Anchor::Absolute { motion_seq, .. } => motion_seq,
        }
    }
}

/// Uso HID de uma tecla: página e identificador, sem caractere nem layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct KeyUsage {
    /// Página HID. Apenas teclado (`0x07`) e controles de consumo (`0x0C`) são aceitos.
    pub page: u16,
    /// Identificador dentro da página, nunca zero.
    pub usage: u16,
}

impl KeyUsage {
    /// Página de teclado e teclado numérico.
    pub const KEYBOARD_PAGE: u16 = 0x07;
    /// Página de controles de consumo, usada por teclas de mídia.
    pub const CONSUMER_PAGE: u16 = 0x0C;

    /// Uso da página de teclado.
    pub const fn keyboard(usage: u16) -> Self {
        Self {
            page: Self::KEYBOARD_PAGE,
            usage,
        }
    }

    /// Uso da página de consumo.
    pub const fn consumer(usage: u16) -> Self {
        Self {
            page: Self::CONSUMER_PAGE,
            usage,
        }
    }

    /// `true` para Control, Shift, Alt e GUI dos dois lados.
    pub const fn is_modifier(self) -> bool {
        self.page == Self::KEYBOARD_PAGE && self.usage >= 0xE0 && self.usage <= 0xE7
    }
}

/// Modo do ponteiro escolhido na ativação.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PointerMode {
    /// Totais acumulados, sem depender de imagem.
    Relative,
    /// Posição sobre a imagem de um monitor.
    Absolute,
}

/// Motivo de encerramento comunicado ao par. Não carrega texto livre.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u16)]
pub enum StopReason {
    /// Tecla de saída ou botão de encerrar em quem controla.
    ControllerExit = 1,
    /// Parada física ou botão de encerrar em quem recebe.
    ReceiverStop = 2,
    /// Autorização retirada.
    Revoked = 3,
    /// Falta de progresso dentro do prazo.
    Timeout = 4,
    /// Captura perdida ou incompleta.
    CaptureLost = 5,
    /// Aplicação de entrada perdida ou parcial.
    InjectionLost = 6,
    /// Fila saturada.
    Overload = 7,
    /// Pacote que viola o contrato.
    Protocol = 8,
    /// Sessão gráfica bloqueada, trocada ou suspensa.
    SessionChanged = 9,
    /// Versões ou capacidades incompatíveis.
    Incompatible = 10,
    /// Uso local simultâneo em conflito com a entrada remota.
    LocalConflict = 11,
    /// Processo auxiliar encerrado.
    ProcessLost = 12,
    /// A imagem da tela caiu, e ninguém deve agir às cegas.
    ImageLost = 13,
}

impl StopReason {
    fn from_wire(value: u16) -> Option<Self> {
        Some(match value {
            1 => Self::ControllerExit,
            2 => Self::ReceiverStop,
            3 => Self::Revoked,
            4 => Self::Timeout,
            5 => Self::CaptureLost,
            6 => Self::InjectionLost,
            7 => Self::Overload,
            8 => Self::Protocol,
            9 => Self::SessionChanged,
            10 => Self::Incompatible,
            11 => Self::LocalConflict,
            12 => Self::ProcessLost,
            13 => Self::ImageLost,
            _ => return None,
        })
    }
}

/// Um monitor de quem recebe, no espaço lógico do desktop.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Monitor {
    /// Posição na lista, de zero a [`MAX_MONITORS`] menos um.
    pub index: u8,
    /// Origem horizontal, que pode ser negativa.
    pub x: i32,
    /// Origem vertical, que pode ser negativa.
    pub y: i32,
    /// Largura em unidades lógicas.
    pub width: u32,
    /// Altura em unidades lógicas.
    pub height: u32,
    /// Escala multiplicada por mil.
    pub scale_milli: u32,
    /// Monitor principal.
    pub primary: bool,
}

/// Formato comprimido da imagem da tela.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Format {
    /// H.264, em pacotes de modo 1.
    H264 = 1,
    /// VP8.
    Vp8 = 2,
}

/// Formatos que alguém sabe decodificar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Formats {
    /// [`Format::H264`].
    pub h264: bool,
    /// [`Format::Vp8`].
    pub vp8: bool,
}

impl Formats {
    /// Se este formato está entre eles.
    pub const fn contains(self, format: Format) -> bool {
        match format {
            Format::H264 => self.h264,
            Format::Vp8 => self.vp8,
        }
    }
}

impl FromIterator<Format> for Formats {
    fn from_iter<T: IntoIterator<Item = Format>>(formats: T) -> Self {
        let mut all = Self::default();
        for format in formats {
            match format {
                Format::H264 => all.h264 = true,
                Format::Vp8 => all.vp8 = true,
            }
        }
        all
    }
}

/// Lugar de um monitor, nas mesmas unidades de [`Monitor`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Area {
    /// Origem horizontal, que pode ser negativa.
    pub x: i32,
    /// Origem vertical, que pode ser negativa.
    pub y: i32,
    /// Largura em unidades lógicas.
    pub width: u32,
    /// Altura em unidades lógicas.
    pub height: u32,
}

impl Area {
    /// Se cabe no protocolo: tem tamanho e nada passa do que um desktop real teria.
    pub fn is_valid(self) -> bool {
        const EDGE: i32 = 1 << 20;
        let (origin, side) = (-EDGE..=EDGE, 1..=1 << 16);
        origin.contains(&self.x)
            && origin.contains(&self.y)
            && side.contains(&self.width)
            && side.contains(&self.height)
    }
}

/// Um compartilhamento de tela.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Showing {
    /// Qual dos pedidos este atende, a partir de 1. Os dois lados contam, e um número nunca se repete.
    pub stream: u16,
    /// Formato dos quadros.
    pub format: Format,
    /// Tempo do último quadro enviado antes deste lugar, na unidade do RTP. Só um quadro posterior o mostra.
    /// Zero se nenhum saiu.
    pub after: u32,
    /// Onde fica o monitor mostrado. Sem isto não há clique na posição da imagem.
    pub area: Option<Area>,
}

/// Passos do compartilhamento de tela, decidido sempre em quem mostra.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VideoStep {
    /// Quem controla pede a imagem, e diz o que sabe decodificar. O primeiro pedido é o número 1.
    Ask(Formats),
    /// Quem recebe escolheu o que mostrar. Repetido com o mesmo número, o monitor mudou de lugar ou de tamanho.
    Show(Showing),
    /// Quem controla já sabe onde a imagem fica. Entre um [`Self::Show`] e a resposta a ele, nenhum quadro sai.
    Ready { stream: u16 },
    /// A imagem acabou, ou nem começou. Qualquer um dos dois decide.
    End { stream: u16, why: VideoEnd },
}

/// Por que um compartilhamento acabou.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VideoEnd {
    /// Alguém desligou a imagem ou fechou o seletor. Pode ser pedida de novo.
    Stopped = 1,
    /// Quem recebe retirou a permissão. Só outra sessão a devolve.
    Revoked = 2,
    /// Quem recebe não comprime nenhum dos formatos do pedido.
    NoFormat = 3,
    /// A captura, o codificador ou o decodificador falhou.
    Failed = 4,
}

/// Corpo de um pacote.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Body {
    /// Quem controla confirma que a captura está ativa e neutra.
    Activate { mode: PointerMode },
    /// Quem recebe confirma que aceita entrada desta geração.
    Activated { mode: PointerMode },
    /// Transição de tecla.
    Key {
        anchor: Anchor,
        key: KeyUsage,
        phase: Phase,
    },
    /// Transição de botão.
    Button {
        anchor: Anchor,
        button: u8,
        phase: Phase,
    },
    /// Rolagem, positiva para cima e para a direita.
    Scroll {
        anchor: Anchor,
        dx: i32,
        dy: i32,
        unit: ScrollUnit,
    },
    /// Prova de progresso da via confiável, enviada mesmo em repouso.
    Sync { counter: u32 },
    /// Encerramento.
    Stop { reason: StopReason },
    /// Uma parte do instantâneo de geometria.
    Geometry {
        geometry: u16,
        count: u8,
        monitor: Monitor,
    },
    /// Compartilhamento de tela.
    Video(VideoStep),
    /// Amostra cumulativa de movimento relativo.
    MotionRelative {
        edge: u32,
        total_x: i64,
        total_y: i64,
    },
    /// Amostra de posição absoluta normalizada.
    MotionAbsolute {
        edge: u32,
        geometry: u16,
        monitor: u8,
        x: u32,
        y: u32,
    },
    /// Pulso simétrico com desafio, eco e progresso.
    Pulse(Pulse),
}

/// Pulso de saúde. Cada lado envia o próprio desafio e devolve o último que recebeu.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pulse {
    /// Desafio novo deste lado, nunca zero.
    pub nonce: u64,
    /// Último desafio recebido do par, ou zero se nenhum chegou ainda.
    pub echo: u64,
    /// Tempo entre receber o desafio e devolvê-lo, em microssegundos.
    pub echo_delay_us: u32,
    /// Maior contador [`Body::Sync`] recebido pela via confiável.
    pub sync_seen: u32,
    /// Última transição aplicada.
    pub edge_applied: u32,
    /// Última amostra de movimento aplicada.
    pub motion_applied: u32,
}

/// Pacote completo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Packet {
    /// Geração do controle. Uma geração encerrada nunca volta a ser aceita.
    pub generation: u32,
    /// Sequência dentro da via.
    pub seq: u32,
    /// Conteúdo.
    pub body: Body,
}

/// Por que um pacote foi recusado.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WireError {
    /// Menos bytes que o necessário.
    Truncated,
    /// Bytes além do corpo declarado, ou corpo com tamanho diferente do tipo.
    Length,
    /// Versão que este codec não fala.
    Version(u8),
    /// Tipo obrigatório desconhecido. Encerra a sessão.
    UnknownKind(u8),
    /// Extensão opcional desconhecida. Pode ser ignorada e contada.
    Optional(u8),
    /// Valor fora do contrato.
    Value,
}

impl WireError {
    /// `true` quando ignorar o pacote é seguro.
    pub const fn is_ignorable(self) -> bool {
        matches!(self, WireError::Optional(_))
    }
}

impl std::fmt::Display for WireError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Truncated => f.write_str("pacote truncado"),
            Self::Length => f.write_str("tamanho incompatível com o tipo"),
            Self::Version(v) => write!(f, "versão de protocolo {v} não suportada"),
            Self::UnknownKind(k) => write!(f, "tipo de pacote {k:#04x} desconhecido"),
            Self::Optional(k) => write!(f, "extensão opcional {k:#04x} ignorada"),
            Self::Value => f.write_str("valor fora do contrato"),
        }
    }
}

impl std::error::Error for WireError {}

mod kind {
    pub const ACTIVATE: u8 = 0x01;
    pub const ACTIVATED: u8 = 0x02;
    pub const KEY: u8 = 0x03;
    pub const BUTTON: u8 = 0x04;
    pub const SCROLL: u8 = 0x05;
    pub const SYNC: u8 = 0x06;
    pub const STOP: u8 = 0x07;
    pub const GEOMETRY: u8 = 0x08;
    pub const VIDEO: u8 = 0x09;
    pub const MOTION_REL: u8 = 0x20;
    pub const MOTION_ABS: u8 = 0x21;
    pub const PULSE: u8 = 0x30;
}

impl Body {
    /// Via em que este corpo pode trafegar.
    pub const fn lane(&self) -> Lane {
        match self {
            Body::MotionRelative { .. } | Body::MotionAbsolute { .. } => Lane::Motion,
            Body::Pulse(_) => Lane::Health,
            _ => Lane::Input,
        }
    }

    /// `true` para as transições que carregam âncora e avançam a contagem de bordas.
    pub const fn is_edge(&self) -> bool {
        matches!(
            self,
            Body::Key { .. } | Body::Button { .. } | Body::Scroll { .. }
        )
    }

    const fn kind(&self) -> u8 {
        match self {
            Body::Activate { .. } => kind::ACTIVATE,
            Body::Activated { .. } => kind::ACTIVATED,
            Body::Key { .. } => kind::KEY,
            Body::Button { .. } => kind::BUTTON,
            Body::Scroll { .. } => kind::SCROLL,
            Body::Sync { .. } => kind::SYNC,
            Body::Stop { .. } => kind::STOP,
            Body::Geometry { .. } => kind::GEOMETRY,
            Body::Video(_) => kind::VIDEO,
            Body::MotionRelative { .. } => kind::MOTION_REL,
            Body::MotionAbsolute { .. } => kind::MOTION_ABS,
            Body::Pulse(_) => kind::PULSE,
        }
    }
}

/// Buffer de pilha com um pacote codificado.
#[derive(Clone, Copy)]
pub struct Encoded {
    bytes: [u8; MAX_PACKET],
    len: usize,
}

impl Encoded {
    /// Bytes prontos para envio.
    pub fn as_slice(&self) -> &[u8] {
        &self.bytes[..self.len]
    }
}

impl std::ops::Deref for Encoded {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        self.as_slice()
    }
}

impl std::fmt::Debug for Encoded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // O conteúdo é entrada de alguém: só o tamanho pode aparecer em registros.
        write!(f, "Encoded({} bytes)", self.len)
    }
}

impl Packet {
    /// Codifica sem alocar. Falha se algum valor estiver fora do contrato, de modo que nada
    /// inválido chega à rede.
    pub fn encode(&self) -> Result<Encoded, WireError> {
        let mut w = Writer::new();
        w.u8(VERSION);
        w.u8(self.body.kind());
        w.u16(0);
        w.u32(self.generation);
        w.u32(self.seq);
        self.body.write(&mut w)?;
        let (mut bytes, len) = w.finish();
        let body = (len - HEADER_LEN) as u16;
        bytes[2..4].copy_from_slice(&body.to_le_bytes());
        Ok(Encoded { bytes, len })
    }

    /// Decodifica um pacote inteiro, sem alocar.
    pub fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        if bytes.len() < HEADER_LEN {
            return Err(WireError::Truncated);
        }
        if bytes.len() > MAX_PACKET {
            return Err(WireError::Length);
        }
        let mut r = Reader::new(bytes);
        let version = r.u8()?;
        if version != VERSION {
            return Err(WireError::Version(version));
        }
        let kind = r.u8()?;
        let declared = usize::from(r.u16()?);
        let generation = r.u32()?;
        let seq = r.u32()?;
        match declared.cmp(&r.remaining()) {
            std::cmp::Ordering::Greater => return Err(WireError::Truncated),
            std::cmp::Ordering::Less => return Err(WireError::Length),
            std::cmp::Ordering::Equal => {}
        }
        let body = Body::read(kind, &mut r)?;
        if r.remaining() != 0 {
            return Err(WireError::Length);
        }
        Ok(Self {
            generation,
            seq,
            body,
        })
    }
}

impl Body {
    fn write(&self, w: &mut Writer) -> Result<(), WireError> {
        match *self {
            Body::Activate { mode } | Body::Activated { mode } => w.u8(mode_to_wire(mode)),
            Body::Key { anchor, key, phase } => {
                check_key(key)?;
                write_anchor(w, anchor)?;
                w.u16(key.page);
                w.u16(key.usage);
                w.u8(phase_to_wire(phase));
            }
            Body::Button {
                anchor,
                button,
                phase,
            } => {
                check((1..=MAX_BUTTON).contains(&button))?;
                write_anchor(w, anchor)?;
                w.u8(button);
                w.u8(phase_to_wire(phase));
            }
            Body::Scroll {
                anchor,
                dx,
                dy,
                unit,
            } => {
                check_scroll(dx, dy)?;
                write_anchor(w, anchor)?;
                w.i32(dx);
                w.i32(dy);
                w.u8(match unit {
                    ScrollUnit::Notch120 => 0,
                    ScrollUnit::Subpixel => 1,
                });
            }
            Body::Sync { counter } => w.u32(counter),
            Body::Stop { reason } => w.u16(reason as u16),
            Body::Geometry {
                geometry,
                count,
                monitor,
            } => {
                check_monitor(count, &monitor)?;
                w.u16(geometry);
                w.u8(count);
                w.u8(monitor.index);
                w.i32(monitor.x);
                w.i32(monitor.y);
                w.u32(monitor.width);
                w.u32(monitor.height);
                w.u32(monitor.scale_milli);
                w.u8(u8::from(monitor.primary));
            }
            Body::Video(step) => write_video(w, step)?,
            Body::MotionRelative {
                edge,
                total_x,
                total_y,
            } => {
                check_totals(total_x, total_y)?;
                w.u32(edge);
                w.i64(total_x);
                w.i64(total_y);
            }
            Body::MotionAbsolute {
                edge,
                geometry,
                monitor,
                x,
                y,
            } => {
                check(monitor < MAX_MONITORS)?;
                w.u32(edge);
                w.u16(geometry);
                w.u8(monitor);
                w.u32(x);
                w.u32(y);
            }
            Body::Pulse(p) => {
                check(p.nonce != 0)?;
                w.u64(p.nonce);
                w.u64(p.echo);
                w.u32(p.echo_delay_us);
                w.u32(p.sync_seen);
                w.u32(p.edge_applied);
                w.u32(p.motion_applied);
            }
        }
        Ok(())
    }

    fn read(kind: u8, r: &mut Reader<'_>) -> Result<Self, WireError> {
        Ok(match kind {
            kind::ACTIVATE => Body::Activate {
                mode: mode_from_wire(r.u8()?)?,
            },
            kind::ACTIVATED => Body::Activated {
                mode: mode_from_wire(r.u8()?)?,
            },
            kind::KEY => {
                let anchor = read_anchor(r)?;
                let key = KeyUsage {
                    page: r.u16()?,
                    usage: r.u16()?,
                };
                check_key(key)?;
                Body::Key {
                    anchor,
                    key,
                    phase: phase_from_wire(r.u8()?)?,
                }
            }
            kind::BUTTON => {
                let anchor = read_anchor(r)?;
                let button = r.u8()?;
                check((1..=MAX_BUTTON).contains(&button))?;
                Body::Button {
                    anchor,
                    button,
                    phase: phase_from_wire(r.u8()?)?,
                }
            }
            kind::SCROLL => {
                let anchor = read_anchor(r)?;
                let (dx, dy) = (r.i32()?, r.i32()?);
                check_scroll(dx, dy)?;
                let unit = match r.u8()? {
                    0 => ScrollUnit::Notch120,
                    1 => ScrollUnit::Subpixel,
                    _ => return Err(WireError::Value),
                };
                Body::Scroll {
                    anchor,
                    dx,
                    dy,
                    unit,
                }
            }
            kind::SYNC => Body::Sync { counter: r.u32()? },
            kind::STOP => Body::Stop {
                reason: StopReason::from_wire(r.u16()?).ok_or(WireError::Value)?,
            },
            kind::GEOMETRY => {
                let geometry = r.u16()?;
                let count = r.u8()?;
                let monitor = Monitor {
                    index: r.u8()?,
                    x: r.i32()?,
                    y: r.i32()?,
                    width: r.u32()?,
                    height: r.u32()?,
                    scale_milli: r.u32()?,
                    primary: read_flag(r)?,
                };
                check_monitor(count, &monitor)?;
                Body::Geometry {
                    geometry,
                    count,
                    monitor,
                }
            }
            kind::VIDEO => Body::Video(read_video(r)?),
            kind::MOTION_REL => {
                let (edge, total_x, total_y) = (r.u32()?, r.i64()?, r.i64()?);
                check_totals(total_x, total_y)?;
                Body::MotionRelative {
                    edge,
                    total_x,
                    total_y,
                }
            }
            kind::MOTION_ABS => {
                let (edge, geometry, monitor) = (r.u32()?, r.u16()?, r.u8()?);
                check(monitor < MAX_MONITORS)?;
                Body::MotionAbsolute {
                    edge,
                    geometry,
                    monitor,
                    x: r.u32()?,
                    y: r.u32()?,
                }
            }
            kind::PULSE => {
                let pulse = Pulse {
                    nonce: r.u64()?,
                    echo: r.u64()?,
                    echo_delay_us: r.u32()?,
                    sync_seen: r.u32()?,
                    edge_applied: r.u32()?,
                    motion_applied: r.u32()?,
                };
                check(pulse.nonce != 0)?;
                Body::Pulse(pulse)
            }
            k if k >= OPTIONAL_KIND => return Err(WireError::Optional(k)),
            k => return Err(WireError::UnknownKind(k)),
        })
    }
}

fn write_anchor(w: &mut Writer, anchor: Anchor) -> Result<(), WireError> {
    match anchor {
        Anchor::Relative {
            motion_seq,
            total_x,
            total_y,
        } => {
            check_totals(total_x, total_y)?;
            w.u8(0);
            w.u32(motion_seq);
            w.i64(total_x);
            w.i64(total_y);
        }
        Anchor::Absolute {
            motion_seq,
            geometry,
            monitor,
            x,
            y,
        } => {
            check(monitor < MAX_MONITORS)?;
            w.u8(1);
            w.u32(motion_seq);
            w.u16(geometry);
            w.u8(monitor);
            w.u32(x);
            w.u32(y);
        }
    }
    Ok(())
}

fn read_anchor(r: &mut Reader<'_>) -> Result<Anchor, WireError> {
    match r.u8()? {
        0 => {
            let (motion_seq, total_x, total_y) = (r.u32()?, r.i64()?, r.i64()?);
            check_totals(total_x, total_y)?;
            Ok(Anchor::Relative {
                motion_seq,
                total_x,
                total_y,
            })
        }
        1 => {
            let (motion_seq, geometry, monitor) = (r.u32()?, r.u16()?, r.u8()?);
            check(monitor < MAX_MONITORS)?;
            Ok(Anchor::Absolute {
                motion_seq,
                geometry,
                monitor,
                x: r.u32()?,
                y: r.u32()?,
            })
        }
        _ => Err(WireError::Value),
    }
}

fn write_video(w: &mut Writer, step: VideoStep) -> Result<(), WireError> {
    match step {
        VideoStep::Ask(formats) => {
            w.u8(1);
            w.u8(u8::from(formats.h264));
            w.u8(u8::from(formats.vp8));
        }
        VideoStep::Show(showing) => {
            check_stream(showing.stream)?;
            w.u8(2);
            w.u16(showing.stream);
            w.u8(showing.format as u8);
            w.u32(showing.after);
            w.u8(u8::from(showing.area.is_some()));
            if let Some(area) = showing.area {
                check_area(area)?;
                w.i32(area.x);
                w.i32(area.y);
                w.u32(area.width);
                w.u32(area.height);
            }
        }
        VideoStep::Ready { stream } => {
            check_stream(stream)?;
            w.u8(3);
            w.u16(stream);
        }
        VideoStep::End { stream, why } => {
            check_stream(stream)?;
            w.u8(4);
            w.u16(stream);
            w.u8(why as u8);
        }
    }
    Ok(())
}

fn read_video(r: &mut Reader<'_>) -> Result<VideoStep, WireError> {
    let step = r.u8()?;
    if step == 1 {
        return Ok(VideoStep::Ask(Formats {
            h264: read_flag(r)?,
            vp8: read_flag(r)?,
        }));
    }
    let stream = r.u16()?;
    check_stream(stream)?;
    Ok(match step {
        2 => {
            let format = match r.u8()? {
                1 => Format::H264,
                2 => Format::Vp8,
                _ => return Err(WireError::Value),
            };
            let after = r.u32()?;
            let area = if read_flag(r)? {
                let area = Area {
                    x: r.i32()?,
                    y: r.i32()?,
                    width: r.u32()?,
                    height: r.u32()?,
                };
                check_area(area)?;
                Some(area)
            } else {
                None
            };
            VideoStep::Show(Showing {
                stream,
                format,
                after,
                area,
            })
        }
        3 => VideoStep::Ready { stream },
        4 => VideoStep::End {
            stream,
            why: match r.u8()? {
                1 => VideoEnd::Stopped,
                2 => VideoEnd::Revoked,
                3 => VideoEnd::NoFormat,
                4 => VideoEnd::Failed,
                _ => return Err(WireError::Value),
            },
        },
        _ => return Err(WireError::Value),
    })
}

fn read_flag(r: &mut Reader<'_>) -> Result<bool, WireError> {
    match r.u8()? {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(WireError::Value),
    }
}

fn check(ok: bool) -> Result<(), WireError> {
    if ok { Ok(()) } else { Err(WireError::Value) }
}

fn check_key(key: KeyUsage) -> Result<(), WireError> {
    let limit = match key.page {
        KeyUsage::KEYBOARD_PAGE => 0xE7,
        KeyUsage::CONSUMER_PAGE => 0x03FF,
        _ => return Err(WireError::Value),
    };
    check(key.usage != 0 && key.usage <= limit)
}

fn check_scroll(dx: i32, dy: i32) -> Result<(), WireError> {
    let range = -MAX_SCROLL..=MAX_SCROLL;
    check(range.contains(&dx) && range.contains(&dy))
}

fn check_totals(x: i64, y: i64) -> Result<(), WireError> {
    let range = -MAX_TOTAL..=MAX_TOTAL;
    check(range.contains(&x) && range.contains(&y))
}

fn check_monitor(count: u8, m: &Monitor) -> Result<(), WireError> {
    check_area(Area {
        x: m.x,
        y: m.y,
        width: m.width,
        height: m.height,
    })?;
    check(
        (1..=MAX_MONITORS).contains(&count)
            && m.index < count
            && (100..=10_000).contains(&m.scale_milli),
    )
}

fn check_area(area: Area) -> Result<(), WireError> {
    check(area.is_valid())
}

fn check_stream(stream: u16) -> Result<(), WireError> {
    check(stream != 0)
}

fn mode_to_wire(mode: PointerMode) -> u8 {
    match mode {
        PointerMode::Relative => 0,
        PointerMode::Absolute => 1,
    }
}

fn mode_from_wire(value: u8) -> Result<PointerMode, WireError> {
    match value {
        0 => Ok(PointerMode::Relative),
        1 => Ok(PointerMode::Absolute),
        _ => Err(WireError::Value),
    }
}

fn phase_to_wire(phase: Phase) -> u8 {
    match phase {
        Phase::Up => 0,
        Phase::Down => 1,
    }
}

fn phase_from_wire(value: u8) -> Result<Phase, WireError> {
    match value {
        0 => Ok(Phase::Up),
        1 => Ok(Phase::Down),
        _ => Err(WireError::Value),
    }
}
