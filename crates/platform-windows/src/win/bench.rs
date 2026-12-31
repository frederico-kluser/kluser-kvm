//! Relógios para a bancada de processos simulados. Nenhum dispositivo é aberto.
use std::{io, time::Duration};

use windows_sys::Win32::Foundation::FILETIME;
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentThread, GetProcessTimes, GetThreadTimes,
};

/// Pede o mesmo período da captura real durante a sessão simulada.
pub fn request_period() -> Option<impl Drop> {
    super::Clock::request()
}

/// Tempo acumulado em modo usuário e no núcleo, do processo e da thread que chama.
pub fn cpu_times() -> io::Result<(Duration, Duration)> {
    let mut start = FILETIME::default();
    let mut end = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    // SAFETY: os pseudoidentificadores valem nesta chamada e os quatro destinos
    // são distintos, graváveis e têm o tipo e o alinhamento exigidos.
    unsafe {
        if GetProcessTimes(
            GetCurrentProcess(),
            &mut start,
            &mut end,
            &mut kernel,
            &mut user,
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        let process = duration(kernel) + duration(user);
        if GetThreadTimes(
            GetCurrentThread(),
            &mut start,
            &mut end,
            &mut kernel,
            &mut user,
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok((process, duration(kernel) + duration(user)))
    }
}

/// O Windows conta intervalos de 100 ns, com a parte alta em outro campo.
fn duration(value: FILETIME) -> Duration {
    let ticks = u64::from(value.dwHighDateTime) << 32 | u64::from(value.dwLowDateTime);
    Duration::from_secs(ticks / 10_000_000) + Duration::from_nanos(ticks % 10_000_000 * 100)
}

#[test]
fn soma_as_duas_partes_do_tempo_sem_arredondar_segundos() {
    assert_eq!(
        duration(FILETIME {
            dwLowDateTime: 7,
            dwHighDateTime: 1
        }),
        Duration::new(429, 496_730_300)
    );
}
