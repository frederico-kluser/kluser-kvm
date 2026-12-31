//! Processo mínimo que captura e aplica a entrada.
//!
//! Cada sessão tem o seu processo, que nasce com ela e termina com ela. Tudo o que decide quem controla o
//! teclado e o mouse está aqui: a guarda da tecla de saída, a ordem das transições, os prazos e a limpeza. O
//! painel só repassa pacotes já codificados e avisa que continua vivo.
//!
//! Threads, nenhuma esperando por outra:
//!
//! - a principal executa um dos papéis ([`control`] ou [`receive`]);
//! - a de leitura recebe os pedidos do painel e, em um pedido de parada, devolve o uso local na hora;
//! - a de escrita envia ao painel;
//! - a de dispositivos abre e fecha o que pode depender de um diálogo do sistema;
//! - a de vigia derruba o processo se a principal parar.

#![forbid(unsafe_code)]

mod control;
mod devices;
mod line;
mod pointer;
mod receive;
mod talk;
mod vitals;

#[cfg(test)]
mod ensaio;

use std::hash::{BuildHasher, Hasher, RandomState};
use std::io::{Read, Write};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, sync_channel};
use std::time::{Duration, Instant};

use kkvm_guard::{Captured, ExitCause, Gate, GateReader, Supervisor};
use kkvm_ipc::{Ending, Event, Opening, Order, Tally};
use kkvm_platform::{Backend, Cancel, DeviceError, Function, Held, Platform, TapState};
use kkvm_receiver::Time;
use kkvm_session::Role;
use kkvm_wire::StopReason;

use line::{Inbox, Input, Orders, Outbox};
use vitals::{Stakes, Vitals};

/// Maior espera do laço principal. Fica bem abaixo do prazo da vigia.
const MAX_WAIT: Duration = Duration::from_millis(100);
/// Espera pelo envio das últimas mensagens antes de terminar.
const LAST_WORDS: Duration = Duration::from_secs(1);
/// Cadência com que se insiste em soltar o que o sistema se recusou a soltar.
const INSIST_EVERY: Duration = Duration::from_millis(250);

/// Atende o painel até a sessão acabar ou o painel fechar o pipe.
///
/// `abort` precisa derrubar o processo na hora. É chamada quando a thread principal trava com a entrada
/// capturada: terminar é o que faz o sistema devolver o teclado e o mouse.
pub fn serve(
    platform: Box<dyn Platform>,
    input: impl Read + Send + 'static,
    output: impl Write + Send + 'static,
    abort: impl Fn() + Send + 'static,
) {
    let (out, written) = line::writer(output);
    let mut orders = Orders::new(input);
    while let Some(order) = orders.next() {
        match order {
            Order::Diagnose => out.send(report(&*platform)),
            Order::Request(function) => {
                platform.diagnosis().request(function);
                out.send(report(&*platform));
            }
            Order::Release(held) => {
                out.send(Event::Ended(release(&*platform, held, orders, &out)));
                break;
            }
            Order::Open(opening) => {
                session(Some(platform), opening, orders, &out, abort);
                break;
            }
            Order::OpenVideo(opening) => {
                session(None, opening, orders, &out, abort);
                break;
            }
            // Só fazem sentido em uma sessão.
            _ => {}
        }
    }
    drop(out);
    written.wait(LAST_WORDS);
}

/// Como [`serve`], pela entrada e pela saída padrão deste processo.
pub fn serve_stdio(
    platform: Box<dyn Platform>,
    abort: impl Fn() + Send + 'static,
) -> std::io::Result<()> {
    let output = std::io::stdout();
    // A saída da biblioteca padrão espera o fim da linha. Aqui cada mensagem sai inteira e na hora.
    #[cfg(unix)]
    let output = std::os::fd::AsFd::as_fd(&output).try_clone_to_owned()?;
    #[cfg(windows)]
    let output = std::os::windows::io::AsHandle::as_handle(&output).try_clone_to_owned()?;
    serve(
        platform,
        std::io::stdin(),
        std::fs::File::from(output),
        abort,
    );
    Ok(())
}

fn report(platform: &dyn Platform) -> Event {
    let diagnosis = platform.diagnosis();
    let list = Function::ALL.map(|f| diagnosis.check(f).into());
    Event::Capabilities(diagnosis.session(), list.into())
}

/// Solta o que uma sessão anterior deixou pressionado. Insiste até conseguir ou até o painel fechar o pipe.
fn release(
    platform: &dyn Platform,
    held: Vec<Held>,
    orders: Orders<impl Read + Send + 'static>,
    out: &Outbox,
) -> Ending {
    let count = held.len() as u32;
    let mut end = End::from(StopReason::ProcessLost).ending(Tally::default());
    // O portal pediria outra autorização, e quem solta ali é o compositor, quando o programa cai.
    let backend = platform.diagnosis().check(Function::Receive).backend;
    let injector = match backend {
        Some(Backend::Portal { .. }) => Err(DeviceError::Unsupported),
        _ => platform.injector(&Cancel::default()),
    };
    match injector {
        Ok(injector) => {
            let (alive, panel) = sync_channel::<()>(0);
            std::thread::spawn(move || {
                let _alive = alive;
                orders.for_each(drop);
            });
            let wait = || panel.recv_timeout(INSIST_EVERY) == Err(RecvTimeoutError::Timeout);
            let released = receive::release(injector, held, out, wait);
            end.released = released.released;
            end.kept = released.kept;
            end.failed = released.failed;
        }
        Err(error) => {
            end.device = Some(error);
            end.failed = count;
        }
    }
    end
}

fn session(
    platform: Option<Box<dyn Platform>>,
    opening: Opening,
    orders: Orders<impl Read + Send + 'static>,
    out: &Outbox,
    abort: impl Fn() + Send + 'static,
) {
    // Só precisa diferir entre sessões. O sorteio da tabela de dispersão já é por processo e por uso.
    let seed = RandomState::new().build_hasher().finish();
    let (mut core, inbox) = Core::new(platform, opening, out.clone(), seed);
    let gate = Arc::clone(core.reader.gate());
    let vitals = Arc::new(Vitals::default());
    vitals::watch(
        &vitals,
        Arc::clone(&gate),
        inbox.clone(),
        Supervisor::LIMIT,
        abort,
    );
    {
        let vitals = Arc::clone(&vitals);
        std::thread::spawn(move || listen(orders, &gate, &inbox, &vitals));
    }
    let born = Instant::now();
    while !core.side.done() {
        let now = born.elapsed();
        let wait = core.side.deadline(now).saturating_sub(now).min(MAX_WAIT);
        core.turn(wait, || born.elapsed());
        vitals.main(core.side.stakes());
    }
}

/// Recebe os pedidos do painel durante a sessão.
fn listen(orders: Orders<impl Read>, gate: &Gate, inbox: &Inbox, vitals: &Vitals) {
    for order in orders {
        match order {
            Order::Alive(beat) => {
                vitals.panel(beat);
                continue;
            }
            // Vale já, sem esperar a fila. O motivo segue atrás.
            Order::Stop(_) => {
                gate.disengage(ExitCause::Requested);
            }
            _ => {}
        }
        if !inbox.put(Input::Order(order)) {
            return;
        }
    }
    gate.disengage(ExitCause::Supervision);
    inbox.put(Input::Orphaned);
}

/// Um dos papéis da sessão, dirigido pela thread principal.
trait Side {
    /// Evento físico, na ordem em que aconteceu.
    fn captured(&mut self, captured: Captured, out: &Outbox);
    /// Qualquer outra coisa que chegou.
    fn input(&mut self, now: Time, input: Input, out: &Outbox) -> Result<(), End>;
    /// Envia o que é devido, cobra prazos e avança de etapa.
    fn tick(&mut self, now: Time, out: &Outbox) -> Result<(), End>;
    /// Encerra. A primeira chamada vence.
    fn leave(&mut self, end: End, out: &Outbox);
    /// Próximo instante em que [`Side::tick`] tem algo a fazer.
    fn deadline(&self, now: Time) -> Time;
    /// O que a vigia precisa cobrar.
    fn stakes(&self) -> Stakes;
    /// Nada mais a fazer: o processo pode terminar.
    fn done(&self) -> bool;
}

/// O papel em curso e o que ele ouve.
struct Core {
    side: Box<dyn Side>,
    reader: GateReader,
    inputs: Receiver<Input>,
    out: Outbox,
}

impl Core {
    fn new(
        platform: Option<Box<dyn Platform>>,
        opening: Opening,
        out: Outbox,
        seed: u64,
    ) -> (Self, Inbox) {
        let (gate, reader) = Gate::new(opening.key);
        let (inbox, inputs) = Inbox::new(Arc::clone(&gate));
        let devices = platform.map(|p| devices::Devices::start(p, inbox.clone()));
        let side: Box<dyn Side> = match (opening.role, devices) {
            (Role::Controller, Some(devices)) => {
                Box::new(control::Control::new(opening, gate, devices, seed))
            }
            // Sem entrada, ambos os lados só precisam da conversa passiva.
            (_, devices) => Box::new(receive::Receive::new(
                opening,
                inbox.clone(),
                devices,
                seed,
                &out,
            )),
        };
        let core = Self {
            side,
            reader,
            inputs,
            out,
        };
        (core, inbox)
    }

    /// Uma volta: os eventos físicos, depois o resto que chegou, depois os prazos.
    fn turn(&mut self, wait: Duration, clock: impl Fn() -> Time) {
        let Self {
            side,
            reader,
            inputs,
            out,
        } = self;
        reader.wait(wait, &mut |captured| side.captured(captured, out));
        while let Ok(input) = inputs.try_recv() {
            if let Err(end) = side.input(clock(), input, out) {
                side.leave(end, out);
            }
        }
        let result = if out.overflowed() {
            Err(StopReason::Overload.into())
        } else {
            side.tick(clock(), out)
        };
        if let Err(end) = result {
            side.leave(end, out);
        }
    }
}

/// Por que a sessão terminou.
#[derive(Clone, Copy, Debug)]
struct End {
    reason: StopReason,
    by_peer: bool,
    device: Option<DeviceError>,
}

impl From<StopReason> for End {
    fn from(reason: StopReason) -> Self {
        Self {
            reason,
            by_peer: false,
            device: None,
        }
    }
}

impl End {
    fn by_peer(reason: StopReason) -> Self {
        Self {
            by_peer: true,
            ..reason.into()
        }
    }

    /// A captura terminou sem a tecla de saída. Sem erro de dispositivo, foi o sistema que a devolveu.
    fn capture(state: TapState) -> Self {
        let device = match state {
            TapState::Lost(error) => Some(error),
            TapState::Engaged | TapState::Disengaged => None,
        };
        let reason = match device {
            Some(DeviceError::SessionChanged) => StopReason::SessionChanged,
            _ => StopReason::CaptureLost,
        };
        Self {
            device,
            ..reason.into()
        }
    }

    fn ending(self, tally: Tally) -> Ending {
        Ending {
            reason: self.reason,
            by_peer: self.by_peer,
            device: self.device,
            released: 0,
            kept: 0,
            failed: 0,
            tally,
        }
    }
}
