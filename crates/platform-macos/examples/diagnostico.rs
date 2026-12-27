//! Mostra o diagnóstico deste processo. Só consulta: não abre diálogo nem muda nada.

#[cfg(target_os = "macos")]
fn main() {
    let diagnosis = kkvm_platform_macos::diagnosis();
    println!("sessão: {:?}", diagnosis.session());
    for function in kkvm_platform::Function::ALL {
        let c = diagnosis.check(function);
        println!("{function:?}: {:?} {:?}", c.availability, c.backend);
        for limitation in &c.limitations {
            println!("  - {}", limitation.describe());
        }
        if let Some(help) = c.help {
            println!("  {help}");
        }
    }
}

#[cfg(not(target_os = "macos"))]
fn main() {
    println!("Este exemplo só roda no macOS.");
}
