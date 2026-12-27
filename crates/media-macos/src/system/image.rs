//! Imagens que ficam na memória do sistema.

use kkvm_media::{Layout, Plane, Planes};
use objc2_core_foundation::CFRetained;
use objc2_core_video::{
    CVPixelBuffer, CVPixelBufferGetBaseAddressOfPlane, CVPixelBufferGetBytesPerRowOfPlane,
    CVPixelBufferGetHeight, CVPixelBufferGetHeightOfPlane, CVPixelBufferGetPixelFormatType,
    CVPixelBufferGetPlaneCount, CVPixelBufferGetWidth, CVPixelBufferLockBaseAddress,
    CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress,
    kCVPixelFormatType_420YpCbCr8BiPlanarFullRange,
};

/// Uma imagem pronta. Cópias desta referência mostram os mesmos pixels.
#[derive(Clone)]
pub(super) struct Image(pub CFRetained<CVPixelBuffer>);

// SAFETY: a contagem de referências do CoreFoundation é atômica, e ninguém escreve nos pixels depois que o
// sistema entrega a imagem.
unsafe impl Send for Image {}
// SAFETY: idem.
unsafe impl Sync for Image {}

impl Image {
    pub(super) fn size(&self) -> (u32, u32) {
        let (width, height) = (
            CVPixelBufferGetWidth(&self.0),
            CVPixelBufferGetHeight(&self.0),
        );
        (width as u32, height as u32)
    }

    /// Se o preto é 0 e o branco é 255.
    pub(super) fn is_full(&self) -> bool {
        CVPixelBufferGetPixelFormatType(&self.0) == kCVPixelFormatType_420YpCbCr8BiPlanarFullRange
    }
}

/// Uma imagem com o endereço dos pixels à mão, sem copiá-los.
pub(super) struct Mapped(Image);

impl Mapped {
    pub(super) fn new(image: Image) -> Option<Self> {
        if CVPixelBufferGetPlaneCount(&image.0) != Layout::Nv12.planes() {
            return None;
        }
        // SAFETY: a imagem é válida. O par desta chamada está em `drop`.
        let locked =
            unsafe { CVPixelBufferLockBaseAddress(&image.0, CVPixelBufferLockFlags::ReadOnly) };
        (locked == 0).then_some(Self(image))
    }
}

impl Drop for Mapped {
    fn drop(&mut self) {
        // SAFETY: `new` prendeu esta imagem do mesmo jeito.
        unsafe { CVPixelBufferUnlockBaseAddress(&self.0.0, CVPixelBufferLockFlags::ReadOnly) };
    }
}

impl Planes for Mapped {
    fn plane(&self, index: usize) -> Plane<'_> {
        let image = &self.0.0;
        assert!(index < Layout::Nv12.planes(), "plano {index}");
        let stride = CVPixelBufferGetBytesPerRowOfPlane(image, index);
        let length = stride * CVPixelBufferGetHeightOfPlane(image, index);
        let start = CVPixelBufferGetBaseAddressOfPlane(image, index);
        assert!(!start.is_null(), "plano {index} sem endereço");
        // SAFETY: a imagem está presa para leitura enquanto `self` existe, e o plano tem este tamanho.
        let bytes = unsafe { std::slice::from_raw_parts(start.cast(), length) };
        Plane { bytes, stride }
    }
}
