// Emula o pior caso do mouse físico (o cursor anda mesmo engolido), tempo de desligamento, teclas de mídia, repetição.
#import "comum.h"
#import <IOKit/hidsystem/ev_keymap.h>
#import <pthread.h>
typedef int CGSConnectionID;
extern CGSConnectionID CGSMainConnectionID(void);
extern CGError CGSGetCurrentCursorLocation(CGSConnectionID, CGPoint *);
static CGPoint sessao(void) { CGEventRef e = CGEventCreate(NULL); CGPoint p = CGEventGetLocation(e); CFRelease(e); return p; }
static CGPoint desenhado(void) { CGPoint p = {-1, -1}; CGSGetCurrentCursorLocation(CGSMainConnectionID(), &p); return p; }
static io_connect_t con;
static io_connect_t hid(void) { io_service_t s = IOServiceGetMatchingService(kIOMainPortDefault, IOServiceMatching(kIOHIDSystemClass)); io_connect_t c = 0; IOServiceOpen(s, mach_task_self(), kIOHIDParamConnectType, &c); IOObjectRelease(s); return c; }
static void anda(int dx, int dy) { NXEventData d = {0}; d.mouseMove.dx = dx; d.mouseMove.dy = dy; IOGPoint p = {dx, dy}; IOHIDPostEvent(con, NX_MOUSEMOVED, p, &d, kNXEventDataVersion, 0, kIOHIDSetRelativeCursorPosition); }
static int engole, warp, assoc; static long vistos; static double somax, somay, corrx, corry, saltox, saltoy; static CGPoint ancora; static double soma_us, pior_us; static long warps;
static CGEventRef cb(CGEventTapProxy px, CGEventType t, CGEventRef e, void *u) {
  if (t != kCGEventMouseMoved) return e;
  double a = agora(); vistos++; double x = CGEventGetDoubleValueField(e, 4), y = CGEventGetDoubleValueField(e, 5); somax += x; somay += y;
  corrx += x - saltox; corry += y - saltoy; saltox = saltoy = 0;
  if (warp) {
    CGPoint p = sessao(); if (!engole) p = CGEventGetLocation(e);
    if (fabs(p.x - ancora.x) + fabs(p.y - ancora.y) >= 0.5) { CGWarpMouseCursorPosition(ancora); if (assoc) CGAssociateMouseAndMouseCursorPosition(true); saltox = ancora.x - p.x; saltoy = ancora.y - p.y; warps++; }
  }
  double d = (agora() - a) * 1000; soma_us += d; if (d > pior_us) pior_us = d;
  return engole ? NULL : e;
}
static CFMachPortRef liga(CGEventMask m, CGEventTapCallBack c) {
  CFMachPortRef p = CGEventTapCreate(kCGSessionEventTap, kCGHeadInsertEventTap, kCGEventTapOptionDefault, m, c, NULL);
  if (!p) { puts("sem tap"); exit(5); }
  CFRunLoopAddSource(CFRunLoopGetCurrent(), CFMachPortCreateRunLoopSource(NULL, p, 0), kCFRunLoopCommonModes); return p;
}
static void gira(double ms) { double f = agora() + ms; while (agora() < f) CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.002, false); }
static void *corre(void *f) { ((void (^)(void))CFBridgingRelease(f))(); return NULL; }
static pthread_t em_outra(void (^f)(void)) { pthread_t t; pthread_create(&t, NULL, corre, (void *)CFBridgingRetain([f copy])); return t; }
static void caso(const char *q, int e, int w, int a, int passo_ms, int n) {
  CGWarpMouseCursorPosition(ancora); CGAssociateMouseAndMouseCursorPosition(true); dorme(400);
  engole = e; warp = w; assoc = a; vistos = warps = 0; somax = somay = corrx = corry = saltox = saltoy = soma_us = pior_us = 0;
  CFMachPortRef p = liga(CGEventMaskBit(kCGEventMouseMoved), cb); __block int fim = 0;
  pthread_t t = em_outra(^{ dorme(50); for (int i = 0; i < n; i++) { anda(i % 2 ? 7 : 11, i % 3 ? 3 : -2); dorme(passo_ms); } dorme(250); fim = 1; });
  while (!fim) CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.01, false);
  pthread_join(t, NULL); double ex = 0, ey = 0; for (int i = 0; i < n; i++) { ex += i % 2 ? 7 : 11; ey += i % 3 ? 3 : -2; }
  CGPoint s = sessao(), d = desenhado();
  printf("%-34s esperado=(%.0f,%.0f) soma=(%.1f,%.1f) corrigida=(%.1f,%.1f) vistos=%ld/%d recolocados=%ld sessao=(%.1f,%.1f) desenhado=(%.1f,%.1f) us medio=%.0f pior=%.0f\n", q, ex, ey, somax, somay, corrx, corry, vistos, n, warps, s.x, s.y, d.x, d.y, vistos ? soma_us / vistos : 0, pior_us);
  CGEventTapEnable(p, false); CFMachPortInvalidate(p); CFRelease(p); gira(50);
}
static double t0; static int dorminhoco; static double desligou; static uint32_t tipo_desl; static CFMachPortRef pt;
static CGEventRef cb_lento(CGEventTapProxy px, CGEventType t, CGEventRef e, void *u) {
  if (t >= kCGEventTapDisabledByTimeout) { desligou = agora(); tipo_desl = t; printf("  %.0f ms: aviso %x, habilitado=%d\n", agora() - t0, t, CGEventTapIsEnabled(pt)); return e; }
  printf("  %.0f ms: evento %d\n", agora() - t0, t); if (dorminhoco) { dorminhoco = 0; dorme(4000); printf("  %.0f ms: callback terminou\n", agora() - t0); }
  return NULL;
}
static CGEventRef cb_sis(CGEventTapProxy px, CGEventType t, CGEventRef e, void *u) { @autoreleasepool {
  if (t != 14) { printf("  tipo %d codigo=%lld rep=%lld\n", t, CGEventGetIntegerValueField(e, 9), CGEventGetIntegerValueField(e, 8)); return e; }
  NSEvent *n = [NSEvent eventWithCGEvent:e]; double a = agora(); for (int i = 0; i < 100; i++) @autoreleasepool { [NSEvent eventWithCGEvent:e]; }
  printf("  sistema subtipo=%d data1=%lx principal=%d custo_us=%.1f campos:", n.subtype, (long)n.data1, (int)NSThread.isMainThread, (agora() - a) * 10);
  for (int i = 0; i < 256; i++) { int64_t v = CGEventGetIntegerValueField(e, i); if (v) printf(" %d=%llx", i, v); }
  puts(""); return n.subtype == 8 ? NULL : e;
} }
static int janela(const char *modo) { // só no runner: esta própria janela em primeiro plano
  NSApplication *app = NSApplication.sharedApplication; [app setActivationPolicy:NSApplicationActivationPolicyRegular];
  NSWindow *w = [[NSWindow alloc] initWithContentRect:NSMakeRect(300, 300, 300, 200) styleMask:NSWindowStyleMaskTitled backing:NSBackingStoreBuffered defer:NO];
  [w makeKeyAndOrderFront:nil]; [app activateIgnoringOtherApps:YES]; CFRetain((__bridge CFTypeRef)w);
  double f = agora() + 1500; while (agora() < f) { NSEvent *e = [app nextEventMatchingMask:NSEventMaskAny untilDate:[NSDate dateWithTimeIntervalSinceNow:0.02] inMode:NSDefaultRunLoopMode dequeue:YES]; if (e) [app sendEvent:e]; }
  ancora = CGPointMake(500, 400); printf("[janela] ativo=%d frente=%d eu=%d\n", app.isActive, frente(), getpid());
  for (int e = 0; e < 2; e++) { char q[60]; CGWarpMouseCursorPosition(ancora); if (!strcmp(modo, "dissocia")) printf("  associa(false)=%d\n", CGAssociateMouseAndMouseCursorPosition(false)); snprintf(q, 60, "janela %s engole=%d", modo, e);
    engole = e; warp = 0; vistos = 0; somax = somay = corrx = corry = 0; CFMachPortRef p = liga(CGEventMaskBit(kCGEventMouseMoved), cb); CGPoint a = desenhado();
    for (int i = 0; i < 40; i++) { anda(10, 2); gira(8); } gira(150); CGPoint b = desenhado(), s = sessao();
    printf("%-34s 40x(10,2): soma=(%.1f,%.1f) desenhado (%.1f,%.1f)->(%.1f,%.1f) sessao=(%.1f,%.1f)\n", q, somax, somay, a.x, a.y, b.x, b.y, s.x, s.y);
    CGEventTapEnable(p, false); CFMachPortInvalidate(p); gira(50); CGAssociateMouseAndMouseCursorPosition(true); }
  return 0;
}
int main(int argc, char **argv) { @autoreleasepool {
  setvbuf(stdout, NULL, _IOLBF, 0); con = hid(); alarm(60);
  if (argc > 1) return janela(argv[1]);
  if (em_uso()) { puts("maquina em uso: desisto"); return 3; }
  pid_t lab = abre_lab("40", "lab.txt");
  if (!lab || !espera_frente(lab, 8000)) { puts("janela de ensaio nao ficou na frente: desisto"); if (lab) kill(lab, 9); return 4; }
  CGPoint antes = sessao(); ancora = CGPointMake(500, 400);
  caso("passa", 0, 0, 0, 8, 40); caso("engole", 1, 0, 0, 8, 40);
  caso("engole+warp+assoc 8ms", 1, 1, 1, 8, 40); caso("engole+warp+assoc 1ms", 1, 1, 1, 1, 300);
  caso("passa+warp 8ms", 0, 1, 0, 8, 40); caso("passa+warp+assoc 8ms", 0, 1, 1, 8, 40); caso("passa+warp+assoc 1ms", 0, 1, 1, 1, 300); caso("passa+warp 1ms", 0, 1, 0, 1, 300);
  puts("== movimento aplicado na sessao e depois movimento fisico");
  CGWarpMouseCursorPosition(CGPointMake(300, 300)); CGAssociateMouseAndMouseCursorPosition(true); dorme(300); anda(1, 0); dorme(100); printf("  fisico em (%.1f,%.1f)\n", sessao().x, sessao().y);
  { CGEventSourceRef f = fonte(0); for (int i = 0; i < 5; i++) { CGEventPost(kCGSessionEventTap, CGEventCreateMouseEvent(f, kCGEventMouseMoved, CGPointMake(600 + i * 10, 450), 0)); dorme(10); } dorme(80);
    printf("  aplicado (640,450): sessao=(%.1f,%.1f) desenhado=(%.1f,%.1f)\n", sessao().x, sessao().y, desenhado().x, desenhado().y);
    anda(1, 0); dorme(80); printf("  um passo fisico (+1,0): sessao=(%.1f,%.1f) desenhado=(%.1f,%.1f)\n", sessao().x, sessao().y, desenhado().x, desenhado().y);
    CGEventPost(kCGSessionEventTap, CGEventCreateMouseEvent(f, kCGEventMouseMoved, CGPointMake(-500, 5000), 0)); dorme(80); printf("  aplicado (-500,5000): sessao=(%.1f,%.1f) desenhado=(%.1f,%.1f)\n", sessao().x, sessao().y, desenhado().x, desenhado().y);
    CGEventPost(kCGSessionEventTap, CGEventCreateMouseEvent(f, kCGEventMouseMoved, CGPointMake(400.25, 400.75), 0)); dorme(80); printf("  aplicado (400.25,400.75): sessao=(%.3f,%.3f)\n", sessao().x, sessao().y); }
  puts("== teclas de midia por NSEvent, tap em outra thread; 'a' mantida 900 ms");
  { __block int fim = 0; pthread_t t = em_outra(^{ CFMachPortRef p = liga(CGEventMaskBit(14) | CGEventMaskBit(10) | CGEventMaskBit(11), cb_sis); while (!fim) CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.01, false); CGEventTapEnable(p, false); CFMachPortInvalidate(p); }); dorme(200);
    for (int s = 0; s < 2; s++) { NSEvent *n = [NSEvent otherEventWithType:NSEventTypeSystemDefined location:NSZeroPoint modifierFlags:(s ? 0xb00 : 0xa00) timestamp:0 windowNumber:0 context:nil subtype:8 data1:(NX_KEYTYPE_PLAY << 16) | ((s ? 0xb : 0xa) << 8) data2:-1]; CGEventRef e = n.CGEvent; CGEventSetIntegerValueField(e, 42, MARCA); CGEventPost(kCGHIDEventTap, e); dorme(60); }
    CGEventSourceRef f = fonte(0); CGEventPost(kCGSessionEventTap, CGEventCreateKeyboardEvent(f, 0, true)); dorme(900); CGEventPost(kCGSessionEventTap, CGEventCreateKeyboardEvent(f, 0, false)); dorme(80); fim = 1; pthread_join(t, NULL); }
  puts("== callback que demora 4 s");
  { __block int fim = 0; t0 = agora(); dorminhoco = 1; pthread_t t = em_outra(^{ pt = liga(CGEventMaskBit(10) | CGEventMaskBit(11), cb_lento); while (!fim) CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.01, false); CFMachPortInvalidate(pt); }); dorme(200);
    CGEventSourceRef f = fonte(0); printf("  %.0f ms: envio b\n", agora() - t0); CGEventPost(kCGSessionEventTap, CGEventCreateKeyboardEvent(f, 11, true)); CGEventPost(kCGSessionEventTap, CGEventCreateKeyboardEvent(f, 11, false));
    int era = 1; for (int i = 0; i < 520; i++) { dorme(10); int h = CGEventTapIsEnabled(pt); if (h != era) { printf("  %.0f ms: CGEventTapIsEnabled=%d (visto de fora)\n", agora() - t0, h); era = h; } }
    CGEventPost(kCGSessionEventTap, CGEventCreateKeyboardEvent(f, 11, true)); CGEventPost(kCGSessionEventTap, CGEventCreateKeyboardEvent(f, 11, false)); dorme(200); fim = 1; pthread_join(t, NULL); }
  CGWarpMouseCursorPosition(antes); CGAssociateMouseAndMouseCursorPosition(true);
  kill(lab, 15); waitpid(lab, NULL, 0);
} return 0; }
