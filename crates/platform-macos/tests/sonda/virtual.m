// Teclado e mouse HID virtuais (IOHIDUserDevice) como fonte fiel ao hardware. Só no runner descartável.
#import "comum.h"
#import <IOKit/hidsystem/IOHIDUserDevice.h>
#import <IOKit/hidsystem/ev_keymap.h>
typedef int CGSConnectionID;
extern CGSConnectionID CGSMainConnectionID(void);
extern CGError CGSSetConnectionProperty(CGSConnectionID, CGSConnectionID, CFStringRef, CFTypeRef);
extern CGError CGSGetCurrentCursorLocation(CGSConnectionID, CGPoint *);
static const uint8_t desc[] = {
  0x05,0x01,0x09,0x06,0xA1,0x01,0x85,0x01,0x05,0x07,0x19,0xE0,0x29,0xE7,0x15,0x00,0x25,0x01,0x75,0x01,0x95,0x08,0x81,0x02,
  0x75,0x08,0x95,0x01,0x81,0x01,0x05,0x07,0x19,0x00,0x29,0xDD,0x15,0x00,0x26,0xDD,0x00,0x75,0x08,0x95,0x06,0x81,0x00,
  0x05,0x08,0x19,0x01,0x29,0x05,0x15,0x00,0x25,0x01,0x75,0x01,0x95,0x05,0x91,0x02,0x75,0x03,0x95,0x01,0x91,0x01,0xC0,
  0x05,0x01,0x09,0x02,0xA1,0x01,0x85,0x02,0x09,0x01,0xA1,0x00,0x05,0x09,0x19,0x01,0x29,0x05,0x15,0x00,0x25,0x01,0x75,0x01,0x95,0x05,0x81,0x02,0x75,0x03,0x95,0x01,0x81,0x01,
  0x05,0x01,0x09,0x30,0x09,0x31,0x16,0x01,0x80,0x26,0xFF,0x7F,0x75,0x10,0x95,0x02,0x81,0x06,0x09,0x38,0x15,0x81,0x25,0x7F,0x75,0x08,0x95,0x01,0x81,0x06,
  0x05,0x0C,0x0A,0x38,0x02,0x15,0x81,0x25,0x7F,0x75,0x08,0x95,0x01,0x81,0x06,0xC0,0xC0,
  0x05,0x0C,0x09,0x01,0xA1,0x01,0x85,0x03,0x15,0x00,0x26,0xFF,0x03,0x19,0x00,0x2A,0xFF,0x03,0x75,0x10,0x95,0x01,0x81,0x00,0xC0};
static IOHIDUserDeviceRef dev;
static IOReturn rel(const uint8_t *b, size_t n) { return IOHIDUserDeviceHandleReportWithTimeStamp(dev, mach_absolute_time(), b, n); }
static IOReturn mouse(uint8_t bt, int dx, int dy, int w, int hw) { uint8_t r[] = {2, bt, dx & 255, (dx >> 8) & 255, dy & 255, (dy >> 8) & 255, (uint8_t)w, (uint8_t)hw}; return rel(r, sizeof r); }
static IOReturn tecla(uint8_t mods, uint8_t k) { uint8_t r[] = {1, mods, 0, k, 0, 0, 0, 0, 0}; return rel(r, sizeof r); }
static IOReturn consumo(uint16_t u) { uint8_t r[] = {3, u & 255, u >> 8}; return rel(r, sizeof r); }
static CGPoint sessao(void) { CGEventRef e = CGEventCreate(NULL); CGPoint p = CGEventGetLocation(e); CFRelease(e); return p; }
static CGPoint desenhado(void) { CGPoint p = {-1, -1}; CGSGetCurrentCursorLocation(CGSMainConnectionID(), &p); return p; }
static double t0; static CFMachPortRef tap; static int engole, detalhe, recoloca; static long vistos, somax, somay; static CGPoint ancora;
#define LOG(...) do { printf("%8.1f ", agora() - t0); printf(__VA_ARGS__); } while (0)
static CGEventRef cb(CGEventTapProxy px, CGEventType t, CGEventRef e, void *u) { @autoreleasepool {
  if (t >= kCGEventTapDisabledByTimeout) { LOG("tap desativado %x\n", t); return e; }
  CGPoint l = CGEventGetLocation(e);
#define I(c) CGEventGetIntegerValueField(e, c)
#define D(c) CGEventGetDoubleValueField(e, c)
  if (t == kCGEventMouseMoved || t == kCGEventLeftMouseDragged) {
    vistos++; somax += I(kCGMouseEventDeltaX); somay += I(kCGMouseEventDeltaY);
    if (detalhe && (vistos <= 4 || vistos % 25 == 0)) LOG("  mov #%ld d=(%lld,%lld) dd=(%.4f,%.4f) crua=(%.4f,%.4f) loc=(%.3f,%.3f) estado=%lld pid=%lld marca=%llx flags=%llx\n", vistos, I(4), I(5), D(4), D(5), D(170), D(171), l.x, l.y, I(45), I(41), I(42), CGEventGetFlags(e));
    if (recoloca) { CGWarpMouseCursorPosition(ancora); if (recoloca == 2) CGAssociateMouseAndMouseCursorPosition(true); }
  } else if (t == kCGEventScrollWheel) {
    LOG("  roda linhas=(%lld,%lld) fixo=(%.4f,%.4f) ponto=(%lld,%lld)/(%.4f,%.4f) acel=(%.4f,%.4f) crua=(%.4f,%.4f) crua_i=(%lld,%lld) continuo=%lld fase=%lld inercia=%lld\n", I(11), I(12), D(93), D(94), I(96), I(97), D(96), D(97), D(176), D(175), D(178), D(177), I(178), I(177), I(88), I(99), I(123));
  } else if (t == kCGEventKeyDown || t == kCGEventKeyUp || t == kCGEventFlagsChanged) {
    LOG("  tecla tipo=%d codigo=%lld flags=%llx repete=%lld teclado=%lld estado=%lld\n", t, I(9), CGEventGetFlags(e), I(8), I(10), I(45));
  } else if (t == 14) {
    NSEvent *n = [NSEvent eventWithCGEvent:e];
    LOG("  sistema subtipo=%d data1=%lx data2=%lx flags=%llx\n", (int)n.subtype, (long)n.data1, (long)n.data2, CGEventGetFlags(e));
  } else LOG("  botao tipo=%d n=%lld clique=%lld loc=(%.1f,%.1f) flags=%llx\n", t, I(3), I(1), l.x, l.y, CGEventGetFlags(e));
  return engole ? NULL : e;
} }
static CFMachPortRef liga(CGEventMask m) {
  CFMachPortRef p = CGEventTapCreate(kCGSessionEventTap, kCGHeadInsertEventTap, kCGEventTapOptionDefault, m, cb, NULL);
  if (!p) { puts("sem tap"); exit(5); }
  CFRunLoopAddSource(CFRunLoopGetCurrent(), CFMachPortCreateRunLoopSource(NULL, p, 0), kCFRunLoopCommonModes); return p;
}
static void gira(double ms) { double f = agora() + ms; while (agora() < f) CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.005, false); }
static void fim(int s) { printf("    [agente] vistos=%ld soma=(%ld,%ld)\n", vistos, somax, somay); exit(0); }
static int agente(const char *modo) {
  alarm(15); setvbuf(stdout, NULL, _IOLBF, 0); signal(SIGTERM, fim); t0 = agora(); engole = 1; detalhe = 1; ancora = desenhado(); CGError r = 0, r2 = 0;
  if (!strncmp(modo, "janela", 6)) { // primeiro plano, com janela própria
    NSApplication *app = NSApplication.sharedApplication; [app setActivationPolicy:NSApplicationActivationPolicyRegular];
    NSWindow *w = [[NSWindow alloc] initWithContentRect:NSMakeRect(300, 300, 300, 200) styleMask:NSWindowStyleMaskTitled backing:NSBackingStoreBuffered defer:NO];
    [w makeKeyAndOrderFront:nil]; [app activateIgnoringOtherApps:YES]; CFRetain((__bridge CFTypeRef)w);
    double f = agora() + 1200; while (agora() < f) { NSEvent *e = [app nextEventMatchingMask:NSEventMaskAny untilDate:[NSDate dateWithTimeIntervalSinceNow:0.02] inMode:NSDefaultRunLoopMode dequeue:YES]; if (e) [app sendEvent:e]; }
    printf("    [agente] ativo=%d frente=%d eu=%d\n", app.isActive, frente(), getpid());
  }
  tap = liga(CGEventMaskBit(kCGEventMouseMoved) | CGEventMaskBit(kCGEventLeftMouseDragged));
  if (!strcmp(modo, "propriedade")) r2 = CGSSetConnectionProperty(CGSMainConnectionID(), CGSMainConnectionID(), CFSTR("SetsCursorInBackground"), kCFBooleanTrue);
  if (!strcmp(modo, "publico") || !strcmp(modo, "propriedade") || !strcmp(modo, "janela-dissocia")) r = CGAssociateMouseAndMouseCursorPosition(false);
  if (!strcmp(modo, "recoloca")) recoloca = 1;
  if (!strcmp(modo, "recoloca2")) recoloca = 2;
  if (!strcmp(modo, "passa")) engole = 0;
  printf("    [agente %s] pronto r=%d r2=%d\n", modo, r, r2);
  for (;;) gira(50);
}
static io_connect_t hid(void) { io_service_t s = IOServiceGetMatchingService(kIOMainPortDefault, IOServiceMatching(kIOHIDSystemClass)); io_connect_t c = 0; IOServiceOpen(s, mach_task_self(), kIOHIDParamConnectType, &c); IOObjectRelease(s); return c; }
static void caps(const char *q) { bool b = false; kern_return_t r = IOHIDGetModifierLockState(hid(), kIOHIDCapsLockState, &b); LOG("%s: caps(IOKit)=%d r=%x flagsHID=%llx tecla57 HID=%d sessao=%d\n", q, b, r, CGEventSourceFlagsState(1), CGEventSourceKeyState(1, 57), CGEventSourceKeyState(0, 57)); }
int main(int argc, char **argv) { @autoreleasepool {
  setvbuf(stdout, NULL, _IOLBF, 0); t0 = agora();
  if (argc > 1) return agente(argv[1]);
  if (!getenv("GITHUB_ACTIONS")) { puts("so no runner descartavel"); return 3; }
  alarm(100);
  NSDictionary *props = @{ @"ReportDescriptor": [NSData dataWithBytes:desc length:sizeof desc], @"VendorID": @0x16C0, @"ProductID": @0x27DB, @"Product": @"Ensaio KVM", @"Transport": @"USB", @"PrimaryUsagePage": @1, @"PrimaryUsage": @6 };
  dev = IOHIDUserDeviceCreateWithProperties(NULL, (__bridge CFDictionaryRef)props, 0);
  printf("dispositivo virtual: %s\n", dev ? "criado" : "RECUSADO"); if (!dev) return 6;
  pid_t lab = abre_lab("90", "lab-virtual.txt");
  if (!lab || !espera_frente(lab, 8000)) { puts("janela de ensaio nao ficou na frente"); }
  dorme(1500);
  LOG("mov r=%x\n", mouse(0, 1, 0, 0, 0)); dorme(100);
  puts("== P1 sem agente: 10 x (10,0), depois 1 x (1,0)");
  CGPoint a = desenhado(); for (int i = 0; i < 10; i++) { mouse(0, 10, 0, 0, 0); dorme(8); } dorme(100); CGPoint b = desenhado(), s = sessao();
  LOG("desenhado (%.3f,%.3f)->(%.3f,%.3f) sessao=(%.3f,%.3f)\n", a.x, a.y, b.x, b.y, s.x, s.y);
  const char *modos[] = {"passa", "engole", "publico", "propriedade", "recoloca", "recoloca2", "janela", "janela-dissocia"};
  for (int m = 0; m < 8; m++) {
    printf("== P2 %s\n", modos[m]);
    CGWarpMouseCursorPosition(CGPointMake(500, 400)); CGAssociateMouseAndMouseCursorPosition(true); dorme(400);
    pid_t p; char *const v[] = {argv[0], (char *)modos[m], NULL}; posix_spawn(&p, argv[0], NULL, NULL, v, environ); dorme(m >= 6 ? 2500 : 700);
    a = desenhado(); for (int i = 0; i < 50; i++) { mouse(0, 10, 2, 0, 0); dorme(8); } dorme(120); b = desenhado(); s = sessao();
    printf("%-15s 50x(10,2): desenhado (%.2f,%.2f)->(%.2f,%.2f) sessao=(%.2f,%.2f)\n", modos[m], a.x, a.y, b.x, b.y, s.x, s.y);
    for (int i = 0; i < 100; i++) { mouse(0, 20, 0, 0, 0); dorme(4); } dorme(120); b = desenhado(); s = sessao();
    printf("%-15s ate a borda: desenhado=(%.2f,%.2f) sessao=(%.2f,%.2f)\n", modos[m], b.x, b.y, s.x, s.y);
    kill(p, m == 2 ? 9 : 15); waitpid(p, NULL, 0); dorme(300);
    b = desenhado(); mouse(0, -2, 0, 0, 0); dorme(100); s = desenhado();
    printf("%-15s depois do agente: (%.2f,%.2f), com um passo de -2: (%.2f,%.2f)\n", modos[m], b.x, b.y, s.x, s.y);
  }
  ativa(lab); dorme(600); printf("frente=%d lab=%d\n", frente(), lab);
  tap = liga(~0ULL); detalhe = 1; vistos = 0;
  puts("== P8 roda: um entalhe, dois, cinco rapidos, horizontal");
  LOG("um para cima\n"); mouse(0, 0, 0, 1, 0); gira(400); LOG("um para baixo\n"); mouse(0, 0, 0, -1, 0); gira(400);
  LOG("um para a direita\n"); mouse(0, 0, 0, 0, 1); gira(400);
  LOG("cinco rapidos\n"); for (int i = 0; i < 5; i++) { mouse(0, 0, 0, 1, 0); gira(15); } gira(300); LOG("relatorio com 3\n"); mouse(0, 0, 0, 3, 0); gira(400);
  puts("== botoes"); mouse(1, 0, 0, 0, 0); gira(40); mouse(1, 5, 0, 0, 0); gira(40); mouse(0, 0, 0, 0, 0); gira(60); mouse(1, 0, 0, 0, 0); gira(40); mouse(0, 0, 0, 0, 0); gira(60); mouse(8, 0, 0, 0, 0); gira(40); mouse(0, 0, 0, 0, 0); gira(200);
  puts("== P9 a mantida 900 ms"); tecla(0, 4); gira(900); tecla(0, 0); gira(100);
  puts("== modificadores dos dois lados"); tecla(0x02, 0); gira(40); tecla(0x22, 0); gira(40); tecla(0x20, 0); gira(40); tecla(0, 0); gira(100);
  puts("== F8"); tecla(0, 0x41); gira(60); tecla(0, 0); gira(100);
  puts("== seta e numerico"); tecla(0, 0x4F); gira(60); tecla(0, 0); gira(60); tecla(0, 0x59); gira(60); tecla(0, 0); gira(100);
  puts("== caps"); caps("antes"); tecla(0, 0x39); gira(250); caps("mantida"); tecla(0, 0); gira(250); caps("ligada");
  tecla(0, 4); gira(60); tecla(0, 0); gira(100); tecla(0, 0x39); gira(250); caps("segunda mantida"); tecla(0, 0); gira(250); caps("desligada");
  tecla(0, 0x39); gira(20); tecla(0, 0); gira(250); caps("toque curto de 20 ms"); 
  puts("== P10 volume e reproduzir (engolidos)"); engole = 1; consumo(0xE9); gira(60); consumo(0); gira(100); consumo(0xCD); gira(60); consumo(0); gira(200); engole = 0;
  puts("== P11 shift sintetico preso por outro processo, depois 'a' fisico");
  { CGEventRef e = CGEventCreateKeyboardEvent(fonte(kCGEventSourceStateCombinedSessionState), 56, true); CGEventPost(kCGSessionEventTap, e); gira(80);
    LOG("shift sessao=%d hid=%d\n", CGEventSourceKeyState(0, 56), CGEventSourceKeyState(1, 56)); tecla(0, 4); gira(60); tecla(0, 0); gira(80); tecla(2, 0); gira(40); tecla(0, 0); gira(80);
    LOG("shift fisico tocado: sessao=%d hid=%d\n", CGEventSourceKeyState(0, 56), CGEventSourceKeyState(1, 56));
    e = CGEventCreateKeyboardEvent(fonte(kCGEventSourceStateCombinedSessionState), 56, false); CGEventPost(kCGSessionEventTap, e); gira(80);
    LOG("shift solto: sessao=%d hid=%d\n", CGEventSourceKeyState(0, 56), CGEventSourceKeyState(1, 56)); tecla(0, 4); gira(60); tecla(0, 0); gira(80); }
  puts("== tecla 'a' sintetica mantida 900 ms: repete?");
  { CGEventSourceRef f = fonte(kCGEventSourceStateCombinedSessionState); CGEventPost(kCGSessionEventTap, CGEventCreateKeyboardEvent(f, 0, true)); gira(900); CGEventPost(kCGSessionEventTap, CGEventCreateKeyboardEvent(f, 0, false)); gira(80); }
  kill(lab, 15); waitpid(lab, NULL, 0);
} return 0; }
