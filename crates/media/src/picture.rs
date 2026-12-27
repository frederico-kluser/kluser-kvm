use std::sync::Arc;

/// Uma imagem decodificada, pronta para desenhar.
#[derive(Clone)]
pub struct Picture {
    /// Largura em pixels.
    pub width: u32,
    /// Altura em pixels.
    pub height: u32,
    /// Como os planos guardam a cor.
    pub layout: Layout,
    /// Como passar para RGB.
    pub colors: Colors,
    /// Os pixels.
    pub planes: Arc<dyn Planes>,
}

/// Sem o conteúdo: um registro nunca leva pedaços da tela.
impl std::fmt::Debug for Picture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Picture({} × {})", self.width, self.height)
    }
}

/// Planos de uma imagem 4:2:0, com 8 bits por amostra. Os de cor têm metade de cada lado, arredondada para
/// cima.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Layout {
    /// Dois planos: Y, e U e V alternados.
    Nv12,
    /// Três planos: Y, U e V.
    I420,
}

impl Layout {
    /// Quantos planos há.
    pub const fn planes(self) -> usize {
        match self {
            Self::Nv12 => 2,
            Self::I420 => 3,
        }
    }

    /// Bytes por linha e linhas de um plano, sem contar sobras no fim de cada linha.
    pub const fn size(self, plane: usize, width: u32, height: u32) -> (usize, usize) {
        let (width, height) = (width as usize, height as usize);
        let (half, rows) = (width.div_ceil(2), height.div_ceil(2));
        match (self, plane) {
            (_, 0) => (width, height),
            (Self::Nv12, _) => (half * 2, rows),
            (Self::I420, _) => (half, rows),
        }
    }
}

/// Como os valores de uma imagem viram RGB.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Colors {
    /// Pesos de cada cor.
    pub matrix: Matrix,
    /// Se o preto é 0 e o branco é 255. O comum em vídeo é de 16 a 235.
    pub full: bool,
}

/// Pesos entre luz e cor.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Matrix {
    /// Imagens com menos de 720 linhas, por costume, e VP8 sempre.
    Bt601,
    /// Alta definição.
    Bt709,
}

/// Acesso aos pixels, que continuam com quem os decodificou. Descartar libera o lugar deles.
pub trait Planes: Send + Sync {
    /// Um plano, de 0 a [`Layout::planes`], com ao menos o que [`Layout::size`] pede.
    fn plane(&self, index: usize) -> Plane<'_>;
}

/// Linhas de um plano, de cima para baixo.
#[derive(Clone, Copy)]
pub struct Plane<'a> {
    /// Amostras.
    pub bytes: &'a [u8],
    /// Bytes do começo de uma linha ao começo da próxima.
    pub stride: usize,
}

/// Planos na memória comum, cada um com o seu `stride`.
impl Planes for Vec<(Vec<u8>, usize)> {
    fn plane(&self, index: usize) -> Plane<'_> {
        let (bytes, stride) = &self[index];
        Plane {
            bytes,
            stride: *stride,
        }
    }
}
