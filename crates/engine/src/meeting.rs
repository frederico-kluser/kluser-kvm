//! Pareamento, nos dois lados: o visitante, que procurou, e o anfitrião, que estava recebendo.

use std::future::pending;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use kkvm_identity::Identity;
use kkvm_identity::envelope::seal;
use kkvm_lan_signaling::{Client, Expect, LanError, Reply, Request, Topic};
use kkvm_net::Interface;
use kkvm_pairing::{Card, LIFETIME, Pairing, PairingError};

use crate::Failure;
use crate::run::{Core, Inside};
use crate::tasks::Task;
use crate::view::{Notice, PairingView};

/// Tempo para uma recusa chegar ao outro lado.
const FAREWELL: Duration = Duration::from_secs(2);

/// Fichas trocadas pelo visitante.
pub(crate) struct Met {
    client: Client,
    known: bool,
    mine: Vec<u8>,
    theirs: Vec<u8>,
}

/// Pareamento em andamento.
pub(crate) struct Meeting {
    /// Distingue as respostas de um pareamento anterior.
    ticket: u32,
    view_after_pairing: bool,
    /// `None` enquanto as fichas não foram trocadas.
    pairing: Option<Pairing>,
    side: Side,
    /// Decisão daqui, já assinada, que o outro lado ainda não buscou.
    mine: Option<Vec<u8>>,
    /// A pessoa daqui recusou, e só falta o outro lado saber.
    refused: bool,
    until: Instant,
}

enum Side {
    Guest {
        /// Onde o anfitrião atende.
        place: (Interface, SocketAddr),
        client: Option<Box<Client>>,
        /// Conversa em andamento. Soltar desiste, e o anfitrião percebe.
        task: Option<Task>,
    },
    Host {
        /// O visitante já decidiu e espera a decisão daqui.
        waiting: Option<Reply>,
    },
}

/// Termina quando um visitante que esperava desiste.
pub(crate) async fn given_up(meeting: &mut Option<Meeting>) {
    match meeting {
        Some(Meeting {
            side: Side::Host {
                waiting: Some(reply),
            },
            ..
        }) => reply.abandoned().await,
        _ => pending().await,
    }
}

async fn meet(
    interface: Interface,
    address: SocketAddr,
    me: Arc<Identity>,
    mine: Vec<u8>,
    saved: Vec<kkvm_identity::PeerId>,
) -> Result<Met, Failure> {
    let mut client = Client::connect(&interface, address, &me, Expect::Stranger).await?;
    let known = saved.contains(&client.peer());
    let theirs = if known {
        Vec::new()
    } else {
        client.ask(Topic::Pair, mine.clone()).await?
    };
    Ok(Met {
        client,
        known,
        mine,
        theirs,
    })
}

impl Core {
    /// Se há um pareamento na tela.
    pub(crate) fn is_meeting(&self) -> bool {
        self.meeting.as_ref().is_some_and(|m| !m.refused)
    }

    pub(crate) fn meeting_view(&self) -> Option<PairingView> {
        let meeting = self.meeting.as_ref().filter(|m| !m.refused)?;
        let pairing = meeting.pairing.as_ref();
        Some(PairingView {
            nickname: pairing.map_or_else(String::new, |p| p.card().nickname.clone()),
            number: pairing.map_or_else(Vec::new, |p| p.number().groups().into()),
            name_taken: pairing
                .is_some_and(|p| self.peers.name_taken(&p.card().nickname, &p.peer())),
            confirmed_here: pairing.is_some_and(Pairing::confirmed_here),
            until: meeting.until,
        })
    }

    fn card(&self, hint: Option<SocketAddr>) -> Vec<u8> {
        let card = Card::new(&self.settings.nickname, hint, self.clock.now());
        seal(&self.me, &card)
    }

    /// Visita o computador neste endereço.
    pub(crate) fn pair(&mut self, address: SocketAddr) {
        self.start_meeting(address, false);
    }

    pub(crate) fn connect_code(&mut self, address: SocketAddr) {
        if self.online.started() || self.has_remote_hands() {
            return;
        }
        let Some(interface) = self.network() else {
            return self.problem(Failure::NoNetwork);
        };
        if interface.towards(address.ip()).is_none() {
            return self.problem(Failure::Other(
                "Confira o código e conecte os dois computadores à mesma rede.".into(),
            ));
        }
        if self
            .reception
            .as_ref()
            .is_some_and(|r| r.addresses().contains(&address))
        {
            return self.problem(Failure::Other(
                "Este é o seu código. Digite o código do outro computador.".into(),
            ));
        }
        self.start_meeting(address, true);
    }

    fn start_meeting(&mut self, address: SocketAddr, view_after_pairing: bool) {
        if self.is_meeting() || self.session.is_some() {
            return;
        }
        let Some(interface) = self.network() else {
            return self.problem(Failure::NoNetwork);
        };
        self.notice = None;
        self.tickets = self.tickets.wrapping_add(1);
        let ticket = self.tickets;
        let place = (interface.clone(), address);
        let saved = if view_after_pairing {
            self.peers.iter().map(|p| p.id).collect()
        } else {
            Vec::new()
        };
        let meeting = meet(
            interface,
            address,
            Arc::clone(&self.me),
            self.card(None),
            saved,
        );
        let inside = self.inside.clone();
        let task = Task::spawn(async move {
            let _ = inside.send(Inside::Met(ticket, meeting.await));
        });
        self.meeting = Some(Meeting {
            ticket,
            view_after_pairing,
            pairing: None,
            side: Side::Guest {
                place,
                client: None,
                task: Some(task),
            },
            mine: None,
            refused: false,
            until: Instant::now() + LIFETIME,
        });
    }

    pub(crate) fn met(&mut self, ticket: u32, met: Result<Met, Failure>) {
        let now = self.clock.now();
        let Some(meeting) = self.meeting.as_mut().filter(|m| m.ticket == ticket) else {
            return;
        };
        if let Ok(met) = &met
            && met.known
            && meeting.view_after_pairing
        {
            self.meeting = None;
            self.view_screen(met.client.peer(), Some(met.client.address()));
            return;
        }
        let begun = met.and_then(|met| {
            let pairing = Pairing::begin(&self.me, &met.mine, &met.theirs, now)?;
            if pairing.peer() != met.client.peer() {
                return Err(LanError::WrongPeer.into());
            }
            Ok((met.client, pairing))
        });
        match begun {
            Ok((client, pairing)) => {
                meeting.until = self.clock.at(pairing.deadline());
                meeting.pairing = Some(pairing);
                if let Side::Guest {
                    client: slot, task, ..
                } = &mut meeting.side
                {
                    (*slot, *task) = (Some(Box::new(client)), None);
                }
            }
            Err(failure) => self.end_meeting(failure),
        }
    }

    /// Um computador desconhecido quer parear com este.
    pub(crate) fn visited(&mut self, request: Request) {
        // Soltar a resposta diz “ocupado”.
        if self.is_meeting() || self.session.is_some() {
            return;
        }
        let hint = self
            .reception
            .as_ref()
            .and_then(|r| r.addresses().first().copied());
        let mine = self.card(hint);
        match Pairing::begin(&self.me, &mine, &request.body, self.clock.now()) {
            Ok(pairing) if pairing.peer() == request.from => {
                request.reply.send(mine);
                self.notice = None;
                self.meeting = Some(Meeting {
                    ticket: 0,
                    view_after_pairing: false,
                    until: self.clock.at(pairing.deadline()),
                    pairing: Some(pairing),
                    side: Side::Host { waiting: None },
                    mine: None,
                    refused: false,
                });
            }
            // A ficha é de outra chave que não a provada na conexão.
            Ok(_) => {}
            Err(error) => self.problem(error.into()),
        }
    }

    /// A pessoa daqui comparou o número, ou desistiu.
    pub(crate) fn confirm(&mut self, accept: bool) {
        let now = self.clock.now();
        let Some(meeting) = self.meeting.as_mut().filter(|m| !m.refused) else {
            return;
        };
        let Some(pairing) = &mut meeting.pairing else {
            if !accept {
                self.meeting = None;
            }
            return;
        };
        if accept && pairing.confirmed_here() {
            return;
        }
        let message = match pairing.decide_here(&self.me, accept, now) {
            Ok(message) => message,
            Err(error) => return self.end_meeting(error.into()),
        };
        let peer = pairing.peer();
        match &mut meeting.side {
            Side::Guest {
                place,
                client,
                task,
            } => match client.take() {
                Some(mut client) if accept => {
                    let (ticket, inside) = (meeting.ticket, self.inside.clone());
                    *task = Some(Task::spawn(async move {
                        let answer = client.ask(Topic::Decide, message).await;
                        let address = client.address();
                        let _ = inside.send(Inside::Decided(ticket, address, answer));
                    }));
                }
                client => {
                    // Quem já tinha confirmado recusa por outra conexão. A primeira espera a resposta do
                    // anfitrião e, se fosse só fechada, talvez nem a confirmação tivesse saído.
                    let ((interface, address), waiting) = (place.clone(), task.take());
                    let me = Arc::clone(&self.me);
                    let refusal = async move {
                        let mut client = match client {
                            Some(client) => client,
                            None => {
                                let host = Expect::Peer(peer);
                                Box::new(Client::connect(&interface, address, &me, host).await?)
                            }
                        };
                        client.ask(Topic::Decide, message).await
                    };
                    self.farewells.spawn_local(async move {
                        let _ = tokio::time::timeout(FAREWELL, refusal).await;
                        drop(waiting);
                    });
                    self.meeting = None;
                }
            },
            Side::Host { waiting } => match waiting.take() {
                Some(reply) => {
                    reply.send(message);
                    if accept {
                        self.paired(None);
                    } else {
                        self.meeting = None;
                    }
                }
                None => {
                    meeting.mine = Some(message);
                    meeting.refused = !accept;
                }
            },
        }
    }

    /// O visitante mandou a decisão dele e espera a daqui.
    pub(crate) fn visitor_decided(&mut self, request: Request) {
        let now = self.clock.now();
        let Some(meeting) = &mut self.meeting else {
            return;
        };
        let (Some(pairing), Side::Host { waiting }) = (&mut meeting.pairing, &mut meeting.side)
        else {
            return;
        };
        if pairing.peer() != request.from {
            return;
        }
        let decision = pairing.decided_there(&self.me, &request.body, now);
        let refused = meeting.refused;
        match (decision, meeting.mine.take()) {
            (Ok(()), None) => *waiting = Some(request.reply),
            (Ok(()), Some(mine)) => {
                request.reply.send(mine);
                if refused {
                    self.meeting = None;
                } else {
                    self.paired(None);
                }
            }
            (Err(error), mine) => {
                if let Some(mine) = mine {
                    request.reply.send(mine);
                }
                self.end_meeting(error.into());
            }
        }
    }

    /// Resposta do anfitrião à decisão daqui.
    pub(crate) fn host_decided(
        &mut self,
        ticket: u32,
        address: SocketAddr,
        answer: Result<Vec<u8>, LanError>,
    ) {
        let now = self.clock.now();
        let Some(meeting) = self.meeting.as_mut().filter(|m| m.ticket == ticket) else {
            return;
        };
        let Some(pairing) = &mut meeting.pairing else {
            return;
        };
        let decision = answer.map_err(Failure::from).and_then(|answer| {
            let decision = pairing.decided_there(&self.me, &answer, now);
            decision.map_err(Failure::from)
        });
        match decision {
            Ok(()) => self.paired(Some(address)),
            Err(failure) => self.end_meeting(failure),
        }
    }

    /// As duas pessoas confirmaram.
    fn paired(&mut self, address: Option<SocketAddr>) {
        let Some(Meeting {
            pairing: Some(pairing),
            view_after_pairing,
            ..
        }) = self.meeting.take()
        else {
            return;
        };
        let Some(mut peer) = pairing.finish(self.clock.now()) else {
            return self.problem(PairingError::Expired.into());
        };
        peer.hint = address.or(peer.hint);
        let nickname = peer.nickname.clone();
        let id = peer.id;
        match self.peers.add(peer) {
            Ok(()) => {
                if let Some(reception) = &mut self.reception {
                    reception.trust(&self.peers);
                    // Cada computador novo depende de outro gesto da pessoa daqui.
                    if reception.pairing {
                        reception.close_to_strangers();
                        self.announce();
                    }
                }
                if view_after_pairing {
                    self.view_screen(id, address);
                } else {
                    self.notice = Some(Notice::Paired(nickname));
                }
            }
            Err(error) => self.problem(error.into()),
        }
    }

    pub(crate) fn visitor_left(&mut self) {
        self.end_meeting(LanError::Interrupted.into());
    }

    pub(crate) fn check_meeting(&mut self) {
        let Some(meeting) = &self.meeting else {
            return;
        };
        if Instant::now() >= meeting.until {
            if meeting.refused {
                self.meeting = None;
            } else {
                self.end_meeting(PairingError::Expired.into());
            }
        }
    }

    fn end_meeting(&mut self, failure: Failure) {
        // Quem recusou não precisa saber que o outro lado também desistiu.
        let silent = self.meeting.take().is_some_and(|m| m.refused);
        self.dirty = true;
        if !silent {
            self.problem(failure);
        }
    }
}
