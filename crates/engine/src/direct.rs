//! Acesso direto é uma decisão local sobre a chave de um par. Nenhum
//! convite, inclusive o de um par conhecido, pode criar esta permissão.

use std::sync::Arc;

use kkvm_pairing::LanGrant;
use kkvm_session::{Cause, Epoch, Grants, PeerId, Role};

use crate::run::{Core, Inside};
use crate::{Failure, Stage};

#[derive(Clone, Copy)]
pub(crate) enum Mode {
    Settings { input: bool },
    Invitation(Epoch),
}

impl Core {
    pub(crate) fn direct_access(&self) -> Vec<(PeerId, Grants)> {
        self.peers
            .iter()
            .filter_map(|peer| {
                let grant = self.peers.lan_grant(&peer.id)?;
                Some((
                    peer.id,
                    Grants {
                        input: grant.input,
                        video: grant.monitor.is_some(),
                    },
                ))
            })
            .collect()
    }

    /// Chamado somente para um convite autenticado na interface LAN escolhida.
    pub(crate) fn direct_grant(&self, peer: &PeerId) -> Option<LanGrant> {
        if !self.settings.trusted_reception
            || self.me.is_ephemeral()
            || self.online.started()
            || self.has_remote_hands()
        {
            return None;
        }
        self.peers.lan_grant(peer)
    }

    fn can_authorize(&self, peer: &PeerId) -> bool {
        self.session.is_none()
            && !self.has_remote_hands()
            && !self.is_meeting()
            && !self.online.started()
            && !self.me.is_ephemeral()
            && self.peers.get(peer).is_some()
    }

    pub(crate) fn change_access(&mut self, peer: PeerId, grants: Option<Grants>) {
        let Some(grants) = grants else {
            if self
                .session
                .as_ref()
                .is_some_and(|s| s.local().is_some() && s.is_with(&peer))
            {
                self.stop(Cause::Revoked, None);
            }
            if let Err(error) = self.peers.set_lan_grant(&peer, None) {
                self.problem(error.into());
            }
            return;
        };
        if !self.can_authorize(&peer) || !(grants.input || grants.video) {
            return;
        }
        if !grants.video {
            return self.save_access(peer, true, None);
        }
        self.request_display(
            peer,
            Mode::Settings {
                input: grants.input,
            },
        );
    }

    fn screen_invitation(&self, peer: PeerId) -> Option<Epoch> {
        let session = self.session.as_ref()?;
        if !session.is_with(&peer)
            || session.local().is_none()
            || session.role != Role::Receiver
            || session.grants.input
            || !session.grants.video
            || self.session_view()?.stage != Stage::Invited
            || self.me.is_ephemeral()
            || self.peers.get(&peer).is_none()
            || self.has_remote_hands()
            || self.online.started()
        {
            return None;
        }
        Some(session.epoch)
    }

    pub(crate) fn remember_screen(&mut self, peer: PeerId) {
        if let Some(epoch) = self.screen_invitation(peer) {
            self.request_display(peer, Mode::Invitation(epoch));
        }
    }

    fn request_display(&mut self, peer: PeerId, mode: Mode) {
        let Some(studio) = self.studio.clone().filter(|s| s.supports_direct_display()) else {
            return self.display_unavailable();
        };
        // Um diálogo do sistema não pode bloquear a rede nem os prazos.
        let ticket = Arc::new(());
        self.pending_display = Some((peer, Arc::clone(&ticket), mode));
        let inside = self.inside.clone();
        tokio::task::spawn_blocking(move || {
            let monitor = studio.primary_display(true).ok();
            let _ = inside.send(Inside::DisplayReady(ticket, monitor));
        });
    }

    pub(crate) fn display_ready(&mut self, ticket: Arc<()>, monitor: Option<[u8; 16]>) {
        let Some((peer, current, mode)) = &self.pending_display else {
            return;
        };
        if !Arc::ptr_eq(current, &ticket) {
            return;
        }
        let (peer, mode) = (*peer, *mode);
        self.pending_display = None;
        let Some(id) = monitor.filter(|id| *id != [0; 16] && *id != [255; 16]) else {
            if matches!(mode, Mode::Invitation(epoch) if self.screen_invitation(peer) == Some(epoch))
            {
                self.decide(None);
            }
            return self.display_unavailable();
        };
        match mode {
            Mode::Settings { input } if self.can_authorize(&peer) => {
                self.save_access(peer, input, Some(id))
            }
            Mode::Invitation(epoch) if self.screen_invitation(peer) == Some(epoch) => {
                if !self.enable_saved_access() {
                    self.decide(None);
                    return;
                }
                // Preserva uma autorização de entrada anterior sem ampliar seu alcance.
                let input = self.peers.lan_grant(&peer).is_some_and(|g| g.input);
                let grant = LanGrant {
                    input,
                    monitor: Some(id),
                };
                match self.peers.set_lan_grant(&peer, Some(grant)) {
                    Ok(_) if self.peers.lan_grant(&peer) == Some(grant) => {
                        if let Some(session) = self.session.as_mut() {
                            session.direct_display = Some(id);
                        }
                        self.decide(Some(Grants {
                            input: false,
                            video: true,
                        }));
                    }
                    Err(error) => {
                        self.decide(None);
                        self.problem(error.into());
                    }
                    _ => self.decide(None),
                }
            }
            _ => {}
        }
    }

    fn display_unavailable(&mut self) {
        self.problem(Failure::Other(
            "A imagem não foi autorizada. Confira o monitor principal e a permissão de gravação da tela do Kluser KVM no sistema. Se solicitado, reabra o aplicativo e tente novamente.".into()
        ));
    }

    fn save_access(&mut self, peer: PeerId, input: bool, monitor: Option<[u8; 16]>) {
        if self.trusted_reception(true)
            && let Err(error) = self
                .peers
                .set_lan_grant(&peer, Some(LanGrant { input, monitor }))
        {
            self.problem(error.into());
        }
    }
}
