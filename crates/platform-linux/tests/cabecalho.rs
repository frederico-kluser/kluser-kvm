//! Compatibilidade de D-Bus na versão ainda usada pelo cofre e pela acessibilidade.
#![cfg(target_os = "linux")]

use zbus5::message::{Flags, Header};
use zbus5::zvariant::serialized::{Context, Data};
use zbus5::zvariant::{LE, Value, to_bytes};

/// Um cabeçalho com uma extensão entre dois campos conhecidos.
fn read(code: u8, flags: u8) -> Option<(String, String, u8)> {
    let fields = vec![
        (2_u8, Value::from("org.example.Interface")),
        (code, Value::from(42_u32)),
        (3_u8, Value::from("Method")),
    ];
    let context = Context::new_dbus(LE, 0);
    let parts = (b'l', 1_u8, flags, 1_u8, 0_u32, 1_u32, fields);
    let bytes: Data<'_, '_> = to_bytes(context, &parts).expect("cabeçalho");
    let (header, _): (Header<'_>, _) = bytes.deserialize().ok()?;
    Some((
        header.interface()?.to_string(),
        header.member()?.to_string(),
        header.primary().flags().bits(),
    ))
}

#[test]
fn extensoes_nao_interrompem_a_leitura_dos_campos_conhecidos() {
    let flag = Flags::NoAutoStart as u8;
    let wanted = Some(("org.example.Interface".into(), "Method".into(), flag));
    assert_eq!(read(10, flag), wanted);
    assert_eq!(read(255, flag | 0x80), wanted);
    // Código reservado e campo conhecido de tipo errado continuam inválidos.
    assert_eq!(read(0, flag), None);
    assert_eq!(read(1, flag), None);
}
