//! Ensaios do adaptador com o sistema de verdade.
//!
//! ```text
//! cargo build -p kkvm-lab-window
//! cargo run -p kkvm-platform-macos --example ensaio -- todos
//! ```
//!
//! Mexem no teclado, no mouse e no cursor deste computador por alguns segundos, com a janela de
//! ensaio em primeiro plano, e desistem se ela sair de lá. Cada um termina sozinho em 25 s. Não rode
//! em um computador que alguém esteja usando. `editor` fica fora de `todos` porque usa o TextEdit.
//!
//! O teclado e o mouse são simulados no nível físico do sistema (`IOHIDPostEvent`), abaixo de
//! qualquer programa. Isso não prova nada sobre aparelhos reais: para eles existe `pessoa`, que pede
//! a alguém para apertar a tecla de saída, usar o controle e sair.

#[cfg(target_os = "macos")]
mod cenarios;
#[cfg(target_os = "macos")]
mod editor;
#[cfg(target_os = "macos")]
mod fisico;
#[cfg(target_os = "macos")]
mod janela;
#[cfg(target_os = "macos")]
mod provisorio;

fn main() {
    #[cfg(target_os = "macos")]
    cenarios::main();
    #[cfg(not(target_os = "macos"))]
    println!("Estes ensaios só existem no macOS.");
}
