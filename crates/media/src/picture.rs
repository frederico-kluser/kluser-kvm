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

impl Picture {
    /// Cor de um pixel. É para conferir uma imagem: desenhá-la inteira assim seria lento.
    pub fn rgb(&self, x: u32, y: u32) -> [u8; 3] {
        let (x, y) = (x as usize, y as usize);
        let sample = |plane, x, y| {
            let Plane { bytes, stride } = self.planes.plane(plane);
            f32::from(bytes[y * stride + x]) / 255.0
        };
        let (half, row) = (x / 2, y / 2);
        let (u, v) = match self.layout {
            Layout::Nv12 => (sample(1, half * 2, row), sample(1, half * 2 + 1, row)),
            Layout::I420 => (sample(1, half, row), sample(2, half, row)),
        };
        let yuv = [sample(0, x, y), u, v];
        self.colors.to_rgb().map(|[a, b, c, constant]| {
            let value = a * yuv[0] + b * yuv[1] + c * yuv[2] + constant;
            (value.clamp(0.0, 1.0) * 255.0).round() as u8
        })
    }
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

impl Colors {
    /// Linhas de R, G e B: os pesos de Y, U e V, e uma constante. Todos os valores vão de 0 a 1.
    pub fn to_rgb(self) -> [[f32; 4]; 3] {
        let (red, blue) = match self.matrix {
            Matrix::Bt601 => (0.299, 0.114),
            Matrix::Bt709 => (0.212_6, 0.072_2),
        };
        let green = 1.0 - red - blue;
        // Quanto esticar a luz e a cor, e onde o preto começa.
        let (light, color, black) = match self.full {
            true => (1.0, 1.0, 0.0),
            false => (255.0 / 219.0, 255.0 / 224.0, 16.0 / 255.0),
        };
        let u = 2.0 * (1.0 - blue) * color;
        let v = 2.0 * (1.0 - red) * color;
        [[0.0, v], [-u * blue / green, -v * red / green], [u, 0.0]].map(|[u, v]| {
            let middle = 128.0 / 255.0;
            [light, u, v, -light * black - middle * (u + v)]
        })
    }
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
