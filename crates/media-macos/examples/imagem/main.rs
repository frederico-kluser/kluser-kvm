//! A imagem da tela com o macOS de verdade, só pela API pública. Mostra e assiste neste computador, sem rede.
//!
//! ```text
//! cargo run --release -p kkvm-media-macos --example imagem -- cena 20
//! ```
//!
//! Cada ensaio abre o seletor do sistema e espera uma escolha. Só aparecem contagens e percentis: nenhuma
//! imagem é guardada ou mostrada.
//!
//! - `tela <segundos>`: mede a tela como ela está.
//! - `cena <segundos>`: cobre a tela com uma cena que não para de mudar e confere cada imagem que chega. No
//!   fim, a rede de mentira para por 2 s e depois perde um quadro. Deixe o ponteiro na barra de menus.
//! - `repetir <vezes>`: abre e fecha, e conta o que sobrou. Pede uma escolha a cada vez.
//! - `trocar`: pede outra escolha antes de encerrar a primeira captura.
//! - `desistir`: encerra com o seletor aberto. O que for escolhido nele depois não pode ser capturado.

#[cfg(target_os = "macos")]
mod cena;
#[cfg(target_os = "macos")]
#[path = "../../tests/comum/mod.rs"]
mod comum;
#[cfg(target_os = "macos")]
mod ensaio;

fn main() {
    #[cfg(target_os = "macos")]
    ensaio::main();
    #[cfg(not(target_os = "macos"))]
    println!("Estes ensaios só existem no macOS.");
}
