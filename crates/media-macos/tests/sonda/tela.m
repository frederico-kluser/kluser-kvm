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
@property NSString *geometria;
@property NSNumber *estadoAntes;
@property(copy) void (^aoParar)(NSError *);
@property double desvio;
@property uint64_t primeiro;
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
  if (estado.intValue > 1 || (self.estadoAntes && self.estadoAntes.intValue > 1)) say(@"    estado %@, imagem %d", estado, CMSampleBufferGetImageBuffer(b) != NULL);
  self.estadoAntes = estado;
  CVImageBufferRef img = CMSampleBufferGetImageBuffer(b);
  if (!img) return;
  if (self.ultimo) [self.intervalos addObject:@(ms(agora - self.ultimo))];
  self.ultimo = agora;
  uint64_t mostrado = [d[SCStreamFrameInfoDisplayTime] unsignedLongLongValue];
  if (mostrado && mostrado < agora) [self.atrasos addObject:@(ms(agora - mostrado))];
  if (!self.primeiro) self.primeiro = agora;
  double dito = CMTimeGetSeconds(CMSampleBufferGetPresentationTimeStamp(b)) * 1000;
  if (mostrado) self.desvio = MAX(self.desvio, fabs(dito - ms(mostrado)));
  size_t w = CVPixelBufferGetWidth(img), h = CVPixelBufferGetHeight(img);
  NSString *(^curto)(NSString *) = ^(NSString *chave) {
    CGRect r = CGRectNull;
    CGRectMakeWithDictionaryRepresentation((__bridge CFDictionaryRef)d[chave], &r);
    return NSStringFromRect(r);
  };
  NSString *g = [NSString stringWithFormat:@"imagem %zux%zu, conteúdo %@, escala do conteúdo %@, da tela %@, na tela %@", w, h,
                 curto(SCStreamFrameInfoContentRect), d[SCStreamFrameInfoContentScale], d[SCStreamFrameInfoScaleFactor], curto(SCStreamFrameInfoScreenRect)];
  if (![g isEqual:self.geometria]) {
    self.geometria = g;
    say(@"    %@", g);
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
  say(@"    %.1f imagens por segundo; horário da amostra e da tela diferem até %.3f ms", self.intervalos.count * 1000.0 / ms(self.ultimo - self.primeiro), self.desvio);
  [self.presos removeAllObjects];
}
@end

static CMTime cadencia = {1, 60, kCMTimeFlags_Valid, 0};
static volatile BOOL anima = YES;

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
  c.minimumFrameInterval = cadencia;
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

static CGDirectDisplayID principal(void) { return CGMainDisplayID(); }

static BOOL modo(size_t w, size_t h) {
  NSArray *modos = CFBridgingRelease(CGDisplayCopyAllDisplayModes(principal(), NULL));
  for (id m in modos) {
    CGDisplayModeRef novo = (__bridge CGDisplayModeRef)m;
    if (CGDisplayModeGetWidth(novo) != w || CGDisplayModeGetHeight(novo) != h) continue;
    uint64_t t = mach_absolute_time();
    CGError e = CGDisplaySetDisplayMode(principal(), novo, NULL);
    say(@"  modo %zux%zu: %d em %.0f ms; pixels %zux%zu", w, h, e, ms(mach_absolute_time() - t), CGDisplayModeGetPixelWidth(novo), CGDisplayModeGetPixelHeight(novo));
    return e == 0;
  }
  say(@"  sem modo %zux%zu", w, h);
  return NO;
}

static void mudou(CGDirectDisplayID d, CGDisplayChangeSummaryFlags f, void *x) {
  say(@"  aviso de mudança: tela %u, sinais 0x%x, na principal %d, agora %@", d, f, NSThread.isMainThread, NSStringFromRect(CGDisplayBounds(d)));
}

static void provas(void) {
  SCShareableContent *c = conteudo();
  SCDisplay *tela = c.displays.firstObject;
  if (!tela) return;
  dispatch_sync(dispatch_get_main_queue(), ^{ CGDisplayRegisterReconfigurationCallback(mudou, NULL); });
  NSMutableArray *nomes = [NSMutableArray new];
  for (id m in (NSArray *)CFBridgingRelease(CGDisplayCopyAllDisplayModes(principal(), NULL)))
    [nomes addObject:[NSString stringWithFormat:@"%zux%zu@%.0f", CGDisplayModeGetWidth((__bridge CGDisplayModeRef)m), CGDisplayModeGetHeight((__bridge CGDisplayModeRef)m), CGDisplayModeGetRefreshRate((__bridge CGDisplayModeRef)m)]];
  say(@"modos: %@", [nomes componentsJoinedByString:@" "]);
  // Outra proporção no meio, primeiro sem reagir e depois com o tamanho novo pedido à captura.
  capturar(tela, 4, 2, 1, ^(SCStream *s, SCContentFilter *f) {
    if (!modo(1920, 1080)) return;
    [NSThread sleepForTimeInterval:2];
    esperar(^(void (^fim)(NSError *)) { [s updateConfiguration:ajuste(1920, 1080, 4) completionHandler:fim]; }, "tamanho novo");
    [NSThread sleepForTimeInterval:2];
  });
  // Já em 1080p: ritmo e atraso.
  capturar(conteudo().displays.firstObject, 4, 2, 4, nil);
  modo(1024, 768);
  [NSThread sleepForTimeInterval:1];
}

static void ritmo(void) {
  uint64_t t = mach_absolute_time();
  double soma = 0;
  for (int i = 0; i < 10000; i++) soma += CGDisplayBounds(principal()).size.width;
  say(@"CGDisplayBounds: %.3f us (%.0f)", ms(mach_absolute_time() - t) / 10, soma);
  t = mach_absolute_time();
  for (int i = 0; i < 1000; i++) {
    CGDirectDisplayID ids[32];
    uint32_t n = 0;
    CGGetActiveDisplayList(32, ids, &n);
    soma += n;
  }
  say(@"CGGetActiveDisplayList: %.3f us", ms(mach_absolute_time() - t));
  t = mach_absolute_time();
  for (int i = 0; i < 1000; i++) CGDisplayModeRelease(CGDisplayCopyDisplayMode(principal()));
  say(@"CGDisplayCopyDisplayMode: %.3f us", ms(mach_absolute_time() - t));
  modo(1920, 1080);
  [NSThread sleepForTimeInterval:1];
  for (int volta = 0; volta < 2; volta++)
    for (NSNumber *n in @[ @60, @90, @120, @0 ]) {
      cadencia = n.intValue ? CMTimeMake(1, n.intValue) : kCMTimeZero;
      say(@"NO MÁXIMO %@ POR SEGUNDO", n);
      capturar(conteudo().displays.firstObject, 4, 2, 4, nil);
    }
  modo(1024, 768);
  [NSThread sleepForTimeInterval:1];
}

static void mover(CGDirectDisplayID d, int x, int y) {
  CGDisplayConfigRef c = NULL;
  CGBeginDisplayConfiguration(&c);
  CGConfigureDisplayOrigin(c, d, x, y);
  CGError e = CGCompleteDisplayConfiguration(c, kCGConfigureForSession);
  say(@"  lugar pedido %d,%d: %d, agora %@", x, y, e, NSStringFromRect(CGDisplayBounds(d)));
}

// A tela muda de lugar, com e sem algo mudando nela, e a captura muda de tamanho com a tela parada.
static void lugar(void) {
  SCDisplay *tela = nil;
  for (SCDisplay *d in conteudo().displays)
    if (d.displayID != CGMainDisplayID()) tela = d;
  if (!tela) return;
  CGDirectDisplayID id = tela.displayID;
  capturar(tela, 4, 2, 1, ^(SCStream *s, SCContentFilter *f) {
    mover(id, 1024, 50);
    [NSThread sleepForTimeInterval:1];
    anima = NO;
    [NSThread sleepForTimeInterval:1];
    say(@"  tela parada");
    mover(id, -800, 120);
    [NSThread sleepForTimeInterval:2];
    mover(id, 1024, 0);
    [NSThread sleepForTimeInterval:2];
    esperar(^(void (^fim)(NSError *)) { [s updateConfiguration:ajuste(800, 600, 4) completionHandler:fim]; }, "tamanho novo");
    [NSThread sleepForTimeInterval:2];
    esperar(^(void (^fim)(NSError *)) { [s updateConfiguration:ajuste(1200, 900, 4) completionHandler:fim]; }, "tamanho novo");
    [NSThread sleepForTimeInterval:2];
    say(@"  outra tela se move");
    mover(CGMainDisplayID(), 0, 0);
    [NSThread sleepForTimeInterval:1];
    mover(id, -800, -100);
    [NSThread sleepForTimeInterval:1];
    anima = YES;
  });
}

static void parada(void) { capturar(conteudo().displays.firstObject, 4, 2, 6, nil); }

static void dorme(void) {
  capturar(conteudo().displays.firstObject, 4, 2, 1, ^(SCStream *s, SCContentFilter *f) {
    say(@"  dormir: %d", system("pmset displaysleepnow"));
    for (int i = 0; i < 6; i++) {
      [NSThread sleepForTimeInterval:1];
      say(@"  tela dormindo %d, ativa %d", CGDisplayIsAsleep(principal()), CGDisplayIsActive(principal()));
    }
    say(@"  acordar: %d", system("caffeinate -u -t 2"));
    [NSThread sleepForTimeInterval:3];
    say(@"  tela dormindo %d", CGDisplayIsAsleep(principal()));
  });
}

static void trava(void) {
  capturar(conteudo().displays.firstObject, 4, 2, 1, ^(SCStream *s, SCContentFilter *f) {
    CGEventRef a = CGEventCreateKeyboardEvent(NULL, 12, true), b = CGEventCreateKeyboardEvent(NULL, 12, false);
    CGEventSetFlags(a, kCGEventFlagMaskCommand | kCGEventFlagMaskControl);
    CGEventSetFlags(b, kCGEventFlagMaskCommand | kCGEventFlagMaskControl);
    CGEventPost(kCGHIDEventTap, a);
    CGEventPost(kCGHIDEventTap, b);
    say(@"  pedido para trancar");
    for (int i = 0; i < 8; i++) {
      [NSThread sleepForTimeInterval:1];
      NSDictionary *d = CFBridgingRelease(CGSessionCopyCurrentDictionary());
      say(@"  trancada %@", d[@"CGSSessionScreenIsLocked"]);
    }
  });
}

// Outra tela, criada por outro processo, que some no meio da captura.
static void some(void) {
  SCDisplay *tela = nil;
  for (SCDisplay *d in conteudo().displays)
    if (d.displayID != CGMainDisplayID()) tela = d;
  SCContentFilter *f = [[SCContentFilter alloc] initWithDisplay:tela excludingWindows:@[]];
  say(@"segunda tela: %u %@, no filtro %@ x%.1f", tela.displayID, NSStringFromRect(tela.frame), NSStringFromRect(f.contentRect), f.pointPixelScale);
  if (!tela) return;
  capturar(tela, 4, 2, 1, ^(SCStream *s, SCContentFilter *f) {
    [@"x" writeToFile:@"/tmp/remover-tela" atomically:YES encoding:NSUTF8StringEncoding error:nil];
    [NSThread sleepForTimeInterval:6];
  });
}

int main(int argc, char **argv) {
  @autoreleasepool {
    NSString *oque = argc > 1 ? @(argv[1]) : @"provas";
    [NSApplication sharedApplication];
    NSApp.activationPolicy = NSApplicationActivationPolicyAccessory;
    // Uma janela que muda sempre, para haver o que capturar.
    NSRect r = NSMakeRect(60, 60, 500, 300);
    NSScreen *onde = [oque isEqual:@"some"] || [oque isEqual:@"lugar"] ? NSScreen.screens.lastObject : NSScreen.mainScreen;
    NSWindow *w = [[NSWindow alloc] initWithContentRect:r styleMask:NSWindowStyleMaskBorderless backing:NSBackingStoreBuffered defer:NO screen:onde];
    w.level = NSFloatingWindowLevel;
    w.contentView.wantsLayer = YES;
    [w orderFrontRegardless];
    __block int n = 0;
    if (![oque isEqual:@"parada"]) [NSTimer scheduledTimerWithTimeInterval:1 / 120.0 repeats:YES block:^(NSTimer *t) {
      if (!anima) return;
      n++;
      [CATransaction begin];
      [CATransaction setDisableActions:YES];
      w.contentView.layer.backgroundColor = [NSColor colorWithSRGBRed:(n % 60) / 60.0 green:0.4 blue:0.7 alpha:1].CGColor;
      [CATransaction commit];
    }];
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
      if ([oque isEqual:@"some"]) some();
      else if ([oque isEqual:@"ritmo"]) ritmo();
      else if ([oque isEqual:@"lugar"]) lugar();
      else if ([oque isEqual:@"parada"]) parada();
      else if ([oque isEqual:@"dorme"]) dorme();
      else if ([oque isEqual:@"trava"]) trava();
      else provas();
      exit(0);
    });
    [NSApp run];
  }
  return 0;
}
