use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, PoisonError};

use super::Setup;
use crate::protocol::Task;

/// Um processo da imagem. Descartar o derruba.
pub(super) struct Helper(Mutex<Option<Child>>);

impl Helper {
    /// Abre um processo e a conversa com ele, que é a entrada padrão dele nos dois sentidos.
    pub(super) fn start(
        setup: &Setup,
        task: Task,
        output: Stdio,
    ) -> io::Result<(Self, UnixStream)> {
        let (ours, theirs) = UnixStream::pair()?;
        let child = Command::new(&setup.program)
            .args(task.args())
            .envs(setup.vars.iter().map(|(name, value)| (name, value)))
            .stdin(OwnedFd::from(theirs))
            .stdout(output)
            .stderr((setup.log)())
            .spawn()?;
        Ok((Self(Mutex::new(Some(child))), ours))
    }

    /// Derruba o processo e só volta quando ele não existe mais. O sistema fecha tudo o que era dele: a sessão
    /// do portal, a captura e o indicador. Um pedido para sair dependeria de ele estar livre para ouvir.
    pub(super) fn stop(&self) {
        let mut child = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(mut child) = child.take() {
            // Já ter terminado não é problema.
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    /// Encerra e diz se o processo já tinha terminado sozinho com este código.
    pub(super) fn ended_with(&self, code: i32) -> bool {
        let mut child = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let status = child.take().and_then(|mut child| {
            // Um que travou não termina sozinho. Isto não muda o código de quem já estava saindo.
            let _ = child.kill();
            child.wait().ok()
        });
        status.is_some_and(|status| status.code() == Some(code))
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        self.stop();
    }
}
