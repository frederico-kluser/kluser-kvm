//! De que monitor uma imagem veio.

use kkvm_media::{Area, fit};

/// O lugar de um monitor na mesa. As medidas são em pontos, que são a unidade do ponteiro.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Place {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    /// Pixels de cada lado de um ponto: 2 em telas Retina.
    pub scale: f64,
}

impl Place {
    /// Com o arredondamento de `Injector::monitors`, no adaptador de entrada.
    pub(crate) fn area(self) -> Area {
        Area {
            x: self.x as i32,
            y: self.y as i32,
            width: self.width as u32,
            height: self.height as u32,
        }
    }

    /// Tamanho da imagem deste monitor com no máximo `pixels`.
    pub(crate) fn size(self, pixels: u32) -> (u32, u32) {
        let real = |points: f64| (points * self.scale).round() as u32;
        fit(real(self.width), real(self.height), pixels)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kkvm_media::Quality;

    fn place(width: f64, height: f64, scale: f64) -> Place {
        Place {
            x: -800.0,
            y: -100.0,
            width,
            height,
            scale,
        }
    }

    #[test]
    fn a_area_e_em_pontos() {
        let area = place(800.0, 600.0, 2.0).area();
        let expected = Area {
            x: -800,
            y: -100,
            width: 800,
            height: 600,
        };
        assert_eq!(area, expected);
    }

    #[test]
    fn a_imagem_usa_os_pixels_de_verdade() {
        let size = |width, height, scale| place(width, height, scale).size(Quality::FULL.pixels);
        assert_eq!(size(1920.0, 1080.0, 1.0), (1920, 1080));
        // A mesma nitidez em qualquer escala do mesmo painel.
        assert_eq!(size(800.0, 600.0, 2.0), (1600, 1200));
        assert_eq!(size(640.0, 360.0, 1.5), (960, 540));
        // Maior que o limite: encolhe sem deformar.
        assert_eq!(size(1920.0, 1080.0, 2.0), (1920, 1080));
        assert_eq!(size(1080.0, 1920.0, 2.0), (1080, 1920));
    }
}
