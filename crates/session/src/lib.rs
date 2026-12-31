//! Máquina de estados da sessão, como redutor puro.
//!
//! Nada aqui lê relógio, abre socket ou toca em dispositivo. Quem usa a máquina entrega eventos com
//! o instante atual e executa os efeitos devolvidos, na ordem em que aparecem. Isso permite provar
//! por teste as garantias que importam:
//!
//! - só [`State::Active`], com autorização vigente, admite entrada;
//! - uma parada sempre vence uma ativação que chegue junto;
//! - uma época encerrada nunca volta a ser aceita, então nada retoma sozinho;
//! - uma instalação não controla e recebe ao mesmo tempo.

#![forbid(unsafe_code)]

use std::time::Duration;

/// Instante monotônico, medido desde uma origem qualquer escolhida por quem chama.
pub type Time = Duration;

/// Identificador da chave pública do par. A máquina só compara, não interpreta.
pub type PeerId = [u8; 32];

/// Papel desta instalação na sessão. Os papéis são exclusivos.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Role {
    /// Tem o teclado e o mouse.
    Controller,
    /// Recebe os comandos.
    Receiver,
}

/// Etapa visível da sessão.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum State {
    /// Nenhuma sessão. O computador pertence a quem está diante dele.
    Local,
    /// Conferindo identidades e aguardando a decisão de quem recebe.
    Validating,
    /// Autorizado, sem captura.
    Ready,
    /// Aguardando a captura ou a aplicação ficar ativa.
    Armed,
    /// Entrada admitida.
    Active,
    /// Limpando. Nenhuma entrada é admitida.
    Leaving,
}

/// Marca de uma sessão neste processo. Cresce sempre e nunca é reutilizada.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Epoch(u32);

impl Epoch {
    /// Valor numérico, usado como geração no protocolo.
    pub const fn get(self) -> u32 {
        self.0
    }
}

/// O que quem recebe permitiu nesta sessão.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Grants {
    /// Teclado e mouse.
    pub input: bool,
    /// Compartilhamento de um monitor.
    pub video: bool,
}

/// Situação da imagem, sempre separada da entrada.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Video {
    /// Sem permissão nesta sessão.
    Denied,
    /// Permitida e desligada.
    Off,
    /// Imagem ativa.
    On,
}

/// Por que uma sessão terminou.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Cause {
    /// Tecla de saída ou parada física, neste computador.
    LocalStop,
    /// O par encerrou.
    PeerStop,
    /// O usuário cancelou antes de ativar.
    Cancelled,
    /// Quem recebe recusou.
    Refused,
    /// Autorização retirada.
    Revoked,
    /// Uma etapa passou do prazo.
    Expired,
    /// A concessão administrativa não foi renovada.
    LeaseExpired,
    /// Falta de progresso na comunicação.
    LinkLost,
    /// Captura ou aplicação de entrada perdida.
    DeviceLost,
    /// Sessão gráfica bloqueada, trocada ou suspensa.
    DesktopChanged,
    /// Processo auxiliar encerrado ou travado.
    ProcessLost,
    /// A imagem caiu durante o controle, ou foi desligada com o ponteiro sobre ela.
    VideoLost,
    /// Violação do protocolo.
    Protocol,
    /// Uso local em conflito com a entrada remota.
    LocalConflict,
}

/// O que aconteceu fora da máquina. Eventos assíncronos trazem a época a que pertencem, para que
/// uma resposta atrasada de uma sessão antiga seja ignorada.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// Escolha explícita de um par, ou pedido recebido de um par validado.
    Begin { role: Role, peer: PeerId },
    /// Envelopes conferidos e decisão local tomada em quem recebe.
    Authorized {
        epoch: Epoch,
        grants: Grants,
        lease: Option<Lease>,
    },
    /// Transporte aberto com o par autenticado.
    TransportUp { epoch: Epoch },
    /// A tecla de saída, ou a parada física de quem recebe, foi ensaiada e reconhecida agora.
    ExitProven { epoch: Epoch },
    /// Pedido local para começar. Com `over_image`, o ponteiro anda sobre a imagem, então ela precisa estar
    /// ativa, e o controle termina se ela for desligada.
    Arm { over_image: bool },
    /// Captura ou aplicação pronta. `neutral` informa se nenhuma tecla ou botão está pressionado.
    DeviceReady { epoch: Epoch, neutral: bool },
    /// Concessão administrativa renovada.
    LeaseRenewed { epoch: Epoch, until: Time },
    /// A fonte de imagem começou.
    VideoStarted { epoch: Epoch },
    /// Desligamento voluntário da imagem, ou retirada só dessa permissão.
    VideoStopped { epoch: Epoch, revoked: bool },
    /// A imagem caiu sem ninguém pedir. Durante o controle, ele termina.
    VideoFailed { epoch: Epoch },
    /// Encerrar. Aceito de qualquer origem e em qualquer etapa.
    Stop(Cause),
    /// Quem executa os efeitos terminou a limpeza.
    Cleaned { epoch: Epoch },
    /// Passagem do tempo.
    Tick,
}

/// Validade administrativa usada no modo online.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lease {
    /// Vale até este instante, se não for renovada.
    pub until: Time,
    /// Limite absoluto da sessão, que a renovação não estende.
    pub hard_limit: Time,
}

/// Ação a executar, na ordem devolvida.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Conferir identidades e pedir autorização.
    Validate {
        epoch: Epoch,
        role: Role,
        peer: PeerId,
    },
    /// Abrir o transporte autenticado.
    OpenTransport { epoch: Epoch },
    /// Preparar captura (quem controla) ou aplicação (quem recebe).
    StartDevice { epoch: Epoch, role: Role },
    /// A partir daqui, a entrada desta época pode ser enviada ou aplicada.
    AdmitInput { epoch: Epoch },
    /// Primeira ação de toda saída: nada mais desta época pode ser enviado ou aplicado.
    CloseAdmission { epoch: Epoch },
    /// Devolver teclado, ponteiro, cursor e foco locais, e soltar o que foi aplicado remotamente.
    ReleaseDevice { epoch: Epoch, role: Role },
    /// Encerrar a fonte de imagem e apagar o último quadro.
    StopVideo { epoch: Epoch },
    /// Tentar avisar o par. A segurança não depende da entrega.
    NotifyPeer { epoch: Epoch, cause: Cause },
    /// Fechar o transporte e descartar filas.
    CloseTransport { epoch: Epoch },
    /// A limpeza passou do prazo: terminar à força o processo auxiliar.
    KillAgent { epoch: Epoch },
    /// O pedido foi recusado porque já existe uma sessão.
    Busy { peer: PeerId },
    /// Sessão encerrada e controle local confirmado.
    Ended { epoch: Epoch, cause: Cause },
}

/// Prazos de cada etapa.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Espera pela decisão de quem recebe.
    pub validating: Duration,
    /// Tempo autorizado sem começar.
    pub ready: Duration,
    /// Espera pela captura ativa. No Wayland inclui cruzar a borda.
    pub armed: Duration,
    /// Limpeza antes de forçar o término do processo auxiliar.
    pub leaving: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            validating: Duration::from_secs(120),
            ready: Duration::from_secs(120),
            armed: Duration::from_secs(30),
            leaving: Duration::from_millis(750),
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Session {
    epoch: Epoch,
    role: Role,
    peer: PeerId,
    grants: Grants,
    lease: Option<Lease>,
    transport_up: bool,
    exit_proven: bool,
    video: Video,
    pointer_depends_on_video: bool,
}

#[derive(Clone, Copy, Debug)]
enum Phase {
    Local,
    Running {
        state: State,
        session: Session,
        deadline: Option<Time>,
    },
    Leaving {
        session: Session,
        cause: Cause,
        deadline: Time,
    },
}

/// Retrato para a interface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct View {
    /// Etapa atual.
    pub state: State,
    /// Dados da sessão, ausentes em [`State::Local`].
    pub session: Option<SessionView>,
}

/// Dados públicos da sessão em andamento.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SessionView {
    /// Época.
    pub epoch: Epoch,
    /// Papel desta instalação.
    pub role: Role,
    /// Par.
    pub peer: PeerId,
    /// Permissões vigentes.
    pub grants: Grants,
    /// Situação da imagem.
    pub video: Video,
    /// Transporte autenticado aberto.
    pub transport_up: bool,
    /// Saída física comprovada nesta sessão.
    pub exit_proven: bool,
}

/// A máquina.
#[derive(Clone, Debug)]
pub struct Machine {
    phase: Phase,
    last_epoch: u32,
    limits: Limits,
}

impl Machine {
    /// Começa em [`State::Local`]. Uma máquina recém-criada nunca herda sessão alguma, o que cobre
    /// reinício do aplicativo e retorno de suspensão.
    pub fn new(limits: Limits) -> Self {
        Self {
            phase: Phase::Local,
            last_epoch: 0,
            limits,
        }
    }

    /// Etapa atual.
    pub fn state(&self) -> State {
        match self.phase {
            Phase::Local => State::Local,
            Phase::Running { state, .. } => state,
            Phase::Leaving { .. } => State::Leaving,
        }
    }

    /// Retrato para a interface.
    pub fn view(&self) -> View {
        let session = match &self.phase {
            Phase::Local => None,
            Phase::Running { session, .. } | Phase::Leaving { session, .. } => Some(SessionView {
                epoch: session.epoch,
                role: session.role,
                peer: session.peer,
                grants: session.grants,
                video: session.video,
                transport_up: session.transport_up,
                exit_proven: session.exit_proven,
            }),
        };
        View {
            state: self.state(),
            session,
        }
    }

    /// Única pergunta que autoriza enviar ou aplicar entrada.
    pub fn admits_input(&self, epoch: Epoch, now: Time) -> bool {
        match &self.phase {
            Phase::Running {
                state: State::Active,
                session,
                ..
            } => {
                session.epoch == epoch
                    && session.grants.input
                    && session
                        .lease
                        .is_none_or(|l| now < l.until && now < l.hard_limit)
            }
            _ => false,
        }
    }

    /// Próximo instante em que [`Event::Tick`] pode mudar algo.
    pub fn next_deadline(&self) -> Option<Time> {
        match &self.phase {
            Phase::Local => None,
            Phase::Running {
                session, deadline, ..
            } => {
                let lease = session.lease.map(|l| l.until.min(l.hard_limit));
                [*deadline, lease].into_iter().flatten().min()
            }
            Phase::Leaving { deadline, .. } => Some(*deadline),
        }
    }

    /// Processa eventos simultâneos dando prioridade às paradas. Use sempre que mais de um evento
    /// estiver pendente, para que uma ativação nunca ganhe a corrida.
    pub fn handle_batch(&mut self, now: Time, events: &[Event]) -> Vec<Effect> {
        let mut effects = Vec::new();
        let is_stop = |e: &&Event| matches!(e, Event::Stop(_));
        for event in events.iter().filter(is_stop) {
            effects.extend(self.handle(now, *event));
        }
        for event in events.iter().filter(|e| !is_stop(e)) {
            effects.extend(self.handle(now, *event));
        }
        effects
    }

    /// Processa um evento. Prazos vencidos são cobrados antes de olhar o evento, então um evento
    /// que chega depois do limite não salva uma sessão expirada.
    pub fn handle(&mut self, now: Time, event: Event) -> Vec<Effect> {
        let mut effects = self.expire(now);
        if event != Event::Tick {
            effects.extend(self.apply(now, event));
        }
        effects
    }

    fn expire(&mut self, now: Time) -> Vec<Effect> {
        match self.phase {
            Phase::Local => Vec::new(),
            Phase::Running {
                session, deadline, ..
            } => {
                if session
                    .lease
                    .is_some_and(|l| now >= l.until || now >= l.hard_limit)
                {
                    self.leave(now, Cause::LeaseExpired)
                } else if deadline.is_some_and(|d| now >= d) {
                    self.leave(now, Cause::Expired)
                } else {
                    Vec::new()
                }
            }
            Phase::Leaving {
                session,
                cause,
                deadline,
            } if now >= deadline => {
                self.phase = Phase::Local;
                vec![
                    Effect::KillAgent {
                        epoch: session.epoch,
                    },
                    Effect::Ended {
                        epoch: session.epoch,
                        cause,
                    },
                ]
            }
            Phase::Leaving { .. } => Vec::new(),
        }
    }

    fn apply(&mut self, now: Time, event: Event) -> Vec<Effect> {
        match (self.phase, event) {
            (Phase::Local, Event::Begin { role, peer }) => self.begin(now, role, peer),
            (_, Event::Begin { peer, .. }) => vec![Effect::Busy { peer }],
            (Phase::Local, _) => Vec::new(),
            (Phase::Leaving { session, cause, .. }, Event::Cleaned { epoch })
                if epoch == session.epoch =>
            {
                self.phase = Phase::Local;
                vec![Effect::Ended { epoch, cause }]
            }
            (Phase::Leaving { .. }, _) => Vec::new(),
            (Phase::Running { .. }, Event::Stop(cause)) => self.leave(now, cause),
            (
                Phase::Running {
                    state,
                    session,
                    deadline,
                },
                event,
            ) => self.advance(now, state, session, deadline, event),
        }
    }

    fn begin(&mut self, now: Time, role: Role, peer: PeerId) -> Vec<Effect> {
        // Esgotar 2^32 épocas num processo é irreal, mas reutilizar uma seria uma falha de
        // segurança: melhor recusar.
        let Some(next) = self.last_epoch.checked_add(1) else {
            return vec![Effect::Busy { peer }];
        };
        self.last_epoch = next;
        let epoch = Epoch(next);
        self.phase = Phase::Running {
            state: State::Validating,
            session: Session {
                epoch,
                role,
                peer,
                grants: Grants::default(),
                lease: None,
                transport_up: false,
                exit_proven: false,
                video: Video::Denied,
                pointer_depends_on_video: false,
            },
            deadline: Some(now + self.limits.validating),
        };
        vec![Effect::Validate { epoch, role, peer }]
    }

    fn advance(
        &mut self,
        now: Time,
        state: State,
        mut session: Session,
        deadline: Option<Time>,
        event: Event,
    ) -> Vec<Effect> {
        let epoch = session.epoch;
        let mut next = state;
        let mut deadline = deadline;
        let mut effects = Vec::new();
        match (state, event) {
            (
                State::Validating,
                Event::Authorized {
                    epoch: e,
                    grants,
                    lease,
                },
            ) if e == epoch => {
                // Somente a LAN admite uma sessão exclusiva de imagem.
                if !grants.input && (!grants.video || lease.is_some()) {
                    return self.leave(now, Cause::Refused);
                }
                session.grants = grants;
                session.lease = lease;
                session.video = if grants.video {
                    Video::Off
                } else {
                    Video::Denied
                };
                next = State::Ready;
                deadline = Some(now + self.limits.ready);
                effects.push(Effect::OpenTransport { epoch });
            }
            (State::Ready, Event::TransportUp { epoch: e }) if e == epoch => {
                session.transport_up = true;
            }
            (State::Ready, Event::ExitProven { epoch: e })
                if e == epoch && session.grants.input =>
            {
                session.exit_proven = true;
            }
            // Sem transporte autenticado ou sem saída comprovada, o pedido não tem efeito.
            // O mesmo vale para um ponteiro sobre uma imagem que não existe.
            (State::Ready, Event::Arm { over_image })
                if session.grants.input
                    && session.transport_up
                    && session.exit_proven
                    && (!over_image || session.video == Video::On) =>
            {
                session.pointer_depends_on_video = over_image;
                next = State::Armed;
                deadline = Some(now + self.limits.armed);
                effects.push(Effect::StartDevice {
                    epoch,
                    role: session.role,
                });
            }
            // Algo ainda pressionado: continua aguardando até ficar neutro ou vencer o prazo.
            (
                State::Armed,
                Event::DeviceReady {
                    epoch: e,
                    neutral: true,
                },
            ) if e == epoch => {
                next = State::Active;
                deadline = None;
                effects.push(Effect::AdmitInput { epoch });
            }
            (_, Event::LeaseRenewed { epoch: e, until }) if e == epoch => {
                if let Some(lease) = &mut session.lease {
                    lease.until = lease.until.max(until);
                }
            }
            (State::Ready | State::Armed | State::Active, Event::VideoStarted { epoch: e })
                if e == epoch && session.video == Video::Off =>
            {
                session.video = Video::On;
                // A imagem na LAN já é um uso da sessão. Não obrigue a
                // pessoa a ativar o teclado para continuar vendo a tela.
                if state == State::Ready && session.transport_up && session.lease.is_none() {
                    deadline = None;
                }
            }
            // Sem entrada, o fim do vídeo encerra a sessão, inclusive quando
            // a fonte falha antes do primeiro quadro.
            (
                State::Ready,
                Event::VideoStopped { epoch: e, .. } | Event::VideoFailed { epoch: e },
            ) if e == epoch && !session.grants.input => {
                return self.leave(now, Cause::VideoLost);
            }
            (_, Event::VideoStopped { epoch: e, revoked }) if e == epoch => {
                let was_on = session.video == Video::On;
                if was_on && session.pointer_depends_on_video {
                    return self.leave(now, Cause::VideoLost);
                }
                if was_on {
                    effects.push(Effect::StopVideo { epoch });
                    if state == State::Ready && deadline.is_none() {
                        deadline = Some(now + self.limits.ready);
                    }
                }
                if revoked {
                    session.grants.video = false;
                    session.video = Video::Denied;
                } else if was_on {
                    session.video = Video::Off;
                }
            }
            // Antes do controle, perder a imagem não encerra nada: a pessoa ainda escolhe como seguir.
            (State::Ready, Event::VideoFailed { epoch: e })
                if e == epoch && session.video == Video::On =>
            {
                session.video = Video::Off;
                deadline.get_or_insert(now + self.limits.ready);
                effects.push(Effect::StopVideo { epoch });
            }
            // Durante o controle, encerra: ninguém deve clicar às cegas.
            (_, Event::VideoFailed { epoch: e }) if e == epoch && session.video == Video::On => {
                return self.leave(now, Cause::VideoLost);
            }
            _ => return Vec::new(),
        }
        self.phase = Phase::Running {
            state: next,
            session,
            deadline,
        };
        effects
    }

    fn leave(&mut self, now: Time, cause: Cause) -> Vec<Effect> {
        let Phase::Running { session, .. } = self.phase else {
            return Vec::new();
        };
        let Session { epoch, role, .. } = session;
        self.phase = Phase::Leaving {
            session,
            cause,
            deadline: now + self.limits.leaving,
        };
        // A ordem é a garantia: primeiro o que é local e imediato, por último o que usa a rede.
        let mut effects = vec![
            Effect::CloseAdmission { epoch },
            Effect::ReleaseDevice { epoch, role },
        ];
        if session.video == Video::On {
            effects.push(Effect::StopVideo { epoch });
        }
        effects.push(Effect::NotifyPeer { epoch, cause });
        effects.push(Effect::CloseTransport { epoch });
        effects
    }
}

impl Default for Machine {
    fn default() -> Self {
        Self::new(Limits::default())
    }
}
