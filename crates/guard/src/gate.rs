use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, TryRecvError, sync_channel};
use std::time::{Duration, Instant};

use kkvm_platform::{DeviceError, KeyUsage, Phase, ScrollUnit, Tap, TapState, Verdict};

/// Transições que cabem na fila entre a captura e o envio.
pub const QUEUE: usize = 256;

/// Etapa da guarda.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Mode {
    /// Tudo passa.
    Idle = 0,
    /// Tudo passa, menos a tecla de saída, que está sendo ensaiada.
    Rehearsal = 1,
    /// Tudo é consumido e enviado, menos a tecla de saída.
    Active = 2,
    /// O uso local já voltou. Só são consumidas a repetição e a soltura de teclas que os
    /// aplicativos daqui nunca viram descer.
    Tail = 3,
}

impl Mode {
    fn from_raw(raw: u8) -> Self {
        match raw {
            1 => Mode::Rehearsal,
            2 => Mode::Active,
            3 => Mode::Tail,
            _ => Mode::Idle,
        }
    }
}

/// O que encerrou a captura.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum ExitCause {
    /// Tecla de saída.
    ExitKey = 1,
    /// Fila cheia: quem envia não acompanhou.
    Overload = 2,
    /// O sistema devolveu a entrada.
    Disengaged = 3,
    /// A captura caiu.
    Lost = 4,
    /// Supervisão: outro processo ou thread parou.
    Supervision = 5,
    /// Pedido normal de encerramento.
    Requested = 6,
}

impl ExitCause {
    fn from_raw(raw: u8) -> Option<Self> {
        Some(match raw {
            1 => Self::ExitKey,
            2 => Self::Overload,
            3 => Self::Disengaged,
            4 => Self::Lost,
            5 => Self::Supervision,
            6 => Self::Requested,
            _ => return None,
        })
    }
}

/// Totais de movimento em 1/256 de pixel. Dão a volta em 32 bits; quem lê soma as diferenças.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Totals {
    /// Horizontal.
    pub x: i32,
    /// Vertical.
    pub y: i32,
}

impl Totals {
    fn pack(self) -> u64 {
        (u64::from(self.x as u32) << 32) | u64::from(self.y as u32)
    }

    fn unpack(raw: u64) -> Self {
        Self {
            x: (raw >> 32) as u32 as i32,
            y: raw as u32 as i32,
        }
    }

    /// Quanto andou desde `earlier`, válido enquanto a diferença couber em 32 bits.
    pub fn since(self, earlier: Self) -> (i64, i64) {
        (
            i64::from(self.x.wrapping_sub(earlier.x)),
            i64::from(self.y.wrapping_sub(earlier.y)),
        )
    }
}

/// O que a captura entrega a quem envia, em ordem.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Captured {
    /// Tecla, com os totais do instante.
    Key {
        key: KeyUsage,
        phase: Phase,
        at: Totals,
    },
    /// Botão, com os totais do instante.
    Button {
        button: u8,
        phase: Phase,
        at: Totals,
    },
    /// Rolagem, com os totais do instante.
    Scroll {
        dx: i32,
        dy: i32,
        unit: ScrollUnit,
        at: Totals,
    },
    /// Movimento posterior a todas as transições já entregues.
    Motion(Totals),
    /// A captura está efetiva.
    Engaged,
}

/// Situação do ensaio da tecla de saída.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rehearsal {
    /// Ainda não foi vista.
    Waiting,
    /// Desceu e falta soltar.
    Pressed,
    /// Desceu e subiu: comprovada.
    Proven,
}

/// Conjunto de teclas sem alocação nem trava. Cobre a página de teclado, as de consumo e botões.
#[derive(Default)]
struct KeySet {
    words: [AtomicU64; 21],
}

impl KeySet {
    fn slot(key: KeyUsage) -> usize {
        match key.page {
            KeyUsage::KEYBOARD_PAGE => usize::from(key.usage & 0xFF),
            _ => 256 + usize::from(key.usage & 0x3FF),
        }
    }

    fn button_slot(button: u8) -> usize {
        1_280 + usize::from(button & 0x3F)
    }

    fn insert(&self, slot: usize) -> bool {
        let bit = 1u64 << (slot % 64);
        self.words[slot / 64].fetch_or(bit, Ordering::Relaxed) & bit == 0
    }

    fn remove(&self, slot: usize) -> bool {
        let bit = 1u64 << (slot % 64);
        self.words[slot / 64].fetch_and(!bit, Ordering::Relaxed) & bit != 0
    }

    fn contains(&self, slot: usize) -> bool {
        self.words[slot / 64].load(Ordering::Relaxed) & (1 << (slot % 64)) != 0
    }

    fn is_empty(&self) -> bool {
        self.words.iter().all(|w| w.load(Ordering::Relaxed) == 0)
    }

    fn clear(&self) {
        for word in &self.words {
            word.store(0, Ordering::Relaxed);
        }
    }
}

/// Lado da captura. Implementa [`Tap`] e roda no contexto exigido pelo sistema.
pub struct Gate {
    mode: AtomicU8,
    exit_key: AtomicU32,
    cause: AtomicU8,
    rehearsal: AtomicU8,
    /// Teclas e botões cuja descida os aplicativos locais não viram.
    hidden: KeySet,
    totals: AtomicU64,
    /// Transições já colocadas na fila. Lido depois dos totais, prova que nenhuma ficou para trás.
    pushed: AtomicU64,
    unmapped: AtomicU32,
    /// Fim da captura informado pelo sistema: zero, devolvida, ou a posição do erro em [`ERRORS`].
    ended: AtomicU8,
    /// Avisa o leitor sem ocupar a fila de transições.
    nudged: AtomicBool,
    queue: SyncSender<Item>,
    /// Origem dos instantes guardados em atômicos.
    born: Instant,
    /// Quando o uso local voltou, em milissegundos desde `born`.
    released_ms: AtomicU64,
}

#[derive(Clone, Copy, Debug)]
enum Item {
    Edge(Captured),
    /// Só acorda o leitor.
    Nudge,
}

impl std::fmt::Debug for Gate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Teclas pressionadas não aparecem em registros.
        f.debug_struct("Gate")
            .field("mode", &self.mode())
            .finish_non_exhaustive()
    }
}

impl Gate {
    /// Tempo máximo consumindo a cauda de teclas mantidas, depois do uso local já devolvido.
    pub const TAIL_LIMIT: Duration = Duration::from_secs(10);

    /// Cria a guarda e o leitor correspondente.
    pub fn new(exit_key: KeyUsage) -> (Arc<Self>, GateReader) {
        // Folga para os avisos, de modo que eles nunca roubem lugar de uma transição.
        let (queue, items) = sync_channel(QUEUE + 2);
        let gate = Arc::new(Self {
            mode: AtomicU8::new(Mode::Idle as u8),
            exit_key: AtomicU32::new(pack_key(exit_key)),
            cause: AtomicU8::new(0),
            rehearsal: AtomicU8::new(0),
            hidden: KeySet::default(),
            totals: AtomicU64::new(0),
            pushed: AtomicU64::new(0),
            unmapped: AtomicU32::new(0),
            ended: AtomicU8::new(0),
            nudged: AtomicBool::new(false),
            queue,
            born: Instant::now(),
            released_ms: AtomicU64::new(0),
        });
        let reader = GateReader {
            gate: Arc::clone(&gate),
            items,
            taken: 0,
            last: Totals::default(),
        };
        (gate, reader)
    }

    /// Etapa atual.
    pub fn mode(&self) -> Mode {
        Mode::from_raw(self.mode.load(Ordering::Acquire))
    }

    /// Tecla reservada para sair.
    pub fn exit_key(&self) -> KeyUsage {
        let raw = self.exit_key.load(Ordering::Relaxed);
        KeyUsage {
            page: (raw >> 16) as u16,
            usage: raw as u16,
        }
    }

    /// Começa o ensaio da tecla de saída. Só com a guarda ociosa.
    pub fn rehearse(&self) -> bool {
        self.rehearsal.store(0, Ordering::Relaxed);
        self.switch(Mode::Idle, Mode::Rehearsal)
    }

    /// Situação do ensaio.
    pub fn rehearsal(&self) -> Rehearsal {
        match self.rehearsal.load(Ordering::Acquire) {
            0 => Rehearsal::Waiting,
            1 => Rehearsal::Pressed,
            _ => Rehearsal::Proven,
        }
    }

    /// Aceita um ensaio feito por outro caminho que também observa a tecla física, como a janela
    /// focada nos sistemas em que só o compositor captura.
    pub fn accept_proof(&self) {
        self.rehearsal.store(2, Ordering::Release);
    }

    /// Termina o ensaio. Devolve se a tecla ficou comprovada.
    pub fn finish_rehearsal(&self) -> bool {
        self.switch(Mode::Rehearsal, Mode::Idle) && self.rehearsal() == Rehearsal::Proven
    }

    /// Prepara para uma captura nova, que ainda vai começar.
    pub fn expect_capture(&self) {
        self.ended.store(0, Ordering::SeqCst);
    }

    /// Como o sistema encerrou a captura, se já encerrou. Vale também antes de [`Gate::engage`].
    pub fn capture_ended(&self) -> Option<TapState> {
        match self.ended.load(Ordering::SeqCst) {
            0 => None,
            1 => Some(TapState::Disengaged),
            code => {
                let error = ERRORS.get(usize::from(code) - 2);
                Some(TapState::Lost(error.copied().unwrap_or(DeviceError::Lost)))
            }
        }
    }

    /// Passa a consumir e enviar. Exige tecla de saída comprovada, e o ensaio vale uma vez só. Recusa
    /// se a captura já caiu, porque sem ela a tecla de saída não seria vista.
    pub fn engage(&self) -> bool {
        if self.rehearsal() != Rehearsal::Proven
            || self.mode() != Mode::Idle
            || self.capture_ended().is_some()
        {
            return false;
        }
        self.rehearsal.store(0, Ordering::Relaxed);
        self.hidden.clear();
        self.cause.store(0, Ordering::Relaxed);
        if !self.switch(Mode::Idle, Mode::Active) {
            return false;
        }
        // A captura pode ter caído entre a consulta e a troca. A ordem total entre as duas variáveis
        // garante que um dos lados vê o outro.
        if let Some(state) = self.capture_ended() {
            self.disengage(cause_of(state));
            return false;
        }
        true
    }

    /// Devolve o uso local agora. A primeira causa vence; as seguintes não mudam nada.
    pub fn disengage(&self, cause: ExitCause) -> bool {
        if !self.switch(Mode::Active, Mode::Tail) {
            return false;
        }
        self.cause.store(cause as u8, Ordering::Release);
        self.released_ms
            .store(self.born.elapsed().as_millis() as u64, Ordering::Release);
        self.nudge();
        true
    }

    /// Causa da saída, depois que ela aconteceu.
    pub fn exit_cause(&self) -> Option<ExitCause> {
        ExitCause::from_raw(self.cause.load(Ordering::Acquire))
    }

    /// `true` quando a captura já pode ser desinstalada: nada pendente, ou prazo vencido.
    pub fn tail_finished(&self) -> bool {
        match self.mode() {
            Mode::Idle => true,
            Mode::Tail => {
                let since = Duration::from_millis(self.released_ms.load(Ordering::Acquire));
                self.hidden.is_empty()
                    || self.born.elapsed().saturating_sub(since) >= Self::TAIL_LIMIT
            }
            _ => false,
        }
    }

    /// Volta a ociosa depois de desinstalar a captura.
    pub fn reset(&self) {
        self.mode.store(Mode::Idle as u8, Ordering::Release);
        self.hidden.clear();
    }

    /// Quantas teclas sem equivalente apareceram.
    pub fn unmapped_count(&self) -> u32 {
        self.unmapped.load(Ordering::Relaxed)
    }

    /// Acorda quem está em [`GateReader::wait`], para atender algo que chegou por outro caminho.
    pub fn wake(&self) {
        self.nudge();
    }

    fn switch(&self, from: Mode, to: Mode) -> bool {
        self.mode
            .compare_exchange(from as u8, to as u8, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
    }

    fn nudge(&self) {
        if !self.nudged.swap(true, Ordering::AcqRel) {
            let _ = self.queue.try_send(Item::Nudge);
        }
    }

    fn at(&self) -> Totals {
        Totals::unpack(self.totals.load(Ordering::Relaxed))
    }

    /// Enfileira uma transição. Fila cheia encerra a captura na hora.
    fn push(&self, item: Captured) -> Verdict {
        let waiting = self.queue.try_send(Item::Edge(item));
        if waiting.is_ok() {
            // Publicado antes de qualquer movimento seguinte, que é da mesma thread.
            self.pushed.fetch_add(1, Ordering::Release);
        } else {
            self.disengage(ExitCause::Overload);
        }
        Verdict::Swallow
    }

    /// Consome a cauda de algo que os aplicativos locais não viram descer. Uma descida que o
    /// sistema garante ser nova é uso local legítimo e passa.
    fn tail(&self, slot: usize, phase: Phase, repeat: Option<bool>) -> Verdict {
        if !self.hidden.contains(slot) {
            return Verdict::Pass;
        }
        match (phase, repeat) {
            (Phase::Up, _) => {
                self.hidden.remove(slot);
                Verdict::Swallow
            }
            (Phase::Down, Some(false)) => {
                self.hidden.remove(slot);
                Verdict::Pass
            }
            (Phase::Down, _) => Verdict::Swallow,
        }
    }
}

/// Erros que cabem em [`Gate::capture_ended`], na ordem em que são guardados.
const ERRORS: [DeviceError; 7] = [
    DeviceError::Permission,
    DeviceError::Unsupported,
    DeviceError::Busy,
    DeviceError::Declined,
    DeviceError::Lost,
    DeviceError::Partial,
    DeviceError::SessionChanged,
];

fn cause_of(state: TapState) -> ExitCause {
    match state {
        TapState::Lost(_) => ExitCause::Lost,
        _ => ExitCause::Disengaged,
    }
}

fn pack_key(key: KeyUsage) -> u32 {
    (u32::from(key.page) << 16) | u32::from(key.usage)
}

impl Tap for Gate {
    fn key(&self, key: KeyUsage, phase: Phase, repeat: Option<bool>) -> Verdict {
        let slot = KeySet::slot(key);
        let is_exit = pack_key(key) == self.exit_key.load(Ordering::Relaxed);
        match self.mode() {
            Mode::Idle => Verdict::Pass,
            Mode::Rehearsal if is_exit => {
                match phase {
                    Phase::Down if repeat != Some(true) => {
                        self.rehearsal.store(1, Ordering::Release);
                    }
                    Phase::Up if self.rehearsal.load(Ordering::Acquire) == 1 => {
                        self.rehearsal.store(2, Ordering::Release);
                    }
                    _ => {}
                }
                self.nudge();
                Verdict::Swallow
            }
            Mode::Rehearsal => Verdict::Pass,
            Mode::Active if is_exit => {
                if phase == Phase::Down {
                    self.hidden.insert(slot);
                    self.disengage(ExitCause::ExitKey);
                }
                Verdict::Swallow
            }
            Mode::Active => match phase {
                // Uma descida repetida, com ou sem a marca do sistema, não vira outra transição.
                Phase::Down if repeat == Some(true) || !self.hidden.insert(slot) => {
                    Verdict::Swallow
                }
                Phase::Down => self.push(Captured::Key {
                    key,
                    phase,
                    at: self.at(),
                }),
                // Soltura de algo pressionado antes de começar: pertence a este computador.
                Phase::Up if !self.hidden.remove(slot) => Verdict::Pass,
                Phase::Up => self.push(Captured::Key {
                    key,
                    phase,
                    at: self.at(),
                }),
            },
            Mode::Tail => self.tail(slot, phase, repeat),
        }
    }

    fn button(&self, button: u8, phase: Phase) -> Verdict {
        let slot = KeySet::button_slot(button);
        match self.mode() {
            Mode::Idle | Mode::Rehearsal => Verdict::Pass,
            Mode::Active => match phase {
                Phase::Down if !self.hidden.insert(slot) => Verdict::Swallow,
                Phase::Down => self.push(Captured::Button {
                    button,
                    phase,
                    at: self.at(),
                }),
                Phase::Up if !self.hidden.remove(slot) => Verdict::Pass,
                Phase::Up => self.push(Captured::Button {
                    button,
                    phase,
                    at: self.at(),
                }),
            },
            Mode::Tail => self.tail(slot, phase, None),
        }
    }

    fn motion(&self, dx: i32, dy: i32) -> Verdict {
        if self.mode() != Mode::Active {
            return Verdict::Pass;
        }
        let now = self.at();
        let next = Totals {
            x: now.x.wrapping_add(dx),
            y: now.y.wrapping_add(dy),
        };
        self.totals.store(next.pack(), Ordering::Release);
        self.nudge();
        Verdict::Swallow
    }

    fn scroll(&self, dx: i32, dy: i32, unit: ScrollUnit) -> Verdict {
        match self.mode() {
            Mode::Active => self.push(Captured::Scroll {
                dx,
                dy,
                unit,
                at: self.at(),
            }),
            _ => Verdict::Pass,
        }
    }

    fn unmapped(&self) -> Verdict {
        match self.mode() {
            Mode::Active => {
                self.unmapped.fetch_add(1, Ordering::Relaxed);
                Verdict::Swallow
            }
            _ => Verdict::Pass,
        }
    }

    fn state(&self, state: TapState) {
        let code = match state {
            TapState::Engaged => {
                self.push(Captured::Engaged);
                return;
            }
            TapState::Disengaged => 1,
            TapState::Lost(error) => {
                2 + ERRORS.iter().position(|e| *e == error).unwrap_or(4) as u8
            }
        };
        self.ended.store(code, Ordering::SeqCst);
        if !self.disengage(cause_of(state)) {
            self.nudge();
        }
    }
}

/// Lado de quem envia.
pub struct GateReader {
    gate: Arc<Gate>,
    items: Receiver<Item>,
    taken: u64,
    last: Totals,
}

impl std::fmt::Debug for GateReader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GateReader").finish_non_exhaustive()
    }
}

impl GateReader {
    /// Guarda correspondente.
    pub fn gate(&self) -> &Arc<Gate> {
        &self.gate
    }

    /// Espera até haver algo ou vencer o prazo. Devolve falso se a guarda deixou de existir.
    pub fn wait(&mut self, timeout: Duration, sink: &mut impl FnMut(Captured)) -> bool {
        match self.items.recv_timeout(timeout) {
            Ok(item) => {
                self.take(item, sink);
                self.drain(sink);
                true
            }
            Err(RecvTimeoutError::Timeout) => {
                self.drain(sink);
                true
            }
            Err(RecvTimeoutError::Disconnected) => false,
        }
    }

    fn take(&mut self, item: Item, sink: &mut impl FnMut(Captured)) {
        let Item::Edge(captured) = item else { return };
        self.taken += 1;
        if let Captured::Key { at, .. }
        | Captured::Button { at, .. }
        | Captured::Scroll { at, .. } = captured
        {
            self.last = at;
        }
        // Depois da saída, nada que ficou na fila pode ser enviado.
        if self.gate.mode() != Mode::Tail {
            sink(captured);
        }
    }

    /// Entrega tudo que já aconteceu. O movimento só sai depois de confirmar que nenhuma transição
    /// anterior a ele ficou na fila.
    pub fn drain(&mut self, sink: &mut impl FnMut(Captured)) {
        self.gate.nudged.store(false, Ordering::Release);
        loop {
            match self.items.try_recv() {
                Ok(item) => {
                    self.take(item, sink);
                    continue;
                }
                Err(TryRecvError::Empty | TryRecvError::Disconnected) => {}
            }
            let totals = Totals::unpack(self.gate.totals.load(Ordering::Acquire));
            if self.gate.pushed.load(Ordering::Acquire) != self.taken {
                std::hint::spin_loop();
                continue;
            }
            if totals != self.last && self.gate.mode() == Mode::Active {
                self.last = totals;
                sink(Captured::Motion(totals));
            }
            return;
        }
    }
}
