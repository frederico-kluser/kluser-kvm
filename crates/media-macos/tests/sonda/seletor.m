// PROVISÓRIO: abre o seletor do sistema e obedece a ordens da entrada padrão, uma por linha.
// seletor <registro> [quieto]
#import "comum.h"
#import <objc/runtime.h>

@interface Pessoa : NSObject <SCContentSharingPickerObserver, SCStreamOutput, SCStreamDelegate>
@property SCStream *stream;
@property int quadros;
@property int parados;
@property uint64_t escolhido;
@property NSString *ultimo;
@end

static NSString *erro(NSError *e) { return e ? [NSString stringWithFormat:@"%@ %ld %@", e.domain, (long)e.code, e.localizedDescription] : @"certo"; }

@implementation Pessoa
- (void)contentSharingPicker:(SCContentSharingPicker *)p didCancelForStream:(SCStream *)s {
  say(@"CANCELADO, na principal %d, com captura %d, ativo %d", NSThread.isMainThread, s != nil, p.isActive);
}
- (void)contentSharingPickerStartDidFailWithError:(NSError *)e { say(@"FALHOU AO ABRIR: %@", erro(e)); }
- (void)contentSharingPicker:(SCContentSharingPicker *)p didUpdateWithFilter:(SCContentFilter *)f forStream:(SCStream *)s {
  say(@"ESCOLHIDO, na principal %d, com captura %d: estilo %ld, %@ x%.1f, telas %lu (%u)", NSThread.isMainThread, s != nil,
      (long)f.style, NSStringFromRect(f.contentRect), f.pointPixelScale, (unsigned long)f.includedDisplays.count,
      f.includedDisplays.firstObject.displayID);
  if (self.stream) return;
  self.escolhido = mach_absolute_time();
  SCStreamConfiguration *c = [SCStreamConfiguration new];
  c.width = f.contentRect.size.width * f.pointPixelScale;
  c.height = f.contentRect.size.height * f.pointPixelScale;
  c.pixelFormat = kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange;
  c.colorMatrix = kCGDisplayStreamYCbCrMatrix_ITU_R_709_2;
  c.colorSpaceName = kCGColorSpaceSRGB;
  c.queueDepth = 4;
  c.minimumFrameInterval = CMTimeMake(1, 60);
  self.stream = [[SCStream alloc] initWithFilter:f configuration:c delegate:self];
  NSError *e = nil;
  [self.stream addStreamOutput:self type:SCStreamOutputTypeScreen sampleHandlerQueue:dispatch_queue_create("olho", 0) error:&e];
  if (e) say(@"saída: %@", e);
  [self.stream startCaptureWithCompletionHandler:^(NSError *e) {
    say(@"começar: %@ (%.1f ms depois da escolha)", erro(e), ms(mach_absolute_time() - self.escolhido));
  }];
}
- (void)stream:(SCStream *)s didOutputSampleBuffer:(CMSampleBufferRef)b ofType:(SCStreamOutputType)t {
  NSDictionary *d = ((__bridge NSArray *)CMSampleBufferGetSampleAttachmentsArray(b, false)).firstObject;
  CVImageBufferRef img = CMSampleBufferGetImageBuffer(b);
  NSString *agora = [NSString stringWithFormat:@"estado %@, imagem %d", d[SCStreamFrameInfoStatus], img != NULL];
  if (![agora isEqual:self.ultimo] && ++self.parados < 40) {
    self.ultimo = agora;
    say(@"%@ (%d quadros)", agora, self.quadros);
  }
  if (!img || self.quadros++) return;
  // Se a imagem tem conteúdo ou veio preta.
  CVPixelBufferLockBaseAddress(img, kCVPixelBufferLock_ReadOnly);
  const uint8_t *y = CVPixelBufferGetBaseAddressOfPlane(img, 0);
  size_t linha = CVPixelBufferGetBytesPerRowOfPlane(img, 0), w = CVPixelBufferGetWidth(img), h = CVPixelBufferGetHeight(img);
  int menor = 255, maior = 0;
  for (size_t r = 0; r < h; r += 4)
    for (size_t x = 0; x < w; x += 4) {
      int v = y[r * linha + x];
      menor = MIN(menor, v);
      maior = MAX(maior, v);
    }
  CVPixelBufferUnlockBaseAddress(img, kCVPixelBufferLock_ReadOnly);
  say(@"primeiro quadro %.1f ms depois da escolha, luz de %d a %d", ms(mach_absolute_time() - self.escolhido), menor, maior);
}
- (void)stream:(SCStream *)s didStopWithError:(NSError *)e {
  say(@"PAROU: %@, seletor ativo %d", erro(e), SCContentSharingPicker.sharedPicker.isActive);
}
@end

static void obedecer(NSString *ordem, Pessoa *eu) {
  SCContentSharingPicker *p = SCContentSharingPicker.sharedPicker;
  if ([ordem isEqual:@"prepara"]) {
    SCContentSharingPickerConfiguration *c = [SCContentSharingPickerConfiguration new];
    c.allowedPickerModes = SCContentSharingPickerModeSingleDisplay;
    c.allowsChangingSelectedContent = NO;
    p.defaultConfiguration = c;
    p.maximumStreamCount = @1;
    [p addObserver:eu];
    p.active = YES;
  } else if ([ordem isEqual:@"abre"]) [p presentPickerUsingContentStyle:SCShareableContentStyleDisplay];
  else if ([ordem isEqual:@"nada"]) [p presentPickerUsingContentStyle:SCShareableContentStyleNone];
  else if ([ordem isEqual:@"presente"]) [p present];
  else if ([ordem isEqual:@"ativo"]) p.active = YES;
  else if ([ordem isEqual:@"inativo"]) p.active = NO;
  else if ([ordem isEqual:@"solta"]) [p removeObserver:eu];
  else if ([ordem isEqual:@"mexe"]) {
    __block int n = 0;
    NSWindow *w = NSApp.windows.firstObject;
    w.contentView.wantsLayer = YES;
    [NSTimer scheduledTimerWithTimeInterval:1 / 60.0 repeats:YES block:^(NSTimer *t) {
      n++;
      w.contentView.layer.backgroundColor = [NSColor colorWithSRGBRed:(n % 60) / 60.0 green:0.4 blue:0.7 alpha:1].CGColor;
    }];
  }
  else if ([ordem isEqual:@"zero"]) p.maximumStreamCount = @0;
  else if ([ordem isEqual:@"configura"]) {
    SCContentSharingPickerConfiguration *c = [SCContentSharingPickerConfiguration new];
    c.allowedPickerModes = SCContentSharingPickerModeSingleWindow;
    p.defaultConfiguration = c;
  } else if ([ordem isEqual:@"para"]) {
    SCStream *s = eu.stream;
    eu.stream = nil;
    uint64_t t = mach_absolute_time();
    [s stopCaptureWithCompletionHandler:^(NSError *e) { say(@"parar: %@ em %.1f ms", erro(e), ms(mach_absolute_time() - t)); }];
  } else if ([ordem isEqual:@"sai"]) exit(0);
  else if ([ordem isEqual:@"termina"]) [NSApp terminate:nil];
  else if ([ordem isEqual:@"metodos"]) {
    for (NSString *nome in @[ @"SCContentSharingPicker", @"SCContentSharingPickerConfiguration" ]) {
      unsigned n = 0;
      Method *m = class_copyMethodList(NSClassFromString(nome), &n);
      NSMutableArray *a = [NSMutableArray new];
      for (unsigned i = 0; i < n; i++) [a addObject:NSStringFromSelector(method_getName(m[i]))];
      free(m);
      say(@"%@: %@", nome, [[a sortedArrayUsingSelector:@selector(compare:)] componentsJoinedByString:@" "]);
    }
  }
  say(@"> %@: ativo %d, quadros %d", ordem, p.isActive, eu.quadros);
}

int main(int argc, char **argv) {
  @autoreleasepool {
    if (argc > 1) saida = fopen(argv[1], "w");
    BOOL quieto = argc > 2 && !strcmp(argv[2], "quieto");
    NSString *fila = argc > 3 ? @(argv[3]) : nil;
    [NSApplication sharedApplication];
    NSApp.activationPolicy = quieto ? NSApplicationActivationPolicyAccessory : NSApplicationActivationPolicyRegular;
    if (!quieto) {
      NSWindow *w = [[NSWindow alloc] initWithContentRect:NSMakeRect(20, 500, 260, 90)
                                                styleMask:NSWindowStyleMaskTitled
                                                  backing:NSBackingStoreBuffered
                                                    defer:NO];
      w.title = @"Ensaio";
      [w orderFrontRegardless];
    }
    say(@"pid %d, pacote %@, permissão de gravar a tela %d", getpid(), NSBundle.mainBundle.bundleIdentifier, CGPreflightScreenCaptureAccess());
    Pessoa *eu = [Pessoa new];
    [NSThread detachNewThreadWithBlock:^{
      FILE *f = fila ? fopen(fila.UTF8String, "r") : stdin;
      char linha[128];
      while (fgets(linha, sizeof linha, f)) {
        NSString *ordem = [@(linha) stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet];
        dispatch_async(dispatch_get_main_queue(), ^{ obedecer(ordem, eu); });
      }
    }];
    [NSApp run];
  }
  return 0;
}
