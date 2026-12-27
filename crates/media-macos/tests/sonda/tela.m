// PROVISÓRIO: como a captura se comporta no runner. A tela dele é descartável, e nada é gravado.
#import "comum.h"
#import <QuartzCore/QuartzCore.h>

@interface Olho : NSObject <SCStreamOutput, SCStreamDelegate>
@property int segura;
@property NSMutableArray *presos;
@property NSMutableDictionary<NSNumber *, NSNumber *> *estados;
@property NSMutableArray *intervalos, *atrasos;
@property uint64_t ultimo;
@property size_t largura, altura;
@property BOOL contou;
@property(copy) void (^aoParar)(NSError *);
@end

@implementation Olho
- (instancetype)init {
  self = [super init];
  _presos = [NSMutableArray new];
  _estados = [NSMutableDictionary new];
  _intervalos = [NSMutableArray new];
  _atrasos = [NSMutableArray new];
  return self;
}
- (void)stream:(SCStream *)stream didOutputSampleBuffer:(CMSampleBufferRef)b ofType:(SCStreamOutputType)type {
  uint64_t agora = mach_absolute_time();
  NSArray *lista = (__bridge NSArray *)CMSampleBufferGetSampleAttachmentsArray(b, false);
  NSDictionary *d = lista.firstObject;
  NSNumber *estado = d[SCStreamFrameInfoStatus] ?: @(-1);
  self.estados[estado] = @(self.estados[estado].intValue + 1);
  CVImageBufferRef img = CMSampleBufferGetImageBuffer(b);
  if (!img) return;
  if (self.ultimo) [self.intervalos addObject:@(ms(agora - self.ultimo))];
  self.ultimo = agora;
  uint64_t mostrado = [d[SCStreamFrameInfoDisplayTime] unsignedLongLongValue];
  if (mostrado && mostrado < agora) [self.atrasos addObject:@(ms(agora - mostrado))];
  size_t w = CVPixelBufferGetWidth(img), h = CVPixelBufferGetHeight(img);
  if (w != self.largura || h != self.altura) {
    self.largura = w;
    self.altura = h;
    say(@"    quadro %zux%zu %@ estado %@, linha %zu/%zu, superfície %d", w, h, fourcc(CVPixelBufferGetPixelFormatType(img)), estado,
        CVPixelBufferGetBytesPerRowOfPlane(img, 0), CVPixelBufferGetBytesPerRowOfPlane(img, 1), CVPixelBufferGetIOSurface(img) != NULL);
    say(@"      dados: %@", [[d description] stringByReplacingOccurrencesOfString:@"\n" withString:@" "]);
    if (!self.contou) {
      self.contou = YES;
      NSDictionary *an = CFBridgingRelease(CVBufferCopyAttachments(img, kCVAttachmentMode_ShouldPropagate));
      say(@"      cor: %@", [[an description] stringByReplacingOccurrencesOfString:@"\n" withString:@" "]);
    }
  }
  [self.presos addObject:(__bridge id)img];
  while ((int)self.presos.count > self.segura) [self.presos removeObjectAtIndex:0];
}
- (void)stream:(SCStream *)stream didStopWithError:(NSError *)error {
  say(@"    parou sozinha: %@ %ld %@", error.domain, (long)error.code, error.localizedDescription);
  if (self.aoParar) self.aoParar(error);
}
- (void)streamDidBecomeActive:(SCStream *)stream { say(@"    ficou ativa"); }
- (void)streamDidBecomeInactive:(SCStream *)stream { say(@"    ficou inativa"); }
- (void)resumo {
  say(@"    estados %@; intervalo %@; atraso até chegar %@", [[self.estados description] stringByReplacingOccurrencesOfString:@"\n" withString:@" "],
      percentis(self.intervalos), percentis(self.atrasos));
  [self.presos removeAllObjects];
}
@end

static SCStreamConfiguration *ajuste(size_t w, size_t h, int fila) {
  SCStreamConfiguration *c = [SCStreamConfiguration new];
  c.width = w;
  c.height = h;
  c.pixelFormat = kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange;
  c.colorMatrix = kCGDisplayStreamYCbCrMatrix_ITU_R_709_2;
  c.colorSpaceName = kCGColorSpaceSRGB;
  c.showsCursor = YES;
  c.capturesAudio = NO;
  c.queueDepth = fila;
  c.minimumFrameInterval = CMTimeMake(1, 60);
  return c;
}

static NSError *esperar(void (^comecar)(void (^)(NSError *)), const char *nome) {
  dispatch_semaphore_t s = dispatch_semaphore_create(0);
  __block NSError *erro = nil;
  uint64_t t = mach_absolute_time();
  comecar(^(NSError *e) {
    erro = e;
    dispatch_semaphore_signal(s);
  });
  long fora = dispatch_semaphore_wait(s, dispatch_time(DISPATCH_TIME_NOW, 10 * NSEC_PER_SEC));
  say(@"  %s: %.1f ms%s%@", nome, ms(mach_absolute_time() - t), fora ? " SEM RESPOSTA" : "",
      erro ? [NSString stringWithFormat:@" erro %@ %ld %@", erro.domain, (long)erro.code, erro.localizedDescription] : @"");
  return erro;
}

static SCShareableContent *conteudo(void) {
  dispatch_semaphore_t s = dispatch_semaphore_create(0);
  __block SCShareableContent *tudo = nil;
  [SCShareableContent getShareableContentExcludingDesktopWindows:NO
                                             onScreenWindowsOnly:YES
                                               completionHandler:^(SCShareableContent *c, NSError *e) {
                                                 tudo = c;
                                                 if (e) say(@"conteúdo: %@ %ld %@", e.domain, (long)e.code, e.localizedDescription);
                                                 dispatch_semaphore_signal(s);
                                               }];
  dispatch_semaphore_wait(s, dispatch_time(DISPATCH_TIME_NOW, 10 * NSEC_PER_SEC));
  return tudo;
}

static void capturar(SCDisplay *tela, int fila, int segura, double segundos, void (^meio)(SCStream *, SCContentFilter *)) {
  SCContentFilter *f = [[SCContentFilter alloc] initWithDisplay:tela excludingWindows:@[]];
  size_t w = f.contentRect.size.width * f.pointPixelScale, h = f.contentRect.size.height * f.pointPixelScale;
  Olho *olho = [Olho new];
  olho.segura = segura;
  SCStream *s = [[SCStream alloc] initWithFilter:f configuration:ajuste(w, h, fila) delegate:olho];
  dispatch_queue_t q = dispatch_queue_create("olho", DISPATCH_QUEUE_SERIAL);
  NSError *e = nil;
  say(@"CAPTURA %zux%zu, fila %d, segurando %d", w, h, fila, segura);
  if (![s addStreamOutput:olho type:SCStreamOutputTypeScreen sampleHandlerQueue:q error:&e]) say(@"  saída: %@", e);
  if (esperar(^(void (^fim)(NSError *)) { [s startCaptureWithCompletionHandler:fim]; }, "começar")) return;
  [NSThread sleepForTimeInterval:segundos];
  if (meio) meio(s, f);
  esperar(^(void (^fim)(NSError *)) { [s stopCaptureWithCompletionHandler:fim]; }, "parar");
  dispatch_sync(q, ^{ [olho resumo]; });
}

static void provas(void) {
  say(@"permissão de gravar a tela: %d", CGPreflightScreenCaptureAccess());
  SCShareableContent *c = conteudo();
  say(@"conteúdo: %lu telas, %lu janelas", (unsigned long)c.displays.count, (unsigned long)c.windows.count);
  for (SCDisplay *d in c.displays) {
    SCContentFilter *f = [[SCContentFilter alloc] initWithDisplay:d excludingWindows:@[]];
    say(@"  tela %u: %ldx%ld, lugar %@; filtro: %@ x%.1f estilo %ld, telas %lu", d.displayID, (long)d.width, (long)d.height,
        NSStringFromRect(d.frame), NSStringFromRect(f.contentRect), f.pointPixelScale, (long)f.style, (unsigned long)f.includedDisplays.count);
  }
  SCDisplay *tela = c.displays.firstObject;
  if (!tela) return;
  capturar(tela, 4, 2, 3, nil);
  capturar(tela, 4, 3, 3, nil);
  capturar(tela, 3, 2, 3, nil);
  capturar(tela, 3, 3, 3, nil);
  capturar(tela, 2, 1, 2, nil);
  capturar(tela, 8, 3, 2, nil);
  // Outro tamanho no meio, como quando a qualidade muda.
  capturar(tela, 4, 2, 1, ^(SCStream *s, SCContentFilter *f) {
    esperar(^(void (^fim)(NSError *)) { [s updateConfiguration:ajuste(640, 480, 4) completionHandler:fim]; }, "mudar o tamanho");
    [NSThread sleepForTimeInterval:1];
  });
  // Outro modo de vídeo no meio, como quando a pessoa muda a resolução.
  capturar(tela, 4, 2, 1, ^(SCStream *s, SCContentFilter *f) {
    CGDisplayModeRef antes = CGDisplayCopyDisplayMode(tela.displayID);
    NSArray *modos = CFBridgingRelease(CGDisplayCopyAllDisplayModes(tela.displayID, NULL));
    for (id m in modos) {
      CGDisplayModeRef novo = (__bridge CGDisplayModeRef)m;
      if (CGDisplayModeGetWidth(novo) == CGDisplayModeGetWidth(antes)) continue;
      CGError e = CGDisplaySetDisplayMode(tela.displayID, novo, NULL);
      say(@"  modo %zux%zu: %d", CGDisplayModeGetWidth(novo), CGDisplayModeGetHeight(novo), e);
      break;
    }
    [NSThread sleepForTimeInterval:2];
    say(@"  agora o filtro diz %@ x%.1f e a tela %@", NSStringFromRect(f.contentRect), f.pointPixelScale,
        NSStringFromRect(CGDisplayBounds(tela.displayID)));
    SCContentFilter *g = [[SCContentFilter alloc] initWithDisplay:conteudo().displays.firstObject excludingWindows:@[]];
    say(@"  um filtro novo diz %@ x%.1f", NSStringFromRect(g.contentRect), g.pointPixelScale);
    CGDisplaySetDisplayMode(tela.displayID, antes, NULL);
    [NSThread sleepForTimeInterval:2];
    CFRelease(antes);
  });
  // Abrir e fechar depressa.
  NSMutableArray *abrir = [NSMutableArray new], *fechar = [NSMutableArray new];
  SCContentFilter *f = [[SCContentFilter alloc] initWithDisplay:tela excludingWindows:@[]];
  for (int n = 0; n < 10; n++) {
    @autoreleasepool {
      Olho *olho = [Olho new];
      SCStream *s = [[SCStream alloc] initWithFilter:f configuration:ajuste(1024, 768, 4) delegate:olho];
      dispatch_queue_t q = dispatch_queue_create("olho", DISPATCH_QUEUE_SERIAL);
      [s addStreamOutput:olho type:SCStreamOutputTypeScreen sampleHandlerQueue:q error:nil];
      dispatch_semaphore_t v = dispatch_semaphore_create(0);
      uint64_t t = mach_absolute_time();
      [s startCaptureWithCompletionHandler:^(NSError *e) { dispatch_semaphore_signal(v); }];
      if (n % 2 == 0) dispatch_semaphore_wait(v, dispatch_time(DISPATCH_TIME_NOW, 5 * NSEC_PER_SEC));
      [abrir addObject:@(ms(mach_absolute_time() - t))];
      t = mach_absolute_time();
      dispatch_semaphore_t p = dispatch_semaphore_create(0);
      [s stopCaptureWithCompletionHandler:^(NSError *e) {
        if (e) say(@"    parar %d: %ld %@", n, (long)e.code, e.localizedDescription);
        dispatch_semaphore_signal(p);
      }];
      long fora = dispatch_semaphore_wait(p, dispatch_time(DISPATCH_TIME_NOW, 5 * NSEC_PER_SEC));
      [fechar addObject:@(ms(mach_absolute_time() - t))];
      if (fora) say(@"    parar %d: sem resposta", n);
    }
  }
  say(@"dez vezes: começar %@; parar %@", percentis(abrir), percentis(fechar));
}

// Outra tela, criada por outro processo, que some no meio da captura.
static void some(void) {
  SCDisplay *tela = nil;
  for (SCDisplay *d in conteudo().displays)
    if (d.displayID != CGMainDisplayID()) tela = d;
  say(@"segunda tela: %u %@", tela.displayID, NSStringFromRect(tela.frame));
  if (!tela) return;
  capturar(tela, 4, 2, 1, ^(SCStream *s, SCContentFilter *f) {
    [@"x" writeToFile:@"/tmp/remover-tela" atomically:YES encoding:NSUTF8StringEncoding error:nil];
    [NSThread sleepForTimeInterval:6];
  });
}

int main(int argc, char **argv) {
  @autoreleasepool {
    NSString *modo = argc > 1 ? @(argv[1]) : @"provas";
    [NSApplication sharedApplication];
    NSApp.activationPolicy = NSApplicationActivationPolicyAccessory;
    // Uma janela que muda sempre, para haver o que capturar.
    NSRect r = NSMakeRect(60, 60, 500, 300);
    NSScreen *onde = [modo isEqual:@"some"] ? NSScreen.screens.lastObject : NSScreen.mainScreen;
    NSWindow *w = [[NSWindow alloc] initWithContentRect:r styleMask:NSWindowStyleMaskBorderless backing:NSBackingStoreBuffered defer:NO screen:onde];
    w.level = NSFloatingWindowLevel;
    w.contentView.wantsLayer = YES;
    [w orderFrontRegardless];
    __block int n = 0;
    [NSTimer scheduledTimerWithTimeInterval:1 / 120.0 repeats:YES block:^(NSTimer *t) {
      n++;
      [CATransaction begin];
      [CATransaction setDisableActions:YES];
      w.contentView.layer.backgroundColor = [NSColor colorWithSRGBRed:(n % 60) / 60.0 green:0.4 blue:0.7 alpha:1].CGColor;
      [CATransaction commit];
    }];
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
      if ([modo isEqual:@"some"]) some();
      else provas();
      exit(0);
    });
    [NSApp run];
  }
  return 0;
}
