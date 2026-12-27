//! Entrega em ordem sobre um canal que perde.
//!
//! O SCTP já oferece entrega confiável, mas espera no mínimo 1 s para repetir uma mensagem sozinha na
//! rede, que é justamente o caso de quem digita. Este módulo repete em dezenas de milissegundos, e
//! desiste no mesmo prazo em que o programa encerra uma sessão sem progresso: um comando chega logo
//! ou não chega. As medidas estão em `docs/adr/rtc.md`.
//!
//! Cada mensagem leva oito bytes à frente:
//!
//! | Bytes | Campo |
//! |---|---|
//! | 0–2 | número da mensagem |
//! | 3 | cópia: 0 na primeira vez, 1 na primeira repetição |
//! | 4–6 | próximo número que este lado espera, o que confirma todos os anteriores |
//! | 7 | zero |
//!
//! Uma mensagem sem conteúdo é só confirmação, e os quatro primeiros bytes repetem os da mensagem que
//! a causou. Assim quem enviou sabe qual cópia chegou e mede a ida e volta sem ambiguidade.
//!
//! Antes da primeira mensagem há um aviso de abertura, também sem conteúdo. Ele leva um número que nenhuma
//! mensagem usa, e no lugar da cópia diz se quem avisa já ouviu o outro lado.

use std::collections::VecDeque;
use std::ops::RangeInclusive;
use std::time::{Duration, Instant};

/// Bytes acrescentados a cada mensagem.
pub(crate) const HEADER: usize = 8;

/// Mensagens que podem esperar confirmação, e que podem esperar por uma anterior.
pub(crate) const WINDOW: usize = 256;

/// Tempo sem confirmação que encerra a conexão.
pub(crate) const PATIENCE: Duration = Duration::from_millis(500);

/// A primeira repetição não espera a ida e volta. Em uma rede local ela só acontece se algo se perdeu;
/// em uma rede longa, custa uma cópia por transição e evita que uma perda custe uma viagem inteira.
const EARLY: Duration = Duration::from_millis(10);

/// Espera pela confirmação enquanto a ida e volta não é conhecida.
const FIRST_RETRY: Duration = Duration::from_millis(50);

/// Limites dessa espera. O mínimo evita repetir por causa de uma pausa do sistema. O máximo ainda deixa
/// caber mais de uma repetição antes de desistir.
const RETRY: RangeInclusive<Duration> = Duration::from_millis(15)..=Duration::from_millis(200);

/// Teto da espera, que dobra a cada repetição.
const RETRY_CAP: Duration = Duration::from_millis(120);

/// Números têm 24 bits e dão a volta.
const NUMBERS: u32 = 1 << 24;

/// Número dos avisos de abertura. Uma sessão termina muito antes de uma mensagem chegar a ele.
const GREETING: [u8; 3] = [0xFF; 3];

/// Aviso de que este lado abriu, dizendo se já ouviu o par.
pub(crate) fn greeting(heard: bool) -> Vec<u8> {
    let [a, b, c] = GREETING;
    vec![a, b, c, heard.into(), 0, 0, 0, 0]
}

/// Se for um aviso do par, diz se ele já ouviu este lado.
pub(crate) fn read_greeting(message: &[u8]) -> Option<bool> {
    let (number, rest) = message.split_first_chunk()?;
    match (*number == GREETING, rest) {
        (true, [heard @ 0..=1, 0, 0, 0, 0]) => Some(*heard == 1),
        _ => None,
    }
}

/// Quantos números separam `from` de `to`, andando para a frente.
fn ahead(from: u32, to: u32) -> u32 {
    to.wrapping_sub(from) % NUMBERS
}

/// O outro lado parou de confirmar, ou enviou algo impossível.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Broken {
    Stalled,
    Malformed,
}

struct Flying {
    message: Vec<u8>,
    /// Quando cada cópia saiu.
    sent: Vec<Instant>,
    repeat_at: Instant,
    wait: Duration,
    /// Chegou, mas uma anterior ainda não.
    arrived: bool,
}

impl Flying {
    fn repeated(&mut self, now: Instant) {
        self.sent.push(now);
        self.repeat_at = if self.sent.len() == 2 {
            // A cópia antecipada não conta como espera pela confirmação.
            (self.sent[0] + self.wait).max(now + EARLY)
        } else {
            self.wait = (self.wait * 2).min(RETRY_CAP.max(self.wait));
            now + self.wait
        };
    }

    fn give_up_at(&self) -> Instant {
        self.sent[0] + PATIENCE
    }
}

#[derive(Default)]
pub(crate) struct Arq {
    /// Mensagens enviadas e ainda não confirmadas, em ordem. A primeira tem o número `oldest`.
    flying: VecDeque<Flying>,
    oldest: u32,
    /// Próximo número esperado do par.
    expected: u32,
    /// Mensagens que chegaram adiantadas. A posição 0 é a de número `expected`.
    early: VecDeque<Option<Vec<u8>>>,
    /// Número e cópia da última mensagem recebida, à espera de confirmação.
    echo: Option<[u8; 4]>,
    /// Média e variação da ida e volta.
    round_trip: Option<(Duration, Duration)>,
    /// Repetições enviadas.
    pub(crate) repeats: u64,
}

impl Arq {
    fn patience_for_ack(&self) -> Duration {
        self.round_trip
            .map_or(FIRST_RETRY, |(mean, spread)| mean + spread * 4)
            .clamp(*RETRY.start(), *RETRY.end())
    }

    /// Prepara uma mensagem nova. `None` se há mensagens demais sem confirmação.
    pub(crate) fn push(&mut self, now: Instant, content: &[u8]) -> Option<&[u8]> {
        if self.flying.len() >= WINDOW {
            return None;
        }
        let number = (self.oldest + self.flying.len() as u32) % NUMBERS;
        let mut message = Vec::with_capacity(HEADER + content.len());
        message.extend_from_slice(&number.to_le_bytes());
        message.extend_from_slice(&self.expected.to_le_bytes());
        message.extend_from_slice(content);
        self.flying.push_back(Flying {
            message,
            sent: vec![now],
            repeat_at: now + EARLY,
            wait: self.patience_for_ack(),
            arrived: false,
        });
        self.flying.back().map(|f| f.message.as_slice())
    }

    /// Recebe uma mensagem do par. O que ficou pronto sai por [`Self::ready`].
    pub(crate) fn receive(&mut self, now: Instant, message: &[u8]) -> Result<(), Broken> {
        let Some((header, content)) = message.split_first_chunk::<HEADER>() else {
            return Err(Broken::Malformed);
        };
        let [a, b, c, copy, d, e, f, 0] = *header else {
            return Err(Broken::Malformed);
        };
        let number = u32::from_le_bytes([a, b, c, 0]);
        let confirmed = u32::from_le_bytes([d, e, f, 0]);
        if content.is_empty() {
            self.arrived(now, number, copy);
            return self.confirm(confirmed);
        }
        self.confirm(confirmed)?;
        // Mesmo repetida, a mensagem merece confirmação: a anterior pode ter se perdido.
        self.echo = Some([a, b, c, copy]);
        let position = ahead(self.expected, number);
        if position >= NUMBERS / 2 {
            return Ok(()); // já entregue
        }
        let position = position as usize;
        if position >= WINDOW {
            return Err(Broken::Malformed);
        }
        if self.early.len() <= position {
            self.early.resize(position + 1, None);
        }
        self.early[position].get_or_insert_with(|| content.to_vec());
        Ok(())
    }

    /// O par diz qual cópia de qual mensagem chegou.
    fn arrived(&mut self, now: Instant, number: u32, copy: u8) {
        let Some(flying) = self.flying.get_mut(ahead(self.oldest, number) as usize) else {
            return; // confirmada antes
        };
        flying.arrived = true;
        if let Some(sent) = flying.sent.get(usize::from(copy)) {
            let sample = now.saturating_duration_since(*sent);
            self.round_trip = Some(match self.round_trip {
                None => (sample, sample / 2),
                Some((mean, spread)) => (
                    (mean * 7 + sample) / 8,
                    (spread * 3 + mean.abs_diff(sample)) / 4,
                ),
            });
        }
    }

    fn confirm(&mut self, confirmed: u32) -> Result<(), Broken> {
        let count = ahead(self.oldest, confirmed);
        if count >= NUMBERS / 2 {
            return Ok(()); // confirmação antiga, chegou fora de ordem
        }
        if count as usize > self.flying.len() {
            return Err(Broken::Malformed);
        }
        self.flying.drain(..count as usize);
        self.oldest = confirmed;
        Ok(())
    }

    /// Próxima mensagem recebida, em ordem.
    pub(crate) fn ready(&mut self) -> Option<Vec<u8>> {
        let ready = self.early.front_mut()?.take()?;
        self.early.pop_front();
        self.expected = (self.expected + 1) % NUMBERS;
        Some(ready)
    }

    /// Mensagens a repetir e a confirmação devida.
    pub(crate) fn due(&mut self, now: Instant) -> Result<Vec<Vec<u8>>, Broken> {
        let expected = self.expected.to_le_bytes();
        let mut out = Vec::new();
        if let Some(echo) = self.echo.take() {
            out.push([echo, expected].concat());
        }
        for flying in self.flying.iter_mut().filter(|f| !f.arrived) {
            if now >= flying.give_up_at() {
                return Err(Broken::Stalled);
            }
            if now >= flying.repeat_at {
                flying.message[3] = flying.sent.len().min(255) as u8;
                flying.message[4..HEADER].copy_from_slice(&expected);
                flying.repeated(now);
                self.repeats += 1;
                out.push(flying.message.clone());
            }
        }
        Ok(out)
    }

    /// Quando [`Self::due`] precisa ser chamado.
    pub(crate) fn deadline(&self) -> Option<Instant> {
        self.flying
            .iter()
            .filter(|f| !f.arrived)
            .map(|f| f.repeat_at.min(f.give_up_at()))
            .min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kkvm_lab::{Conditions, Net, Samples};

    const MS: Duration = Duration::from_millis(1);

    struct Outcome {
        got: Vec<u32>,
        delivery: Samples,
        repeats: u64,
    }

    /// Leva uma mensagem a cada 10 ms por uma rede que perde, repete e troca a ordem.
    fn deliver(seed: u64, delay: Duration, loss: f64, count: usize) -> Outcome {
        let conditions = Conditions {
            delay,
            jitter: delay / 2,
            loss,
            duplicate: 0.05,
            ..Conditions::default()
        };
        let (mut there, mut back) = (Net::new(seed, conditions), Net::new(!seed, conditions));
        let (mut a, mut b) = (Arq::default(), Arq::default());
        let start = Instant::now();
        let (mut got, mut delivery, mut sent) = (Vec::new(), Samples::default(), Vec::new());
        let mut now = Duration::ZERO;
        while got.len() < count {
            let at = start + now;
            if sent.len() < count && now >= MS * 10 * sent.len() as u32 {
                let content = (sent.len() as u32).to_le_bytes();
                let message = a.push(at, &content).expect("janela").to_vec();
                there.send(now, message.len(), message);
                sent.push(now);
            }
            while let Some(m) = there.receive(now) {
                b.receive(at, &m).expect("válida");
                while let Some(content) = b.ready() {
                    let n = u32::from_le_bytes(content.try_into().expect("quatro bytes"));
                    delivery.add(now - sent[n as usize]);
                    got.push(n);
                }
                // Uma confirmação por mensagem, como na conexão.
                for m in b.due(at).expect("progresso") {
                    back.send(now, m.len(), m);
                }
            }
            while let Some(m) = back.receive(now) {
                a.receive(at, &m).expect("válida");
            }
            for m in a.due(at).expect("progresso") {
                there.send(now, m.len(), m);
            }
            now += MS / 4;
            assert!(now < Duration::from_secs(300), "parou em {}", got.len());
        }
        Outcome {
            got,
            delivery,
            repeats: a.repeats,
        }
    }

    #[test]
    fn entrega_tudo_uma_vez_e_em_ordem_com_perda() {
        for (seed, delay, loss, worst) in [
            (1, MS, 0.0, MS * 2),
            (2, MS, 0.01, MS * 40),
            (3, MS * 2, 0.05, MS * 120),
            (4, MS * 20, 0.0, MS * 31),
            (5, MS * 20, 0.05, MS * 300),
            (6, MS * 5, 0.20, MS * 400),
            (7, MS * 60, 0.0, MS * 91),
        ] {
            let o = deliver(seed, delay, loss, 2_000);
            assert_eq!(o.got, (0..2_000).collect::<Vec<_>>());
            let slowest = o.delivery.summary();
            let case = format!(
                "atraso {delay:?}, perda {loss}: {slowest}, {} repetições",
                o.repeats
            );
            assert_eq!(o.delivery.above(worst), 0, "{case}");
            // Sem perda, uma rede local não repete nada, e uma longa repete cada mensagem uma vez.
            // O começo repete um pouco mais, enquanto a ida e volta não é conhecida.
            let expected = if delay < MS * 3 { 0 } else { 2_120 };
            assert!(loss > 0.0 || o.repeats <= expected, "{case}");
        }
    }

    #[test]
    fn desiste_no_prazo_da_seguranca() {
        let start = Instant::now();
        let mut a = Arq::default();
        for _ in 0..20 {
            // Rede local: a primeira espera cai para o mínimo.
            let echo = a.push(start, b"x").expect("janela")[..4].to_vec();
            let next = ahead(0, a.oldest + 1).to_le_bytes();
            a.receive(start + MS, &[echo, next.to_vec()].concat())
                .expect("válida");
        }
        a.push(start, b"x").expect("janela");
        let mut copies = 0;
        let mut now = start;
        let why = loop {
            now = a.deadline().expect("há o que fazer").max(now);
            match a.due(now) {
                Ok(m) => copies += m.len(),
                Err(why) => break why,
            }
        };
        assert_eq!((why, now - start), (Broken::Stalled, PATIENCE));
        assert_eq!(copies, 7, "em 10, 20, 50, 110, 230, 350 e 470 ms");
    }

    fn message(number: u32, confirmed: u32, content: &[u8]) -> Vec<u8> {
        [&number.to_le_bytes(), &confirmed.to_le_bytes(), content].concat()
    }

    #[test]
    fn mensagem_impossivel_e_erro() {
        let now = Instant::now();
        let mut arq = Arq::default();
        for bad in [
            b"curta".to_vec(),
            message(0, 1, b""),              // confirma o que não foi enviado
            message(0, 1 << 24, b"x"),       // reservado
            message(WINDOW as u32, 0, b"x"), // além da janela
        ] {
            assert_eq!(arq.receive(now, &bad), Err(Broken::Malformed), "{bad:?}");
        }
        // Antiga ou repetida não é erro, é confirmada, e não é entregue de novo.
        for expected in [Some(b"x".to_vec()), None, None] {
            assert_eq!(arq.receive(now, &message(0, 0, b"x")), Ok(()));
            assert_eq!(arq.ready(), expected);
            assert_eq!(arq.due(now), Ok(vec![message(0, 1, b"")]));
        }
        assert_eq!(arq.due(now), Ok(vec![]));
    }

    #[test]
    fn mensagem_que_ja_chegou_nao_e_repetida() {
        let now = Instant::now();
        let mut a = Arq::default();
        for _ in 0..3 {
            a.push(now, b"x").expect("janela");
        }
        // A primeira se perdeu. As outras duas foram recebidas, mas ainda não confirmadas em ordem.
        a.receive(now + MS, &message(1, 0, b"")).expect("válida");
        a.receive(now + MS, &message(2, 0, b"")).expect("válida");
        let repeated = a.due(now + MS * 10).expect("progresso");
        assert_eq!(
            repeated,
            [message(1 << 24, 0, b"x")],
            "só a primeira, cópia 1"
        );
        a.receive(now + MS * 61, &message(1 << 24, 3, b""))
            .expect("válida");
        assert_eq!(a.deadline(), None);
    }

    #[test]
    fn numeros_dao_a_volta() {
        let now = Instant::now();
        let (mut a, mut b) = (Arq::default(), Arq::default());
        a.oldest = NUMBERS - 3;
        b.expected = NUMBERS - 3;
        for i in 0..6u8 {
            let m = a.push(now, &[i]).expect("janela").to_vec();
            b.receive(now, &m).expect("válida");
            assert_eq!(b.ready(), Some(vec![i]));
            for m in b.due(now).expect("confirma") {
                a.receive(now, &m).expect("válida");
            }
            assert!(a.flying.is_empty());
        }
        assert_eq!((a.oldest, b.expected), (3, 3));
    }

    #[test]
    fn janela_cheia_recusa() {
        let now = Instant::now();
        let mut a = Arq::default();
        for _ in 0..WINDOW {
            assert!(a.push(now, b"x").is_some());
        }
        assert!(a.push(now, b"x").is_none());
    }
}
