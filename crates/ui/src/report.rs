//! Diagnóstico em texto, para colar em um pedido de ajuda.

use std::fmt::Write;

use kkvm_engine::Snapshot;
use kkvm_net::Kind;
use kkvm_platform::SessionKind;

use crate::text;

/// Versão do produto.
pub fn version() -> &'static str {
    include_str!("../../../version.txt").trim()
}

/// O que este computador consegue fazer. Não inclui nomes, endereços nem chaves.
pub fn report(view: &Snapshot) -> String {
    let mut report = String::new();
    // Escrever em um texto não falha.
    let _ = fill(&mut report, view);
    report
}

fn fill(out: &mut String, view: &Snapshot) -> std::fmt::Result {
    use std::env::consts::{ARCH, OS};
    writeln!(out, "Kluser KVM {} ({OS} {ARCH})", version())?;
    let count = |kind| view.interfaces.iter().filter(|i| i.kind == kind).count();
    writeln!(
        out,
        "Redes: {} por cabo, {} por Wi-Fi, {} virtuais",
        count(Kind::Wired),
        count(Kind::WiFi),
        count(Kind::Virtual)
    )?;
    let yes = |can| if can { "sim" } else { "não" };
    if view.video_checked {
        writeln!(
            out,
            "Imagem da tela: mostra a daqui, {}; abre a de outro, {}",
            yes(view.can_show),
            yes(view.can_watch)
        )?;
    } else {
        writeln!(out, "Consultando os formatos de vídeo.")?;
    }
    let Some(abilities) = &view.abilities else {
        return out.write_str("O sistema ainda não respondeu às consultas de permissão.\n");
    };
    let session = match abilities.session {
        SessionKind::MacAqua => "macOS",
        SessionKind::WindowsDesktop => "área de trabalho do Windows",
        SessionKind::Wayland => "Wayland",
        SessionKind::X11 => "X11",
        SessionKind::None => "nenhuma",
    };
    writeln!(out, "Sessão gráfica: {session}")?;
    for ability in &abilities.list {
        let name = text::function(ability.function);
        write!(out, "{name}: {}", text::availability(ability.availability))?;
        if let Some(backend) = ability.backend {
            write!(out, " [{backend:?}]")?;
        }
        out.write_char('\n')?;
        for limitation in &ability.limitations {
            writeln!(out, "  - {}", limitation.describe())?;
        }
    }
    Ok(())
}
