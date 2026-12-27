//! O que os dois lados do contrato HTTP precisam entender da mesma forma.

use kkvm_signal_api::{
    Access, Blob, Incoming, Outgoing, Problem, Refusal, Relay, RelayStatus, origin,
};

#[test]
fn origem_tem_uma_so_forma() {
    for text in [
        "https://kvm.example.com",
        "https://kvm.example.com/",
        "https://kvm.example.com:443",
        " HTTPS://KVM.Example.com ",
    ] {
        assert_eq!(origin(text).as_deref(), Some("https://kvm.example.com"));
    }
    let port = "https://kvm.example.com:8443";
    assert_eq!(origin(port).as_deref(), Some(port));

    for text in [
        "",
        "kvm.example.com",
        "https://",
        "http://kvm.example.com",
        "http://127.0.0.1:19445",
        "ftp://kvm.example.com",
        "https://kvm.example.com/v1",
        "https://kvm.example.com/?a=1",
        "https://kvm.example.com/#a",
        "https://pessoa@kvm.example.com",
        "https://pessoa:senha@kvm.example.com",
    ] {
        assert_eq!(origin(text), None, "{text}");
    }
}

#[test]
fn identificadores_e_bytes_tem_uma_so_escrita() {
    let message = Outgoing {
        session: [0xab; 16],
        to: [1; 32],
        sequence: 1,
        envelope: Blob(vec![0xfb, 0xff]),
    };
    let text = serde_json::to_string(&message).unwrap();
    assert_eq!(
        text,
        format!(
            r#"{{"session":"{}","to":"{}","sequence":1,"envelope":"-_8"}}"#,
            "ab".repeat(16),
            "01".repeat(32)
        )
    );
    assert_eq!(serde_json::from_str::<Outgoing>(&text).unwrap(), message);
    // Maiúsculas, tamanho errado, preenchimento e campo desconhecido são recusados.
    for wrong in [
        text.replace("abab", "ABAB"),
        text.replace("0101", "01"),
        text.replace("-_8", "-_8="),
        text.replace("-_8", "+/8"),
        text.replace("\"to\"", "\"extra\":1,\"to\""),
    ] {
        assert!(serde_json::from_str::<Outgoing>(&wrong).is_err(), "{wrong}");
    }
}

#[test]
fn codigos_novos_nao_quebram_um_cliente_antigo() {
    let problem: Problem = serde_json::from_str(r#"{"error":"algo-novo"}"#).unwrap();
    assert_eq!(problem, Refusal::Unknown.into());
    let status: RelayStatus = serde_json::from_str(r#""algo-novo""#).unwrap();
    assert_eq!(status, RelayStatus::Unavailable);
    let problem = Problem {
        error: Refusal::TooMany,
        retry_after_ms: Some(5),
    };
    let text = serde_json::to_string(&problem).unwrap();
    assert_eq!(text, r#"{"error":"too-many","retry_after_ms":5}"#);
}

#[test]
fn segredos_nao_aparecem_na_depuracao() {
    let secret = "SEGREDO";
    let access = Access {
        token: secret.into(),
        valid_for_ms: 1,
        instance: [0; 16],
    };
    let relay = Relay {
        urls: vec![secret.into()],
        username: secret.into(),
        credential: secret.into(),
        valid_for_ms: 1,
        max_bits_per_second: 1,
        max_packets_per_second: 1,
    };
    let message = Incoming {
        cursor: 1,
        session: [0; 16],
        from: [0; 32],
        envelope: Blob(secret.into()),
    };
    let text = format!("{access:?} {relay:?} {message:?}");
    assert!(!text.contains(secret), "{text}");
    let bytes = format!("{:?}", secret.as_bytes());
    assert!(!text.contains(bytes.trim_matches(['[', ']'])), "{text}");
}
