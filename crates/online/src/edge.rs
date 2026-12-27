//! O que quer dizer uma resposta que não veio do sinalizador.
//!
//! Entre este programa e ele há uma borda: a porta de entrada, o túnel e a rede de quem hospeda. Ela
//! responde no lugar dele quando algo não vai bem, e uma resposta dela nunca é parte da negociação.

use reqwest::Url;

use crate::error::OnlineError;

/// Traduz uma resposta da borda. `location` é o destino de um desvio, e `gated` diz se o perfil tem porta
/// de entrada.
pub fn explain(status: u16, location: Option<&str>, origin: &str, gated: bool) -> OnlineError {
    match status {
        300..=399 => match location.map(|to| same_origin(origin, to)) {
            // Um desvio para a própria origem leva à página de entrada.
            Some(true) => OnlineError::CodeNeeded,
            Some(false) => OnlineError::Elsewhere,
            None => OnlineError::Protocol,
        },
        401 => OnlineError::CodeNeeded,
        403 => OnlineError::EdgeRefused,
        // Só quem tem uma porta de entrada conta códigos.
        429 if gated => OnlineError::TooManyCodes,
        429 => OnlineError::EdgeRefused,
        404 | 410 => OnlineError::NotPublished,
        500..600 => OnlineError::ServerDown,
        // Há portas que mostram o formulário no lugar da página pedida, como se tudo estivesse bem.
        200..300 if gated => OnlineError::CodeNeeded,
        _ => OnlineError::Protocol,
    }
}

fn same_origin(origin: &str, to: &str) -> bool {
    Url::parse(origin).is_ok_and(|base| {
        let target = base.join(to);
        target.is_ok_and(|target| target.origin() == base.origin())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use OnlineError::*;

    const ORIGIN: &str = "https://kvm.example.com";

    #[test]
    fn cada_resposta_da_borda_pede_uma_acao() {
        for (status, gated, meaning) in [
            (200, true, CodeNeeded),
            (200, false, Protocol),
            (400, true, Protocol),
            (401, true, CodeNeeded),
            (401, false, CodeNeeded),
            (403, true, EdgeRefused),
            (404, true, NotPublished),
            (405, true, Protocol),
            (429, true, TooManyCodes),
            (429, false, EdgeRefused),
            (500, true, ServerDown),
            (502, true, ServerDown),
            (530, true, ServerDown),
        ] {
            assert_eq!(explain(status, None, ORIGIN, gated), meaning, "{status}");
        }
    }

    #[test]
    fn desvio_so_vale_dentro_da_origem() {
        let to = |location| explain(303, location, ORIGIN, true);
        for inside in [
            "/",
            "/entrar?volta=/",
            "entrar",
            "https://kvm.example.com:443/entrar",
        ] {
            assert_eq!(to(Some(inside)), CodeNeeded, "{inside}");
        }
        for outside in [
            "https://outro.example.com/",
            "//outro.example.com/",
            "http://kvm.example.com/",
            "https://kvm.example.com:8443/",
            "https://kvm.example.com.outro.example.com/",
            "https://kvm.example.com@outro.example.com/",
        ] {
            assert_eq!(to(Some(outside)), Elsewhere, "{outside}");
        }
        assert_eq!(to(None), Protocol);
    }
}
