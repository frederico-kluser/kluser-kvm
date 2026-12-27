//! Trabalho que não depende de quem o espera.
//!
//! Todo pedido roda em tarefa própria. Assim, uma espera abandonada pela metade nunca segura uma trava
//! de que outra precisa, e cancelar não interrompe um pedido no meio.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::watch;
use tokio::task::{JoinError, JoinHandle};
use tokio::time::{Instant, sleep};

use crate::error::OnlineError;
use crate::lock;

/// Por quanto tempo um resultado que ninguém buscou ainda responde à mesma pergunta.
const FRESH: Duration = Duration::from_secs(3);

/// Pausa depois da primeira falha, e a maior delas.
const FIRST_PAUSE: Duration = Duration::from_millis(250);
const LAST_PAUSE: Duration = Duration::from_secs(5);

/// Tarefa que acaba junto com quem a criou.
pub struct Work<T>(JoinHandle<T>);

impl<T: Send + 'static> Work<T> {
    pub fn start(work: impl Future<Output = T> + Send + 'static) -> Self {
        Self(tokio::spawn(work))
    }

    /// Espera o resultado. Cancelar esta espera não cancela a tarefa.
    pub async fn done(&mut self) -> T {
        finished((&mut self.0).await)
    }
}

impl<T> Drop for Work<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Resultado de uma tarefa que ninguém cancelou: só falta se ela falhou por erro de programação, e então a
/// falha segue adiante.
pub fn finished<T>(result: Result<T, JoinError>) -> T {
    result.unwrap_or_else(|failure| std::panic::resume_unwind(failure.into_panic()))
}

/// Pedido que pode ser retomado.
///
/// Quem cancela só para de esperar. A próxima chamada com a mesma pergunta encontra o pedido em andamento
/// ou recém-terminado; com outra pergunta, espera o anterior terminar, para que os dois cheguem em ordem.
/// Sem isso, uma chamada refeita a cada evento de teclado recomeçaria do zero e nunca terminaria.
///
/// Nenhuma espera segura trava alguma: uma que ficou guardada, sem ser consultada, não para as outras.
pub struct Slot<T, K = ()>(Mutex<Option<Arc<Run<T, K>>>>);

impl<T, K> Default for Slot<T, K> {
    fn default() -> Self {
        Self(Mutex::new(None))
    }
}

impl<T: Clone + Send + Sync + 'static, K: PartialEq> Slot<T, K> {
    pub async fn run<F>(&self, question: K, start: impl FnOnce() -> F) -> T
    where
        F: Future<Output = T> + Send + 'static,
    {
        let run = loop {
            let other = {
                let mut slot = lock(&self.0);
                match slot.as_ref() {
                    Some(run) if run.question == question && run.is_fresh() => break run.clone(),
                    Some(run) if run.finished_at().is_none() => run.clone(),
                    _ => break slot.insert(Arc::new(Run::start(question, start()))).clone(),
                }
            };
            other.done().await;
        };
        let value = run.done().await;
        let mut slot = lock(&self.0);
        // Resposta entregue. A mesma pergunta, da próxima vez, é um pedido novo.
        if slot.as_ref().is_some_and(|now| Arc::ptr_eq(now, &run)) {
            *slot = None;
        }
        value
    }
}

/// Um pedido em andamento ou terminado, e a hora em que terminou.
struct Run<T, K> {
    question: K,
    result: watch::Receiver<Option<(T, Instant)>>,
    _work: Work<()>,
}

impl<T: Clone + Send + Sync + 'static, K> Run<T, K> {
    fn start(question: K, work: impl Future<Output = T> + Send + 'static) -> Self {
        let (tell, result) = watch::channel(None);
        let work = Work::start(async move {
            let value = work.await;
            tell.send_replace(Some((value, Instant::now())));
        });
        Self {
            question,
            result,
            _work: work,
        }
    }

    async fn done(&self) -> T {
        let mut result = self.result.clone();
        let done = result.wait_for(Option::is_some).await;
        let value = done.ok().and_then(|done| Some(done.as_ref()?.0.clone()));
        value.expect("o pedido só fica sem resultado por um erro de programação")
    }

    fn finished_at(&self) -> Option<Instant> {
        self.result.borrow().as_ref().map(|(_, at)| *at)
    }

    fn is_fresh(&self) -> bool {
        self.finished_at().is_none_or(|at| at.elapsed() < FRESH)
    }
}

/// Repete enquanto a falha for passageira e couber no prazo.
pub async fn persist<T, F>(until: Instant, mut attempt: impl FnMut() -> F) -> Result<T, OnlineError>
where
    F: Future<Output = Result<T, OnlineError>>,
{
    let mut longest = FIRST_PAUSE;
    loop {
        let error = match attempt().await {
            Ok(value) => return Ok(value),
            Err(error) if !error.is_temporary() => return Err(error),
            Err(error) => error,
        };
        let [roll] = kkvm_identity::random();
        let mut wait = pause(longest, roll);
        if let OnlineError::TooMany(asked) = error {
            wait = wait.max(asked);
        }
        if Instant::now() + wait >= until {
            return Err(error);
        }
        sleep(wait).await;
        longest = (longest * 2).min(LAST_PAUSE);
    }
}

/// Entre metade e o total, por sorteio, para que vários computadores não voltem todos juntos.
fn pause(longest: Duration, roll: u8) -> Duration {
    longest / 2 + longest / 2 * u32::from(roll) / 255
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU32, Ordering::SeqCst};
    use tokio::time::timeout;

    const S: Duration = Duration::from_secs(1);

    #[tokio::test(start_paused = true)]
    async fn quem_cancela_reencontra_o_mesmo_pedido() {
        let started = Arc::new(AtomicU32::new(0));
        let slot = Slot::default();
        let ask = || {
            let started = started.clone();
            slot.run((), move || async move {
                sleep(10 * S).await;
                started.fetch_add(1, SeqCst) + 1
            })
        };
        // Desiste a cada milissegundo, como um laço que atende o teclado.
        let mut turns = 0;
        let answer = loop {
            match timeout(Duration::from_millis(1), ask()).await {
                Ok(answer) => break answer,
                Err(_) => turns += 1,
            }
        };
        assert_eq!(answer, 1);
        assert!(turns > 1_000);
        assert_eq!(ask().await, 2);
    }

    #[tokio::test(start_paused = true)]
    async fn resultado_velho_nao_responde_a_uma_pergunta_nova() {
        let slot = Slot::default();
        let ask = |n: u32| slot.run((), move || async move { n });
        let abandon = async |n| assert!(timeout(Duration::ZERO, ask(n)).await.is_err());
        abandon(1).await;
        sleep(FRESH - Duration::from_millis(5)).await;
        assert_eq!(ask(2).await, 1);
        abandon(3).await;
        sleep(FRESH + Duration::from_millis(5)).await;
        assert_eq!(ask(4).await, 4);
    }

    #[tokio::test(start_paused = true)]
    async fn perguntas_diferentes_chegam_em_ordem() {
        let log = Arc::new(std::sync::Mutex::new(Vec::new()));
        let slot = Slot::default();
        let ask = |question: &'static str| {
            let log = log.clone();
            slot.run(question, move || async move {
                sleep(5 * S).await;
                crate::lock(&log).push(question);
            })
        };
        assert!(timeout(S, ask("abre")).await.is_err());
        ask("fecha").await;
        assert_eq!(*crate::lock(&log), ["abre", "fecha"]);
    }

    #[tokio::test(start_paused = true)]
    async fn espera_guardada_sem_ser_consultada_nao_para_as_outras() {
        let slot = Slot::default();
        let ask = |n: u32| {
            slot.run(n, move || async move {
                sleep(S).await;
                n
            })
        };
        let mut kept = std::pin::pin!(ask(1));
        assert!(timeout(S / 2, kept.as_mut()).await.is_err());
        // Daqui em diante ninguém olha para `kept`, que continua viva.
        assert_eq!(timeout(10 * S, ask(2)).await, Ok(2));
        assert_eq!(kept.await, 1);
    }

    #[tokio::test(start_paused = true)]
    async fn soltar_cancela() {
        let ran = Arc::new(AtomicU32::new(0));
        let slot = Slot::default();
        let mark = ran.clone();
        let ask = slot.run((), move || async move {
            sleep(S).await;
            mark.store(1, SeqCst);
        });
        assert!(timeout(S / 2, ask).await.is_err());
        drop(slot);
        sleep(2 * S).await;
        assert_eq!(ran.load(SeqCst), 0);
    }

    /// Quantas tentativas e quanto tempo, para uma falha que sempre se repete.
    async fn insist(error: OnlineError, patience: Duration) -> (u32, u64) {
        let (start, tries) = (Instant::now(), Cell::new(0));
        let result = persist(start + patience, || {
            tries.set(tries.get() + 1);
            async move { Err::<(), _>(error) }
        });
        assert_eq!(result.await, Err(error));
        (tries.get(), start.elapsed().as_secs())
    }

    #[tokio::test(start_paused = true)]
    async fn insiste_so_no_que_e_passageiro_e_so_ate_o_prazo() {
        assert_eq!(insist(OnlineError::EdgeExpired, 60 * S).await, (1, 0));
        let (tries, spent) = insist(OnlineError::Unreachable, 60 * S).await;
        // Pausas de 2,5 a 5 s depois das primeiras.
        assert!((13..=28).contains(&tries), "{tries}");
        assert!((50..60).contains(&spent), "{spent}");
        // O servidor disse quanto esperar.
        assert_eq!(insist(OnlineError::TooMany(20 * S), 50 * S).await, (3, 40));
    }

    #[test]
    fn pausa_tem_sorteio_dentro_de_limites() {
        assert_eq!(pause(4 * S, 0), 2 * S);
        assert_eq!(pause(4 * S, 255), 4 * S);
        assert!(pause(4 * S, 100) < pause(4 * S, 101));
    }
}
