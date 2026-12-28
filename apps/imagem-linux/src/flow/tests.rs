use super::*;

const LEFT: Area = area(0, 0, 1_920, 1_080);
const RIGHT: Area = area(1_920, 0, 1_280, 720);

const fn area(x: i32, y: i32, width: u32, height: u32) -> Area {
    Area {
        x,
        y,
        width,
        height,
    }
}

const fn ms(ms: u64) -> Duration {
    Duration::from_millis(ms)
}

/// Um relógio que só anda quando mandam, e o que está na tela.
struct Lab {
    flow: Flow<u32>,
    now: Instant,
}

impl Lab {
    /// Dois monitores ligados, e nada escolhido.
    fn new() -> Self {
        let mut lab = Self {
            flow: Flow::default(),
            now: Instant::now(),
        };
        lab.arrange(&[(1, LEFT), (2, RIGHT)]);
        lab
    }

    /// Já mostrando o monitor da esquerda, com a imagem 1 enviada.
    fn showing() -> Self {
        let mut lab = Self::new();
        lab.flow.choose(Some(LEFT), lab.now);
        lab.shot(1, (1_920, 1_080));
        assert_eq!(lab.next(), tell(0, Some(LEFT)));
        lab.ask(true);
        assert_eq!(lab.encoded(), (1, true, true));
        lab
    }

    fn pass(&mut self, time: Duration) {
        self.now += time;
    }

    fn arrange(&mut self, outputs: &[(u32, Area)]) {
        let outputs = outputs.iter().map(|&(id, area)| Output { id, area });
        self.flow.arrange(outputs.collect(), self.now);
    }

    /// Uma imagem que levou 3 ms para chegar.
    fn shot(&mut self, image: u32, size: (u32, u32)) {
        self.flow.show(Shot {
            image,
            size,
            at: self.now - ms(3),
            came: self.now,
        });
    }

    fn ask(&mut self, key: bool) {
        let quality = Quality::FULL;
        self.flow.ask(Ask { key, quality });
    }

    fn next(&mut self) -> Step<u32> {
        self.flow.next(self.now)
    }

    /// A imagem comprimida, se era nova e se é um quadro inteiro.
    fn encoded(&mut self) -> (u32, bool, bool) {
        match self.next() {
            Step::Encode {
                image,
                new,
                key,
                at,
                ..
            } => {
                let expected = if new { self.now - ms(3) } else { self.now };
                assert_eq!(at, expected, "o instante é o da imagem ou o da repetição");
                (image, new, key)
            }
            step => panic!("{step:?}"),
        }
    }
}

const fn tell(unused: usize, area: Option<Area>) -> Step<u32> {
    Step::Tell { unused, area }
}

#[test]
fn nada_acontece_antes_da_escolha() {
    let mut lab = Lab::new();
    lab.pass(Duration::from_secs(600));
    assert_eq!(lab.next(), Step::Wait(None));
}

#[test]
fn o_lugar_vai_antes_do_primeiro_quadro() {
    let mut lab = Lab::new();
    lab.flow.choose(Some(RIGHT), lab.now);
    assert_eq!(lab.next(), Step::Wait(Some(lab.now + FIRST)));
    lab.shot(1, (1_280, 720));
    lab.shot(2, (1_280, 720));
    assert_eq!(lab.next(), tell(0, Some(RIGHT)));
    assert_eq!(lab.next(), Step::Wait(None));
    lab.ask(true);
    assert_eq!(lab.encoded(), (2, true, true));
}

#[test]
fn sem_imagem_depois_da_escolha_a_captura_falhou() {
    let mut lab = Lab::new();
    lab.flow.choose(Some(LEFT), lab.now);
    lab.pass(FIRST - ms(1));
    assert!(matches!(lab.next(), Step::Wait(Some(_))));
    lab.pass(ms(1));
    assert_eq!(lab.next(), Step::End(End::Failed));
}

#[test]
fn uma_tela_parada_e_repetida_devagar() {
    let mut lab = Lab::showing();
    let sent = lab.now;
    lab.ask(false);
    assert_eq!(lab.next(), Step::Wait(Some(sent + STILL)));
    lab.pass(STILL);
    assert_eq!(lab.encoded(), (1, false, false));
    // Uma novidade não espera.
    lab.ask(false);
    lab.pass(ms(1));
    lab.shot(2, (1_920, 1_080));
    assert_eq!(lab.encoded(), (2, true, false));
}

fn slow(key: bool) -> Ask {
    Ask {
        key,
        quality: Quality {
            pixels: 1_600 * 900,
            rate: 30,
            bitrate: 250_000,
        },
    }
}

#[test]
fn com_pouca_banda_so_se_comprime_a_imagem_mais_nova_no_prazo() {
    let mut lab = Lab::showing();
    lab.flow.ask(slow(false));
    let due = lab.now + STILL;
    for image in 2..=6 {
        lab.pass(ms(49));
        lab.shot(image, (1_920, 1_080));
        assert_eq!(lab.next(), Step::Wait(Some(due)));
    }
    lab.pass(ms(5));
    lab.shot(7, (1_920, 1_080));
    assert_eq!(
        lab.next(),
        Step::Encode {
            image: 7,
            new: true,
            key: false,
            quality: Quality {
                rate: 4,
                ..slow(false).quality
            },
            at: lab.now - ms(3),
        }
    );
    lab.flow.ask(slow(true));
    assert_eq!(lab.encoded(), (7, false, true));
    lab.ask(false);
    lab.shot(8, (1_920, 1_080));
    assert_eq!(lab.encoded(), (8, true, false));
}

#[test]
fn revogar_durante_a_espera_pela_banda_interrompe_a_compressao() {
    let mut lab = Lab::showing();
    lab.flow.ask(slow(false));
    lab.shot(2, (1_920, 1_080));
    assert_eq!(lab.next(), Step::Wait(Some(lab.now + STILL)));
    lab.flow.warn(Sign::Closed, lab.now);
    lab.pass(STILL);
    assert_eq!(lab.next(), Step::Wait(Some(lab.now - STILL + GRACE)));
    lab.pass(GRACE - STILL);
    assert_eq!(lab.next(), Step::End(End::Cancelled));
}

#[test]
fn um_pedido_de_quadro_inteiro_nao_espera_novidade() {
    let mut lab = Lab::showing();
    lab.pass(ms(1));
    lab.ask(true);
    assert_eq!(lab.encoded(), (1, false, true));
}

#[test]
fn depois_de_uma_pausa_vai_a_tela_de_agora() {
    let mut lab = Lab::showing();
    for image in 2..200 {
        lab.pass(ms(16));
        lab.shot(image, (1_920, 1_080));
        assert_eq!(lab.next(), Step::Wait(None));
    }
    lab.ask(true);
    assert_eq!(lab.encoded(), (199, true, true));
    // As outras imagens da pausa não aparecem.
    lab.ask(false);
    assert_eq!(lab.next(), Step::Wait(Some(lab.now + STILL)));
}

#[test]
fn mudar_de_posicao_devolve_as_vezes_e_mantem_a_imagem() {
    let mut lab = Lab::showing();
    lab.ask(false);
    lab.ask(false);
    let moved = area(300, 200, 1_920, 1_080);
    lab.arrange(&[(1, moved), (2, RIGHT)]);
    assert_eq!(lab.next(), tell(2, Some(moved)));
    // O mesmo lugar outra vez não diz nada.
    lab.arrange(&[(2, RIGHT), (1, moved)]);
    assert_eq!(lab.next(), Step::Wait(None));
    lab.ask(true);
    assert_eq!(lab.encoded(), (1, false, true));
}

#[test]
fn mudar_de_tamanho_espera_a_imagem_do_monitor_novo() {
    let mut lab = Lab::showing();
    lab.pass(ms(5));
    let small = area(0, 0, 1_280, 720);
    lab.arrange(&[(1, small), (2, RIGHT)]);
    lab.ask(true);
    // A proporção é a mesma, mas a imagem na mão é de antes: um clique nela cairia em outro lugar.
    assert_eq!(lab.next(), Step::Wait(Some(lab.now + RESIZED)));
    lab.pass(ms(20));
    lab.shot(2, (1_280, 720));
    assert_eq!(lab.next(), tell(1, Some(small)));
    lab.ask(true);
    assert_eq!(lab.encoded(), (2, true, true));
}

#[test]
fn de_pe_so_serve_uma_imagem_de_pe() {
    let mut lab = Lab::showing();
    let standing = area(0, 0, 1_080, 1_920);
    lab.pass(ms(5));
    lab.arrange(&[(1, standing)]);
    lab.pass(ms(5));
    lab.shot(2, (1_920, 1_080));
    assert!(matches!(lab.next(), Step::Wait(Some(_))));
    lab.shot(3, (1_080, 1_920));
    assert_eq!(lab.next(), tell(0, Some(standing)));
}

#[test]
fn sem_a_imagem_nova_o_lugar_fica_desconhecido_ate_ela_vir() {
    let mut lab = Lab::showing();
    let small = area(0, 0, 1_280, 720);
    lab.pass(ms(5));
    lab.arrange(&[(1, small)]);
    lab.pass(RESIZED);
    assert_eq!(lab.next(), tell(0, None));
    lab.ask(true);
    assert_eq!(lab.encoded(), (1, false, true));
    lab.shot(2, (1_280, 720));
    assert_eq!(lab.next(), tell(0, Some(small)));
}

#[test]
fn sem_certeza_do_monitor_nao_ha_lugar() {
    let unknown = [
        // O portal não disse.
        (None, vec![(1, LEFT)]),
        // Dois espelhados.
        (Some(LEFT), vec![(1, LEFT), (2, LEFT)]),
        // Nenhum no lugar.
        (Some(RIGHT), vec![(1, LEFT)]),
        // Sem conversa com o compositor.
        (Some(LEFT), vec![]),
    ];
    for (place, outputs) in unknown {
        let mut lab = Lab::new();
        lab.arrange(&outputs);
        lab.flow.choose(place, lab.now);
        lab.shot(1, (1_920, 1_080));
        assert_eq!(lab.next(), tell(0, None), "{place:?}");
        // Ele não passa a ser outro só porque o arranjo mudou.
        lab.arrange(&[(3, RIGHT), (4, LEFT)]);
        assert_eq!(lab.next(), Step::Wait(None));
    }
}

#[test]
fn o_monitor_desligado_encerra_e_nunca_vira_outro() {
    let mut lab = Lab::showing();
    lab.ask(true);
    // Outro ocupa o lugar dele.
    lab.arrange(&[(2, LEFT)]);
    lab.shot(9, (1_920, 1_080));
    assert_eq!(lab.next(), Step::End(End::SourceGone));
    // Ele voltar não retoma nada.
    lab.arrange(&[(1, LEFT)]);
    assert_eq!(lab.next(), Step::End(End::SourceGone));
}

#[test]
fn os_avisos_do_fim_se_completam_em_qualquer_ordem() {
    use Sign::{Broken, Closed, Removed};
    let cases = [
        (vec![Closed], End::Cancelled),
        (vec![Broken, Removed, Closed], End::Cancelled),
        (vec![Removed, Broken], End::SourceGone),
        (vec![Broken, Removed], End::SourceGone),
        (vec![Broken], End::Failed),
    ];
    for (signs, why) in cases {
        let mut lab = Lab::showing();
        let first = lab.now;
        lab.ask(true);
        for sign in &signs {
            lab.flow.warn(*sign, lab.now);
            lab.shot(5, (1_920, 1_080));
            // Nada mais sai, nem a tela de quem parou de mostrar.
            assert_eq!(lab.next(), Step::Wait(Some(first + GRACE)), "{signs:?}");
            lab.pass(ms(20));
        }
        lab.pass(GRACE);
        assert_eq!(lab.next(), Step::End(why), "{signs:?}");
        // O compositor contou a tempo que o monitor sumiu.
        let mut lab = Lab::showing();
        for sign in signs {
            lab.flow.warn(sign, lab.now);
        }
        lab.arrange(&[(2, RIGHT)]);
        assert_eq!(lab.next(), Step::End(End::SourceGone));
    }
}

#[test]
fn um_motivo_certo_encerra_na_hora_e_e_o_unico() {
    let mut lab = Lab::new();
    lab.flow.end(End::Denied);
    lab.flow.end(End::Failed);
    assert_eq!(lab.next(), Step::End(End::Denied));
}

#[test]
fn uma_terceira_vez_em_aberto_quebra_o_protocolo() {
    let mut lab = Lab::new();
    for _ in 0..3 {
        lab.ask(true);
    }
    assert!(lab.flow.stopped());
    assert_eq!(lab.flow.next(lab.now), Step::End(End::Failed));
}

#[test]
fn o_aviso_de_fim_invalida_a_compressao_em_andamento() {
    let mut lab = Lab::showing();
    assert!(!lab.flow.stopped());
    lab.flow.warn(Sign::Closed, lab.now);
    assert!(lab.flow.stopped());
}
