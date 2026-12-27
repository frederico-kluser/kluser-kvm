// PROVISÓRIO: abre o seletor do sistema e conta quadros do que for escolhido.
// seletor <registro> [fecha <s>] [solta] [presente] [prende]
#import "comum.h"

@interface Pessoa : NSObject <SCContentSharingPickerObserver, SCStreamOutput, SCStreamDelegate>
@property SCStream *stream;
@property int quadros;
@property uint64_t escolhido;
@end

@implementation Pessoa
- (void)contentSharingPicker:(SCContentSharingPicker *)p didCancelForStream:(SCStream *)s {
  say(@"CANCELADO, na principal %d, com captura %d, ativo %d", NSThread.isMainThread, s != nil, p.isActive);
}
- (void)contentSharingPickerStartDidFailWithError:(NSError *)e {
  say(@"FALHOU AO ABRIR: %@ %ld %@", e.domain, (long)e.code, e.localizedDescription);
}
- (void)contentSharingPicker:(SCContentSharingPicker *)p didUpdateWithFilter:(SCContentFilter *)f forStream:(SCStream *)s {
  say(@"ESCOLHIDO, na principal %d, com captura %d: estilo %ld, %@ x%.1f, telas %lu (%u), janelas %lu, apps %lu", NSThread.isMainThread,
      s != nil, (long)f.style, NSStringFromRect(f.contentRect), f.pointPixelScale, (unsigned long)f.includedDisplays.count,
      f.includedDisplays.firstObject.displayID, (unsigned long)f.includedWindows.count, (unsigned long)f.includedApplications.count);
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
    say(@"começar: %@ (%.1f ms depois da escolha)", e ? [NSString stringWithFormat:@"%@ %ld %@", e.domain, (long)e.code, e.localizedDescription] : @"certo",
        ms(mach_absolute_time() - self.escolhido));
  }];
}
- (void)stream:(SCStream *)s didOutputSampleBuffer:(CMSampleBufferRef)b ofType:(SCStreamOutputType)t {
  if (!CMSampleBufferGetImageBuffer(b)) return;
  if (self.quadros++ == 0) say(@"primeiro quadro %.1f ms depois da escolha", ms(mach_absolute_time() - self.escolhido));
}
- (void)stream:(SCStream *)s didStopWithError:(NSError *)e {
  say(@"PAROU: %@ %ld %@", e.domain, (long)e.code, e.localizedDescription);
}
@end

int main(int argc, char **argv) {
  @autoreleasepool {
    NSMutableArray<NSString *> *a = [NSMutableArray new];
    for (int i = 1; i < argc; i++) [a addObject:@(argv[i])];
    if (a.count) saida = fopen(a.firstObject.UTF8String, "w");
    double (^valor)(NSString *) = ^(NSString *nome) {
      NSUInteger i = [a indexOfObject:nome];
      return i == NSNotFound ? 0.0 : a[i + 1].doubleValue;
    };
    [NSApplication sharedApplication];
    NSApp.activationPolicy = NSApplicationActivationPolicyRegular;
    NSWindow *w = [[NSWindow alloc] initWithContentRect:NSMakeRect(20, 500, 260, 90)
                                              styleMask:NSWindowStyleMaskTitled
                                                backing:NSBackingStoreBuffered
                                                  defer:NO];
    w.title = @"Ensaio do seletor";
    [w orderFrontRegardless];
    say(@"pid %d, pacote %@, permissão de gravar a tela %d", getpid(), NSBundle.mainBundle.bundleIdentifier, CGPreflightScreenCaptureAccess());
    Pessoa *eu = [Pessoa new];
    SCContentSharingPicker *p = SCContentSharingPicker.sharedPicker;
    say(@"seletor: ativo %d, máximo %@, modos %lu, troca %d", p.isActive, p.maximumStreamCount,
        (unsigned long)p.defaultConfiguration.allowedPickerModes, p.defaultConfiguration.allowsChangingSelectedContent);
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, NSEC_PER_SEC), dispatch_get_main_queue(), ^{
      [NSApp activate];
      SCContentSharingPickerConfiguration *c = [SCContentSharingPickerConfiguration new];
      c.allowedPickerModes = SCContentSharingPickerModeSingleDisplay;
      c.allowsChangingSelectedContent = NO;
      p.defaultConfiguration = c;
      p.maximumStreamCount = @1;
      [p addObserver:eu];
      p.active = YES;
      if ([a containsObject:@"presente"]) [p present];
      else [p presentPickerUsingContentStyle:SCShareableContentStyleDisplay];
      say(@"pedido: ativo %d", p.isActive);
    });
    if ([a containsObject:@"fecha"])
      dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)(valor(@"fecha") * NSEC_PER_SEC)), dispatch_get_main_queue(), ^{
        if ([a containsObject:@"solta"]) [p removeObserver:eu];
        p.active = NO;
        say(@"fechado pelo programa: ativo %d", p.isActive);
        if (eu.stream) [eu.stream stopCaptureWithCompletionHandler:^(NSError *e) { say(@"parar: %@", e ? @(e.code) : @"certo"); }];
        if ([a containsObject:@"prende"]) {
          say(@"principal presa");
          [NSThread sleepForTimeInterval:5];
        }
      });
    [NSTimer scheduledTimerWithTimeInterval:2 repeats:YES block:^(NSTimer *t) {
      [w setTitle:[NSString stringWithFormat:@"Ensaio %d", eu.quadros]];
      say(@"quadros %d, seletor ativo %d, permissão %d", eu.quadros, p.isActive, CGPreflightScreenCaptureAccess());
    }];
    [NSApp run];
  }
  return 0;
}
