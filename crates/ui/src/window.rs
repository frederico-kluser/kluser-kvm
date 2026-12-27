//! O que as telas pedem à janela do sistema, e o que ela conta ao motor.

use std::time::{Duration, Instant};

use egui::{Context, UserAttentionType, ViewportCommand, WindowLevel};
use kkvm_engine::{Command, Snapshot, Stage};
use kkvm_session::Role;

/// Intervalo entre tentativas de trazer de volta o aviso minimizado.
const RESTORE_EVERY: Duration = Duration::from_secs(1);
/// Passo das contagens de tempo na tela.
const TICK: Duration = Duration::from_millis(250);

#[derive(Default)]
pub(crate) struct Window {
    /// Foco e visibilidade já informados.
    told: Option<(bool, bool)>,
    /// O aviso de controle precisa ficar à vista.
    pinned: bool,
    restored: Option<Instant>,
    /// Algo espera uma decisão da pessoa.
    calling: bool,
    title: String,
}

impl Window {
    /// Compara a janela com o que o momento pede. Roda a cada volta do laço, mesmo com ela escondida.
    pub(crate) fn follow(&mut self, ctx: &Context, view: &Snapshot) -> Option<Command> {
        let (focused, minimized, covered) = ctx.input(|i| {
            let window = i.viewport();
            (
                window.focused.unwrap_or(i.focused),
                window.minimized == Some(true),
                window.occluded == Some(true),
            )
        });
        self.pin(ctx, view, minimized);
        self.call(ctx, view);
        self.name(ctx, view);
        if view.receiving.is_some() || view.pairing.is_some() || view.session.is_some() {
            ctx.request_repaint_after(TICK);
        }
        let now = (focused, !minimized && !covered);
        (self.told.replace(now) != Some(now)).then_some(Command::Window {
            focused: now.0,
            visible: now.1,
        })
    }

    /// Mantém o aviso acima das outras janelas enquanto alguém pode usar este computador.
    fn pin(&mut self, ctx: &Context, view: &Snapshot, minimized: bool) {
        let pinned = view.session.as_ref().is_some_and(|s| {
            s.role == Role::Receiver
                && matches!(s.stage, Stage::Ready | Stage::Arming | Stage::Active)
        });
        if pinned != self.pinned {
            self.pinned = pinned;
            ctx.send_viewport_cmd(ViewportCommand::WindowLevel(match pinned {
                true => WindowLevel::AlwaysOnTop,
                false => WindowLevel::Normal,
            }));
            ctx.send_viewport_cmd(ViewportCommand::EnableButtons {
                close: true,
                minimized: !pinned,
                maximize: true,
            });
        }
        let due = self.restored.is_none_or(|at| at.elapsed() >= RESTORE_EVERY);
        if pinned && minimized && due {
            self.restored = Some(Instant::now());
            ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
        }
    }

    /// Chama a atenção sem roubar o foco: uma tecla que a pessoa já ia apertar não pode decidir nada.
    fn call(&mut self, ctx: &Context, view: &Snapshot) {
        let invited = view
            .session
            .as_ref()
            .is_some_and(|s| s.stage == Stage::Invited);
        let comparing = view
            .pairing
            .as_ref()
            .is_some_and(|p| !p.number.is_empty() && !p.confirmed_here);
        let calling = invited || comparing;
        if calling != self.calling {
            self.calling = calling;
            ctx.send_viewport_cmd(ViewportCommand::RequestUserAttention(match calling {
                true => UserAttentionType::Critical,
                false => UserAttentionType::Reset,
            }));
        }
    }

    /// A barra de tarefas também diz o que está acontecendo.
    fn name(&mut self, ctx: &Context, view: &Snapshot) {
        let title = match &view.session {
            Some(s) if s.stage == Stage::Active => match s.role {
                Role::Controller => format!("Controlando {}", s.nickname),
                Role::Receiver => format!("{} está usando este computador", s.nickname),
            },
            Some(s) if s.stage == Stage::Invited => format!("Pedido de {}", s.nickname),
            _ => "Kluser KVM".into(),
        };
        if title != self.title {
            ctx.send_viewport_cmd(ViewportCommand::Title(title.clone()));
            self.title = title;
        }
    }
}
