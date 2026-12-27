//! O que quem mostra a tela pede ao Windows enquanto a mostra: ritmo, e a tela acesa.

use std::marker::PhantomData;

use windows::Win32::Media::{timeBeginPeriod, timeEndPeriod};
use windows::Win32::System::Power::{
    ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, SetThreadExecutionState,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, PROCESS_POWER_THROTTLING_CURRENT_VERSION,
    PROCESS_POWER_THROTTLING_EXECUTION_SPEED, PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION,
    PROCESS_POWER_THROTTLING_STATE, ProcessPowerThrottling, SetProcessInformation,
};

/// Enquanto existe, as esperas deste programa são precisas. Pelo relógio comum do Windows elas acabam de 16 em
/// 16 ms, que é o tempo de um quadro, e a imagem andaria aos trancos.
///
/// A tela também não se apaga por falta de uso: quem só assiste de outro computador não mexe no mouse deste.
pub struct Pace {
    timer: bool,
    thread: PhantomData<*const ()>,
}

impl Pace {
    pub fn keep() -> Self {
        hurry(
            PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION
                | PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
        );
        // SAFETY: só mudam o relógio deste programa e os pedidos desta thread, até o `drop`.
        unsafe {
            let timer = timeBeginPeriod(1) == 0;
            SetThreadExecutionState(ES_CONTINUOUS | ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED);
            Self {
                timer,
                thread: PhantomData,
            }
        }
    }
}

impl Drop for Pace {
    fn drop(&mut self) {
        // SAFETY: desfaz os pedidos de `keep`, na mesma thread, porque isto não muda de thread.
        unsafe {
            SetThreadExecutionState(ES_CONTINUOUS);
            if self.timer {
                timeEndPeriod(1);
            }
        }
        hurry(0);
    }
}

/// Proíbe as economias `which`, e deixa as outras com o sistema. Quem mostra a tela costuma estar com a janela deste
/// programa minimizada ou coberta, e aí o Windows 11 ignora o relógio pedido e, na bateria, desacelera o programa.
fn hurry(which: u32) {
    let state = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: which,
        StateMask: 0,
    };
    // SAFETY: a chamada só lê a estrutura, do tamanho dito. Um Windows que não a conhece devolve erro.
    let _ = unsafe {
        SetProcessInformation(
            GetCurrentProcess(),
            ProcessPowerThrottling,
            (&raw const state).cast(),
            size_of_val(&state) as u32,
        )
    };
}
