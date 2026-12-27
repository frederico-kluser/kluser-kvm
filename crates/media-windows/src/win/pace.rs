//! O ritmo de quem mostra a tela.

use windows::Win32::Media::{timeBeginPeriod, timeEndPeriod};
use windows::Win32::System::Threading::{
    GetCurrentProcess, PROCESS_POWER_THROTTLING_CURRENT_VERSION,
    PROCESS_POWER_THROTTLING_EXECUTION_SPEED, PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION,
    PROCESS_POWER_THROTTLING_STATE, ProcessPowerThrottling, SetProcessInformation,
};

/// Enquanto existe, as esperas deste programa são precisas. Pelo relógio comum do Windows elas acabam de 16 em
/// 16 ms, que é o tempo de um quadro, e a imagem andaria aos trancos.
pub struct Pace;

impl Pace {
    pub fn keep() -> Self {
        hurry(
            PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION
                | PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
        );
        // SAFETY: só muda o relógio deste programa, até o `drop`.
        unsafe { timeBeginPeriod(1) };
        Self
    }
}

impl Drop for Pace {
    fn drop(&mut self) {
        // SAFETY: desfaz o pedido de `keep`.
        unsafe { timeEndPeriod(1) };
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
