// PROVISÓRIO: o que o VideoToolbox oferece neste computador.
#import "comum.h"

static CVPixelBufferRef quadro(int w, int h, int n, OSType format) {
  NSDictionary *attrs = @{(id)kCVPixelBufferIOSurfacePropertiesKey : @{}};
  CVPixelBufferRef b = NULL;
  CVPixelBufferCreate(NULL, w, h, format, (__bridge CFDictionaryRef)attrs, &b);
  CVPixelBufferLockBaseAddress(b, 0);
  uint8_t *y = CVPixelBufferGetBaseAddressOfPlane(b, 0);
  size_t ys = CVPixelBufferGetBytesPerRowOfPlane(b, 0);
  uint8_t *c = CVPixelBufferGetBaseAddressOfPlane(b, 1);
  size_t cs = CVPixelBufferGetBytesPerRowOfPlane(b, 1);
  for (int r = 0; r < h; r++)
    for (int x = 0; x < w; x++) {
      unsigned v = ((unsigned)(x + n * 4) / 8 * 73856093u) ^ ((unsigned)r / 8 * 19349663u);
      y[r * ys + x] = r < h / 2 ? 16 + (x + n * 3) % 219 : 16 + (v >> 7) % 219;
    }
  for (int r = 0; r < h / 2; r++)
    for (int x = 0; x < w / 2; x++) {
      c[r * cs + 2 * x] = 64 + (x + n) % 128;
      c[r * cs + 2 * x + 1] = 64 + (r + n) % 128;
    }
  CVPixelBufferUnlockBaseAddress(b, 0);
  return b;
}

typedef struct {
  const char *nome;
  int w, h, fps, taxa, quadros;
  BOOL baixa, ritmo;
  CFStringRef perfil;
  int chave;   // quadro em que se pede uma chave, ou -1
  int troca;   // quadro em que a taxa cai para um sexto, ou -1
  double camada;  // fração da camada de base, ou 0 para não mexer
  OSType formato;
  BOOL propriedades;
} Caso;

static void prop(VTSessionRef s, CFStringRef k, CFTypeRef v) {
  OSStatus e = VTSessionSetProperty(s, k, v);
  if (e) say(@"    propriedade %@ = %@: %d", k, v, (int)e);
}

static NSString *nals(const uint8_t *b, size_t n) {
  NSMutableString *s = [NSMutableString new];
  size_t at = 0;
  while (at + 5 <= n) {
    size_t len = ((size_t)b[at] << 24) | (b[at + 1] << 16) | (b[at + 2] << 8) | b[at + 3];
    [s appendFormat:@"%d/%d:%zu ", b[at + 4] & 31, b[at + 4] >> 5 & 3, len];
    at += 4 + len;
  }
  return s;
}

static void abrir(NSArray<NSData *> *dados, CMFormatDescriptionRef formato, int pular, BOOL lixo) {
  NSDictionary *attrs = @{
    (id)kCVPixelBufferPixelFormatTypeKey : @(kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange),
    (id)kCVPixelBufferIOSurfacePropertiesKey : @{}
  };
  VTDecompressionSessionRef d = NULL;
  uint64_t t0 = mach_absolute_time();
  OSStatus e = VTDecompressionSessionCreate(NULL, formato, NULL, (__bridge CFDictionaryRef)attrs, NULL, &d);
  CFTypeRef placa = NULL;
  if (d) VTSessionCopyProperty(d, kVTDecompressionPropertyKey_UsingHardwareAcceleratedVideoDecoder, NULL, &placa);
  say(@"  abrir: criar=%d em %.1f ms, placa=%@", (int)e, ms(mach_absolute_time() - t0), placa);
  if (!d) return;
  NSMutableArray *tempos = [NSMutableArray new];
  __block int fora = 0, erros = 0;
  __block BOOL primeiro = YES;
  for (int n = 0; n < (int)dados.count; n++) {
    if (n == pular) continue;
    NSMutableData *cru = [dados[n] mutableCopy];
    if (lixo && n == pular + 1) memset((uint8_t *)cru.mutableBytes + 6, 0x5A, MIN(400, cru.length - 6));
    CMBlockBufferRef bloco = NULL;
    CMBlockBufferCreateWithMemoryBlock(NULL, cru.mutableBytes, cru.length, kCFAllocatorNull, NULL, 0, cru.length, 0, &bloco);
    CMSampleBufferRef amostra = NULL;
    size_t tamanho = cru.length;
    CMSampleBufferCreateReady(NULL, bloco, formato, 1, 0, NULL, 1, &tamanho, &amostra);
    __block BOOL saiu = NO;
    uint64_t t = mach_absolute_time();
    VTDecodeInfoFlags info = 0;
    OSStatus r = VTDecompressionSessionDecodeFrameWithOutputHandler(d, amostra, 0, &info, ^(OSStatus st, VTDecodeInfoFlags fl, CVImageBufferRef img, CMTime a, CMTime b) {
      saiu = YES;
      if (st || !img) {
        if (erros++ < 4) say(@"    quadro %d: estado %d, sinais %u, imagem %d", n, (int)st, (unsigned)fl, img != NULL);
        return;
      }
      if (primeiro) {
        primeiro = NO;
        CGRect limpo = CVImageBufferGetCleanRect(img);
        NSDictionary *an = CFBridgingRelease(CVBufferCopyAttachments(img, kCVAttachmentMode_ShouldPropagate));
        say(@"    imagem %zux%zu %@ linha %zu/%zu limpo %.0f,%.0f %.0fx%.0f superfície %d", CVPixelBufferGetWidth(img), CVPixelBufferGetHeight(img),
            fourcc(CVPixelBufferGetPixelFormatType(img)), CVPixelBufferGetBytesPerRowOfPlane(img, 0), CVPixelBufferGetBytesPerRowOfPlane(img, 1),
            limpo.origin.x, limpo.origin.y, limpo.size.width, limpo.size.height, CVPixelBufferGetIOSurface(img) != NULL);
        for (NSString *k in an) say(@"      %@ = %@", k, [[an[k] description] stringByReplacingOccurrencesOfString:@"\n" withString:@" "]);
      }
    });
    [tempos addObject:@(ms(mach_absolute_time() - t))];
    if (r && erros++ < 4) say(@"    quadro %d: a chamada devolveu %d", n, (int)r);
    if (!saiu) fora++;
    CFRelease(amostra);
    CFRelease(bloco);
  }
  say(@"  abrir%s%s: %@, sem saída na hora %d, erros %d", pular >= 0 ? " com falta" : "", lixo ? " e lixo" : "", percentis(tempos), fora, erros);
  VTDecompressionSessionInvalidate(d);
  CFRelease(d);
}

static void rodar(Caso c) {
  say(@"CASO %s: %dx%d a %d, %d bit/s, baixa latência %d, perfil %@", c.nome, c.w, c.h, c.fps, c.taxa, c.baixa, c.perfil);
  NSMutableDictionary *spec = [NSMutableDictionary new];
  if (c.baixa) spec[(id)kVTVideoEncoderSpecification_EnableLowLatencyRateControl] = @YES;
  NSDictionary *attrs = @{
    (id)kCVPixelBufferPixelFormatTypeKey : @(c.formato),
    (id)kCVPixelBufferIOSurfacePropertiesKey : @{}
  };
  VTCompressionSessionRef s = NULL;
  uint64_t t0 = mach_absolute_time();
  OSStatus e = VTCompressionSessionCreate(NULL, c.w, c.h, kCMVideoCodecType_H264, (__bridge CFDictionaryRef)spec,
                                          (__bridge CFDictionaryRef)attrs, NULL, NULL, NULL, &s);
  say(@"  criar: %d em %.1f ms", (int)e, ms(mach_absolute_time() - t0));
  if (e || !s) return;
  prop(s, kVTCompressionPropertyKey_RealTime, kCFBooleanTrue);
  prop(s, kVTCompressionPropertyKey_AllowFrameReordering, kCFBooleanFalse);
  prop(s, kVTCompressionPropertyKey_ProfileLevel, c.perfil);
  prop(s, kVTCompressionPropertyKey_AverageBitRate, (__bridge CFTypeRef) @(c.taxa));
  prop(s, kVTCompressionPropertyKey_ExpectedFrameRate, (__bridge CFTypeRef) @(c.fps));
  prop(s, kVTCompressionPropertyKey_MaxKeyFrameInterval, (__bridge CFTypeRef) @(INT_MAX));
  prop(s, kVTCompressionPropertyKey_MaxKeyFrameIntervalDuration, (__bridge CFTypeRef) @0);
  prop(s, kVTCompressionPropertyKey_MaxFrameDelayCount, (__bridge CFTypeRef) @0);
  prop(s, kVTCompressionPropertyKey_ColorPrimaries, kCVImageBufferColorPrimaries_ITU_R_709_2);
  prop(s, kVTCompressionPropertyKey_TransferFunction, kCVImageBufferTransferFunction_ITU_R_709_2);
  prop(s, kVTCompressionPropertyKey_YCbCrMatrix, kCVImageBufferYCbCrMatrix_ITU_R_709_2);
  prop(s, kVTCompressionPropertyKey_PrioritizeEncodingSpeedOverQuality, kCFBooleanTrue);
  if (c.camada > 0) prop(s, kVTCompressionPropertyKey_BaseLayerFrameRateFraction, (__bridge CFTypeRef) @(c.camada));
  t0 = mach_absolute_time();
  e = VTCompressionSessionPrepareToEncodeFrames(s);
  say(@"  preparar: %d em %.1f ms", (int)e, ms(mach_absolute_time() - t0));
  NSDictionary *todas = nil;
  CFDictionaryRef tmp = NULL;
  VTSessionCopySupportedPropertyDictionary(s, &tmp);
  todas = CFBridgingRelease(tmp);
  if (c.propriedades) {
    say(@"  propriedades: %@", [[todas.allKeys sortedArrayUsingSelector:@selector(compare:)] componentsJoinedByString:@" "]);
    for (NSString *k in @[ (id)kVTCompressionPropertyKey_ProfileLevel ])
      say(@"  %@: %@", k, [[todas[k] description] stringByReplacingOccurrencesOfString:@"\n" withString:@" "]);
  }
  for (NSString *k in @[
         (id)kVTCompressionPropertyKey_EncoderID, (id)kVTCompressionPropertyKey_UsingHardwareAcceleratedVideoEncoder,
         (id)kVTCompressionPropertyKey_ProfileLevel, (id)kVTCompressionPropertyKey_MaxKeyFrameInterval,
         (id)kVTCompressionPropertyKey_BaseLayerFrameRateFraction, (id)kVTCompressionPropertyKey_ReferenceBufferCount,
         (id)kVTCompressionPropertyKey_H264EntropyMode, (id)kVTCompressionPropertyKey_MaxFrameDelayCount
       ]) {
    CFTypeRef v = NULL;
    OSStatus r = VTSessionCopyProperty(s, (__bridge CFStringRef)k, NULL, &v);
    say(@"  %@ = %@ (%d)", k, v, (int)r);
    if (v) CFRelease(v);
  }
  enum { VARIOS = 16 };
  CVPixelBufferRef fontes[VARIOS];
  for (int i = 0; i < VARIOS; i++) fontes[i] = quadro(c.w, c.h, i, c.formato);
  NSMutableArray<NSData *> *dados = [NSMutableArray new];
  NSMutableArray *tempos = [NSMutableArray new], *chaves = [NSMutableArray new];
  __block CMFormatDescriptionRef formato = NULL;
  __block int saidas = 0, perdidos = 0, ordem = -1, desordem = 0, formatos = 0;
  __block size_t antes = 0, depois = 0;
  dispatch_semaphore_t vez = dispatch_semaphore_create(0);
  NSObject *trava = [NSObject new];
  uint64_t comeco = mach_absolute_time();
  for (int n = 0; n < c.quadros; n++) {
    if (n == c.troca) prop(s, kVTCompressionPropertyKey_AverageBitRate, (__bridge CFTypeRef) @(c.taxa / 6));
    NSDictionary *opcoes = n == c.chave ? @{(id)kVTEncodeFrameOptionKey_ForceKeyFrame : @YES} : nil;
    uint64_t t = mach_absolute_time();
    VTEncodeInfoFlags sinais = 0;
    OSStatus r = VTCompressionSessionEncodeFrameWithOutputHandler(
        s, fontes[n % VARIOS], CMTimeMake(n, c.fps), kCMTimeInvalid, (__bridge CFDictionaryRef)opcoes, &sinais,
        ^(OSStatus st, VTEncodeInfoFlags fl, CMSampleBufferRef sb) {
          double d = ms(mach_absolute_time() - t);
          @synchronized(trava) {
            saidas++;
            if (st || !sb || (fl & kVTEncodeInfo_FrameDropped)) {
              if (perdidos++ < 4) say(@"    quadro %d: estado %d, sinais %u", n, (int)st, (unsigned)fl);
            } else {
              [tempos addObject:@(d)];
              if (n < ordem) desordem++;
              ordem = n;
              NSArray *an = (__bridge NSArray *)CMSampleBufferGetSampleAttachmentsArray(sb, false);
              BOOL chave = ![an.firstObject[(id)kCMSampleAttachmentKey_NotSync] boolValue];
              CMBlockBufferRef bloco = CMSampleBufferGetDataBuffer(sb);
              size_t tam = CMBlockBufferGetDataLength(bloco);
              NSMutableData *cru = [NSMutableData dataWithLength:tam];
              CMBlockBufferCopyDataBytes(bloco, 0, tam, cru.mutableBytes);
              [dados addObject:cru];
              if (c.troca >= 0 && n >= c.troca) depois += tam;
              else antes += tam;
              if (n < 6 || chave || n == c.troca)
                say(@"    quadro %d: %.2f ms, chave %d, %zu bytes, nal/ref: %@ %@", n, d, chave, tam, nals(cru.bytes, tam),
                    n < 2 ? [[an.firstObject description] stringByReplacingOccurrencesOfString:@"\n" withString:@" "] : @"");
              if (chave) [chaves addObject:@(n)];
              CMFormatDescriptionRef f = CMSampleBufferGetFormatDescription(sb);
              if (!formato || !CMFormatDescriptionEqual(f, formato)) {
                if (formato) CFRelease(formato);
                formato = (CMFormatDescriptionRef)CFRetain(f);
                formatos++;
                size_t quantos = 0;
                int prefixo = 0;
                CMVideoFormatDescriptionGetH264ParameterSetAtIndex(f, 0, NULL, NULL, &quantos, &prefixo);
                for (size_t i = 0; i < quantos; i++) {
                  const uint8_t *p = NULL;
                  size_t len = 0;
                  CMVideoFormatDescriptionGetH264ParameterSetAtIndex(f, i, &p, &len, NULL, NULL);
                  say(@"    parâmetros %zu/%zu (prefixo %d): %@", i, quantos, prefixo, hex(p, len));
                }
                say(@"    extensões: %@", [[(__bridge NSDictionary *)CMFormatDescriptionGetExtensions(f) description] stringByReplacingOccurrencesOfString:@"\n" withString:@" "]);
              }
            }
          }
          dispatch_semaphore_signal(vez);
        });
    if (r) {
      say(@"    quadro %d: a chamada devolveu %d", n, (int)r);
      break;
    }
    if (c.ritmo) mach_wait_until(comeco + ticks((n + 1) * 1000.0 / c.fps));
    else if (dispatch_semaphore_wait(vez, dispatch_time(DISPATCH_TIME_NOW, 2 * NSEC_PER_SEC))) {
      say(@"    quadro %d: nada saiu em 2 s sem o seguinte", n);
      break;
    }
  }
  double total = ms(mach_absolute_time() - comeco);
  VTCompressionSessionCompleteFrames(s, kCMTimeInvalid);
  say(@"  comprimir: %@; saídas %d, perdidos %d, fora de ordem %d, formatos %d, chaves %@, %.1f q/s", percentis(tempos), saidas, perdidos,
      desordem, formatos, [chaves componentsJoinedByString:@","], c.quadros * 1000.0 / total);
  int a = c.troca >= 0 ? c.troca : c.quadros;
  say(@"  bits por segundo: %.0f%@", antes * 8.0 * c.fps / a,
      c.troca >= 0 ? [NSString stringWithFormat:@" e, depois da troca, %.0f", depois * 8.0 * c.fps / (c.quadros - c.troca)] : @"");
  VTCompressionSessionInvalidate(s);
  CFRelease(s);
  if (formato && dados.count > 8) {
    abrir(dados, formato, -1, NO);
    if (c.propriedades) {
      abrir(dados, formato, 5, NO);
      abrir(dados, formato, 5, YES);
    }
  }
  for (int i = 0; i < VARIOS; i++) CFRelease(fontes[i]);
}

int main(int argc, char **argv) {
  @autoreleasepool {
    say(@"abre H.264 na placa: %d", VTIsHardwareDecodeSupported(kCMVideoCodecType_H264));
    CFArrayRef lista = NULL;
    VTCopyVideoEncoderList(NULL, &lista);
    for (NSDictionary *d in (NSArray *)CFBridgingRelease(lista)) {
      if ([d[(id)kVTVideoEncoderList_CodecType] unsignedIntValue] != kCMVideoCodecType_H264) continue;
      say(@"codificador: %@", [[d description] stringByReplacingOccurrencesOfString:@"\n" withString:@" "]);
    }
    OSType v = kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange, f = kCVPixelFormatType_420YpCbCr8BiPlanarFullRange;
    CFStringRef alto = kVTProfileLevel_H264_High_AutoLevel;
    int muitos = argc > 1 ? atoi(argv[1]) : 1500;
    rodar((Caso){"baixa-1080", 1920, 1080, 60, 12000000, 240, YES, YES, alto, 120, -1, 0, v, YES});
    rodar((Caso){"baixa-1080-uma-camada", 1920, 1080, 60, 12000000, 180, YES, YES, alto, -1, 90, 1.0, v, NO});
    rodar((Caso){"baixa-1080-nivel-4.2", 1920, 1080, 60, 12000000, 30, YES, NO, kVTProfileLevel_H264_High_4_2, -1, -1, 0, v, NO});
    rodar((Caso){"baixa-1080-restrito", 1920, 1080, 60, 12000000, 30, YES, NO, kVTProfileLevel_H264_ConstrainedHigh_AutoLevel, -1, -1, 0, v, NO});
    rodar((Caso){"comum-1080", 1920, 1080, 60, 12000000, 240, NO, YES, alto, 120, -1, 0, v, YES});
    rodar((Caso){"comum-1080-nivel-4.2", 1920, 1080, 60, 12000000, 30, NO, NO, kVTProfileLevel_H264_High_4_2, -1, -1, 0, v, NO});
    rodar((Caso){"baixa-720", 1280, 720, 30, 4000000, 120, YES, YES, alto, 60, -1, 0, v, NO});
    rodar((Caso){"baixa-360", 640, 360, 30, 1500000, 12, YES, NO, alto, 6, -1, 0, v, NO});
    rodar((Caso){"baixa-360-faixa-inteira", 640, 360, 30, 1500000, 12, YES, NO, alto, 6, -1, 0, f, NO});
    rodar((Caso){"baixa-retrato", 1080, 1920, 60, 12000000, 30, YES, NO, alto, -1, -1, 0, v, NO});
    rodar((Caso){"baixa-larga", 2202, 942, 60, 12000000, 30, YES, NO, alto, -1, -1, 0, v, NO});
    rodar((Caso){"baixa-larguissima", 3754, 552, 60, 12000000, 30, YES, NO, alto, -1, -1, 0, v, NO});
    rodar((Caso){"baixa-muitos", 640, 360, 60, 1500000, muitos, YES, NO, alto, -1, -1, 0, v, NO});
    rodar((Caso){"comum-muitos", 640, 360, 60, 1500000, muitos, NO, NO, alto, -1, -1, 0, v, NO});
    rodar((Caso){"baixa-estreita", 1920, 1080, 60, 300000, 120, YES, YES, alto, -1, -1, 0, v, NO});
  }
  return 0;
}
