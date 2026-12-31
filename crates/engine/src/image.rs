//! A imagem da tela dentro de uma sessão.
//!
//! O controle existe sem ela, mas nunca continua às cegas: se ela cai sem ninguém pedir, ou se alguém a desliga
//! com o ponteiro andando sobre ela, a máquina de estados encerra. Quem captura, comprime e decodifica é o
//! [`Studio`](kkvm_media::Studio) do sistema, em outras threads. Por aqui só passam quadros comprimidos.

use std::future::pending;
use std::sync::Arc;
use std::time::{Duration, Instant};

use kkvm_ipc::{Order, Sight, View};
use kkvm_media::{Adaptation, Choice, Closer, Coded, End, Shared, Sharing, Watched, Watching};
use kkvm_net::Wire;
use kkvm_platform::Monitor;
use kkvm_session::{Cause, Event as Step, Role, State, Video};
use kkvm_transport::{Measure, Pace};
use kkvm_wire::{Area, Body, Format, Formats, PointerMode, Showing, VideoEnd, VideoStep};

use crate::run::Core;
use crate::session::{Incoming, Session};
use crate::view::{ImageEnd, ImageStage, ImageView};

/// Tempo para a primeira imagem aparecer depois de a pessoa escolher o que mostrar.
const FIRST: Duration = Duration::from_secs(10);
/// Quem mostra repete uma tela parada quatro vezes por segundo. Depois deste silêncio, o que está na janela
/// pode não ser mais o que acontece lá.
const STALE: Duration = Duration::from_secs(1);
/// O que se supõe da rede até medir. A procura por mais começa daí.
const PACE: Pace = Pace {
    first: 8_000_000,
    most: 8_000_000,
};
/// Quando os monitores de quem recebe mudam, a captura e o processo de entrada de lá notam cada um a seu tempo.
/// Até os dois concordarem, o lugar da imagem pode ser o de outro monitor.
const SETTLE: Duration = Duration::from_millis(500);

/// A imagem de uma sessão, nos dois papéis.
#[derive(Default)]
pub(crate) struct Image {
    /// Pedidos até agora. É também o número do último, que os dois lados contam do mesmo jeito.
    asks: u16,
    work: Work,
    pub ended: Option<ImageEnd>,
    /// Tamanho da imagem na janela, em 1/256 da unidade do mouse deste computador.
    canvas: (u32, u32),
    /// O que o processo de entrada sabe que a pessoa vê.
    sight: Sight,
    /// Quando os monitores de lá mudaram pela última vez.
    moved: Option<Instant>,
}

#[derive(Default)]
#[expect(clippy::large_enum_variant, reason = "só existe um por sessão")]
enum Work {
    #[default]
    Nothing,
    /// Quem controla pediu, e a pessoa do outro lado escolhe.
    Asked,
    /// Quem recebe ainda responde ao sistema sobre a entrada. Dois diálogos ao mesmo tempo confundiriam.
    Queued(Formats),
    /// Quem recebe escolhe, e depois mostra.
    Showing(Show),
    /// Quem controla assiste.
    Watching(Watch),
}

struct Show {
    sharing: Sharing,
    /// Quanto pedir ao codificador.
    adaptation: Adaptation,
    closer: Closer,
    format: Format,
    stage: ImageStage,
    area: Option<Area>,
    /// Quantas vezes quem controla ainda precisa dizer que sabe do lugar.
    unanswered: u32,
    /// Cabe mais um quadro na conexão.
    room: bool,
    /// Até quantos bits por segundo a conexão procura.
    goal: u32,
    /// A última ida e volta do teclado e do mouse.
    felt: Duration,
}

struct Watch {
    watching: Watching,
    format: Format,
    stage: ImageStage,
    area: Option<Area>,
    since: Instant,
}

/// Se uma imagem tem a forma deste monitor. Os lados dela são pares, então cada um pode ter perdido até dois
/// pixels. Uma forma diferente é de outro monitor, ou deste antes de girar.
fn has_shape_of((width, height): (u32, u32), area: Area) -> bool {
    let [w, h, wide, high] = [width, height, area.width, area.height].map(i64::from);
    (w * high - h * wide).abs() <= 2 * (wide + high)
}

impl Image {
    /// Próximo acontecimento da captura ou do decodificador. Pode ser cancelada sem perder nada.
    pub async fn next(&self) -> Incoming {
        match &self.work {
            Work::Showing(show) => Incoming::Shared(show.sharing.next(show.room).await),
            Work::Watching(watch) => Incoming::Watched(watch.watching.next().await),
            Work::Nothing | Work::Asked | Work::Queued(_) => pending().await,
        }
    }

    /// Alguém ainda escolhe o que mostrar, neste computador ou no outro.
    pub fn is_choosing(&self) -> bool {
        self.stage() == ImageStage::Choosing
    }

    fn is_busy(&self) -> bool {
        !matches!(self.work, Work::Nothing)
    }

    fn stage(&self) -> ImageStage {
        match &self.work {
            Work::Nothing => ImageStage::Off,
            Work::Asked | Work::Queued(_) => ImageStage::Choosing,
            Work::Showing(show) => show.stage,
            Work::Watching(watch) => watch.stage,
        }
    }

    fn area(&self) -> Option<Area> {
        match &self.work {
            Work::Nothing | Work::Asked | Work::Queued(_) => None,
            Work::Showing(show) => show.area,
            Work::Watching(watch) => watch.area,
        }
    }

    /// Para tudo. Depois disto nenhum quadro sai daqui nem aparece aqui.
    pub fn close(&mut self, wire: Option<&mut Wire>) {
        match std::mem::take(&mut self.work) {
            Work::Nothing | Work::Asked | Work::Queued(_) => return,
            // Fechar uma captura pode demorar, e o motor não espera por isso.
            Work::Showing(Show { closer, .. }) => {
                tokio::task::spawn_blocking(move || drop(closer));
            }
            Work::Watching(_) => {}
        }
        if let Some(wire) = wire {
            wire.close_track();
        }
    }

    /// Um quadro chegou do par.
    pub fn push(&self, frame: Coded, time: u32, contiguous: bool) {
        if let Work::Watching(watch) = &self.work {
            watch.watching.push(frame, time, contiguous);
        }
    }

    /// Os monitores do par mudaram.
    pub fn unsettle(&mut self) {
        self.moved = Some(Instant::now());
    }

    /// Quem assiste perdeu um quadro.
    pub fn refresh(&mut self) {
        if let Work::Showing(show) = &mut self.work {
            show.sharing.refresh();
            show.adaptation.refreshed(Instant::now());
        }
    }

    /// Cabe mais um quadro na conexão.
    pub fn make_room(&mut self) {
        if let Work::Showing(show) = &mut self.work {
            show.room = true;
            show.adaptation.left(Instant::now());
        }
    }

    /// Como está o caminho até quem assiste. Se ele se encheu, a imagem para agora. Devolve se a pessoa vê
    /// diferença.
    pub fn measure(&mut self, measure: Measure, wire: &mut Wire) -> bool {
        let Work::Showing(show) = &mut self.work else {
            return false;
        };
        show.adaptation.budget(measure.budget);
        show.adaptation.loss(Instant::now(), measure.loss);
        if let Some(delay) = measure.delay {
            show.adaptation.delay(Instant::now(), delay);
        }
        show.adapt(wire)
    }

    /// Ida e volta do teclado e do mouse. Enquanto nenhuma imagem sai, é a única notícia do caminho.
    pub fn feel(&mut self, delay: Duration) {
        if let Work::Showing(show) = &mut self.work
            // Sem resposta nova, a última vem de novo.
            && std::mem::replace(&mut show.felt, delay) != delay
        {
            show.adaptation.delay(Instant::now(), delay);
        }
    }
}

impl Show {
    /// Põe um quadro na conexão.
    fn send(&mut self, frame: &Coded, wire: &mut Wire) {
        self.adaptation.leaves(frame.at);
        self.room = wire.show(frame);
        if self.room {
            self.adaptation.left(Instant::now());
        }
    }

    /// Refaz as contas do que a rede e este computador aguentam. Devolve se a pessoa vê diferença.
    fn adapt(&mut self, wire: &mut Wire) -> bool {
        // Antes de a imagem começar não há o que medir, e depois de uma pausa ela só volta por aqui.
        if !matches!(self.stage, ImageStage::Live | ImageStage::Stalled) {
            return false;
        }
        let now = Instant::now();
        let choice = self.adaptation.decide(now);
        let stage = match choice {
            None => self.stage,
            Some(Choice::Show(quality)) => {
                self.sharing.tune(quality);
                ImageStage::Live
            }
            Some(Choice::Hold) => {
                self.sharing.pause();
                wire.hold();
                // Dura tão pouco que avisar só assustaria.
                self.stage
            }
            Some(Choice::Pause) => {
                self.sharing.pause();
                ImageStage::Stalled
            }
        };
        let goal = self.adaptation.goal(now);
        if let Some(first) = self.adaptation.restart() {
            wire.pace(Pace { first, most: goal });
        } else if self.goal != goal {
            wire.seek(goal);
        }
        self.goal = goal;
        std::mem::replace(&mut self.stage, stage) != stage
    }
}

impl Session {
    fn say(&mut self, step: VideoStep) {
        self.order(Order::Say(Body::Video(step)));
    }

    pub(crate) fn image_view(&self) -> ImageView {
        ImageView {
            stage: self.image.stage(),
            screen: match &self.image.work {
                Work::Watching(watch) => Some(watch.watching.screen()),
                _ => None,
            },
            monitor: self.shown_monitor(),
            held: match self.image.sight {
                Sight::Free => self.mode == PointerMode::Absolute,
                Sight::Over(_) => false,
                Sight::Frozen => true,
            },
            ended: self.image.ended,
        }
    }

    /// Qual dos monitores de quem recebe a imagem mostra. Uma unidade de diferença vem de arredondar escalas.
    fn shown_monitor(&self) -> Option<u8> {
        let area = self.image.area()?;
        let near = |a: i64, b: i64| (a - b).abs() <= 1;
        let same = |m: &&Monitor| {
            near(m.x.into(), area.x.into())
                && near(m.y.into(), area.y.into())
                && near(m.width.into(), area.width.into())
                && near(m.height.into(), area.height.into())
        };
        self.monitors.1.iter().find(same).map(|m| m.index)
    }

    /// Onde a imagem está, se um clique nela tem lugar certo para cair.
    fn canvas(&self) -> Option<View> {
        let Work::Watching(watch) = &self.image.work else {
            return None;
        };
        let (width, height) = self.image.canvas;
        let settled = self.image.moved.is_none_or(|at| at.elapsed() >= SETTLE);
        let (area, shown) = (watch.area?, watch.watching.last()?);
        // A imagem na janela ainda pode ser de antes de o monitor mudar de lugar ou de tamanho.
        let current = shown.current && has_shape_of(shown.size, area);
        let usable = width > 0 && height > 0 && settled && current;
        let monitor = self.shown_monitor().filter(|_| usable)?;
        Some(View {
            geometry: self.monitors.0,
            monitor,
            width,
            height,
        })
    }

    /// O que a pessoa daqui vê da tela do par.
    fn sight(&self) -> Sight {
        match self.image.stage() {
            ImageStage::Stalled => Sight::Frozen,
            ImageStage::Live => self.canvas().map_or(Sight::Free, Sight::Over),
            ImageStage::Off | ImageStage::Choosing | ImageStage::Opening => Sight::Free,
        }
    }

    /// Se o ponteiro pode andar sobre a imagem, como o processo de entrada já sabe.
    pub(crate) fn can_point(&self) -> bool {
        matches!(self.image.sight, Sight::Over(_))
    }

    /// Diz ao processo de entrada o que a pessoa vê agora. Devolve se mudou.
    pub(crate) fn look(&mut self) -> bool {
        let sight = self.sight();
        let changed = self.role == Role::Controller && self.image.sight != sight;
        if changed {
            self.image.sight = sight;
            self.order(Order::Sight(sight));
        }
        changed
    }
}

/// O que as pessoas pedem.
impl Core {
    /// Quem controla pede a imagem. Só antes de começar: depois, o seletor do outro lado poderia ser respondido
    /// por quem controla.
    pub(crate) fn ask_for_image(&mut self) {
        let ready = self.machine.state() == State::Ready;
        let formats: Formats = self.decodes.iter().copied().collect();
        let Some(session) = self.session.as_mut().filter(|s| {
            let allowed = s.role == Role::Controller && s.grants.video;
            ready && allowed && s.open && !s.image.is_busy()
        }) else {
            return;
        };
        let Some(asks) = session.image.asks.checked_add(1) else {
            return;
        };
        session.image.asks = asks;
        session.image.work = Work::Asked;
        session.image.ended = None;
        session.say(VideoStep::Ask(formats));
        self.dirty = true;
    }

    /// A pessoa daqui não quer mais a imagem.
    pub(crate) fn stop_image(&mut self) {
        self.image_over(ImageEnd::Here);
    }

    /// A imagem mudou de tamanho na janela.
    pub(crate) fn resize_image(&mut self, width: u32, height: u32) {
        if let Some(session) = &mut self.session {
            session.image.canvas = (width, height);
            self.dirty |= session.look();
        }
    }
}

/// O que acontece com ela.
impl Core {
    /// O par deu um passo na conversa sobre a imagem.
    pub(crate) fn image_step(&mut self, step: VideoStep) {
        let running = self.machine.state() != State::Leaving;
        let Some(session) = self.session.as_ref().filter(|_| running) else {
            return;
        };
        let (asks, busy) = (session.image.asks, session.image.is_busy());
        let stream = match (session.role, step) {
            (Role::Receiver, VideoStep::Ask(formats)) if !busy && asks < u16::MAX => {
                return self.image_asked(formats);
            }
            (Role::Controller, VideoStep::Show(Showing { stream, .. }))
            | (Role::Receiver, VideoStep::Ready { stream })
            | (_, VideoStep::End { stream, .. })
                if stream <= asks =>
            {
                stream
            }
            // Um passo que quem controla ou quem recebe não poderia dar agora.
            _ => return self.stop(Cause::Protocol, None),
        };
        // Um passo de um pedido já encerrado só está atrasado.
        if stream == asks && busy {
            match step {
                VideoStep::Show(showing) => self.watch_image(showing),
                VideoStep::Ready { .. } => self.begin_image(),
                VideoStep::End { why, .. } => self.image_over(ImageEnd::There(why)),
                VideoStep::Ask(_) => {}
            }
        }
    }

    /// Quem controla pediu a imagem.
    fn image_asked(&mut self, formats: Formats) {
        let off = |s: kkvm_session::SessionView| s.video == Video::Off;
        let allowed = self.machine.view().session.is_some_and(off);
        let Some(session) = &mut self.session else {
            return;
        };
        session.image.asks += 1;
        // Com o controle já admitido, quem escolheria no seletor poderia ser quem controla.
        if !allowed || session.admitted {
            let stream = session.image.asks;
            let why = VideoEnd::Revoked;
            return session.say(VideoStep::End { stream, why });
        }
        session.image.ended = None;
        session.image.work = Work::Queued(formats);
        self.dirty = true;
        self.share_image();
    }

    /// Abre o seletor, se há um pedido e o sistema não está perguntando outra coisa. A pessoa daqui já deixou
    /// mostrar, e agora escolhe o quê.
    pub(crate) fn share_image(&mut self) {
        let Some(session) = self.session.as_mut().filter(|s| s.prepared) else {
            return;
        };
        let Work::Queued(formats) = &session.image.work else {
            return;
        };
        let format = self.encodes.iter().find(|f| formats.contains(**f));
        let (Some(&format), Some(studio)) = (format, &self.studio) else {
            return self.image_over(ImageEnd::NoFormat);
        };
        let (sharing, outlet) = Sharing::new();
        session.image.work = Work::Showing(Show {
            sharing,
            adaptation: Adaptation::default(),
            closer: match session.direct_display {
                Some(display) => studio.share_display(format, outlet, display),
                None => studio.share(format, outlet),
            },
            format,
            stage: ImageStage::Choosing,
            area: None,
            unanswered: 0,
            room: true,
            goal: PACE.most,
            felt: Duration::ZERO,
        });
    }

    /// Novidade da captura deste computador.
    pub(crate) fn shared(&mut self, news: Shared) {
        match news {
            // O caminho quente: nada além de enviar.
            Shared::Frame(frame) => {
                if let Some(session) = &mut self.session
                    && let Some(wire) = &mut session.wire
                    && let Work::Showing(show) = &mut session.image.work
                {
                    show.send(&frame, wire);
                }
            }
            Shared::Chosen(area) => self.show_image(area),
            Shared::Ended(why) => self.image_over(ImageEnd::Capture(why)),
        }
    }

    /// A pessoa daqui escolheu o monitor, ou ele mudou. Os quadros esperam até o par saber.
    fn show_image(&mut self, area: Option<Area>) {
        let Some(session) = &mut self.session else {
            return;
        };
        let stream = session.image.asks;
        let Work::Showing(show) = &mut session.image.work else {
            return;
        };
        let format = show.format;
        let area = area.filter(|a| a.is_valid());
        show.area = area;
        show.unanswered += 1;
        if show.stage == ImageStage::Choosing {
            show.stage = ImageStage::Opening;
            let wire = session.wire.as_mut();
            if !wire.is_some_and(|w| w.share(stream, format, PACE).is_ok()) {
                return self.image_over(ImageEnd::Capture(End::Failed));
            }
        }
        session.say(VideoStep::Show(Showing {
            stream,
            format,
            after: session.wire.as_ref().map_or(0, Wire::last_shown),
            area,
        }));
        self.dirty = true;
        self.admit();
    }

    /// Quem controla já sabe onde a imagem fica, e está pronto para os quadros.
    fn begin_image(&mut self) {
        let Some(session) = &mut self.session else {
            return;
        };
        let epoch = session.epoch;
        let show = match &mut session.image.work {
            Work::Showing(show) if show.unanswered > 0 => show,
            // Uma resposta a mais, ou ao que ainda não foi escolhido.
            _ => return self.stop(Cause::Protocol, None),
        };
        show.unanswered -= 1;
        if show.unanswered == 0 {
            show.sharing.begin();
        }
        if show.stage == ImageStage::Opening {
            show.stage = ImageStage::Live;
            self.drive(&[Step::VideoStarted { epoch }]);
            self.dirty = true;
        }
    }

    /// Quem recebe escolheu o que mostrar, ou o monitor mudou de lugar ou de tamanho.
    fn watch_image(&mut self, showing: Showing) {
        let Showing {
            stream,
            format,
            after,
            area,
        } = showing;
        let Some(session) = &mut self.session else {
            return;
        };
        self.dirty = true;
        if let Work::Watching(watch) = &mut session.image.work {
            if watch.format != format {
                return self.stop(Cause::Protocol, None);
            }
            watch.area = area;
            watch.watching.moved(after);
            session.look();
            return session.say(VideoStep::Ready { stream });
        }
        // Só vale um formato que estava no pedido.
        if !self.decodes.contains(&format) {
            return self.stop(Cause::Protocol, None);
        }
        let wire = session.wire.as_mut();
        let opened = wire.is_some_and(|w| w.watch(stream, format).is_ok());
        let Some(studio) = self.studio.as_ref().filter(|_| opened) else {
            return self.image_over(ImageEnd::Decoder);
        };
        let notify = Arc::clone(&self.notify);
        let (watching, reel) = Watching::new(move || notify());
        watching.moved(after);
        studio.watch(format, reel);
        session.image.work = Work::Watching(Watch {
            watching,
            format,
            stage: ImageStage::Opening,
            area,
            since: Instant::now(),
        });
        session.say(VideoStep::Ready { stream });
        let epoch = session.epoch;
        self.drive(&[Step::VideoStarted { epoch }]);
    }

    /// Novidade do decodificador deste computador.
    pub(crate) fn watched(&mut self, news: Watched) {
        match news {
            Watched::NeedKey => {
                if let Some(wire) = self.session.as_mut().and_then(|s| s.wire.as_mut()) {
                    wire.refresh();
                }
            }
            Watched::Failed => self.image_over(ImageEnd::Decoder),
        }
    }

    /// Confere se a imagem apareceu e continua em dia, e se dá para mostrá-la assim.
    pub(crate) fn check_image(&mut self) {
        let Some(session) = &mut self.session else {
            return;
        };
        let watch = match &mut session.image.work {
            Work::Watching(watch) => watch,
            Work::Showing(show) => {
                // Um quadro que não termina de sair não traz medida nova nenhuma.
                if let Some(wire) = &mut session.wire {
                    self.dirty |= show.adapt(wire);
                }
                return;
            }
            Work::Nothing | Work::Asked | Work::Queued(_) => return,
        };
        let stage = match watch.watching.last() {
            None if watch.since.elapsed() > FIRST => return self.image_over(ImageEnd::Late),
            None => ImageStage::Opening,
            Some(shown) if shown.at.elapsed() > STALE => ImageStage::Stalled,
            Some(_) => ImageStage::Live,
        };
        let changed = std::mem::replace(&mut watch.stage, stage) != stage;
        // A primeira imagem do lugar novo também muda o que o ponteiro pode fazer.
        self.dirty |= session.look() | changed;
    }

    /// A imagem acabou, ou não vai haver. A máquina diz se o controle continua sem ela.
    fn image_over(&mut self, end: ImageEnd) {
        let Some(session) = self.session.as_mut().filter(|s| s.image.is_busy()) else {
            return;
        };
        let epoch = session.epoch;
        let why = match end {
            ImageEnd::There(why) => why,
            ImageEnd::NoFormat => VideoEnd::NoFormat,
            // Quem recebe e desiste de mostrar não quer ouvir o mesmo pedido outra vez. Já fechar o seletor
            // pode ter sido sem querer.
            ImageEnd::Here if session.role == Role::Receiver => VideoEnd::Revoked,
            ImageEnd::Capture(End::Cancelled) if !session.image.is_choosing() => VideoEnd::Revoked,
            ImageEnd::Here | ImageEnd::Capture(End::Cancelled) => VideoEnd::Stopped,
            ImageEnd::Capture(_) | ImageEnd::Decoder | ImageEnd::Late => VideoEnd::Failed,
        };
        if !matches!(end, ImageEnd::There(_)) {
            let stream = session.image.asks;
            session.say(VideoStep::End { stream, why });
        }
        if why == VideoEnd::Revoked {
            session.grants.video = false;
        }
        session.image.ended = Some(end);
        session.image.close(session.wire.as_mut());
        session.look();
        self.dirty = true;
        // Quando o pedido de imagem é a sessão inteira, indique quem parou.
        // Nos outros casos a máquina trata a falha da imagem.
        if !session.grants.input {
            match end {
                ImageEnd::Here | ImageEnd::Capture(End::Cancelled) => {
                    return self.stop(Cause::LocalStop, None);
                }
                ImageEnd::There(VideoEnd::Stopped | VideoEnd::Revoked) => {
                    return self.stop(Cause::PeerStop, None);
                }
                _ => {}
            }
        }
        self.drive(&[match why {
            VideoEnd::Failed => Step::VideoFailed { epoch },
            why => Step::VideoStopped {
                epoch,
                revoked: why == VideoEnd::Revoked,
            },
        }]);
        self.admit();
    }

    /// Fecha a imagem sem conversa: a sessão está acabando, e o par é avisado dela inteira.
    pub(crate) fn close_image(&mut self) {
        if let Some(session) = &mut self.session {
            session.image.close(session.wire.as_mut());
        }
    }
}
