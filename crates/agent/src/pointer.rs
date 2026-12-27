use kkvm_ipc::View;
use kkvm_wire::SUBPIXEL;

/// Ponteiro virtual sobre a imagem do outro computador.
///
/// O mouse continua capturado: os deslocamentos levam um ponto que o painel desenha dentro da imagem, na mesma
/// velocidade que ele teria na tela. Assim não existe clique fora da imagem, e a ordem entre movimento e clique
/// é a da captura, sem passar pela interface.
#[derive(Debug)]
pub(crate) struct Pointer {
    view: Option<View>,
    x: f64,
    y: f64,
}

/// Ponto normalizado sobre um monitor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Spot {
    pub geometry: u16,
    pub monitor: u8,
    pub x: u32,
    pub y: u32,
}

impl Default for Pointer {
    fn default() -> Self {
        Self {
            view: None,
            x: 0.5,
            y: 0.5,
        }
    }
}

impl Pointer {
    /// Troca o lugar da imagem. Sem área, o ponteiro fica suspenso.
    pub fn show(&mut self, view: View) {
        self.view = (view.width > 0 && view.height > 0).then_some(view);
    }

    /// Anda `dx` e `dy`, em 1/256 de pixel deste computador.
    pub fn advance(&mut self, dx: i64, dy: i64) {
        if let Some(view) = self.view {
            let along = |at: f64, delta: i64, size: u32| {
                (at + delta as f64 / SUBPIXEL as f64 / f64::from(size)).clamp(0.0, 1.0)
            };
            self.x = along(self.x, dx, view.width);
            self.y = along(self.y, dy, view.height);
        }
    }

    /// Onde está, ou `None` enquanto não há imagem válida.
    pub fn spot(&self) -> Option<Spot> {
        let scale = |at: f64| (at * f64::from(u32::MAX)).round() as u32;
        self.view.map(|view| Spot {
            geometry: view.geometry,
            monitor: view.monitor,
            x: scale(self.x),
            y: scale(self.y),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VIEW: View = View {
        geometry: 2,
        monitor: 1,
        width: 800,
        height: 400,
    };

    #[test]
    fn anda_na_escala_da_tela_e_para_na_borda() {
        let mut pointer = Pointer::default();
        assert_eq!(pointer.spot(), None, "sem imagem não há posição");
        pointer.advance(1_000_000, 0);
        pointer.show(VIEW);
        let start = pointer.spot().unwrap();
        assert_eq!((start.geometry, start.monitor), (2, 1));
        assert_eq!(start.x, start.y);
        // 200 pixels são um quarto da largura e metade da altura.
        pointer.advance(200 * 256, 200 * 256);
        let spot = pointer.spot().unwrap();
        assert_eq!(spot.x, (0.75 * f64::from(u32::MAX)).round() as u32);
        assert_eq!(spot.y, u32::MAX);
        pointer.advance(-9_000 * 256, -9_000 * 256);
        let spot = pointer.spot().unwrap();
        assert_eq!((spot.x, spot.y), (0, 0));
    }

    #[test]
    fn mudar_o_tamanho_conserva_o_lugar_e_sumir_suspende() {
        let mut pointer = Pointer::default();
        pointer.show(VIEW);
        pointer.advance(100 * 256, 0);
        let before = pointer.spot().unwrap();
        pointer.show(View {
            width: 1_600,
            height: 800,
            ..VIEW
        });
        assert_eq!(pointer.spot(), Some(before));
        pointer.show(View { width: 0, ..VIEW });
        assert_eq!(pointer.spot(), None);
    }

    #[test]
    fn fracoes_de_pixel_se_somam() {
        let mut pointer = Pointer::default();
        pointer.show(VIEW);
        for _ in 0..256 * 80 {
            pointer.advance(1, 0);
        }
        let expected = 0.6 * f64::from(u32::MAX);
        assert!((f64::from(pointer.spot().unwrap().x) - expected).abs() < 2.0);
    }
}
