//! Codificação mínima: inteiros little-endian, listas com tamanho e variantes com um byte.

/// Valor que atravessa o pipe.
pub trait Field: Sized {
    /// Acrescenta a forma codificada.
    fn put(&self, out: &mut Vec<u8>);
    /// Lê e avança. Devolve `None` se faltar algo ou o valor não existir.
    fn take(input: &mut &[u8]) -> Option<Self>;
}

macro_rules! integers {
    ($($type:ty),+) => {$(
        impl Field for $type {
            fn put(&self, out: &mut Vec<u8>) {
                out.extend_from_slice(&self.to_le_bytes());
            }
            fn take(input: &mut &[u8]) -> Option<Self> {
                let (bytes, rest) = input.split_first_chunk()?;
                *input = rest;
                Some(Self::from_le_bytes(*bytes))
            }
        }
    )+};
}
integers!(u8, u16, u32, u64);

impl Field for bool {
    fn put(&self, out: &mut Vec<u8>) {
        out.push(u8::from(*self));
    }

    fn take(input: &mut &[u8]) -> Option<Self> {
        match u8::take(input)? {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }
}

impl Field for String {
    fn put(&self, out: &mut Vec<u8>) {
        crate::Bytes(self.clone().into_bytes()).put(out);
    }

    fn take(input: &mut &[u8]) -> Option<Self> {
        String::from_utf8(crate::Bytes::take(input)?.0).ok()
    }
}

impl<T: Field> Field for Option<T> {
    fn put(&self, out: &mut Vec<u8>) {
        self.is_some().put(out);
        if let Some(value) = self {
            value.put(out);
        }
    }

    fn take(input: &mut &[u8]) -> Option<Self> {
        if bool::take(input)? {
            T::take(input).map(Some)
        } else {
            Some(None)
        }
    }
}

impl<T: Field> Field for Vec<T> {
    fn put(&self, out: &mut Vec<u8>) {
        (self.len() as u16).put(out);
        for item in self {
            item.put(out);
        }
    }

    fn take(input: &mut &[u8]) -> Option<Self> {
        // Sem reservar pelo tamanho declarado: a lista cresce só com o que de fato chegou.
        (0..u16::take(input)?).map(|_| T::take(input)).collect()
    }
}

/// Variantes sem dados. O `match` obriga a lista a acompanhar o tipo.
macro_rules! codes {
    ($type:ident { $($variant:ident = $code:literal),+ $(,)? }) => {
        impl Field for $type {
            fn put(&self, out: &mut Vec<u8>) {
                out.push(match self { $($type::$variant => $code),+ });
            }
            fn take(input: &mut &[u8]) -> Option<Self> {
                match u8::take(input)? {
                    $($code => Some($type::$variant),)+
                    _ => None,
                }
            }
        }
    };
}

/// Estrutura, campo a campo.
macro_rules! record {
    ($type:ident { $($field:ident),+ $(,)? }) => {
        impl Field for $type {
            fn put(&self, out: &mut Vec<u8>) {
                $(self.$field.put(out);)+
            }
            fn take(input: &mut &[u8]) -> Option<Self> {
                $(let $field = Field::take(input)?;)+
                Some(Self { $($field),+ })
            }
        }
    };
}

/// Variantes com dados posicionais.
macro_rules! message {
    ($type:ident { $($code:literal => $variant:ident $(($($field:ident),+))?),+ $(,)? }) => {
        impl Field for $type {
            fn put(&self, out: &mut Vec<u8>) {
                match self {
                    $(Self::$variant $(($($field),+))? => {
                        out.push($code);
                        $($($field.put(out);)+)?
                    })+
                }
            }
            fn take(input: &mut &[u8]) -> Option<Self> {
                match u8::take(input)? {
                    $($code => {
                        $($(let $field = Field::take(input)?;)+)?
                        Some(Self::$variant $(($($field),+))?)
                    })+
                    _ => None,
                }
            }
        }
    };
}

pub(crate) use {codes, message, record};
