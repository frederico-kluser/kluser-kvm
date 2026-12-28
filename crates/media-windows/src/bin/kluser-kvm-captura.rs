//! Auxiliar descartável do seletor e do compartilhamento no Windows.
use std::process::ExitCode;

fn main() -> ExitCode {
    #[cfg(windows)]
    {
        std::panic::set_hook(Box::new(|_| {}));
        if kkvm_media_windows::capture_process() {
            return ExitCode::SUCCESS;
        }
    }
    ExitCode::FAILURE
}
