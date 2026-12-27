// PROVISÓRIO: procura um jeito de o próprio programa fechar o seletor do sistema. Só no runner descartável.
#import "comum.h"

static int abertas(void) {
  int n = 0;
  for (NSDictionary *d in (NSArray *)CFBridgingRelease(CGWindowListCopyWindowInfo(kCGWindowListOptionOnScreenOnly, kCGNullWindowID))) {
    NSRunningApplication *a = [NSRunningApplication runningApplicationWithProcessIdentifier:[d[(id)kCGWindowOwnerPID] intValue]];
    if ([a.bundleIdentifier isEqual:@"com.apple.controlcenter"] && [d[(id)kCGWindowLayer] intValue] == 499) n++;
  }
  return n;
}

@interface Ouvinte : NSObject <SCContentSharingPickerObserver>
@end
@implementation Ouvinte
- (void)contentSharingPicker:(SCContentSharingPicker *)p didCancelForStream:(SCStream *)s {
  say(@"   aviso: cancelado");
}
- (void)contentSharingPicker:(SCContentSharingPicker *)p didUpdateWithFilter:(SCContentFilter *)f forStream:(SCStream *)s {
  say(@"   aviso: escolhido");
}
- (void)contentSharingPickerStartDidFailWithError:(NSError *)e {
  say(@"   aviso: %@", e);
}
@end

static void abrir(void) {
  SCContentSharingPicker *p = SCContentSharingPicker.sharedPicker;
  SCContentSharingPickerConfiguration *c = [SCContentSharingPickerConfiguration new];
  c.allowedPickerModes = SCContentSharingPickerModeSingleDisplay;
  c.allowsChangingSelectedContent = NO;
  p.defaultConfiguration = c;
  p.active = YES;
  [p presentPickerUsingContentStyle:SCShareableContentStyleDisplay];
}

int main(void) {
  @autoreleasepool {
    [NSApplication sharedApplication];
    [NSApp setActivationPolicy:NSApplicationActivationPolicyRegular];
    static Ouvinte *ouvinte;
    static NSWindow *janela;
    ouvinte = [Ouvinte new];
    SCContentSharingPicker *p = SCContentSharingPicker.sharedPicker;
    [p addObserver:ouvinte];
    NSArray *passos = @[
      @[ @"configuração sem nenhum modo", ^{ p.defaultConfiguration = [SCContentSharingPickerConfiguration new];
         SCContentSharingPickerConfiguration *c = [SCContentSharingPickerConfiguration new];
         c.allowedPickerModes = 0;
         p.defaultConfiguration = c; } ],
      @[ @"pedir com o estilo nenhum", ^{ [p presentPickerUsingContentStyle:SCShareableContentStyleNone]; } ],
      @[ @"ativar o programa", ^{ [NSApp activateIgnoringOtherApps:YES]; } ],
      @[ @"uma janela nossa na frente", ^{
         janela = [[NSWindow alloc] initWithContentRect:NSMakeRect(200, 200, 300, 200) styleMask:NSWindowStyleMaskTitled backing:NSBackingStoreBuffered defer:NO];
         [janela makeKeyAndOrderFront:nil]; } ],
      @[ @"esconder o programa", ^{ [NSApp hide:nil]; } ],
      @[ @"desativar e ativar o seletor", ^{ p.active = NO; p.active = YES; } ],
      @[ @"retirar quem ouve, sem modos e desativar", ^{ [p removeObserver:ouvinte];
         SCContentSharingPickerConfiguration *c = [SCContentSharingPickerConfiguration new];
         c.allowedPickerModes = 0;
         p.defaultConfiguration = c;
         p.maximumStreamCount = @0;
         p.active = NO; } ],
    ];
    dispatch_async(dispatch_get_global_queue(0, 0), ^{
      for (NSArray *passo in passos) {
        dispatch_sync(dispatch_get_main_queue(), ^{ if (!abertas()) abrir(); });
        for (int i = 0; i < 50 && !abertas(); i++) usleep(100000);
        sleep(1);
        int antes = abertas();
        dispatch_sync(dispatch_get_main_queue(), passo[1]);
        sleep(2);
        say(@"%@: %d janelas do seletor antes, %d depois", passo[0], antes, abertas());
      }
      exit(0);
    });
    [NSApp run];
  }
  return 0;
}
