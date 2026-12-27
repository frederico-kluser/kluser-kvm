//! Uma única captura em pipes anônimos. O primeiro pedido identifica a versão e
//! a janela que deve estar em primeiro plano. Nenhuma mensagem contém um título.
use kkvm_media::{Area, End, Quality};
use std::io::{Error, ErrorKind, Read, Result, Write};
use std::sync::Arc;

const VERSION: &[u8; 4] = b"KVC1";
const MAX_FRAME: usize = 1 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Request {
    pub key: bool,
    pub quality: Quality,
}

pub enum Reply {
    Chosen(Option<Area>),
    Frame {
        key: bool,
        time: i64,
        bytes: Arc<[u8]>,
    },
    End(End),
}

fn invalid() -> Error {
    ErrorKind::InvalidData.into()
}

fn read<const N: usize>(pipe: &mut impl Read) -> Result<[u8; N]> {
    let mut data = [0; N];
    pipe.read_exact(&mut data)?;
    Ok(data)
}

fn flag(pipe: &mut impl Read) -> Result<bool> {
    match read(pipe)? {
        [0] => Ok(false),
        [1] => Ok(true),
        _ => Err(invalid()),
    }
}

fn number(pipe: &mut impl Read) -> Result<u32> {
    Ok(u32::from_le_bytes(read(pipe)?))
}

pub fn hello(pipe: &mut impl Write, parent: u32) -> Result<()> {
    pipe.write_all(VERSION)?;
    pipe.write_all(&parent.to_le_bytes())?;
    pipe.flush()
}

pub fn parent(pipe: &mut impl Read) -> Result<u32> {
    if &read::<4>(pipe)? != VERSION {
        return Err(invalid());
    }
    let id = number(pipe)?;
    if id == 0 {
        return Err(invalid());
    }
    Ok(id)
}

impl Request {
    pub fn send(self, pipe: &mut impl Write) -> Result<()> {
        pipe.write_all(&[u8::from(self.key)])?;
        for value in [self.quality.bitrate, self.quality.rate, self.quality.pixels] {
            pipe.write_all(&value.to_le_bytes())?;
        }
        pipe.flush()
    }
    pub fn receive(pipe: &mut impl Read) -> Result<Self> {
        let key = flag(pipe)?;
        let quality = Quality {
            bitrate: number(pipe)?,
            rate: number(pipe)?,
            pixels: number(pipe)?,
        };
        if !(1..=Quality::FULL.bitrate).contains(&quality.bitrate)
            || !(1..=Quality::FULL.rate).contains(&quality.rate)
            || !(1..=Quality::FULL.pixels).contains(&quality.pixels)
        {
            return Err(invalid());
        }
        Ok(Self { key, quality })
    }
}

impl Reply {
    pub fn send(&self, pipe: &mut impl Write) -> Result<()> {
        match self {
            Self::Chosen(None) => pipe.write_all(&[0])?,
            Self::Chosen(Some(area)) => {
                pipe.write_all(&[1])?;
                pipe.write_all(&area.x.to_le_bytes())?;
                pipe.write_all(&area.y.to_le_bytes())?;
                pipe.write_all(&area.width.to_le_bytes())?;
                pipe.write_all(&area.height.to_le_bytes())?;
            }
            Self::Frame { key, time, bytes } => {
                if !(1..=MAX_FRAME).contains(&bytes.len()) {
                    return Err(invalid());
                }
                pipe.write_all(&[2, u8::from(*key)])?;
                pipe.write_all(&time.to_le_bytes())?;
                pipe.write_all(&(bytes.len() as u32).to_le_bytes())?;
                pipe.write_all(bytes)?;
            }
            Self::End(why) => pipe.write_all(&[match why {
                End::Cancelled => 3,
                End::Denied => 4,
                End::NoMonitor => 5,
                End::SourceGone => 6,
                End::Unsupported => 7,
                End::Failed => 8,
            }])?,
        }
        pipe.flush()
    }

    pub fn receive(pipe: &mut impl Read) -> Result<Self> {
        Ok(match read(pipe)? {
            [0] => Self::Chosen(None),
            [1] => {
                let area = Area {
                    x: i32::from_le_bytes(read(pipe)?),
                    y: i32::from_le_bytes(read(pipe)?),
                    width: number(pipe)?,
                    height: number(pipe)?,
                };
                if !area.is_valid() {
                    return Err(invalid());
                }
                Self::Chosen(Some(area))
            }
            [2] => {
                let key = flag(pipe)?;
                let time = i64::from_le_bytes(read(pipe)?);
                let size = number(pipe)? as usize;
                if time < 0 || !(1..=MAX_FRAME).contains(&size) {
                    return Err(invalid());
                }
                let mut bytes = vec![0; size];
                pipe.read_exact(&mut bytes)?;
                Self::Frame {
                    key,
                    time,
                    bytes: bytes.into(),
                }
            }
            [3] => Self::End(End::Cancelled),
            [4] => Self::End(End::Denied),
            [5] => Self::End(End::NoMonitor),
            [6] => Self::End(End::SourceGone),
            [7] => Self::End(End::Unsupported),
            [8] => Self::End(End::Failed),
            _ => return Err(invalid()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn so_uma_versao_conhecida_e_uma_janela_do_programa() {
        let mut data = Vec::new();
        hello(&mut data, 92).unwrap();
        assert_eq!(parent(&mut data.as_slice()).unwrap(), 92);
        data[0] ^= 1;
        assert!(parent(&mut data.as_slice()).is_err());
        assert!(parent(&mut &b"KVC1\0\0\0\0"[..]).is_err());
    }

    #[test]
    fn cada_pedido_e_uma_unica_vez_de_comprimir() {
        let mut data = vec![];
        let request = Request {
            key: true,
            quality: Quality::FULL,
        };
        request.send(&mut data).unwrap();
        assert_eq!(Request::receive(&mut data.as_slice()).unwrap(), request);
        for len in 0..data.len() {
            assert!(Request::receive(&mut &data[..len]).is_err());
        }
        for i in [0, 4, 8, 12] {
            let mut wrong = data.clone();
            wrong[i] = 255;
            assert!(Request::receive(&mut wrong.as_slice()).is_err());
        }
    }

    #[test]
    fn uma_troca_de_lugar_e_uma_fonte_que_sumiu() {
        let area = Area {
            x: -100,
            y: 10,
            width: 640,
            height: 360,
        };
        let mut bytes = vec![];
        Reply::Chosen(Some(area)).send(&mut bytes).unwrap();
        Reply::Chosen(None).send(&mut bytes).unwrap();
        Reply::End(End::SourceGone).send(&mut bytes).unwrap();
        let mut input = bytes.as_slice();
        assert!(matches!(Reply::receive(&mut input), Ok(Reply::Chosen(Some(a))) if a == area));
        assert!(matches!(
            Reply::receive(&mut input),
            Ok(Reply::Chosen(None))
        ));
        assert!(matches!(
            Reply::receive(&mut input),
            Ok(Reply::End(End::SourceGone))
        ));
        assert!(input.is_empty());
    }

    #[test]
    fn recusa_quadro_truncado_ou_grande_demais() {
        let mut data = vec![];
        Reply::Frame {
            key: true,
            time: 42,
            bytes: Arc::from([2, 4, 8]),
        }
        .send(&mut data)
        .unwrap();
        for len in 0..data.len() {
            assert!(Reply::receive(&mut &data[..len]).is_err());
        }
        assert!(
            matches!(Reply::receive(&mut data.as_slice()), Ok(Reply::Frame {key:true,time:42,bytes}) if bytes.as_ref()==[2,4,8])
        );
        data[10..14].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(
            Reply::receive(&mut data.as_slice()).err().unwrap().kind(),
            ErrorKind::InvalidData
        );
        assert!(Reply::receive(&mut &[99][..]).is_err());
    }
}
