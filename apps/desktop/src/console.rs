//! Saída de texto dos subcomandos.

/// No Windows, um programa com janela não herda o console de quem o chamou. Liga a saída a ele, se houver.
pub fn attach() {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
        // SAFETY: não recebe ponteiros. Falha, sem efeito, se não houver console ou já houver um ligado.
        unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
    }
}
