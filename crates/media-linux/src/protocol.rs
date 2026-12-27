//! O que a janela e o processo da imagem dizem um ao outro.
//!
//! Cada mensagem vai com o tamanho na frente. Quem recebe o que não entende encerra a conversa: os dois
//! programas são instalados juntos.

use std::io::{self, ErrorKind, Read, Write};
use std::sync::Arc;

use kkvm_media::{Area, Colors, End, Format, Layout, Matrix, Quality};

/// Nenhuma mensagem é maior. Um quadro inteiro de uma tela cheia fica em centenas de quilobytes.
const LIMIT: usize = 16 << 20;

/// O que o processo faz. É o primeiro argumento dele.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Task {
    /// Diz o que este computador comprime e decodifica, e termina.
    Probe,
    /// Pergunta o que mostrar e comprime a tela.
    Show(Format),
    /// Decodifica.
    Open(Format),
}

impl Task {
    /// Os argumentos.
    pub fn args(self) -> Vec<&'static str> {
        let name = |format| match format {
            Format::H264 => "h264",
            Format::Vp8 => "vp8",
        };
        match self {
            Self::Probe => vec!["sondar"],
            Self::Show(format) => vec!["mostrar", name(format)],
            Self::Open(format) => vec!["abrir", name(format)],
        }
    }

    /// Lê o que [`Self::args`] escreveu.
    pub fn parse(args: &[String]) -> Option<Self> {
        let formats = [Format::H264, Format::Vp8];
        let shows = formats.map(Self::Show);
        let opens = formats.map(Self::Open);
        let mut all = [Self::Probe].into_iter().chain(shows).chain(opens);
        all.find(|task| task.args() == args)
    }
}

/// Da janela para o processo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Order {
    /// A vez de comprimir um quadro.
    Turn {
        /// Ele precisa ser decodificável sozinho.
        key: bool,
        /// Vale a partir dele.
        quality: Quality,
    },
    /// Um quadro para decodificar.
    Open {
        /// Onde deixar a imagem. Veja [`crate::slots`].
        slot: u8,
        /// O quadro.
        frame: Arc<[u8]>,
    },
}

/// Do processo para a janela.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// Resposta a [`Task::Probe`].
    Able(Able),
    /// Onde está o monitor escolhido. As vezes que o processo tinha já voltaram.
    Chosen(Option<Area>),
    /// O quadro da vez mais antiga.
    Coded {
        /// Se ele é decodificável sozinho.
        key: bool,
        /// Quando a imagem foi capturada, em nanossegundos do relógio de [`crate::clock`].
        at: u64,
        /// O quadro.
        bytes: Arc<[u8]>,
    },
    /// A vez mais antiga volta sem quadro.
    Skipped,
    /// Não há mais imagem.
    Ended(End),
    /// A imagem do último quadro está no lugar pedido.
    Opened(Image),
    /// O último quadro não gerou imagem.
    Rejected,
}

/// O que este computador consegue.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Able {
    /// Formatos que ele comprime, do preferido ao último.
    pub encodes: Vec<Format>,
    /// Formatos que ele decodifica, do preferido ao último.
    pub decodes: Vec<Format>,
    /// O que não está instalado.
    pub lacks: Vec<Piece>,
}

/// Uma parte de que a imagem depende.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Piece {
    /// O processo que esta conversa abre.
    Helper,
    /// O GStreamer e o que converte cores nele.
    Gstreamer,
    /// O que liga o GStreamer ao PipeWire, por onde o sistema entrega a tela.
    Source,
    /// Um codificador de H.264.
    Encoder,
    /// Um decodificador de H.264.
    Decoder,
}

/// Forma de uma imagem decodificada.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Image {
    /// Em pixels.
    pub width: u32,
    /// Em pixels.
    pub height: u32,
    /// Como os planos guardam a cor.
    pub layout: Layout,
    /// Como passar para RGB.
    pub colors: Colors,
}

/// O que anda na conversa.
pub trait Message: Sized {
    /// Acrescenta a mensagem.
    fn write(&self, out: &mut Vec<u8>);
    /// Lê a mensagem inteira, ou nada.
    fn read(bytes: &[u8]) -> Option<Self>;
}

/// Envia uma mensagem.
pub fn send(to: &mut impl Write, message: &impl Message) -> io::Result<()> {
    let mut bytes = vec![0; 4];
    message.write(&mut bytes);
    let length = u32::try_from(bytes.len() - 4).map_err(|_| ErrorKind::InvalidInput)?;
    bytes[..4].copy_from_slice(&length.to_le_bytes());
    to.write_all(&bytes)
}

/// Espera uma mensagem. Falha também quando o outro lado fecha.
pub fn receive<M: Message>(from: &mut impl Read) -> io::Result<M> {
    let mut length = [0; 4];
    from.read_exact(&mut length)?;
    let length = u32::from_le_bytes(length) as usize;
    if length > LIMIT {
        return Err(ErrorKind::InvalidData.into());
    }
    let mut bytes = vec![0; length];
    from.read_exact(&mut bytes)?;
    M::read(&bytes).ok_or(ErrorKind::InvalidData.into())
}

/// Bytes por ler.
struct Bytes<'a>(&'a [u8]);

impl Bytes<'_> {
    fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (head, rest) = self.0.split_first_chunk()?;
        self.0 = rest;
        Some(*head)
    }

    fn byte(&mut self) -> Option<u8> {
        self.array().map(|[byte]| byte)
    }

    fn flag(&mut self) -> Option<bool> {
        match self.byte()? {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    fn number(&mut self) -> Option<u32> {
        self.array().map(u32::from_le_bytes)
    }

    /// Um item da tabela, pela posição.
    fn one_of<T: Copy>(&mut self, all: &[T]) -> Option<T> {
        all.get(usize::from(self.byte()?)).copied()
    }

    fn many<T: Copy>(&mut self, all: &[T]) -> Option<Vec<T>> {
        (0..self.byte()?).map(|_| self.one_of(all)).collect()
    }

    fn rest(&mut self) -> Arc<[u8]> {
        std::mem::take(&mut self.0).into()
    }
}

const FORMATS: [Format; 2] = [Format::H264, Format::Vp8];
const LAYOUTS: [Layout; 2] = [Layout::Nv12, Layout::I420];
const MATRICES: [Matrix; 2] = [Matrix::Bt601, Matrix::Bt709];
const PIECES: [Piece; 5] = [
    Piece::Helper,
    Piece::Gstreamer,
    Piece::Source,
    Piece::Encoder,
    Piece::Decoder,
];
const ENDS: [End; 6] = [
    End::Cancelled,
    End::Denied,
    End::NoMonitor,
    End::SourceGone,
    End::Unsupported,
    End::Failed,
];

/// Posição na tabela. O teste confere que nenhum valor fica fora dela.
fn place<T: PartialEq>(all: &[T], one: &T) -> u8 {
    all.iter().position(|other| other == one).unwrap_or(255) as u8
}

fn list<T: PartialEq>(out: &mut Vec<u8>, all: &[T], some: &[T]) {
    out.push(some.len() as u8);
    out.extend(some.iter().map(|one| place(all, one)));
}

impl Message for Order {
    fn write(&self, out: &mut Vec<u8>) {
        match self {
            Self::Turn { key, quality } => {
                out.extend([0, u8::from(*key)]);
                for number in [quality.bitrate, quality.rate, quality.pixels] {
                    out.extend(number.to_le_bytes());
                }
            }
            Self::Open { slot, frame } => {
                out.extend([1, *slot]);
                out.extend(&**frame);
            }
        }
    }

    fn read(bytes: &[u8]) -> Option<Self> {
        let mut from = Bytes(bytes);
        let order = match from.byte()? {
            0 => Self::Turn {
                key: from.flag()?,
                quality: Quality {
                    bitrate: from.number()?,
                    rate: from.number()?,
                    pixels: from.number()?,
                },
            },
            1 => Self::Open {
                slot: from.byte()?,
                frame: from.rest(),
            },
            _ => return None,
        };
        from.0.is_empty().then_some(order)
    }
}

impl Message for Event {
    fn write(&self, out: &mut Vec<u8>) {
        match self {
            Self::Able(able) => {
                out.push(0);
                list(out, &FORMATS, &able.encodes);
                list(out, &FORMATS, &able.decodes);
                list(out, &PIECES, &able.lacks);
            }
            Self::Chosen(area) => {
                out.extend([1, u8::from(area.is_some())]);
                if let Some(area) = area {
                    let (x, y) = (area.x.cast_unsigned(), area.y.cast_unsigned());
                    for number in [x, y, area.width, area.height] {
                        out.extend(number.to_le_bytes());
                    }
                }
            }
            Self::Coded { key, at, bytes } => {
                out.extend([2, u8::from(*key)]);
                out.extend(at.to_le_bytes());
                out.extend(&**bytes);
            }
            Self::Skipped => out.push(3),
            Self::Ended(why) => out.extend([4, place(&ENDS, why)]),
            Self::Opened(image) => {
                out.push(5);
                out.extend(image.width.to_le_bytes());
                out.extend(image.height.to_le_bytes());
                out.extend([
                    place(&LAYOUTS, &image.layout),
                    place(&MATRICES, &image.colors.matrix),
                    u8::from(image.colors.full),
                ]);
            }
            Self::Rejected => out.push(6),
        }
    }

    fn read(bytes: &[u8]) -> Option<Self> {
        let mut from = Bytes(bytes);
        let event = match from.byte()? {
            0 => Self::Able(Able {
                encodes: from.many(&FORMATS)?,
                decodes: from.many(&FORMATS)?,
                lacks: from.many(&PIECES)?,
            }),
            1 => Self::Chosen(match from.flag()? {
                true => Some(Area {
                    x: from.number()?.cast_signed(),
                    y: from.number()?.cast_signed(),
                    width: from.number()?,
                    height: from.number()?,
                }),
                false => None,
            }),
            2 => Self::Coded {
                key: from.flag()?,
                at: from.array().map(u64::from_le_bytes)?,
                bytes: from.rest(),
            },
            3 => Self::Skipped,
            4 => Self::Ended(from.one_of(&ENDS)?),
            5 => Self::Opened(Image {
                width: from.number()?,
                height: from.number()?,
                layout: from.one_of(&LAYOUTS)?,
                colors: Colors {
                    matrix: from.one_of(&MATRICES)?,
                    full: from.flag()?,
                },
            }),
            6 => Self::Rejected,
            _ => return None,
        };
        from.0.is_empty().then_some(event)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn passes<M: Message + PartialEq + std::fmt::Debug>(message: M) {
        let mut wire = Vec::new();
        send(&mut wire, &message).unwrap();
        assert_eq!(receive::<M>(&mut &wire[..]).unwrap(), message);
        // Um byte a menos não pode virar outra mensagem, e um a mais não pode passar despercebido.
        let body = &wire[4..];
        let whole = M::read(body);
        assert_eq!(whole.as_ref(), Some(&message));
        if let Some(shorter) = M::read(&body[..body.len() - 1]) {
            assert_ne!(shorter, message);
        }
        assert_ne!(M::read(&[body, &[7]].concat()), Some(message));
        // Fechar no meio é um erro, e não um fim.
        assert!(receive::<M>(&mut &wire[..wire.len() - 1]).is_err());
    }

    #[test]
    fn toda_mensagem_atravessa() {
        let quality = Quality::FULL;
        passes(Order::Turn { key: true, quality });
        passes(Order::Open {
            slot: 3,
            frame: vec![1, 2, 3].into(),
        });
        for formats in [&FORMATS[..], &FORMATS[1..], &[]] {
            passes(Event::Able(Able {
                encodes: formats.to_vec(),
                decodes: FORMATS.to_vec(),
                lacks: PIECES.to_vec(),
            }));
        }
        passes(Event::Chosen(None));
        passes(Event::Chosen(Some(Area {
            x: -1_920,
            y: 40,
            width: 1_920,
            height: 1_080,
        })));
        passes(Event::Coded {
            key: false,
            at: u64::MAX - 5,
            bytes: vec![0, 0, 0, 1, 0x41].into(),
        });
        passes(Event::Skipped);
        passes(Event::Rejected);
        for end in ENDS {
            passes(Event::Ended(end));
        }
        for (layout, matrix) in LAYOUTS.into_iter().zip(MATRICES) {
            passes(Event::Opened(Image {
                width: 1_920,
                height: 1_080,
                layout,
                colors: Colors { matrix, full: true },
            }));
        }
    }

    #[test]
    fn tamanho_absurdo_e_lixo_sao_recusados() {
        let huge = u32::MAX.to_le_bytes();
        assert!(receive::<Event>(&mut &huge[..]).is_err());
        assert!(receive::<Event>(&mut &[][..]).is_err());
        for bytes in [&[][..], &[200], &[1, 2], &[4, 99], &[0, 1, 9]] {
            assert_eq!(Event::read(bytes), None, "{bytes:?}");
        }
        assert_eq!(Order::read(&[9]), None);
    }

    #[test]
    fn as_tarefas_voltam_dos_argumentos() {
        let formats = [Format::H264, Format::Vp8];
        let all = [Task::Probe]
            .into_iter()
            .chain(formats.map(Task::Show))
            .chain(formats.map(Task::Open));
        for task in all {
            let args: Vec<String> = task.args().into_iter().map(str::to_owned).collect();
            assert_eq!(Task::parse(&args), Some(task));
        }
        assert_eq!(Task::parse(&["mostrar".to_owned()]), None);
        assert_eq!(Task::parse(&[]), None);
    }
}
