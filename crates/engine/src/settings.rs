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
    /// Manter a recepção local de pares nesta interface enquanto o aplicativo estiver aberto.
    pub trusted_reception: bool,
    /// A pessoa pediu para não receber por código, inclusive ao reabrir a janela.
    pub code_paused: bool,
    /// Só o comando local de reativar o código pode restaurar esta preferência.
    pub(crate) resume_trusted: bool,
    /// Uma autorização dada por código não deve iniciar um anúncio ao abrir o motor.
    pub(crate) prefer_code: bool,
}

#[derive(Serialize, Deserialize)]
struct File {
    version: u8,
    nickname: String,
    exit_key: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    network: Option<String>,
    #[serde(default)]
    trusted_reception: bool,
    #[serde(default)]
    code_paused: bool,
    #[serde(default)]
    prefer_code: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            path: None,
            nickname: "Computador".into(),
            exit_key: EXIT_KEYS[0],
            network: None,
            trusted_reception: false,
            code_paused: false,
            resume_trusted: false,
            prefer_code: false,
        }
    }
}

impl Settings {
    /// A janela usará a escuta por código. Antes do primeiro comando dela,
    /// não anuncie o nome por causa de uma preferência antiga de recepção.
    pub fn prefer_code(&mut self) {
        self.prefer_code = true;
    }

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
            settings.code_paused = file.code_paused;
            settings.prefer_code = file.prefer_code;
            // A pausa conserva a escolha no disco, sem autorizar convites
            // recebidos por outro caminho enquanto o código estiver pausado.
            let trusted = file.trusted_reception && settings.network.is_some();
            settings.resume_trusted = trusted && file.code_paused && file.prefer_code;
            settings.trusted_reception = trusted && !settings.resume_trusted;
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
            trusted_reception: self.trusted_reception || self.resume_trusted,
            code_paused: self.code_paused,
            prefer_code: self.resume_trusted || (self.trusted_reception && self.prefer_code),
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
