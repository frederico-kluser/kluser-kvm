//! Motor do aplicativo: rede local, pareamento, negociação e sessão, sem interface.
//!
//! Roda em uma thread própria. A interface manda [`Command`]s, mostra o último [`Snapshot`] e prova que está
//! viva com [`Engine::beat`]. Nenhuma decisão de segurança depende dela: a tecla de saída, os prazos e a
//! limpeza pertencem ao processo de entrada, e o motor só repassa os pacotes, sem abri-los.

#![forbid(unsafe_code)]

mod direct;
mod failure;
mod image;
mod lan;
mod meeting;
mod online;
mod process;
mod run;
mod session;
mod settings;
mod tasks;
mod view;

use std::io;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread::JoinHandle;

use kkvm_identity::Identity;
use kkvm_media::Studio;
use kkvm_net::Interface;
use kkvm_pairing::TrustStore;
use kkvm_platform::{Function, KeyUsage};
use kkvm_session::{Grants, Limits, PeerId};
use kkvm_wire::PointerMode;
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};
use tokio::sync::watch;

pub use failure::Failure;
pub use kkvm_net::{Reach, RelayTransport, RouteKind};
pub use kkvm_online::{GateProfile, OnlineError, ReasonCookie, ServerProfile};
pub use online::{AccessStage, EntryCode, OnlineView};
pub use process::{EventPipe, Installed, Launcher, Spawned};
pub use settings::{EXIT_KEYS, Settings};
pub use view::{
    Abilities, Computer, ImageEnd, ImageStage, ImageView, Me, Notice, Outcome, PairingView,
    Receiving, SessionView, Snapshot, Stage, Standing,
};

/// O que a pessoa pede.
#[derive(Clone, PartialEq, Eq)]
pub enum Command {
    /// Trocar o nome mostrado aos outros.
    Rename(String),
    /// Trocar a tecla de saída, por uma de [`EXIT_KEYS`].
    ExitKey(KeyUsage),
    /// Escolher a rede, pelo nome no sistema.
    Network(String),
    /// Ligar ou desligar a procura.
    Search(bool),
    /// Procurar quem está em um endereço digitado.
    Look(SocketAddr),
    /// Ficar visível e aceitar pedidos por dois minutos. `pairing` aceita também computadores novos.
    Receive {
        /// Se aceita computadores ainda não pareados.
        pairing: bool,
    },
    /// Manter ou encerrar a recepção para pares, só na interface escolhida.
    TrustedReception(bool),
    /// Deixar de receber e desligar também a disponibilidade persistente.
    StopReceiving,
    /// Receber por código na janela, sem anunciar o nome.
    CodeReception(bool),
    /// Parear se necessário e pedir a imagem, sem acesso ao teclado.
    ConnectCode(SocketAddr),
    /// Aceitar o convite de visualização e salvar essa autorização no destino.
    RememberScreen(PeerId),
    /// Solicitar somente a imagem na rede local.
    View {
        /// Computador escolhido.
        peer: PeerId,
        /// Endereço se conhecido.
        at: Option<SocketAddr>,
    },
    /// Parear com quem atende neste endereço.
    Pair(SocketAddr),
    /// Resposta à comparação do número de segurança, ou desistência.
    ConfirmPairing(bool),
    /// Trocar o nome de um par, só neste computador.
    RenamePeer(PeerId, String),
    /// Autorizar um par na LAN sem confirmação por convite. `None` revoga.
    DirectAccess(PeerId, Option<Grants>),
    /// Esquecer um par, encerrando a sessão com ele.
    Forget(PeerId),
    /// Iniciar a entrada no servidor escolhido e sair da descoberta local.
    GoOnline(ServerProfile),
    /// Enviar uma única resposta à solicitação de código da borda.
    SubmitCode(EntryCode),
    /// Consultar novamente quais pares estão visíveis.
    RefreshOnline,
    /// Ficar visível para os pares por dois minutos, ou esconder-se já.
    VisibleOnline(bool),
    /// Encerrar a sessão pela internet e sair do servidor.
    GoOffline,
    /// Convidar um par anunciado, pela internet.
    ConnectOnline {
        /// Par já conhecido neste computador.
        peer: PeerId,
        /// Caminhos permitidos.
        reach: Reach,
        /// Se pede também a imagem.
        video: bool,
    },
    /// Pedir para controlar um par.
    Connect {
        /// Quem.
        peer: PeerId,
        /// Endereço digitado, se a pessoa não quer usar o que foi encontrado.
        at: Option<SocketAddr>,
        /// Se pede também a imagem.
        video: bool,
    },
    /// Responder a um pedido recebido. `None` recusa.
    Decide(Option<Grants>),
    /// Ensaiar a tecla de saída.
    Rehearse,
    /// A tecla de saída foi vista pela janela, quando o ensaio é feito nela.
    KeySeen,
    /// Pedir de novo a imagem da tela de quem recebe, antes de começar.
    AskImage,
    /// Desligar a imagem, ou deixar de mostrar a tela. Em quem recebe, vale até o fim da sessão.
    StopImage,
    /// A imagem ocupa este espaço na janela, em 1/256 da unidade do mouse deste computador. Zero quando não
    /// aparece.
    Canvas {
        /// Largura.
        width: u32,
        /// Altura.
        height: u32,
    },
    /// Começar a controlar. O ponteiro só anda sobre a imagem se ela está em dia e se sabe que monitor mostra.
    Arm(PointerMode),
    /// Encerrar ou cancelar a sessão.
    Stop,
    /// A janela ganhou ou perdeu o foco, ou foi minimizada.
    Window {
        /// Está na frente.
        focused: bool,
        /// Está na tela.
        visible: bool,
    },
    /// Conferir as permissões, sem pedir nenhuma.
    Diagnose,
    /// Pedir ao sistema a permissão de uma função.
    Request(Function),
    /// Fechar o aviso e o resultado mostrados.
    Dismiss,
    /// Encerrar tudo e terminar.
    Quit,
}

// Os argumentos podem incluir endereço, chave, apelido, tecla ou código de entrada.
impl std::fmt::Debug for Command {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Command(..)")
    }
}

/// O que o motor precisa para começar.
pub struct Config {
    /// Chave desta instalação.
    pub identity: Identity,
    /// Computadores pareados.
    pub peers: TrustStore,
    /// Preferências.
    pub settings: Settings,
    /// Como iniciar o processo que opera a entrada.
    pub launcher: Box<dyn Launcher>,
    /// Lista as redes do computador.
    pub networks: Arc<dyn Fn() -> Vec<Interface> + Send + Sync>,
    /// Placas para a internet, sem VPN ou endereços IPv6 permanentes dispensáveis.
    pub cards: Arc<dyn Fn() -> Vec<Interface> + Send + Sync>,
    /// Porta TCP em que recebe contatos.
    pub port: u16,
    /// Prazos da sessão.
    pub limits: Limits,
    /// Quem captura a tela e abre a imagem do outro computador. Sem isto, o controle funciona sem imagem.
    pub studio: Option<Arc<dyn Studio>>,
    /// Chamada quando há um retrato ou uma imagem nova e, durante uma sessão, a cada 100 ms, para a interface
    /// dar uma volta no laço dela. No Windows, só um chamado de fora a alcança enquanto alguém arrasta a janela.
    pub notify: Arc<dyn Fn() + Send + Sync>,
}

impl Config {
    /// Rede local, porta e prazos padrão.
    pub fn new(
        identity: Identity,
        peers: TrustStore,
        settings: Settings,
        launcher: Box<dyn Launcher>,
    ) -> Self {
        Self {
            identity,
            peers,
            settings,
            launcher,
            networks: Arc::new(Interface::list),
            cards: Arc::new(Interface::cards),
            port: kkvm_lan_signaling::PORT,
            limits: Limits::default(),
            studio: None,
            notify: Arc::new(|| {}),
        }
    }
}

/// O motor em funcionamento. Soltar encerra a sessão, avisa o par e espera a thread terminar.
pub struct Engine {
    commands: UnboundedSender<Command>,
    view: watch::Receiver<Arc<Snapshot>>,
    beats: Arc<AtomicU32>,
    thread: Option<JoinHandle<()>>,
}

impl Engine {
    /// Inicia. Só uma escolha já salva pode abrir a recepção local ao iniciar.
    pub fn start(config: Config) -> io::Result<Self> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let (commands, orders) = unbounded_channel();
        let (inside, results) = unbounded_channel();
        let beats = Arc::new(AtomicU32::new(0));
        let (ready, started) = std::sync::mpsc::sync_channel(1);
        let shared = Arc::clone(&beats);
        let thread = std::thread::Builder::new()
            .name("motor".into())
            .spawn(move || {
                let core = run::Core::new(config, inside, shared);
                let (publisher, view) = watch::channel(Arc::new(core.snapshot()));
                let _ = ready.send(view);
                let local = tokio::task::LocalSet::new();
                local.block_on(&runtime, core.run(orders, results, publisher));
                drop(local);
                // Uma consulta ao sistema ainda em curso não segura o fim do programa.
                runtime.shutdown_background();
            })?;
        let view = started
            .recv()
            .map_err(|_| io::Error::other("o motor não iniciou"))?;
        Ok(Self {
            commands,
            view,
            beats,
            thread: Some(thread),
        })
    }

    /// Pede algo. O resultado aparece no próximo retrato.
    pub fn ask(&self, command: Command) {
        let _ = self.commands.send(command);
    }

    /// Último retrato.
    pub fn view(&self) -> Arc<Snapshot> {
        Arc::clone(&self.view.borrow())
    }

    /// Prova que a interface continua andando. Chame a cada volta do laço dela, ao menos a cada 100 ms durante
    /// uma sessão: sem isto o controle termina.
    pub fn beat(&self) {
        self.beats.fetch_add(1, Ordering::Relaxed);
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.ask(Command::Quit);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
