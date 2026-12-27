//! O seletor de verdade, aberto pelo contrato e respondido pela acessibilidade, como um leitor de tela faria.

use kkvm_media::{Area, End, Format, Shared, Studio};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationExpandCollapsePattern,
    IUIAutomationInvokePattern, IUIAutomationSelectionItemPattern, TreeScope_Descendants,
    UIA_ExpandCollapsePatternId, UIA_InvokePatternId, UIA_ListItemControlTypeId,
    UIA_SelectionItemPatternId,
};
use windows::Win32::UI::WindowsAndMessaging::IsWindow;

use super::canvas::{Canvas, monitor};
use super::share::Show;
use super::*;
use crate::win::System;
use crate::win::picker::frames;

const PLACE: Area = Area {
    x: 60,
    y: 80,
    width: 640,
    height: 360,
};

/// O seletor aberto por este programa.
struct Picker {
    automation: IUIAutomation,
    frame: HWND,
}

/// O que a pessoa pode escolher no filtro do alto.
#[derive(Clone, Copy)]
enum Kind {
    Window,
    Monitor,
}

impl Picker {
    /// Espera ele aparecer.
    fn appears() -> Self {
        let opening = eventually("seletor aberto", || !frames().is_empty());
        report(format_args!("seletor: aparece em {opening:?}"));
        // SAFETY: só cria o objeto.
        let automation = unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) };
        let picker = Self {
            automation: automation.expect("acessibilidade"),
            frame: frames()[0],
        };
        eventually("botões do seletor", || {
            picker.button("CancelButton").is_some()
        });
        picker
    }

    fn is_open(&self) -> bool {
        // SAFETY: só pergunta.
        unsafe { IsWindow(Some(self.frame)) }.as_bool()
    }

    /// O que há no seletor agora: tipo, classe, nome e identificador de cada parte.
    fn parts(&self) -> Vec<(i32, [String; 3], IUIAutomationElement)> {
        // SAFETY: só perguntas, a objetos vivos.
        let all = || unsafe {
            let root = self.automation.ElementFromHandle(self.frame)?;
            let any = self.automation.CreateTrueCondition()?;
            let all = root.FindAll(TreeScope_Descendants, &any)?;
            (0..all.Length()?)
                .map(|n| {
                    let part = all.GetElement(n)?;
                    let texts = [
                        part.CurrentClassName()?,
                        part.CurrentName()?,
                        part.CurrentAutomationId()?,
                    ];
                    let texts = texts.map(|text| String::from_utf16_lossy(&text));
                    Ok((part.CurrentControlType()?.0, texts, part))
                })
                .collect::<windows::core::Result<_>>()
        };
        all().unwrap_or_default()
    }

    fn button(&self, id: &str) -> Option<IUIAutomationElement> {
        let mut parts = self.parts().into_iter();
        parts.find_map(|(_, texts, part)| (texts[2] == id).then_some(part))
    }

    fn press(&self, id: &str) {
        eventually("botão ativo", || {
            let Some(button) = self.button(id) else {
                return false;
            };
            // SAFETY: chamadas a um objeto vivo.
            unsafe {
                button.CurrentIsEnabled().is_ok_and(|on| on.as_bool())
                    && button
                        .GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
                        .and_then(|button| button.Invoke())
                        .is_ok()
            }
        });
    }

    fn items(&self, class: &str) -> Vec<(String, IUIAutomationElement)> {
        let parts = self.parts().into_iter();
        parts
            .filter(|(kind, texts, _)| *kind == UIA_ListItemControlTypeId.0 && texts[0] == class)
            .map(|(_, [_, name, _], part)| (name, part))
            .collect()
    }

    /// Escolhe algo e aperta OK.
    fn choose(&self, kind: Kind, name: &str) {
        eventually("filtro aberto", || {
            let Some(filter) = self.button("ItemFilterComboBox") else {
                return false;
            };
            // SAFETY: chamadas a um objeto vivo.
            let _ = unsafe {
                filter
                    .GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(
                        UIA_ExpandCollapsePatternId,
                    )
                    .and_then(|filter| filter.Expand())
            };
            self.items("ComboBoxItem").len() > 1
        });
        for (name, _) in self.items("ComboBoxItem") {
            report(format_args!("seletor: filtro {name:?}"));
        }
        let place = match kind {
            Kind::Window => 0,
            Kind::Monitor => 1,
        };
        select(&self.items("ComboBoxItem")[place].1);
        eventually("item no seletor", || {
            let items = self.items("ListViewItem");
            match items.iter().find(|(theirs, _)| theirs == name) {
                Some((_, item)) => select(item),
                None => false,
            }
        });
        self.press("AcceptButton");
    }
}

fn select(item: &IUIAutomationElement) -> bool {
    // SAFETY: chamadas a um objeto vivo.
    unsafe {
        item.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId)
            .and_then(|item| item.Select())
            .is_ok()
    }
}

fn share() -> Show {
    Show::with(|outlet| System.share(Format::H264, outlet))
}

/// O que há no seletor. Só para quem escreve estes ensaios.
#[test]
fn explora_o_seletor() {
    let Some(_turn) = screen() else { return };
    let canvas = Canvas::open("Ensaio do seletor", PLACE);
    canvas.show(1);
    canvas.come_forward();
    let show = share();
    let picker = Picker::appears();
    let list = |what: &str| {
        for (kind, [class, name, id], _) in picker.parts() {
            report(format_args!("{what}: {kind} [{class}] {name:?} #{id}"));
        }
    };
    list("no começo");
    let filter = picker.button("ItemFilterComboBox").expect("filtro");
    // SAFETY: chamadas a um objeto vivo.
    let opened = unsafe {
        filter
            .GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(UIA_ExpandCollapsePatternId)
            .and_then(|filter| filter.Expand())
    };
    report(format_args!("abrir o filtro: {opened:?}"));
    sleep(Duration::from_millis(500));
    list("com o filtro aberto");
    let options = picker.items("ComboBoxItem");
    if let Some((name, option)) = options.last() {
        report(format_args!("filtro {name:?}: {}", select(option)));
        sleep(Duration::from_millis(1_000));
        list("com os monitores");
    }
    drop(show);
}

/// A pessoa escolhe o monitor: o lugar dele chega ao motor, e a imagem é a dele.
#[test]
fn escolher_o_monitor() {
    let Some(_turn) = screen() else { return };
    let (item, area) = monitor();
    let name = item.DisplayName().expect("nome").to_string_lossy();
    let canvas = Canvas::open("Ensaio do seletor", PLACE);
    canvas.show(1);
    canvas.come_forward();
    let mut show = share();
    let picker = Picker::appears();
    picker.choose(Kind::Monitor, &name);
    assert_eq!(show.next(), Shared::Chosen(Some(area)));
    eventually("seletor fechado", || !picker.is_open());
    show.sharing.begin();
    let frame = show.frame();
    assert!(frame.key);
    let picture = show.open(&frame);
    assert_eq!((picture.width, picture.height), (area.width, area.height));
    let closing = Instant::now();
    show.closer = None;
    report(format_args!("encerrar: {:?}", closing.elapsed()));
    assert_eq!(show.next(), Shared::Ended(End::Cancelled));
}

/// Uma janela no lugar de um monitor não tem lugar.
#[test]
fn escolher_uma_janela() {
    let Some(_turn) = screen() else { return };
    let canvas = Canvas::open("Ensaio do seletor", PLACE);
    canvas.show(9);
    canvas.come_forward();
    let mut show = share();
    Picker::appears().choose(Kind::Window, "Ensaio do seletor");
    assert_eq!(show.next(), Shared::Chosen(None));
    show.sharing.begin();
    show.wait_for(9);
}

/// Desistir não é uma falha, e o teclado volta para a janela que o tinha.
#[test]
fn desistir() {
    let Some(_turn) = screen() else { return };
    let canvas = Canvas::open("Ensaio do seletor", PLACE);
    canvas.come_forward();
    let show = share();
    let picker = Picker::appears();
    picker.press("CancelButton");
    assert_eq!(show.next(), Shared::Ended(End::Cancelled));
    eventually("seletor fechado", || !picker.is_open());
    eventually("teclado de volta", || canvas.is_in_front());
}

/// Encerrar fecha o seletor de verdade, em qualquer momento da abertura dele.
#[test]
fn encerrar_fecha_o_seletor() {
    let Some(_turn) = screen() else { return };
    let canvas = Canvas::open("Ensaio do seletor", PLACE);
    for delay in [None, Some(0), Some(20), Some(60), Some(150), Some(400)] {
        canvas.come_forward();
        let mut show = share();
        match delay {
            None => drop(Picker::appears()),
            Some(delay) => sleep(Duration::from_millis(delay)),
        }
        let closing = Instant::now();
        show.closer = None;
        let took = closing.elapsed();
        assert_eq!(show.next(), Shared::Ended(End::Cancelled));
        report(format_args!(
            "seletor: encerrar depois de {delay:?} ms levou {took:?}"
        ));
        assert!(took < Duration::from_secs(3));
        // Nem fica aberto, nem aparece depois.
        let until = Instant::now() + Duration::from_millis(700);
        while Instant::now() < until {
            assert!(frames().is_empty(), "sobrou um seletor");
            sleep(Duration::from_millis(10));
        }
    }
}

/// Com outro programa na frente, o Windows não abre o seletor. Ele espera a pessoa voltar.
#[test]
fn o_seletor_espera_a_janela_do_programa() {
    let Some(_turn) = screen() else { return };
    let canvas = Canvas::open("Ensaio do seletor", PLACE);
    canvas.come_forward();
    canvas.leave_front();
    let mut show = share();
    let until = Instant::now() + Duration::from_millis(700);
    while Instant::now() < until {
        assert!(frames().is_empty());
        sleep(Duration::from_millis(10));
    }
    canvas.come_forward();
    let picker = Picker::appears();
    show.closer = None;
    assert!(!picker.is_open());
}
