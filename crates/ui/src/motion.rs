//! Movimento decorativo da janela. Nenhum prazo da sessão depende dele.

use std::time::Duration;

use egui::{Context, Id, Ui, emath};

const FRAME: Duration = Duration::from_millis(16);

fn preference() -> Id {
    Id::unique("kluser-kvm.reduzir-movimento")
}

/// Aplica a preferência da instalação antes de exibir a primeira tela.
pub fn set_reduced_motion(ctx: &Context, reduced: bool) {
    ctx.data_mut(|data| data.insert_persisted(preference(), reduced));
}

/// Preferência escolhida pela pessoa, para a janela nativa salvar quando mudar.
pub fn reduced_motion(ctx: &Context) -> bool {
    ctx.data_mut(|data| data.get_persisted(preference()).unwrap_or(false))
}

pub(crate) fn toggle(ui: &mut Ui) {
    let mut reduced = reduced_motion(ui.ctx());
    if ui.checkbox(&mut reduced, "Reduzir movimento").changed() {
        set_reduced_motion(ui.ctx(), reduced);
    }
}

/// A mensagem ao lado continua visível com o movimento reduzido.
pub(crate) fn spinner(ui: &mut Ui) {
    if ui.style().animation_time > 0. && !reduced_motion(ui.ctx()) {
        ui.spinner();
    }
}

/// Duração das transições. A bancada também pode desativá-las pelo estilo.
pub(crate) fn seconds(ui: &Ui, duration: f32) -> f32 {
    if duration.is_finite()
        && duration > 0.0
        && ui.style().animation_time > 0.0
        && !reduced_motion(ui.ctx())
    {
        duration
    } else {
        0.0
    }
}

#[derive(Clone, Copy)]
struct Opening {
    start: f64,
    last: f64,
    frame: u64,
}

/// Uma entrada por identificador e por janela. Voltar ao início não repete a animação.
pub(crate) fn entrance(ui: &Ui, id: Id, duration: f32) -> f32 {
    let ctx = ui.ctx();
    let duration = seconds(ui, duration);
    let time = ui.input(|input| input.raw.time);
    let frame = ctx.cumulative_frame_nr();
    let progress = ctx.data_mut(|data| {
        let state = data.get_temp_mut_or_insert_with(id.with("entrada"), || {
            time.map(|start| Opening {
                start,
                last: start,
                frame,
            })
        });
        let Some(opening) = state else {
            return 1.0;
        };
        // Vários passes de layout podem usar o mesmo instante no mesmo quadro.
        // Sem relógio, ou se ele parar entre quadros, mostre já o estado final.
        let Some(now) = time else {
            *state = None;
            return 1.0;
        };
        let elapsed = now - opening.start;
        if !elapsed.is_finite()
            || (opening.frame != frame && now <= opening.last)
            || elapsed >= f64::from(duration)
        {
            *state = None;
            return 1.0;
        }
        opening.last = now;
        opening.frame = frame;
        emath::easing::cubic_out((elapsed as f32 / duration).clamp(0.0, 1.0))
    });
    if progress < 1.0 {
        ctx.request_repaint_after(FRAME);
    }
    progress
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{RawInput, ViewportId};
    use egui_kittest::{Harness, kittest::Queryable};

    fn draw(ctx: &Context, time: Option<f64>) -> (f32, Duration) {
        let mut value = 0.0;
        let input = RawInput {
            time,
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            value = entrance(ui, Id::unique("faixa"), 0.25);
        });
        output.textures_delta.clear();
        (
            value,
            output.viewport_output[&ViewportId::ROOT].repaint_delay,
        )
    }

    #[test]
    fn entrada_cubica_termina_sem_agendar_outros_quadros() {
        let ctx = Context::default();
        assert_eq!(draw(&ctx, Some(2.0)).0, 0.0);
        let (halfway, delay) = draw(&ctx, Some(2.125));
        assert_eq!(halfway, 0.875);
        assert!(delay <= FRAME);
        assert_eq!(draw(&ctx, Some(2.25)).0, 1.0);
        assert_eq!(draw(&ctx, Some(9.0)), (1.0, Duration::MAX));
    }

    #[test]
    fn sem_relogio_ou_com_relogio_parado_mostra_o_quadro_final() {
        assert_eq!(draw(&Context::default(), None).0, 1.0);
        let ctx = Context::default();
        assert_eq!(draw(&ctx, Some(1.0)).0, 0.0);
        assert_eq!(draw(&ctx, Some(1.0)).0, 1.0);
        assert_eq!(draw(&ctx, Some(1.0)), (1.0, Duration::MAX));
    }

    #[test]
    fn reduzir_interrompe_a_entrada_e_desmarcar_nao_a_repete() {
        let ctx = Context::default();
        assert!(!reduced_motion(&ctx));
        assert_eq!(draw(&ctx, Some(0.0)).0, 0.0);
        set_reduced_motion(&ctx, true);
        assert_eq!(draw(&ctx, Some(0.05)).0, 1.0);
        set_reduced_motion(&ctx, false);
        assert_eq!(draw(&ctx, Some(0.1)).0, 1.0);
    }

    #[test]
    fn ajuste_funciona_na_bancada_sem_animar() {
        let mut window = Harness::new_ui_state(
            |ui, state| {
                toggle(ui);
                *state = reduced_motion(ui.ctx());
                assert_eq!(seconds(ui, 0.25), 0.0);
                assert_eq!(entrance(ui, Id::unique("faixa"), 0.25), 1.0);
            },
            false,
        );
        for expected in [true, false] {
            window.get_by_label("Reduzir movimento").click();
            assert!(window.run_ok().is_some());
            assert_eq!(*window.state(), expected);
        }
    }
}
