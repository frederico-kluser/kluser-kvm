//! O seletor de verdade, aberto pelo contrato e respondido pela acessibilidade, como um leitor de tela faria.

use kkvm_media::{Area, End, Format, Shared, Studio};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::UI::Accessibility::{
    CUIAutomation8, IUIAutomation, IUIAutomation2, IUIAutomationElement,
    IUIAutomationExpandCollapsePattern, IUIAutomationInvokePattern,
    IUIAutomationSelectionItemPattern, TreeScope_Descendants, UIA_ExpandCollapsePatternId,
    UIA_InvokePatternId, UIA_ListItemControlTypeId, UIA_SelectionItemPatternId,
};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};
use windows::core::Interface;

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
pub struct Picker {
    automation: IUIAutomation,
}

/// O que a pessoa pode escolher no filtro do alto.
#[derive(Clone, Copy)]
pub enum Kind {
    Window,
    Monitor,
}

impl Picker {
    /// Espera ele aparecer, mesmo que ainda vazio.
    fn appears() -> Self {
        let opening = eventually("seletor aberto", || !frames().is_empty());
        report(format_args!("seletor: aparece em {opening:?}"));
        Self {
            automation: automation().expect("acessibilidade"),
        }
    }

    /// Espera ele ter o que responder. `false` se isso não acontece.
    fn fills(&self) -> bool {
        let since = Instant::now();
        while self.button("CancelButton").is_none() {
            if since.elapsed() > Duration::from_secs(4) {
                return false;
            }
            sleep(Duration::from_millis(5));
        }
        true
    }

    fn is_open(&self) -> bool {
        !frames().is_empty()
    }

    /// O que há no seletor agora: tipo, classe, nome e identificador de cada parte.
    fn parts(&self) -> Vec<(i32, [String; 3], IUIAutomationElement)> {
        // SAFETY: só perguntas, a objetos vivos.
        let all = || unsafe {
            let frame = frames().first().copied().unwrap_or_default();
            let root = self.automation.ElementFromHandle(frame)?;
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
    pub fn choose(&self, kind: Kind, name: &str) {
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

/// Com prazos curtos: enquanto o seletor se monta, uma pergunta a ele pode não ter resposta, e basta repeti-la.
fn automation() -> windows::core::Result<IUIAutomation> {
    const LIMIT_MS: u32 = 1_000;
    // SAFETY: só cria o objeto e ajusta os prazos dele.
    unsafe {
        let new: IUIAutomation2 = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
        new.SetConnectionTimeout(LIMIT_MS)?;
        new.SetTransactionTimeout(LIMIT_MS)?;
        new.cast()
    }
}

/// Fecha uma moldura, como a pessoa faria pelo X.
fn close(frame: HWND) {
    // SAFETY: só põe uma mensagem na fila dela.
    let _ = unsafe { PostMessageW(Some(frame), WM_CLOSE, WPARAM(0), LPARAM(0)) };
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

/// Pede para mostrar a tela, e espera o seletor. Se ele vem vazio, acaba como uma desistência, e a pessoa pede de novo.
fn ask(canvas: &Canvas) -> (Show, Picker) {
    for _ in 0..5 {
        canvas.come_forward();
        let show = share();
        let picker = Picker::appears();
        if picker.fills() {
            return (show, picker);
        }
        report(format_args!("seletor: veio vazio"));
        frames().into_iter().for_each(close);
        assert_eq!(show.next(), Shared::Ended(End::Cancelled));
        eventually("seletor fechado", || !picker.is_open());
    }
    panic!("nenhum seletor se encheu");
}

/// Nenhum seletor aparece por conta própria.
#[track_caller]
fn nothing_opens() {
    let since = Instant::now();
    while since.elapsed() < Duration::from_millis(700) {
        let later = since.elapsed();
        assert!(frames().is_empty(), "um seletor {later:?} depois");
        sleep(Duration::from_millis(10));
    }
}

/// A pessoa escolhe o monitor: o lugar dele chega ao motor, e a imagem é a dele.
#[test]
fn escolher_o_monitor() {
    let Some(_turn) = screen() else { return };
    let (item, area) = monitor();
    let name = item.DisplayName().expect("nome").to_string_lossy();
    let canvas = Canvas::open("Ensaio do seletor", PLACE);
    canvas.show(1);
    let (mut show, picker) = ask(&canvas);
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
    let (mut show, picker) = ask(&canvas);
    picker.choose(Kind::Window, "Ensaio do seletor");
    assert_eq!(show.next(), Shared::Chosen(None));
    show.sharing.begin();
    show.wait_for(9);
    drop(canvas);
    assert_eq!(show.after_frames(), Shared::Ended(End::SourceGone));
}

/// Desistir, no botão ou no X, não é uma falha. O teclado volta para a janela que o tinha, e nada se abre de novo.
#[test]
fn desistir() {
    let Some(_turn) = screen() else { return };
    let canvas = Canvas::open("Ensaio do seletor", PLACE);
    let button = |picker: &Picker| picker.press("CancelButton");
    let corner = |_: &Picker| frames().into_iter().for_each(close);
    for give_up in [button as fn(&Picker), corner] {
        let (show, picker) = ask(&canvas);
        give_up(&picker);
        assert_eq!(show.next(), Shared::Ended(End::Cancelled));
        eventually("seletor fechado", || !picker.is_open());
        eventually("teclado de volta", || canvas.is_in_front());
        nothing_opens();
    }
}

/// A ativação automática do Windows às vezes já devolveu a frente ao
/// painel. Force o outro caso com duas janelas separadas da bancada.
#[test]
fn devolver_o_teclado_so_quando_a_dona_esta_na_frente() {
    let Some(_turn) = screen() else { return };
    let panel = Canvas::open("Janela do painel", PLACE);
    let owner = Canvas::open("Janela do auxiliar", PLACE);
    let other = Canvas::open("Outra janela", PLACE);
    let give_back = || {
        crate::win::picker::give_back(owner.window(), panel.window(), std::process::id(), || false)
    };
    owner.come_forward();
    eventually("auxiliar na frente", || owner.is_in_front());
    give_back();
    eventually("teclado do painel", || panel.is_in_front());

    other.come_forward();
    eventually("outra janela na frente", || other.is_in_front());
    give_back();
    assert!(
        other.is_in_front(),
        "o programa tomou o teclado de outra janela"
    );
}

/// Encerrar fecha o seletor de verdade, em qualquer momento da abertura dele.
#[test]
fn encerrar_fecha_o_seletor() {
    let Some(_turn) = screen() else { return };
    let canvas = Canvas::open("Ensaio do seletor", PLACE);
    for delay in [None, Some(0), Some(20), Some(60), Some(150), Some(400)] {
        let mut show = match delay {
            None => ask(&canvas).0,
            Some(delay) => {
                canvas.come_forward();
                let show = share();
                sleep(Duration::from_millis(delay));
                show
            }
        };
        let closing = Instant::now();
        show.closer = None;
        let took = closing.elapsed();
        assert_eq!(show.next(), Shared::Ended(End::Cancelled));
        report(format_args!(
            "seletor: encerrar depois de {delay:?} ms levou {took:?}"
        ));
        assert!(took < Duration::from_secs(3));
        nothing_opens();
    }
}

/// Com outro programa na frente, o Windows não abre o seletor. Ele espera a pessoa voltar.
#[test]
fn o_seletor_espera_a_janela_do_programa() {
    let Some(_turn) = screen() else { return };
    let canvas = Canvas::open("Ensaio do seletor", PLACE);
    canvas.come_forward();
    let process = std::process::id();
    assert_eq!(crate::win::picker::in_front(process), Some(canvas.window()));
    canvas.leave_front();
    assert!(crate::win::picker::in_front(process).is_none());
    let mut show = share();
    nothing_opens();
    canvas.come_forward();
    let picker = Picker::appears();
    show.closer = None;
    assert!(!picker.is_open());
}

/// O sistema fecha o pipe quando o painel morre. Simular a perda do canal
/// sem enviar nenhuma ordem final, com o seletor ainda à vista.
#[test]
fn o_seletor_fecha_se_o_painel_some() {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    use windows::Win32::System::Threading::CREATE_NO_WINDOW;

    let Some(_turn) = screen() else { return };
    let canvas = Canvas::open("Ensaio do seletor", PLACE);
    canvas.come_forward();
    let previous = frames();
    let mut helper = Command::new(crate::win::process::program().expect("auxiliar"))
        .arg("mostrar")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW.0)
        .spawn()
        .expect("abrir o auxiliar");
    // SAFETY: como no painel, só o processo que acabamos de iniciar.
    let _ =
        unsafe { windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(helper.id()) };
    let mut pipe = helper.stdin.take().unwrap();
    crate::pipe::hello(&mut pipe, std::process::id()).unwrap();
    let picker = Picker::appears();
    let start = Instant::now();
    drop(pipe);
    let finished = eventually("fim do auxiliar", || helper.try_wait().unwrap().is_some());
    let status = helper.wait().expect("auxiliar encerrado");
    if !status.success() {
        // O Explorer pode conservar a janela depois da morte do auxiliar.
        // Retire apenas a que o ensaio abriu e mantenha a falha visível.
        for frame in frames().into_iter().filter(|f| !previous.contains(f)) {
            close(frame);
        }
        eventually("limpeza do seletor", || !picker.is_open());
        panic!("o vigia precisou intervir");
    }
    assert!(finished < Duration::from_secs(3));
    eventually("seletor fechado", || !picker.is_open());
    report(format_args!(
        "canal interrompido, fechamento em {:?}",
        start.elapsed()
    ));
    nothing_opens();
}
