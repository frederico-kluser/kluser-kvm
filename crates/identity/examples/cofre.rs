//! Ensaio do cofre real do sistema, com uma entrada própria que é apagada no fim.
//!
//! cargo run -p kkvm-identity --features os-vault --example cofre

use kkvm_identity::{Identity, OsVault, Vault};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let vault = OsVault::open("Kluser KVM (ensaio)")?;
    vault.delete()?;
    let first = Identity::load_or_create(&vault)?;
    let again = Identity::load_or_create(&OsVault::open("Kluser KVM (ensaio)")?)?;
    assert_eq!(first.id(), again.id(), "a identidade precisa sobreviver");
    let rotated = Identity::rotate(&vault)?;
    assert_ne!(first.id(), rotated.id(), "a rotação precisa trocar a chave");
    vault.delete()?;
    assert!(vault.load()?.is_none(), "a remoção precisa apagar");
    println!("cofre do sistema: gravou, releu, trocou e apagou");
    Ok(())
}
