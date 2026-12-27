use std::io;
use std::path::PathBuf;

use kkvm_pairing::{clean_nickname, replace_file};
use kkvm_platform::KeyUsage;
use serde::{Deserialize, Serialize};

/// Teclas que servem de saída: raras no uso comum e presentes nos três sistemas. A primeira é a sugerida.
pub const EXIT_KEYS: [KeyUsage; 9] = [
    KeyUsage::keyboard(0x41), // F8
    KeyUsage::keyboard(0x3F), // F6
    KeyUsage::keyboard(0x40), // F7
    KeyUsage::keyboard(0x42), // F9
    KeyUsage::keyboard(0x43), // F10
    KeyUsage::keyboard(0x44), // F11
    KeyUsage::keyboard(0x45), // F12
    KeyUsage::keyboard(0x47), // Scroll Lock
    KeyUsage::keyboard(0x48), // Pause
];

/// Preferências desta instalação.
#[derive(Debug)]
pub struct Settings {
    path: Option<PathBuf>,
    /// Nome mostrado aos outros. Nunca é tirado do sistema.
    pub nickname: String,
    /// Tecla de saída de quem controla e de parada de quem recebe.
    pub exit_key: KeyUsage,
    /// Rede escolhida, pelo nome no sistema.
    pub network: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct File {
    version: u8,
    nickname: String,
    exit_key: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    network: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            path: None,
            nickname: "Computador".into(),
            exit_key: EXIT_KEYS[0],
            network: None,
        }
    }
}

impl Settings {
    /// Lê as preferências. Arquivo ausente ou ilegível vale como o padrão: nada nele decide confiança.
    pub fn load(path: PathBuf) -> Self {
        let mut settings = Self::default();
        let file = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str::<File>(&text).ok())
            .filter(|file| file.version == 1);
        if let Some(file) = file {
            settings.set_nickname(&file.nickname);
            settings.set_exit_key(KeyUsage::keyboard(file.exit_key));
            settings.network = file.network;
        }
        settings.path = Some(path);
        settings
    }

    /// Guarda no arquivo, se houver um.
    pub fn save(&self) -> io::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let file = File {
            version: 1,
            nickname: self.nickname.clone(),
            exit_key: self.exit_key.usage,
            network: self.network.clone(),
        };
        replace_file(path, &serde_json::to_string_pretty(&file)?)
    }

    /// Troca o nome, se sobrar algo depois de limpo.
    pub fn set_nickname(&mut self, raw: &str) {
        if let Some(nickname) = clean_nickname(raw) {
            self.nickname = nickname;
        }
    }

    /// Troca a tecla de saída, só por uma de [`EXIT_KEYS`].
    pub fn set_exit_key(&mut self, key: KeyUsage) {
        if EXIT_KEYS.contains(&key) {
            self.exit_key = key;
        }
    }
}
