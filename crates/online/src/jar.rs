//! Cookies da borda. Ficam só em memória, e quem os guarda só fala com uma origem.

use std::collections::BTreeMap;
use std::time::SystemTime;

/// Uma porta de entrada usa um ou dois.
const MAX_COOKIES: usize = 16;
const MAX_LENGTH: usize = 4096;

/// Pote de cookies de um perfil.
#[derive(Default)]
pub struct Jar(BTreeMap<String, String>);

impl Jar {
    /// Aplica um cabeçalho `Set-Cookie`. O que não estiver no formato é ignorado.
    pub fn store(&mut self, header: &str, now: SystemTime) {
        let mut parts = header.split(';').map(|part| {
            let (name, value) = part.split_once('=').unwrap_or((part, ""));
            (name.trim(), value.trim())
        });
        let Some((name, value)) = parts.next() else {
            return;
        };
        let clean = |text: &str| text.bytes().all(|b| b.is_ascii_graphic() && b != b',');
        if name.is_empty() || !clean(name) || !clean(value) || header.len() > MAX_LENGTH {
            return;
        }
        let (mut by_age, mut by_date) = (None, None);
        for (attribute, value) in parts {
            if attribute.eq_ignore_ascii_case("max-age") {
                by_age = value.parse::<i64>().ok().map(|age| age <= 0);
            } else if attribute.eq_ignore_ascii_case("expires") {
                by_date = httpdate::parse_http_date(value).ok().map(|at| at <= now);
            }
        }
        // Quando os dois aparecem, vale a idade (RFC 6265, seção 5.3).
        if by_age.or(by_date) == Some(true) {
            self.0.remove(name);
        } else if self.0.len() < MAX_COOKIES || self.0.contains_key(name) {
            self.0.insert(name.to_owned(), value.to_owned());
        }
    }

    /// Valor do cabeçalho `Cookie`, se houver algum.
    pub fn header(&self) -> Option<String> {
        let pairs: Vec<_> = self.0.iter().map(|(n, v)| format!("{n}={v}")).collect();
        (!pairs.is_empty()).then(|| pairs.join("; "))
    }

    /// Tira um cookie do pote.
    pub fn take(&mut self, name: &str) -> Option<String> {
        self.0.remove(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, UNIX_EPOCH};

    fn jar(headers: &[&str]) -> Jar {
        let mut jar = Jar::default();
        let now = UNIX_EPOCH + Duration::from_secs(1_800_000_000);
        headers.iter().for_each(|header| jar.store(header, now));
        jar
    }

    #[test]
    fn guarda_troca_e_devolve() {
        let mut jar = jar(&[
            "porta=abc=; Path=/; HttpOnly; SameSite=Strict; Secure; Max-Age=43200",
            "outro=1",
            "porta=xyz; Path=/",
        ]);
        assert_eq!(jar.header().as_deref(), Some("outro=1; porta=xyz"));
        assert_eq!(jar.take("porta").as_deref(), Some("xyz"));
        assert_eq!(jar.take("porta"), None);
        assert_eq!(jar.header().as_deref(), Some("outro=1"));
    }

    #[test]
    fn a_borda_pode_apagar() {
        let past = "Expires=Thu, 01 Jan 1970 00:00:00 GMT";
        for gone in [
            "porta=; Max-Age=0",
            "porta=; max-age=-1",
            &format!("porta=; {past}"),
        ] {
            assert_eq!(jar(&["porta=abc", gone]).header(), None, "{gone}");
        }
        // Com os dois, a idade decide.
        let kept = format!("porta=abc; {past}; Max-Age=60");
        assert_eq!(jar(&[&kept]).header().as_deref(), Some("porta=abc"));
    }

    #[test]
    fn nada_que_quebre_um_cabecalho_entra() {
        let long = format!("porta={}", "a".repeat(MAX_LENGTH));
        for header in [
            "",
            ";",
            "=abc",
            "a b=c",
            "porta=a b",
            "porta=\u{e1}",
            "porta=a\r\nb",
            &long,
        ] {
            assert_eq!(jar(&[header]).header(), None, "{header}");
        }
        let many: Vec<_> = (0..100).map(|n| format!("c{n}=1")).collect();
        let many: Vec<_> = many.iter().map(String::as_str).collect();
        let header = jar(&many).header().unwrap();
        assert_eq!(header.split("; ").count(), MAX_COOKIES);
    }
}
