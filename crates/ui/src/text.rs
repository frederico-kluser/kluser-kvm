//! Nomes e textos curtos.

use std::net::{IpAddr, SocketAddr};
use std::time::{Duration, Instant};

use kkvm_lan_signaling::PORT;
use kkvm_net::{Interface, Kind};
use kkvm_platform::{Availability, Function, KeyUsage, Missing};

/// Nome da tecla, como está escrito nela.
pub(crate) fn key_name(key: KeyUsage) -> String {
    match key.usage {
        n @ 0x3A..=0x45 => format!("F{}", n - 0x39),
        0x47 => "Scroll Lock".into(),
        0x48 => "Pause".into(),
        _ => "a tecla de saída".into(),
    }
}

/// A mesma tecla, como a janela a recebe.
pub(crate) fn window_key(key: KeyUsage) -> Option<egui::Key> {
    use egui::Key;
    Some(match key.usage {
        0x3F => Key::F6,
        0x40 => Key::F7,
        0x41 => Key::F8,
        0x42 => Key::F9,
        0x43 => Key::F10,
        0x44 => Key::F11,
        0x45 => Key::F12,
        0x47 => Key::ScrollLock,
        0x48 => Key::Pause,
        _ => return None,
    })
}

/// Lê um endereço digitado. Sem porta, vale a padrão.
pub fn parse_address(text: &str) -> Option<SocketAddr> {
    let text = text.trim();
    text.parse().ok().or_else(|| {
        let ip: IpAddr = text.trim_matches(['[', ']']).parse().ok()?;
        Some(SocketAddr::new(ip, PORT))
    })
}

/// Minutos e segundos.
pub(crate) fn clock(time: Duration) -> String {
    let seconds = time.as_secs();
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

/// Quanto falta. Chega a zero só quando acabou.
pub(crate) fn left(until: Instant) -> String {
    clock(until.saturating_duration_since(Instant::now()) + Duration::from_millis(999))
}

/// Medida da conexão, em milissegundos inteiros. Um valor menor que 1 não vira zero.
pub(crate) fn round_trip(rtt: Duration) -> String {
    match rtt.as_millis() {
        0 => "ida e volta em menos de 1 ms".into(),
        ms => format!("ida e volta em {ms} ms"),
    }
}

pub(crate) fn network(interface: &Interface) -> String {
    let kind = match interface.kind {
        Kind::Wired => "cabo",
        Kind::WiFi => "Wi-Fi",
        Kind::Virtual => "virtual",
        Kind::Loopback => "ensaio",
    };
    match interface.subnets.first() {
        Some(subnet) => format!("{} ({kind}, {})", interface.label, subnet.address),
        None => format!("{} ({kind})", interface.label),
    }
}

pub(crate) fn function(function: Function) -> &'static str {
    match function {
        Function::Control => "Controlar outro computador",
        Function::Receive => "Receber teclado e mouse",
        Function::ShareScreen => "Compartilhar a tela",
        Function::Discover => "Aparecer na rede local",
    }
}

pub(crate) fn availability(availability: Availability) -> &'static str {
    match availability {
        Availability::Granted => "Pronto",
        Availability::Unverified => "O sistema não confirma",
        Availability::NotRequested => "O sistema ainda não perguntou",
        Availability::Denied => "Negado no sistema",
        Availability::Revoked => "A permissão foi retirada",
        Availability::Unavailable(missing) => match missing {
            Missing::GraphicalSession => "Não há sessão gráfica",
            Missing::PortalInterface => "Este ambiente gráfico não oferece o recurso",
            Missing::PortalVersion => "O portal deste ambiente gráfico é antigo demais",
            Missing::X11Extension => "Falta uma extensão do servidor X11",
            Missing::SystemVersion => "Esta versão do sistema não tem o recurso",
            Missing::NotBuilt => "Esta versão do programa não inclui o recurso",
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enderecos_digitados() {
        let read = |text| parse_address(text).map(|a| a.to_string());
        assert_eq!(read(" 192.0.2.7 ").as_deref(), Some("192.0.2.7:19446"));
        assert_eq!(read("192.0.2.7:4000").as_deref(), Some("192.0.2.7:4000"));
        assert_eq!(read("2001:db8::7").as_deref(), Some("[2001:db8::7]:19446"));
        assert_eq!(read("[2001:db8::7]:1").as_deref(), Some("[2001:db8::7]:1"));
        for bad in ["", "sala", "192.0.2", "192.0.2.7:70000", "kvm.example.com"] {
            assert_eq!(read(bad), None, "{bad}");
        }
    }

    #[test]
    fn toda_tecla_de_saida_tem_nome_e_equivalente_na_janela() {
        for key in kkvm_engine::EXIT_KEYS {
            assert_ne!(key_name(key), "a tecla de saída");
            assert!(window_key(key).is_some(), "{}", key_name(key));
        }
    }

    #[test]
    fn o_tempo_que_falta() {
        let now = Instant::now();
        assert_eq!(left(now), "0:00");
        assert_eq!(left(now + Duration::from_secs(120)), "2:00");
    }
}
