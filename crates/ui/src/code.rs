//! Código de localização na LAN. É um endereço com dígito de conferência,
//! nunca uma senha. A identidade continua sendo conferida no pareamento.

use std::net::{Ipv4Addr, SocketAddr};

use kkvm_lan_signaling::PORT;

// Intervalos sem sobreposição. Fora das redes privadas, use as opções de rede.
const RANGES: [(Ipv4Addr, u32, u32); 5] = [
    (Ipv4Addr::new(10, 0, 0, 0), 10000000, 1 << 24),
    (Ipv4Addr::new(172, 16, 0, 0), 30000000, 1 << 20),
    (Ipv4Addr::new(192, 168, 0, 0), 40000000, 1 << 16),
    (Ipv4Addr::new(169, 254, 0, 0), 50000000, 1 << 16),
    (Ipv4Addr::LOCALHOST, 60000000, 1),
];

/// Em uma porta alternativa, o código inclui mais dois grupos.
pub(crate) fn format(address: &SocketAddr) -> Option<String> {
    let SocketAddr::V4(address) = address else {
        return None;
    };
    let n = RANGES.iter().find_map(|(base, offset, len)| {
        let delta = address.ip().to_bits().checked_sub(base.to_bits())?;
        (delta < *len).then(|| offset + delta)
    })?;
    let digits = if address.port() == PORT {
        n.to_string()
    } else {
        format!("{n}{:06}", address.port())
    };
    let raw = format!("{digits}{}", check(&digits));
    Some(
        (0..raw.len())
            .step_by(3)
            .map(|start| &raw[start..start + 3])
            .collect::<Vec<_>>()
            .join(" "),
    )
}

fn check(text: &str) -> u32 {
    text.bytes()
        .enumerate()
        .map(|(i, byte)| {
            let n = u32::from(byte - b'0');
            if i % 2 == 0 {
                n
            } else {
                2 * n % 10 + 2 * n / 10
            }
        })
        .sum::<u32>()
        % 10
}

pub(crate) fn parse(text: &str) -> Option<SocketAddr> {
    let raw: String = text
        .chars()
        .filter(|ch| !ch.is_whitespace() && *ch != '-')
        .collect();
    if !matches!(raw.len(), 9 | 15) || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let (body, digit) = raw.split_at(raw.len() - 1);
    if Some(check(body)) != digit.parse().ok() {
        return None;
    }
    let n = body[..8].parse::<u32>().ok()?;
    let port = if body.len() == 8 {
        PORT
    } else {
        body[8..].parse().ok()?
    };
    if port < 1024 {
        return None;
    }
    RANGES.iter().find_map(|(base, offset, len)| {
        let delta = n.checked_sub(*offset)?;
        (delta < *len)
            .then(|| SocketAddr::from((Ipv4Addr::from_bits(base.to_bits() + delta), port)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codigo_agrupado_ou_colado_chega_a_mesma_porta() {
        for (base, _, len) in RANGES {
            for delta in [0, len - 1] {
                for port in [PORT, 54123] {
                    let address =
                        SocketAddr::from((Ipv4Addr::from_bits(base.to_bits() + delta), port));
                    let code = format(&address).unwrap();
                    assert_eq!(parse(&code), Some(address));
                    assert_eq!(parse(&code.replace(' ', "")), Some(address));
                    assert_eq!(parse(&code.replace(' ', "-")), Some(address));
                    for (i, ch) in code.char_indices().filter(|(_, ch)| ch.is_ascii_digit()) {
                        let mut wrong = code.clone();
                        wrong.replace_range(i..i + 1, if ch == '7' { "3" } else { "7" });
                        assert!(parse(&wrong).is_none());
                    }
                }
            }
        }
        assert!(format(&SocketAddr::from(([192, 0, 2, 1], PORT))).is_none());
        for invalid in ["", "123", "abc123456", "10000000０", "000000000"] {
            assert!(parse(invalid).is_none());
        }
    }
}
