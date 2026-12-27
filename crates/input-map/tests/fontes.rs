//! Compara a tabela com os cabeçalhos do sistema em que o teste roda, quando existem. É uma segunda
//! fonte, independente dos vetores transcritos.

use std::collections::HashMap;
use std::path::Path;

use kkvm_input_map::*;

/// `(nome, valor)` de cada constante inteira do cabeçalho.
fn constants(path: &Path, prefix: &str) -> Option<HashMap<String, u32>> {
    let text = String::from_utf8_lossy(&std::fs::read(path).ok()?).into_owned();
    let mut map = HashMap::new();
    for line in text.lines() {
        let line = line.trim().trim_start_matches("#define").trim();
        let Some(rest) = line.strip_prefix(prefix) else {
            continue;
        };
        let mut parts = rest.split([' ', '\t', '=', ',']).filter(|p| !p.is_empty());
        let (Some(name), Some(value)) = (parts.next(), parts.next()) else {
            continue;
        };
        let parsed = match value.strip_prefix("0x") {
            Some(hex) => u32::from_str_radix(hex, 16).ok(),
            None => value.parse().ok(),
        };
        if let Some(value) = parsed {
            map.insert(name.to_owned(), value);
        }
    }
    Some(map)
}

#[test]
fn linux_confere_com_o_cabecalho_do_sistema() {
    let path = Path::new("/usr/include/linux/input-event-codes.h");
    let Some(codes) = constants(path, "KEY_") else {
        println!("pulado: {} não existe aqui", path.display());
        return;
    };
    let expect = [
        (0x04, "A"),
        (0x1D, "Z"),
        (0x28, "ENTER"),
        (0x33, "SEMICOLON"),
        (0x41, "F8"),
        (0x46, "SYSRQ"),
        (0x64, "102ND"),
        (0x85, "KPCOMMA"),
        (0x87, "RO"),
        (0x89, "YEN"),
        (0xE0, "LEFTCTRL"),
        (0xE3, "LEFTMETA"),
        (0xE6, "RIGHTALT"),
        (0x73, "F24"),
    ];
    for (usage, name) in expect {
        let code = to_evdev(KeyUsage::keyboard(usage)).map(u32::from);
        assert_eq!(code, codes.get(name).copied(), "KEY_{name}");
    }
    for (usage, name) in [
        (0xE9, "VOLUMEUP"),
        (0xE2, "MUTE"),
        (0xCD, "PLAYPAUSE"),
        (0x183, "CONFIG"),
    ] {
        let code = to_evdev(KeyUsage::consumer(usage)).map(u32::from);
        assert_eq!(code, codes.get(name).copied(), "KEY_{name}");
    }
}

#[test]
fn macos_confere_com_o_cabecalho_do_sdk() {
    let sdk = "/Applications/Xcode.app/Contents/Developer/Platforms/MacOSX.platform/Developer/SDKs/MacOSX.sdk";
    let clt = "/Library/Developer/CommandLineTools/SDKs/MacOSX.sdk";
    let header = "System/Library/Frameworks/Carbon.framework/Frameworks/HIToolbox.framework/Headers/Events.h";
    let found = [sdk, clt]
        .iter()
        .find_map(|r| constants(&Path::new(r).join(header), "kVK_"));
    let Some(codes) = found else {
        println!("pulado: Events.h não existe aqui");
        return;
    };
    let expect = [
        (0x04, "ANSI_A"),
        (0x1D, "ANSI_Z"),
        (0x28, "Return"),
        (0x33, "ANSI_Semicolon"),
        (0x41, "F8"),
        (0x64, "ISO_Section"),
        (0x85, "JIS_KeypadComma"),
        (0x87, "JIS_Underscore"),
        (0x89, "JIS_Yen"),
        (0xE0, "Control"),
        (0xE3, "Command"),
        (0xE6, "RightOption"),
        (0x58, "ANSI_KeypadEnter"),
        (0x4C, "ForwardDelete"),
    ];
    for (usage, name) in expect {
        let code = to_mac(KeyUsage::keyboard(usage));
        let expected = codes.get(name).map(|c| MacKey::Virtual(*c as u16));
        assert_eq!(code, expected, "kVK_{name}");
    }
}
