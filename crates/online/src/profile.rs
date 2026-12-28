//! O que a pessoa configura uma vez sobre um servidor. Não guarda código, cookie nem chave.

use std::fmt::{Display, Formatter};

use serde::{Deserialize, Serialize};

/// Endereço de um sinalizador e a porta de entrada que houver na frente dele.
///
/// Em um arquivo de configuração, com valores de exemplo:
///
/// ```
/// let perfil = r#"{
///     "origin": "https://kvm.example.com",
///     "gate": {
///         "path": "/entrar",
///         "field": "codigo",
///         "reason": { "cookie": "motivo", "reused": "repetido", "limited": "limite" }
///     }
/// }"#;
/// let perfil: kkvm_online::ServerProfile = serde_json::from_str(perfil).unwrap();
/// assert!(perfil.has_gate());
/// ```
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Raw")]
pub struct ServerProfile {
    pub(crate) origin: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) gate: Option<GateProfile>,
}

impl std::fmt::Debug for ServerProfile {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.write_str("ServerProfile(..)")
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Raw {
    origin: String,
    #[serde(default)]
    gate: Option<GateProfile>,
}

/// Formulário que a borda põe na frente do sinalizador para pedir um código TOTP.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GateProfile {
    /// Caminho que recebe o formulário, como `/entrar`.
    pub path: String,
    /// Nome do campo em que vai o código.
    pub field: String,
    /// Como a borda conta por que recusou, se ela contar.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<ReasonCookie>,
}

/// Cookie de vida curta em que a borda diz por que recusou um código. Qualquer valor diferente dos dois
/// quer dizer que o código está errado.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReasonCookie {
    /// Nome do cookie.
    pub cookie: String,
    /// Valor para um código que já foi usado.
    pub reused: String,
    /// Valor para tentativas demais.
    pub limited: String,
}

/// O que está errado em um perfil.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProfileError {
    /// Não é só um endereço `https`.
    Origin,
    /// Caminho ou nome que não serve para um formulário.
    Gate,
}

impl Display for ProfileError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Origin => "Use só o endereço do servidor, como https://kvm.example.com.",
            Self::Gate => {
                "A porta de entrada precisa de um caminho, como /entrar, e do nome do campo do código."
            }
        })
    }
}

impl std::error::Error for ProfileError {}

impl ServerProfile {
    /// Perfil para `origin`, que é só o endereço, sempre com `https`.
    pub fn new(origin: &str, gate: Option<GateProfile>) -> Result<Self, ProfileError> {
        let origin = kkvm_signal_api::origin(origin).ok_or(ProfileError::Origin)?;
        Self::checked(origin, gate)
    }

    /// Perfil para um servidor em 127.0.0.1, sem TLS. Só para testes.
    #[cfg(feature = "loopback")]
    pub fn loopback(port: u16, gate: Option<GateProfile>) -> Result<Self, ProfileError> {
        Self::checked(format!("http://127.0.0.1:{port}"), gate)
    }

    fn checked(origin: String, gate: Option<GateProfile>) -> Result<Self, ProfileError> {
        if gate.as_ref().is_some_and(|gate| !gate.makes_sense()) {
            return Err(ProfileError::Gate);
        }
        Ok(Self { origin, gate })
    }

    /// Endereço, na forma em que é assinado.
    pub fn origin(&self) -> &str {
        &self.origin
    }

    /// Se o servidor tem uma porta de entrada que pede código.
    pub fn has_gate(&self) -> bool {
        self.gate.is_some()
    }
}

impl TryFrom<Raw> for ServerProfile {
    type Error = ProfileError;

    fn try_from(raw: Raw) -> Result<Self, ProfileError> {
        Self::new(&raw.origin, raw.gate)
    }
}

impl GateProfile {
    /// Nada que mude o destino do pedido, ou acrescente campos e cabeçalhos a ele.
    fn makes_sense(&self) -> bool {
        let made_of = |text: &str, extra: &[u8]| {
            let allowed = |b: u8| b.is_ascii_alphanumeric() || extra.contains(&b);
            (1..=128).contains(&text.len()) && text.bytes().all(allowed)
        };
        let name = |text: &str| made_of(text, b"-_.");
        let path = |text: &str| {
            text.starts_with('/') && !text.starts_with("//") && made_of(text, b"/-_.~")
        };
        path(&self.path)
            && name(&self.field)
            && self
                .reason
                .as_ref()
                .is_none_or(|r| name(&r.cookie) && name(&r.reused) && name(&r.limited))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gate(path: &str, field: &str) -> GateProfile {
        GateProfile {
            path: path.into(),
            field: field.into(),
            reason: None,
        }
    }

    #[test]
    fn so_https_e_so_o_endereco() {
        let profile = ServerProfile::new("https://KVM.example.com/", None).unwrap();
        assert_eq!(profile.origin(), "https://kvm.example.com");
        assert!(!profile.has_gate());
        for wrong in [
            "kvm.example.com",
            "http://kvm.example.com",
            "http://127.0.0.1:19445",
            "https://kvm.example.com/v1",
            "https://pessoa:senha@kvm.example.com",
        ] {
            assert_eq!(ServerProfile::new(wrong, None), Err(ProfileError::Origin));
        }
    }

    #[test]
    fn porta_de_entrada_nao_muda_o_destino_do_pedido() {
        let with = |gate| ServerProfile::new("https://kvm.example.com", Some(gate));
        assert!(with(gate("/entrar", "codigo")).unwrap().has_gate());
        for path in [
            "",
            "entrar",
            "//outro.example.com",
            "/entrar?a=1",
            "/entrar#a",
            "/a b",
            "/a\r\nb",
            "@outro.example.com/",
        ] {
            assert_eq!(
                with(gate(path, "codigo")),
                Err(ProfileError::Gate),
                "{path}"
            );
        }
        for field in ["", "a=1&b", "a b", "á"] {
            assert_eq!(
                with(gate("/entrar", field)),
                Err(ProfileError::Gate),
                "{field}"
            );
        }
        let reason = ReasonCookie {
            cookie: "a;b".into(),
            reused: "repetido".into(),
            limited: "limite".into(),
        };
        let gate = GateProfile {
            reason: Some(reason),
            ..gate("/entrar", "codigo")
        };
        assert_eq!(with(gate), Err(ProfileError::Gate));
    }

    #[test]
    fn configuracao_lida_de_arquivo_passa_pelas_mesmas_regras() {
        let text =
            r#"{"origin":"https://kvm.example.com","gate":{"path":"/entrar","field":"codigo"}}"#;
        let profile: ServerProfile = serde_json::from_str(text).unwrap();
        assert_eq!(serde_json::to_string(&profile).unwrap(), text);
        for wrong in [
            r#"{"origin":"http://127.0.0.1:19445"}"#,
            r#"{"origin":"https://kvm.example.com","gate":{"path":"entrar","field":"codigo"}}"#,
            r#"{"origin":"https://kvm.example.com","semente":"nunca aqui"}"#,
        ] {
            assert!(
                serde_json::from_str::<ServerProfile>(wrong).is_err(),
                "{wrong}"
            );
        }
    }
}
