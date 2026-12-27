//! Linha de comando.

use std::ffi::OsString;
use std::path::PathBuf;

pub const HELP: &str = "\
Use o teclado e o mouse deste computador em outro, com permissão.

Uso: kluser-kvm [opções] [comando]

Sem comando, abre a janela.

Comandos:
  diagnostico       Mostra o que este computador consegue fazer. Não inclui nomes, endereços nem chaves.

Opções:
  --dados <pasta>   Usa outra pasta de dados, com identidade e computadores pareados próprios.
  --version         Mostra a versão.
  --help            Mostra esta ajuda.";

/// O que fazer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Task {
    #[default]
    Window,
    Report,
    Version,
    Help,
}

/// Linha de comando já lida.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Args {
    pub task: Task,
    /// Pasta de dados escolhida.
    pub folder: Option<PathBuf>,
}

pub fn parse(words: impl IntoIterator<Item = OsString>) -> Result<Args, String> {
    let mut args = Args::default();
    let mut words = words.into_iter();
    while let Some(word) = words.next() {
        match word.to_str() {
            Some("diagnostico" | "diagnóstico") => args.task = Task::Report,
            Some("--version" | "-V") => args.task = Task::Version,
            Some("--help" | "-h") => args.task = Task::Help,
            Some("--dados") => {
                let folder = words.next().filter(|f| !f.is_empty());
                args.folder = Some(folder.ok_or("Falta a pasta depois de --dados.")?.into());
            }
            // O macOS acrescenta isto ao abrir um programa pelo Finder.
            Some(word) if word.starts_with("-psn_") => {}
            _ => return Err("Comando ou opção desconhecida.".into()),
        }
    }
    Ok(args)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(words: &[&str]) -> Result<Args, String> {
        parse(words.iter().map(OsString::from))
    }

    #[test]
    fn sem_argumentos_abre_a_janela() {
        assert_eq!(read(&[]), Ok(Args::default()));
        assert_eq!(read(&["-psn_0_12345"]), Ok(Args::default()));
    }

    #[test]
    fn comandos_e_opcoes() {
        let task = |words: &[&str]| read(words).map(|a| a.task);
        assert_eq!(task(&["diagnostico"]), Ok(Task::Report));
        assert_eq!(task(&["--version"]), Ok(Task::Version));
        assert_eq!(task(&["--help"]), Ok(Task::Help));
        let args = read(&["--dados", "outra pasta"]).expect("pasta");
        assert_eq!(args.folder, Some(PathBuf::from("outra pasta")));
    }

    #[test]
    fn o_que_nao_conhece_e_recusado() {
        for words in [&["--dados"][..], &["--dados", ""], &["--tudo"], &["abrir"]] {
            assert!(read(words).is_err(), "{words:?}");
        }
    }

    #[test]
    fn mensagem_de_erro_nao_repete_texto_colado() {
        let error = read(&["--opcao=sentinela"]).unwrap_err();
        assert!(!error.contains("sentinela"));
    }
}
