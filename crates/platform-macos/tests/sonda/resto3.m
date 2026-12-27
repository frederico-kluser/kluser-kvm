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
static int passa_tudo, mostra; static long nn;
static CGEventRef cb3(CGEventTapProxy px, CGEventType t, CGEventRef e, void *u) {
  if (CGEventGetIntegerValueField(e, 42) == MARCA) return e;
  nn++; CGPoint l = CGEventGetLocation(e); if (mostra) printf(" #%ld D=(%lld,%lld) L=(%.0f,%.0f)", nn, CGEventGetIntegerValueField(e, 4), CGEventGetIntegerValueField(e, 5), l.x, l.y);
  return passa_tudo ? e : NULL;
}
extern CGError CGSetLocalEventsSuppressionInterval(CFTimeInterval);
static CGEventSourceRef f0;
static void recoloca(int v) {
  if (v == 0) return;
  if (v == 1) CGWarpMouseCursorPosition(ancora);
  if (v == 2) { CGWarpMouseCursorPosition(ancora); CGAssociateMouseAndMouseCursorPosition(true); }
  if (v == 3) { CGSetLocalEventsSuppressionInterval(0); CGWarpMouseCursorPosition(ancora); CGSetLocalEventsSuppressionInterval(0.25); }
  if (v == 4) { CGEventRef e = CGEventCreateMouseEvent(f0, kCGEventMouseMoved, ancora, 0); CGEventPost(kCGSessionEventTap, e); CFRelease(e); }
  if (v == 5) { CGSetLocalEventsSuppressionInterval(0); CGWarpMouseCursorPosition(ancora); }
}
int main(int argc, char **argv) { @autoreleasepool {
  setvbuf(stdout, NULL, _IOLBF, 0); con = hid(); alarm(60); f0 = fonte(0);
  if (em_uso()) { puts("maquina em uso: desisto"); return 3; }
  pid_t lab = abre_lab("40", "lab.txt");
  if (!lab || !espera_frente(lab, 8000)) { puts("janela de ensaio nao ficou na frente: desisto"); if (lab) kill(lab, 9); return 4; }
  CGPoint antes = sessao(); ancora = CGPointMake(500, 400); const char *nome[] = {"nada", "warp", "warp+assoc", "supressao0+warp+volta", "evento na sessao", "supressao0+warp"};
  for (int v = 0; v < 6; v++) {
    recoloca(4); dorme(400); anda(1, 0); dorme(50); recoloca(4); dorme(300);
    printf("== %s\n  cursor anda (pior caso), passo (10,2) a cada 20 ms:", nome[v]); nn = 0; passa_tudo = 1; mostra = 1;
    CFMachPortRef p = liga(CGEventMaskBit(kCGEventMouseMoved), cb3);
    for (int i = 0; i < 8; i++) { anda(10, 2); gira(10); recoloca(v); gira(10); } gira(30); CGPoint s = sessao(); printf("\n  sessao=(%.0f,%.0f)\n", s.x, s.y);
    recoloca(4); gira(400); passa_tudo = 0; nn = 0; printf("  engolindo 6 passos (10,2):"); for (int i = 0; i < 6; i++) { anda(10, 2); gira(10); } s = sessao(); printf("\n  sessao=(%.0f,%.0f); solta e anda (5,0) a cada 25 ms:", s.x, s.y);
    CGEventTapEnable(p, false); CFMachPortInvalidate(p); CFRelease(p); recoloca(v);
    for (int i = 0; i < 14; i++) { dorme(5); anda(5, 0); dorme(20); s = sessao(); printf(" %.0f", s.x); } puts("");
  }
  CGSetLocalEventsSuppressionInterval(0.25); CGWarpMouseCursorPosition(antes); CGAssociateMouseAndMouseCursorPosition(true);
  kill(lab, 15); waitpid(lab, NULL, 0);
} return 0; }
