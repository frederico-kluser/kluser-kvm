//! Contas do ponteiro, da roda e da repetição, sem chamar o sistema.

use std::time::Duration;

use kkvm_platform::ScrollUnit;

/// Partes de um pixel no contrato.
const SUBPIXEL: i64 = 256;

/// Um entalhe da roda, em unidades do Windows.
const NOTCH: i64 = 120;

/// Pixels de rolagem fina que equivalem a um entalhe, como fazem os navegadores no Windows.
const PIXELS_PER_NOTCH: i64 = 100;

/// Maior rolagem aceita de uma vez, a mesma do protocolo.
const MAX_SCROLL: i64 = 1_000 * NOTCH;

/// A mensagem da roda leva 16 bits com sinal. Este é o maior múltiplo de um entalhe que cabe.
const MAX_WHEEL: i32 = 32_760;

/// Posição de `SendInput` que o sistema converte exatamente no pixel `point`, em um desktop virtual
/// que começa em `origin` e mede `size`.
///
/// O sistema faz `origin + valor * size / 65536`, descartando a fração. Mirar o meio do pixel deixa
/// a conta longe das duas bordas. Fora do desktop, vale o pixel mais próximo.
pub(crate) fn absolute(point: i32, origin: i32, size: i32) -> i32 {
    let size = i64::from(size.max(1));
    let pixel = (i64::from(point) - i64::from(origin)).clamp(0, size - 1);
    ((2 * pixel + 1) * 32_768 / size) as i32
}

/// Movimento em 1/256 de pixel que ainda não completou um pixel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Fraction {
    x: i64,
    y: i64,
}

impl Fraction {
    /// Soma o deslocamento e devolve os pixels inteiros. O resto fica para a próxima vez.
    pub fn take(&mut self, dx: i64, dy: i64) -> (i32, i32) {
        fn whole(rest: &mut i64, delta: i64) -> i32 {
            let total = rest.saturating_add(delta);
            *rest = total % SUBPIXEL;
            (total / SUBPIXEL).clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
        }
        (whole(&mut self.x, dx), whole(&mut self.y, dy))
    }
}

/// Rolagem que ainda não completou uma unidade do Windows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Wheel {
    x: i64,
    y: i64,
}

impl Wheel {
    /// Converte para 1/120 de entalhe.
    pub fn take(&mut self, dx: i32, dy: i32, unit: ScrollUnit) -> (i32, i32) {
        fn along(rest: &mut i64, value: i32, unit: ScrollUnit) -> i32 {
            let value = i64::from(value);
            let turned = match unit {
                ScrollUnit::Notch120 => value,
                ScrollUnit::Subpixel => {
                    let total = *rest + value * NOTCH;
                    *rest = total % (SUBPIXEL * PIXELS_PER_NOTCH);
                    total / (SUBPIXEL * PIXELS_PER_NOTCH)
                }
            };
            turned.clamp(-MAX_SCROLL, MAX_SCROLL) as i32
        }
        (along(&mut self.x, dx, unit), along(&mut self.y, dy, unit))
    }
}

/// Divide uma rolagem no que cabe em cada mensagem.
pub(crate) fn wheel_steps(mut value: i32) -> impl Iterator<Item = i32> {
    std::iter::from_fn(move || {
        let step = value.clamp(-MAX_WHEEL, MAX_WHEEL);
        value -= step;
        (step != 0).then_some(step)
    })
}

/// Converte a posição informada pelo gancho em deslocamento.
///
/// Com o movimento consumido o cursor não sai do lugar, então cada posição é o cursor mais o
/// deslocamento, já com a velocidade e a aceleração que a pessoa usa aqui, e sem parar na borda.
/// Dispositivos absolutos (máquinas virtuais, sessões remotas) informam o ponto final, e aí a
/// referência é o ponto anterior.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Travel {
    absolute: bool,
    last: (i32, i32),
}

impl Travel {
    /// Deslocamento em 1/256 de pixel até `at`, com o cursor parado em `cursor`.
    pub fn step(&mut self, at: (i32, i32), cursor: (i32, i32)) -> (i32, i32) {
        let from = if self.absolute { self.last } else { cursor };
        self.last = at;
        let along = |to: i32, from: i32| to.saturating_sub(from).saturating_mul(SUBPIXEL as i32);
        (along(at.0, from.0), along(at.1, from.1))
    }

    /// O Raw Input disse de que tipo é o dispositivo que acabou de se mover.
    pub fn device(&mut self, absolute: bool) {
        self.absolute = absolute;
    }
}

/// Espera e intervalo de repetição a partir das preferências do Windows: `delay` vai de 0 a 3, em
/// passos de 250 ms, e `speed`, de 0 a 31, entre 2,5 e 30 repetições por segundo.
pub(crate) fn cadence(delay: i32, speed: i32) -> (Duration, Duration) {
    let delay = 250 * (delay.clamp(0, 3) as u64 + 1);
    let per_second = 2.5 + 27.5 * f64::from(speed.clamp(0, 31)) / 31.0;
    (
        Duration::from_millis(delay),
        Duration::from_secs_f64(1.0 / per_second),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeticao_segue_as_preferencias_do_sistema() {
        let (delay, interval) = cadence(1, 31);
        assert_eq!(delay, Duration::from_millis(500));
        assert!((33..=34).contains(&interval.as_millis()));
        let (delay, interval) = cadence(3, 0);
        assert_eq!((delay.as_millis(), interval.as_millis()), (1_000, 400));
        assert_eq!(cadence(-7, 900), cadence(0, 31), "valor fora da faixa");
    }

    /// A conta do sistema, medida no Windows pixel a pixel em um desktop de 1024 por 768.
    fn system(value: i32, origin: i32, size: i32) -> i32 {
        origin + (i64::from(value) * i64::from(size) / 65_536) as i32
    }

    #[test]
    fn todo_pixel_e_alcancado_inclusive_os_cantos() {
        for size in [
            1, 2, 3, 640, 768, 1_024, 1_080, 1_440, 1_920, 3_840, 4_480, 7_680, 32_767,
        ] {
            for origin in [0, -1_920, -200, 1_440] {
                for pixel in 0..size {
                    let value = absolute(origin + pixel, origin, size);
                    assert!((0..=65_535).contains(&value));
                    assert_eq!(
                        system(value, origin, size),
                        origin + pixel,
                        "tamanho {size}"
                    );
                }
            }
        }
    }

    #[test]
    fn fora_do_desktop_vale_o_pixel_mais_proximo() {
        assert_eq!(
            system(absolute(-5_000, -1_920, 4_480), -1_920, 4_480),
            -1_920
        );
        assert_eq!(system(absolute(9_000, -1_920, 4_480), -1_920, 4_480), 2_559);
        assert_eq!(absolute(i32::MAX, i32::MIN, 0), 32_768);
    }

    #[test]
    fn a_fracao_acumula_sem_perder_nada() {
        let mut fraction = Fraction::default();
        let mut moved = (0, 0);
        for _ in 0..256 {
            let (x, y) = fraction.take(1, -3);
            moved = (moved.0 + x, moved.1 + y);
        }
        assert_eq!(moved, (1, -3));
        assert_eq!(fraction, Fraction::default());
        // Ir e voltar menos de um pixel não tira o ponteiro do lugar.
        assert_eq!(fraction.take(-200, 200), (0, 0));
        assert_eq!(fraction.take(200, -200), (0, 0));
        assert_eq!(fraction, Fraction::default());
        assert_eq!(fraction.take(i64::MAX, i64::MIN), (i32::MAX, i32::MIN));
    }

    #[test]
    fn roda_fina_preserva_a_fracao() {
        let mut wheel = Wheel::default();
        assert_eq!(wheel.take(-15, 30, ScrollUnit::Notch120), (-15, 30));
        // 100 pixels, um entalhe, chegando em pedaços de um pixel.
        let mut turned = 0;
        for _ in 0..100 {
            turned += wheel.take(0, 256, ScrollUnit::Subpixel).1;
        }
        assert_eq!(turned, 120);
        assert_eq!(wheel, Wheel::default());
        assert_eq!(
            wheel.take(i32::MAX, i32::MIN, ScrollUnit::Notch120),
            (120_000, -120_000)
        );
    }

    #[test]
    fn rolagem_grande_cabe_em_varias_mensagens() {
        for value in [0, 1, -120, 32_760, 32_761, 120_000, -120_000] {
            let steps: Vec<i32> = wheel_steps(value).collect();
            assert_eq!(steps.iter().sum::<i32>(), value);
            assert!(steps.iter().all(|s| i16::try_from(*s).is_ok() && *s != 0));
            assert!(steps.len() <= 4);
        }
    }

    #[test]
    fn deslocamento_continua_na_borda_e_nao_acumula_o_cursor_parado() {
        let mut travel = Travel::default();
        assert_eq!(travel.step((-73, -43), (0, 0)), (-73 * 256, -43 * 256));
        assert_eq!(travel.step((1, 0), (0, 0)), (256, 0));
        assert_eq!(travel.step((1, 0), (0, 0)), (256, 0));
    }

    #[test]
    fn dispositivo_absoluto_e_medido_contra_o_ponto_anterior() {
        let mut travel = Travel::default();
        let cursor = (100, 100);
        assert_eq!(travel.step((110, 100), cursor), (10 * 256, 0));
        travel.device(true);
        assert_eq!(travel.step((130, 100), cursor), (20 * 256, 0));
        assert_eq!(travel.step((130, 90), cursor), (0, -10 * 256));
        travel.device(false);
        assert_eq!(travel.step((101, 100), cursor), (256, 0));
    }
}
