//! Imagem da tela no macOS: captura, compressão e decodificação.

mod absent;

use std::sync::Arc;

use kkvm_media::Studio;

/// O que este computador captura, comprime e abre.
pub fn studio() -> Arc<dyn Studio> {
    Arc::new(absent::Absent)
}
