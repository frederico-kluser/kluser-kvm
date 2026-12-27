//! Situação das permissões. Consultar nunca abre diálogo.
//!
//! As regras são puras e testadas com respostas simuladas; quem pergunta ao macOS é [`Probe`].

use kkvm_platform::{
    Availability, Backend, Capability, Diagnosis, Function, Limitation, Missing, SessionKind,
};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

/// Versão do sistema, na ordem de lançamento.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Version(pub u32, pub u32);

impl Version {
    /// A partir daqui, capturar o teclado inteiro depende também de "Ignorar Proteções do Sistema".
    /// Não conhecemos chamada documentada que diga se ela está ligada, e a resposta sobre
    /// Acessibilidade não basta: o diagnóstico diz que não sabe.
    pub(crate) fn hides_full_access(self) -> bool {
        self >= Version(27, 3)
    }
}

/// Resposta do sistema sobre uma permissão.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Access {
    Granted,
    Denied,
    NeverAsked,
}

/// Perguntas ao sistema. Só os métodos `ask_*` podem abrir diálogo.
pub(crate) trait Probe {
    fn graphical_session(&self) -> bool;
    fn version(&self) -> Version;
    fn input(&self) -> Access;
    fn ask_input(&self);
}

/// O que este processo já viu. Sem isso, "retirada" e "nunca pedida" seriam iguais.
#[derive(Debug, Default)]
pub(crate) struct Memory {
    input_granted: AtomicBool,
    keyboard_incomplete: AtomicBool,
}

impl Memory {
    /// Registra se o teclado chegou à última captura. É a única resposta que o uso dá e o sistema
    /// não.
    pub(crate) fn keyboard(&self, complete: bool) {
        self.keyboard_incomplete.store(!complete, Relaxed);
    }
}

const NO_SESSION: &str = "Abra o programa dentro da sua sessão gráfica do Mac.";

const INPUT: &str = "Abra Ajustes do Sistema > Privacidade e Segurança > Acessibilidade (no \
    macOS 27, Controle do Dispositivo e Acesso a Dados) e ligue este programa.";

const INPUT_SPLIT: &str = "Abra Ajustes do Sistema > Privacidade e Segurança > Ignorar a Proteção \
    do Sistema e dos Apps (System & App Protection Override), adicione este programa e escolha \
    Ignorar Proteções do Sistema (Bypass ou Override System Protections). É uma permissão ampla: \
    retire quando não usar mais o programa.";

const INPUT_UNVERIFIED: &str = "O macOS não informa se a permissão do teclado está completa. Se \
    ele funcionar só em parte, abra Ajustes do Sistema > Privacidade e Segurança > Ignorar a \
    Proteção do Sistema e dos Apps (System & App Protection Override) e confira se este programa \
    está com Ignorar Proteções do Sistema (Bypass ou Override System Protections).";

const INCOMPLETE_SPLIT: &str = "O teclado chegou incompleto na última vez. Abra Ajustes do Sistema > \
    Privacidade e Segurança > Ignorar a Proteção do Sistema e dos Apps (System & App Protection \
    Override) e escolha Ignorar Proteções do Sistema (Bypass ou Override System Protections) para \
    este programa. Com Escolher Apps, parte das teclas não chega.";

const INCOMPLETE: &str = "O teclado chegou incompleto na última vez. Em Ajustes do Sistema > \
    Privacidade e Segurança > Acessibilidade (no macOS 27, Controle do Dispositivo e Acesso a \
    Dados), desligue e ligue este programa, e feche outros programas que mudam o teclado.";

const SCREEN: &str = "Escolha um monitor no seletor do macOS a cada compartilhamento.";

const NETWORK: &str = "O macOS não informa esta permissão: ele pergunta na primeira busca. Para \
    mudar depois, abra Ajustes do Sistema > Privacidade e Segurança > Rede Local.";

/// Diagnóstico por função.
pub(crate) struct Diagnoser<P> {
    probe: P,
    memory: Arc<Memory>,
}

impl<P: Probe> Diagnoser<P> {
    pub(crate) fn new(probe: P, memory: Arc<Memory>) -> Self {
        Self { probe, memory }
    }

    fn input(&self) -> (Availability, Option<&'static str>) {
        let split = self.probe.version().hides_full_access();
        let missing = match self.probe.input() {
            Access::Granted => {
                self.memory.input_granted.store(true, Relaxed);
                let incomplete = self.memory.keyboard_incomplete.load(Relaxed);
                return match (incomplete, split) {
                    (true, true) => (Availability::Unverified, Some(INCOMPLETE_SPLIT)),
                    (true, false) => (Availability::Unverified, Some(INCOMPLETE)),
                    (false, true) => (Availability::Unverified, Some(INPUT_UNVERIFIED)),
                    (false, false) => (Availability::Granted, None),
                };
            }
            _ if self.memory.input_granted.load(Relaxed) => Availability::Revoked,
            Access::Denied => Availability::Denied,
            Access::NeverAsked => Availability::NotRequested,
        };
        (missing, Some(if split { INPUT_SPLIT } else { INPUT }))
    }
}

impl<P: Probe> Diagnosis for Diagnoser<P> {
    fn session(&self) -> SessionKind {
        if self.probe.graphical_session() {
            SessionKind::MacAqua
        } else {
            SessionKind::None
        }
    }

    fn check(&self, function: Function) -> Capability {
        let (availability, help) = match function {
            // Sem consulta no macOS, e sem depender da sessão gráfica.
            Function::Discover => (Availability::NotRequested, Some(NETWORK)),
            _ if !self.probe.graphical_session() => (
                Availability::Unavailable(Missing::GraphicalSession),
                Some(NO_SESSION),
            ),
            Function::Control | Function::Receive => self.input(),
            Function::ShareScreen if self.probe.version() < Version(14, 0) => (
                Availability::Unavailable(Missing::SystemVersion),
                Some("Para escolher um monitor, use o macOS 14 ou posterior."),
            ),
            // A função é o seletor do sistema. A escolha do monitor só vale para aquele pedido.
            Function::ShareScreen => (Availability::Granted, Some(SCREEN)),
        };
        let backend = match function {
            Function::Control | Function::Receive => Backend::CoreGraphics,
            Function::ShareScreen => Backend::ScreenCaptureKit,
            Function::Discover => Backend::Mdns,
        };
        Capability {
            function,
            availability,
            backend: (!matches!(availability, Availability::Unavailable(_))).then_some(backend),
            limitations: match function {
                Function::Control => CONTROL_LIMITS.to_vec(),
                Function::Receive => RECEIVE_LIMITS.to_vec(),
                _ => Vec::new(),
            },
            help,
        }
    }

    fn request(&self, function: Function) -> Capability {
        if self.probe.graphical_session() {
            match function {
                Function::Control | Function::Receive => self.probe.ask_input(),
                // Nem o diagnóstico nem o processo de entrada pedem acesso geral à tela.
                Function::ShareScreen | Function::Discover => {}
            }
        }
        self.check(function)
    }
}

/// Exceções de quem controla: gestos e atalhos que o sistema trata antes, campos de senha e teclas
/// que dependem do teclado.
pub(crate) const CONTROL_LIMITS: [Limitation; 3] = [
    Limitation::SystemShortcuts,
    Limitation::SecureInput,
    Limitation::MediaKeys,
];

/// Exceções de quem recebe: com um campo de senha em foco, a tecla de parada não chega.
pub(crate) const RECEIVE_LIMITS: [Limitation; 2] = [Limitation::SecureInput, Limitation::MediaKeys];

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::rc::Rc;

    /// Respostas simuladas, com contagem do que foi perguntado.
    struct Fake {
        session: Cell<bool>,
        version: Version,
        input: Cell<Access>,
        seen: [Cell<u32>; 2],
    }

    const INPUT_SEEN: usize = 0;
    const INPUT_ASKED: usize = 1;

    impl Fake {
        fn new(version: Version, input: Access) -> Rc<Self> {
            Rc::new(Self {
                session: Cell::new(true),
                version,
                input: Cell::new(input),
                seen: Default::default(),
            })
        }

        fn count(&self, what: usize) {
            self.seen[what].set(self.seen[what].get() + 1);
        }

        fn seen(&self) -> [u32; 2] {
            [0, 1].map(|i| self.seen[i].get())
        }
    }

    impl Probe for Rc<Fake> {
        fn graphical_session(&self) -> bool {
            self.session.get()
        }
        fn version(&self) -> Version {
            self.version
        }
        fn input(&self) -> Access {
            self.count(INPUT_SEEN);
            self.input.get()
        }
        fn ask_input(&self) {
            self.count(INPUT_ASKED);
        }
    }

    fn diagnoser(fake: &Rc<Fake>) -> Diagnoser<Rc<Fake>> {
        Diagnoser::new(Rc::clone(fake), Arc::default())
    }

    const INPUT_FUNCTIONS: [Function; 2] = [Function::Control, Function::Receive];

    #[test]
    fn ate_o_27_2_a_resposta_do_sistema_basta() {
        for version in [
            Version(15, 7),
            Version(26, 7),
            Version(27, 0),
            Version(27, 2),
        ] {
            let d = diagnoser(&Fake::new(version, Access::Granted));
            for function in INPUT_FUNCTIONS {
                let c = d.check(function);
                assert_eq!(
                    (c.availability, c.help),
                    (Availability::Granted, None),
                    "{version:?}"
                );
            }
        }
    }

    #[test]
    fn a_partir_do_27_3_diz_que_nao_sabe_e_onde_conferir() {
        for version in [Version(27, 3), Version(27, 10), Version(28, 0)] {
            let d = diagnoser(&Fake::new(version, Access::Granted));
            for function in INPUT_FUNCTIONS {
                let c = d.check(function);
                assert_eq!(c.availability, Availability::Unverified, "{version:?}");
                let help = c.help.expect("sem aviso");
                for part in [
                    "não informa",
                    "só em parte",
                    "Ignorar Proteções do Sistema",
                    "System & App Protection Override",
                    "Bypass ou Override System Protections",
                ] {
                    assert!(help.contains(part), "{part}");
                }
            }
        }
    }

    #[test]
    fn captura_incompleta_muda_o_aviso_ate_o_teclado_chegar() {
        for (version, place) in [
            (Version(27, 3), "Override System Protections"),
            (Version(27, 2), "Acessibilidade"),
        ] {
            let memory = Arc::new(Memory::default());
            let d = Diagnoser::new(Fake::new(version, Access::Granted), Arc::clone(&memory));
            let before = d.check(Function::Control);
            memory.keyboard(false);
            let c = d.check(Function::Control);
            assert_eq!(c.availability, Availability::Unverified);
            let help = c.help.expect("sem aviso");
            assert!(
                help.contains("incompleto") && help.contains(place),
                "{help}"
            );
            memory.keyboard(true);
            assert_eq!(d.check(Function::Control), before);
        }
    }

    #[test]
    fn a_duvida_do_27_3_nao_alcanca_a_tela_nem_cria_permissao() {
        let fake = Fake::new(Version(27, 3), Access::NeverAsked);
        let d = diagnoser(&fake);
        let c = d.check(Function::Control);
        assert_eq!(c.availability, Availability::NotRequested);
        assert!(c.help.is_some_and(|h| h.contains("adicione este programa")));
        let c = d.check(Function::ShareScreen);
        assert_eq!(
            (c.availability, c.help),
            (Availability::Granted, Some(SCREEN))
        );
    }

    #[test]
    fn o_seletor_precisa_do_macos_14_e_nunca_pede_acesso_geral() {
        for major in [13, 14, 26, 27] {
            let fake = Fake::new(Version(major, 0), Access::Denied);
            let d = diagnoser(&fake);
            let c = d.check(Function::ShareScreen);
            assert_eq!(d.request(Function::ShareScreen), c);
            if major < 14 {
                assert_eq!(
                    c.availability,
                    Availability::Unavailable(Missing::SystemVersion)
                );
                assert_eq!(c.backend, None);
            } else {
                assert_eq!(c.backend, Some(Backend::ScreenCaptureKit));
                assert!(c.availability.is_ready());
                assert_eq!(c.help, Some(SCREEN));
            }
            assert_eq!(fake.seen(), [0, 0]);
        }
    }

    #[test]
    fn mudanca_de_permissao_aparece_na_consulta_seguinte() {
        let fake = Fake::new(Version(27, 2), Access::NeverAsked);
        let d = diagnoser(&fake);
        let see = |access| {
            fake.input.set(access);
            let c = d.check(Function::Control);
            assert_eq!(c.help.is_none(), c.availability == Availability::Granted);
            c.availability
        };
        assert_eq!(see(Access::NeverAsked), Availability::NotRequested);
        assert_eq!(see(Access::Denied), Availability::Denied);
        assert_eq!(see(Access::Granted), Availability::Granted);
        assert_eq!(see(Access::Denied), Availability::Revoked);
        assert_eq!(see(Access::Granted), Availability::Granted);
    }

    #[test]
    fn consultar_nao_pede_nem_toca_em_outra_funcao() {
        let fake = Fake::new(Version(27, 2), Access::Denied);
        let d = diagnoser(&fake);
        d.check(Function::Discover);
        assert_eq!(fake.seen(), [0, 0]);
        d.check(Function::ShareScreen);
        assert_eq!(fake.seen(), [0, 0]);
        d.check(Function::Control);
        assert_eq!(fake.seen(), [1, 0]);
    }

    #[test]
    fn pedir_so_pede_a_propria_permissao() {
        let fake = Fake::new(Version(27, 2), Access::NeverAsked);
        let d = diagnoser(&fake);
        d.request(Function::Discover);
        assert_eq!(fake.seen()[INPUT_ASKED], 0);
        d.request(Function::Receive);
        assert_eq!(fake.seen()[INPUT_ASKED], 1);
        assert_eq!(
            d.request(Function::ShareScreen).availability,
            Availability::Granted
        );
        assert_eq!(fake.seen()[INPUT_ASKED], 1);
    }

    #[test]
    fn sem_sessao_grafica_nada_e_perguntado() {
        let fake = Fake::new(Version(27, 3), Access::Granted);
        fake.session.set(false);
        let d = diagnoser(&fake);
        assert_eq!(d.session(), SessionKind::None);
        for function in [Function::Control, Function::Receive, Function::ShareScreen] {
            let c = d.request(function);
            assert_eq!(
                (c.availability, c.backend),
                (Availability::Unavailable(Missing::GraphicalSession), None)
            );
        }
        assert_eq!(fake.seen(), [0, 0]);
        assert_eq!(
            d.check(Function::Discover).backend,
            Some(Backend::Mdns),
            "a rede local não depende da sessão gráfica"
        );
    }
}
