//! Imagem da tela no Linux.
//!
//! O GStreamer, o portal e o PipeWire ficam em outro processo, o `kluser-kvm-imagem`, instalado ao lado do
//! programa da janela. Aqui está só a conversa com ele. Assim um codificador que trava ou cai leva junto a
//! imagem, e não a janela, e quem não tem o GStreamer instalado usa o resto do programa.
//!
//! Há um processo por imagem. Derrubá-lo é o que fecha o seletor do sistema ou a captura: o portal encerra a
//! sessão de quem some do barramento, mesmo que o processo estivesse ocupado.

#[cfg(any(target_os = "linux", test))]
mod missing;
pub mod protocol;
pub mod slots;
#[cfg(target_os = "linux")]
mod system;

#[cfg(target_os = "linux")]
pub use system::{Linux, Setup, clock, missing, studio};
