// Sonda só de leitura: permissões, sessão, janela ativa, taps e estado de entrada. Não aplica nada.
#import <AppKit/AppKit.h>
#import <ApplicationServices/ApplicationServices.h>
#import <Carbon/Carbon.h>
#import <IOKit/hidsystem/IOHIDLib.h>
int main(void) {
  @autoreleasepool {
    printf("AXIsProcessTrusted=%d post=%d listen=%d screen=%d\n", AXIsProcessTrusted(),
           CGPreflightPostEventAccess(), CGPreflightListenEventAccess(), CGPreflightScreenCaptureAccess());
    printf("IOHIDCheckAccess post=%d listen=%d (0=concedido 1=negado 2=desconhecido)\n",
           IOHIDCheckAccess(kIOHIDRequestTypePostEvent), IOHIDCheckAccess(kIOHIDRequestTypeListenEvent));
    CFDictionaryRef d = CGSessionCopyCurrentDictionary();
    if (d) {
      NSDictionary *n = (__bridge NSDictionary *)d;
      for (NSString *k in n) {
        if ([k containsString:@"UserName"] || [k containsString:@"LongUserName"]) { printf("  %s=<omitido>\n", k.UTF8String); continue; }
        printf("  %s=%s\n", k.UTF8String, [[n[k] description] UTF8String]);
      }
    } else printf("sem dicionario de sessao\n");
    printf("secure input=%d\n", IsSecureEventInputEnabled());
    printf("ocioso HID=%.1fs sessao=%.1fs\n",
           CGEventSourceSecondsSinceLastEventType(kCGEventSourceStateHIDSystemState, kCGAnyInputEventType),
           CGEventSourceSecondsSinceLastEventType(kCGEventSourceStateCombinedSessionState, kCGAnyInputEventType));
    NSRunningApplication *f = NSWorkspace.sharedWorkspace.frontmostApplication;
    printf("frente: %s pid=%d\n", f.bundleIdentifier.UTF8String ?: "-", f.processIdentifier);
    uint32_t n = 0; CGEventTapInformation t[64];
    CGGetEventTapList(64, t, &n);
    printf("taps=%u\n", n);
    for (uint32_t i = 0; i < n; i++)
      printf("  id=%u ponto=%d opt=%d mask=%llx pid=%d ativo=%d lat us %.0f/%.0f/%.0f\n", t[i].eventTapID, t[i].tapPoint, t[i].options,
             t[i].eventsOfInterest, t[i].tappingProcess, t[i].enabled, t[i].minUsecLatency, t[i].avgUsecLatency, t[i].maxUsecLatency);
    printf("delay=%.3f interval=%.4f dbl=%.3f\n", NSEvent.keyRepeatDelay, NSEvent.keyRepeatInterval, NSEvent.doubleClickInterval);
    uint32_t c = 0; CGDirectDisplayID ids[16];
    CGGetActiveDisplayList(16, ids, &c);
    for (uint32_t i = 0; i < c; i++) { CGRect r = CGDisplayBounds(ids[i]);
      printf("tela %u: %.0f,%.0f %.0fx%.0f principal=%d\n", ids[i], r.origin.x, r.origin.y, r.size.width, r.size.height, CGDisplayIsMain(ids[i])); }
    CGEventRef e = CGEventCreate(NULL); CGPoint p = CGEventGetLocation(e); printf("cursor %.2f,%.2f\n", p.x, p.y); CFRelease(e);
    printf("flags HID=%llx sessao=%llx\n", CGEventSourceFlagsState(kCGEventSourceStateHIDSystemState), CGEventSourceFlagsState(kCGEventSourceStateCombinedSessionState));
  }
  return 0;
}
