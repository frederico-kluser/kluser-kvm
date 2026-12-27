//! Mostra o diagnóstico deste processo. Só consulta: não abre diálogo nem muda nada.

fn main() {
    std::process::exit(kkvm_platform_macos::run(|platform| {
        let diagnosis = platform.diagnosis();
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
        0
    }));
}
