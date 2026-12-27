//! O que uma sessão pela internet recebe de fora, e o que ela conta de volta. Nada aqui mostra endereço,
//! nome ou credencial.

use std::fmt;
use std::net::Ipv6Addr;
use std::time::Duration;

/// Servidores de uma sessão pela internet.
#[derive(Clone, Default)]
pub struct Servers {
    /// Quem mostra a este computador o endereço dele na internet, como `stun:host:porta`.
    pub stun: Vec<String>,
    /// Acesso a um relay, se houver.
    pub relay: Option<RelayAccess>,
}

impl fmt::Debug for Servers {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Servers")
            .field("stun", &self.stun.len())
            .field("relay", &self.relay)
            .finish()
    }
}

/// Credencial temporária de um relay.
#[derive(Clone)]
pub struct RelayAccess {
    /// Endereços, como `turn:host:porta?transport=udp` ou `turns:host:porta?transport=tcp`.
    pub urls: Vec<String>,
    /// Usuário temporário.
    pub username: String,
    /// Senha temporária.
    pub credential: String,
    /// Quanto a credencial ainda vale. Depois disso o relay não é mais usado.
    pub valid_for: Duration,
    /// Vazão que este lado não passa.
    pub max_bits_per_second: u32,
    /// Pacotes por segundo que este lado não passa.
    pub max_packets_per_second: u32,
    /// Certificados de autoridades aceitas além das do sistema, em DER. Vêm de quem configura este computador,
    /// ou de um ensaio, e nunca do sinalizador.
    pub authorities: Vec<Vec<u8>>,
}

impl fmt::Debug for RelayAccess {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RelayAccess")
            .field("urls", &self.urls.len())
            .field("valid_for", &self.valid_for)
            .finish_non_exhaustive()
    }
}

/// Por onde a conexão pode passar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
    /// Direto, se der. O relay é a alternativa.
    Any,
    /// Só pelo relay. O outro computador não vê o endereço deste, e nenhum pacote vai direto a ele.
    RelayOnly,
}

/// Como este computador fala com o relay.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RelayTransport {
    /// Datagramas. É o melhor caminho para teclas e imagem.
    Udp,
    /// Uma conexão TCP. Um pacote perdido segura os seguintes.
    Tcp,
    /// Uma conexão TLS, para redes que só deixam passar o que parece ser da web.
    Tls,
}

/// Por onde a conexão passa de fato, olhando os dois candidatos escolhidos.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RouteKind {
    /// De um computador ao outro.
    Direct,
    /// Por um relay reservado por qualquer uma das pontas. Diz como este computador chega a ele.
    Relay(RelayTransport),
}

/// Por que um servidor não ajudou. A ordem vai do que menos explica ao que mais explica.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Trouble {
    /// O sinalizador não ofereceu nenhum.
    Absent,
    /// Nada respondeu no prazo, ou a rede barrou a saída.
    Silent,
    /// O nome dele não foi encontrado.
    Name,
    /// O endereço oferecido não é de um tipo conhecido.
    Unusable,
    /// Ele recusou por outro motivo, ou não respondeu no protocolo esperado.
    Refused,
    /// O certificado não é do nome esperado, ou não é de confiança.
    Certificate,
    /// Não cabe mais uma reserva.
    Quota,
    /// A credencial foi recusada.
    Credential,
    /// A credencial venceu no meio da sessão.
    Expired,
    /// Parou de responder no meio da sessão.
    Lost,
}

/// O que não funcionou ao abrir a sessão, ou deixou de funcionar no meio dela.
///
/// Uma sessão pode estar bem mesmo assim: sem relay, o caminho direto ainda serve. O texto só interessa
/// quando ela não abriu ou caiu.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Troubles {
    /// Com quem mostra o endereço deste computador na internet.
    pub stun: Option<Trouble>,
    /// Com o relay.
    pub relay: Option<Trouble>,
    /// A placa em uso sumiu, ou trocou de endereço.
    pub moved: bool,
    /// Por onde a sessão passava, se chegou a haver um caminho. Daí em diante, o que faltou no começo não explica
    /// mais uma queda, e um relay que não estava em uso também não.
    pub route: Option<RouteKind>,
}

impl fmt::Display for Trouble {
    /// O que houve com o relay, e o que fazer.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Absent => "O servidor não ofereceu um relay. Fale com quem administra o servidor.",
            Self::Silent => {
                "O relay não respondeu. Um firewall pode estar barrando a saída: tente outra rede."
            }
            Self::Name => {
                "O endereço do relay não foi encontrado. Confira a internet deste computador e tente de novo."
            }
            Self::Unusable => {
                "O servidor ofereceu um relay que este programa não sabe usar. Fale com quem administra o servidor."
            }
            Self::Refused => {
                "O relay recusou a reserva. Tente de novo; se continuar, fale com quem administra o servidor."
            }
            Self::Certificate => {
                "O certificado do relay não é de confiança. Esta rede pode estar interceptando a conexão: use outra."
            }
            Self::Quota => "O relay está sem lugar. Tente de novo em alguns minutos.",
            Self::Credential => "O relay recusou a credencial. Peça a sessão de novo.",
            Self::Expired => "O tempo de uso do relay acabou. Peça a sessão de novo.",
            Self::Lost => "O relay parou de responder. Peça a sessão de novo.",
        })
    }
}

impl fmt::Display for Troubles {
    /// Por que a conexão não abriu ou caiu, até onde este lado sabe.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self { moved: true, .. } => {
                "A rede deste computador mudou. Peça a sessão de novo."
            }
            Self {
                route: Some(RouteKind::Relay(_)),
                relay: Some(trouble @ (Trouble::Expired | Trouble::Lost)),
                ..
            } => return trouble.fmt(f),
            Self { route: Some(_), .. } => {
                "O outro computador parou de responder. Peça a sessão de novo."
            }
            Self {
                relay: Some(Trouble::Absent),
                stun: Some(_),
                ..
            } => "Esta rede barra a conexão direta, e o servidor não oferece um relay. Tente outra rede.",
            Self {
                relay: Some(Trouble::Absent),
                ..
            } => {
                "A conexão direta não funcionou, e o servidor não oferece um relay. Tente outra rede."
            }
            Self {
                relay: Some(trouble),
                ..
            } => return trouble.fmt(f),
            _ => "Nenhum caminho até o outro computador funciona. Tente de novo.",
        })
    }
}

/// Destino tirado de um endereço de relay.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Target {
    pub via: RelayTransport,
    pub host: String,
    pub port: u16,
}

/// Lê `turn:host[:porta][?transport=udp|tcp]` ou `turns:host[:porta][?transport=tcp]` (RFC 7065).
pub(crate) fn relay_target(url: &str) -> Option<Target> {
    let (scheme, rest) = url.split_once(':')?;
    let (place, query) = match rest.split_once('?') {
        Some((place, query)) => (place, Some(query.strip_prefix("transport=")?)),
        None => (rest, None),
    };
    let via = match (scheme, query) {
        ("turn", None | Some("udp")) => RelayTransport::Udp,
        ("turn", Some("tcp")) => RelayTransport::Tcp,
        ("turns", None | Some("tcp")) => RelayTransport::Tls,
        _ => return None,
    };
    let usual = if via == RelayTransport::Tls {
        5349
    } else {
        3478
    };
    let (host, port) = place_of(place, usual)?;
    Some(Target { via, host, port })
}

/// Lê `stun:host[:porta]` (RFC 7064).
pub(crate) fn stun_target(url: &str) -> Option<(String, u16)> {
    place_of(url.strip_prefix("stun:")?, 3478)
}

fn place_of(text: &str, usual: u16) -> Option<(String, u16)> {
    let (host, port) = if let Some(rest) = text.strip_prefix('[') {
        let (host, port) = rest.split_once(']')?;
        host.parse::<Ipv6Addr>().ok()?;
        (host, port)
    } else {
        let end = text.find(':').unwrap_or(text.len());
        let (host, port) = text.split_at(end);
        let known = |b: u8| b.is_ascii_alphanumeric() || b"-._".contains(&b);
        if !(1..=253).contains(&host.len()) || !host.bytes().all(known) {
            return None;
        }
        (host, port)
    };
    let port = match port.strip_prefix(':') {
        Some(digits) if digits.bytes().all(|b| b.is_ascii_digit()) => digits.parse().ok()?,
        None if port.is_empty() => usual,
        _ => return None,
    };
    (port != 0).then(|| (host.to_owned(), port))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(url: &str) -> Option<(RelayTransport, String, u16)> {
        relay_target(url).map(|t| (t.via, t.host, t.port))
    }

    #[test]
    fn enderecos_de_relay() {
        use RelayTransport::{Tcp, Tls, Udp};
        for (url, via, host, port) in [
            ("turn:relay.example.com", Udp, "relay.example.com", 3478),
            (
                "turn:relay.example.com:53?transport=udp",
                Udp,
                "relay.example.com",
                53,
            ),
            ("turn:192.0.2.1:80?transport=tcp", Tcp, "192.0.2.1", 80),
            (
                "turns:relay.example.com?transport=tcp",
                Tls,
                "relay.example.com",
                5349,
            ),
            ("turns:relay.example.com:443", Tls, "relay.example.com", 443),
            ("turn:[2001:db8::1]:3479", Udp, "2001:db8::1", 3479),
            ("turn:[2001:db8::1]", Udp, "2001:db8::1", 3478),
        ] {
            assert_eq!(read(url), Some((via, host.to_owned(), port)), "{url}");
        }
        for url in [
            "",
            "turn:",
            "turn::3478",
            "turn:host:",
            "turn:host:0",
            "turn:host:+1",
            "turn:host:65536",
            "turn:host?transport=sctp",
            "turn:host?tls",
            "turns:host?transport=udp",
            "turn://host",
            "turn:user@host",
            "turn:[::1",
            "turn:[host]:1",
            "turn:[::1]3478",
            "turn:a b",
            "stun:host",
            "http:host",
        ] {
            assert_eq!(read(url), None, "{url}");
        }
        assert_eq!(read(&format!("turn:{}", "a".repeat(254))), None);
    }

    #[test]
    fn enderecos_de_stun() {
        let host = |h: &str, p| Some((h.to_owned(), p));
        assert_eq!(
            stun_target("stun:s.example.com"),
            host("s.example.com", 3478)
        );
        assert_eq!(stun_target("stun:192.0.2.1:80"), host("192.0.2.1", 80));
        assert_eq!(stun_target("stuns:s.example.com"), None);
        assert_eq!(stun_target("stun:s.example.com?transport=udp"), None);
    }

    /// Nomes, usuário e senha não saem em uma mensagem de depuração, nem por engano.
    #[test]
    fn a_depuracao_nao_mostra_nada_particular() {
        let servers = Servers {
            stun: vec!["stun:segredo.example.com".into()],
            relay: Some(RelayAccess {
                urls: vec!["turn:segredo.example.com".into()],
                username: "segredo".into(),
                credential: "segredo".into(),
                valid_for: Duration::from_secs(60),
                max_bits_per_second: 1,
                max_packets_per_second: 1,
                authorities: vec![b"segredo".to_vec()],
            }),
        };
        let text = format!("{servers:?}");
        assert!(!text.contains("segredo") && !text.contains("115"), "{text}");
        assert!(
            text.contains("stun: 1") && text.contains("urls: 1"),
            "{text}"
        );
    }

    /// Toda falha diz o que houve e o que fazer, em duas frases. A mais próxima da causa é a que aparece.
    #[test]
    fn cada_falha_diz_o_que_fazer() {
        use Trouble::*;
        let explains = |text: String| {
            let sentences = text.matches(['.', ':', ';']).count();
            assert!(text.ends_with('.') && sentences >= 2, "{text}");
            text
        };
        let all = [
            Absent,
            Silent,
            Name,
            Unusable,
            Refused,
            Certificate,
            Quota,
            Credential,
            Expired,
            Lost,
        ];
        let mut texts: Vec<_> = all.iter().map(|t| explains(t.to_string())).collect();

        let mut troubles = Troubles::default();
        texts.push(explains(troubles.to_string()));
        troubles.relay = Some(Quota);
        assert_eq!(troubles.to_string(), Quota.to_string());
        troubles.relay = Some(Absent);
        texts.push(explains(troubles.to_string()));
        troubles.stun = Some(Silent);
        texts.push(explains(troubles.to_string()));
        // Uma sessão que abriu sem relay e caiu depois não caiu por falta dele.
        troubles.route = Some(RouteKind::Direct);
        texts.push(explains(troubles.to_string()));
        troubles.relay = Some(Lost);
        assert_ne!(troubles.to_string(), Lost.to_string());
        troubles.route = Some(RouteKind::Relay(RelayTransport::Udp));
        assert_eq!(troubles.to_string(), Lost.to_string());
        troubles.moved = true;
        texts.push(explains(troubles.to_string()));

        let count = texts.len();
        texts.sort_unstable();
        texts.dedup();
        assert_eq!(texts.len(), count, "dois casos com o mesmo texto");
    }
}
