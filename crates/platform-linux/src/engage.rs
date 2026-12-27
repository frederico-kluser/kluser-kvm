//! Quando uma ativação do compositor vale.

/// Parte do fluxo de eventos que começa junto com uma ativação.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// Teclas.
    Keyboard,
    /// Movimento, botões e rolagem.
    Pointer,
}

/// Junta os avisos de uma mesma ativação. O do portal vem pelo D-Bus e os do fluxo vêm por outro
/// soquete, então não há ordem garantida entre eles.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Engagement {
    portal: Option<u32>,
    keyboard: Option<u32>,
    pointer: Option<u32>,
}

impl Engagement {
    /// O portal avisou a ativação `id`.
    pub fn activated(&mut self, id: u32) {
        self.portal = Some(id);
    }

    /// Uma parte do fluxo começou, com o número `id`.
    pub fn started(&mut self, part: Part, id: u32) {
        match part {
            Part::Keyboard => self.keyboard = Some(id),
            Part::Pointer => self.pointer = Some(id),
        }
    }

    /// Se algum aviso já chegou: o compositor pode estar retendo a entrada.
    pub fn begun(&self) -> bool {
        self.id().is_some()
    }

    /// Se todos chegaram e falam da mesma ativação.
    pub fn complete(&self) -> bool {
        self.portal.is_some() && self.portal == self.keyboard && self.portal == self.pointer
    }

    /// Número a informar ao devolver a entrada.
    pub fn id(&self) -> Option<u32> {
        self.portal.or(self.keyboard).or(self.pointer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type Step = fn(&mut Engagement);

    #[test]
    fn vale_com_todos_os_avisos_em_qualquer_ordem() {
        let steps: [Step; 3] = [
            |e| e.activated(7),
            |e| e.started(Part::Keyboard, 7),
            |e| e.started(Part::Pointer, 7),
        ];
        for order in [
            [0, 1, 2],
            [0, 2, 1],
            [1, 0, 2],
            [1, 2, 0],
            [2, 0, 1],
            [2, 1, 0],
        ] {
            let mut engagement = Engagement::default();
            assert!(!engagement.begun() && !engagement.complete());
            for (count, step) in order.into_iter().enumerate() {
                assert!(!engagement.complete(), "faltam avisos: {order:?} {count}");
                steps[step](&mut engagement);
                assert!(engagement.begun());
                assert_eq!(engagement.id(), Some(7));
            }
            assert!(engagement.complete(), "{order:?}");
        }
    }

    #[test]
    fn numeros_diferentes_nunca_formam_uma_ativacao() {
        let mut engagement = Engagement::default();
        engagement.activated(2);
        engagement.started(Part::Keyboard, 1);
        engagement.started(Part::Pointer, 1);
        assert!(!engagement.complete(), "o fluxo é de uma ativação antiga");
        assert!(engagement.begun());
        engagement.started(Part::Keyboard, 2);
        assert!(!engagement.complete(), "só metade alcançou a atual");
        engagement.started(Part::Pointer, 2);
        assert!(engagement.complete());
    }
}
