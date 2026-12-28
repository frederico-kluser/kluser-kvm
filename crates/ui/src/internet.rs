//! A tela só pede o código depois de o servidor escolhido responder. Os dados do formulário
//! nunca vão para as preferências nem para o diagnóstico.
use std::time::{Duration, Instant};

use data_encoding::HEXLOWER;
use egui::{RichText, TextEdit, Ui};
use kkvm_engine::{
    AccessStage, Command, GateProfile, OnlineView, Reach, ReasonCookie, ServerProfile, Snapshot,
};
use zeroize::Zeroizing;

use crate::parts::{self, Look, Tone, beside, button, button_for, card, weak};
use crate::{Asks, Screens, text};

#[derive(Default)]
pub(crate) struct Form {
    address: String,
    error: Option<String>,
    code: Zeroizing<String>,
    copied: Option<Instant>,
    relay_only: bool,
    video: bool,
}

impl Screens {
    pub(crate) fn internet(&mut self, ui: &mut Ui, view: &Snapshot, asks: &mut Asks) {
        let settled = self.is_settled(ui.ctx());
        let form = &mut self.internet;
        let Some(online) = &view.online else {
            form.enter(ui, view, asks, settled);
            return;
        };
        let exit = beside(
            ui,
            |ui| button(ui, Look::Plain, true, "Sair do servidor"),
            |ui| {
                ui.label(RichText::new("Internet").strong());
                weak(ui, form.address.trim());
            },
        );
        if exit {
            form.code = Zeroizing::default();
            asks.push(Command::GoOffline);
            return;
        }
        match online.stage {
            AccessStage::Entering => {
                ui.label("Conferindo o acesso…");
            }
            AccessStage::Code => form.challenge(ui, asks),
            AccessStage::Ready => form.ready(ui, view, online, asks, settled),
        }
    }
}

impl Form {
    /// A saída também pode vir do motor, sem passar pelo botão do formulário.
    pub(crate) fn clear_code(&mut self) {
        self.code = Zeroizing::default();
    }

    fn enter(&mut self, ui: &mut Ui, view: &Snapshot, asks: &mut Asks, settled: bool) {
        parts::heading(
            ui,
            "Conectar pela internet",
            "Use um servidor de confiança. Você só pode convidar computadores já pareados na rede local.",
        );
        let label = ui.label("Endereço HTTPS do servidor");
        let field = ui
            .add(
                TextEdit::singleline(&mut self.address)
                    .hint_text("https://kvm.example.com")
                    .char_limit(512)
                    .desired_width(ui.available_width()),
            )
            .labelled_by(label.id);
        if field.changed() {
            self.error = None;
        }
        if let Some(error) = &self.error {
            parts::note(ui, Tone::Warning, error);
        }
        weak(
            ui,
            "Ao entrar, a procura e a recepção na rede local param. O servidor recebe as chaves públicas dos pares. Você escolhe quando ficar visível.",
        );
        let ready = settled && !self.address.trim().is_empty();
        if button(ui, Look::Primary, ready, "Entrar no servidor") {
            // A borda opcional segue o formulário definido em docs/api-signal.md.
            let gate = GateProfile {
                path: "/entrar".into(),
                field: "codigo".into(),
                reason: Some(ReasonCookie {
                    cookie: "motivo".into(),
                    reused: "repetido".into(),
                    limited: "limite".into(),
                }),
            };
            match ServerProfile::new(self.address.trim(), Some(gate)) {
                Ok(profile) => {
                    self.address = profile.origin().to_owned();
                    asks.push(Command::GoOnline(profile));
                }
                Err(error) => self.error = Some(error.to_string()),
            }
        }
        parts::section(ui, "Cadastro no servidor");
        weak(
            ui,
            "Envie a chave pública deste computador apenas a quem administra o servidor. Ela identifica esta instalação.",
        );
        if view.me.ephemeral {
            weak(ui, "Esta chave é temporária e muda ao reabrir o programa.");
        }
        if button(ui, Look::Plain, settled, "Copiar chave pública") {
            ui.ctx().copy_text(HEXLOWER.encode(&view.me.public_key));
            self.copied = Some(Instant::now());
        }
        if let Some(left) = self
            .copied
            .and_then(|at| Duration::from_secs(3).checked_sub(at.elapsed()))
        {
            weak(ui, "Chave pública copiada.");
            ui.ctx().request_repaint_after(left);
        }
    }

    fn challenge(&mut self, ui: &mut Ui, asks: &mut Asks) {
        let label = ui.label("Código de uso único do autenticador");
        let mut field = TextEdit::singleline(&mut *self.code)
            .password(true)
            .char_limit(12)
            .desired_width(150.0)
            .show(ui);
        let response = field.response.response.labelled_by(label.id);
        // O histórico de desfazer não pode repor um código já enviado.
        field.state.clear_undoer();
        field.state.store(ui.ctx(), response.id);
        weak(
            ui,
            "Se já usou este código no outro computador, espere o próximo.",
        );
        let mut digits = self.code.chars().filter(|c| !c.is_whitespace());
        let ready = (6..=8).contains(&digits.clone().count()) && digits.all(|c| c.is_ascii_digit());
        if button(ui, Look::Primary, ready, "Enviar código") {
            asks.push(Command::SubmitCode(std::mem::take(&mut *self.code).into()));
        }
    }

    fn ready(
        &mut self,
        ui: &mut Ui,
        view: &Snapshot,
        online: &OnlineView,
        asks: &mut Asks,
        settled: bool,
    ) {
        let ready = settled && !online.updating;
        card(ui, |ui| {
            ui.label(RichText::new("Receber um pedido").strong());
            if let Some(until) = online.visible_until {
                weak(
                    ui,
                    format!("Visível para seus pares por mais {}", text::left(until)),
                );
                if button(ui, Look::Plain, true, "Parar de receber") {
                    asks.push(Command::VisibleOnline(false));
                }
            } else {
                weak(ui, "Você ainda precisará autorizar a sessão aqui.");
                if button(ui, Look::Plain, ready, "Ficar visível por 2 minutos") {
                    asks.push(Command::VisibleOnline(true));
                }
            }
        });
        ui.label(RichText::new("Controlar um par").strong());
        ui.checkbox(&mut self.relay_only, "Usar só relay");
        if self.relay_only {
            weak(
                ui,
                "O relay oculta seu endereço do outro computador. Sem ele, a sessão não começa.",
            );
        } else {
            weak(
                ui,
                "A conexão tenta o caminho direto e pode usar um relay. O par pode ver seu endereço de rede.",
            );
        }
        if view.can_watch {
            ui.checkbox(&mut self.video, "Pedir também a imagem da tela");
        }
        if button(ui, Look::Plain, ready, "Atualizar pares") {
            asks.push(Command::RefreshOnline);
        }
        if online.peers.is_empty() {
            weak(
                ui,
                "Nenhum par visível. No outro computador, entre no mesmo servidor e ative a visibilidade.",
            );
        }
        for computer in &view.computers {
            let Some(peer) = computer.peer.filter(|id| online.peers.contains(id)) else {
                continue;
            };
            card(ui, |ui| {
                let clicked = beside(
                    ui,
                    |ui| button_for(ui, Look::Primary, ready, "Controlar", &computer.nickname),
                    |ui| {
                        ui.label(RichText::new(&computer.nickname).strong());
                        if let Some(id) = &computer.short_id {
                            weak(ui, id);
                        }
                    },
                );
                if clicked {
                    asks.push(Command::ConnectOnline {
                        peer,
                        reach: if self.relay_only {
                            Reach::RelayOnly
                        } else {
                            Reach::Any
                        },
                        video: self.video && view.can_watch,
                    });
                }
            });
        }
    }
}
