// E3: a dissociação do cursor funciona a partir de um processo de fundo? Ela some com a morte dele?
// Movimento "de hardware" é simulado por IOHIDPostEvent relativo, que entra pelo IOHIDSystem.
#import "comum.h"
static io_connect_t hid(void) {
  io_service_t s = IOServiceGetMatchingService(kIOMainPortDefault, IOServiceMatching(kIOHIDSystemClass));
  io_connect_t c = 0; kern_return_t r = IOServiceOpen(s, mach_task_self(), kIOHIDParamConnectType, &c);
  if (r) printf("IOServiceOpen=%x\n", r); IOObjectRelease(s); return c;
}
static kern_return_t move_rel(io_connect_t c, int dx, int dy) {
  NXEventData d; memset(&d, 0, sizeof d); d.mouseMove.dx = dx; d.mouseMove.dy = dy;
  IOGPoint p = {(SInt16)dx, (SInt16)dy};
  return IOHIDPostEvent(c, NX_MOUSEMOVED, p, &d, kNXEventDataVersion, 0, kIOHIDSetRelativeCursorPosition);
}
static CGPoint cursor(void) { CGEventRef e = CGEventCreate(NULL); CGPoint p = CGEventGetLocation(e); CFRelease(e); return p; }
static long vistos, somax, somay; static int engole = 1;
static CFMachPortRef tap;
static CGEventRef cb(CGEventTapProxy px, CGEventType t, CGEventRef e, void *u) {
  if (t == kCGEventTapDisabledByTimeout || t == kCGEventTapDisabledByUserInput) { printf("  [agente] tap desativado %x\n", t); return e; }
  long dx = CGEventGetIntegerValueField(e, kCGMouseEventDeltaX), dy = CGEventGetIntegerValueField(e, kCGMouseEventDeltaY);
  CGPoint p = CGEventGetLocation(e);
  vistos++; somax += dx; somay += dy;
  if (vistos <= 3 || vistos % 20 == 0) printf("  [agente] #%ld tipo=%d d=(%ld,%ld) dd=(%.3f,%.3f) crua=(%.3f,%.3f) loc=(%.2f,%.2f) pid=%lld estado=%lld\n", vistos, t, dx, dy,
      CGEventGetDoubleValueField(e, kCGMouseEventDeltaX), CGEventGetDoubleValueField(e, kCGMouseEventDeltaY),
      CGEventGetDoubleValueField(e, 170), CGEventGetDoubleValueField(e, 171), p.x, p.y,
      CGEventGetIntegerValueField(e, kCGEventSourceUnixProcessID), CGEventGetIntegerValueField(e, kCGEventSourceStateID));
  return engole ? NULL : e;
}
static int agente(int dissocia) { // processo de fundo, sem janela
  alarm(12); setvbuf(stdout, NULL, _IOLBF, 0);
  tap = CGEventTapCreate(kCGSessionEventTap, kCGHeadInsertEventTap, kCGEventTapOptionDefault,
        CGEventMaskBit(kCGEventMouseMoved) | CGEventMaskBit(kCGEventLeftMouseDragged), cb, NULL);
  if (!tap) { puts("  [agente] sem tap"); return 1; }
  CFRunLoopAddSource(CFRunLoopGetCurrent(), CFMachPortCreateRunLoopSource(NULL, tap, 0), kCFRunLoopCommonModes);
  CGError r = dissocia ? CGAssociateMouseAndMouseCursorPosition(false) : 0;
  printf("  [agente] pronto dissocia=%d r=%d\n", dissocia, r);
  CFRunLoopRunInMode(kCFRunLoopDefaultMode, 10, false);
  return 0;
}
static pid_t lanca(const char *eu, const char *modo) { pid_t p; char *const a[] = {(char *)eu, (char *)modo, NULL}; return posix_spawn(&p, eu, NULL, NULL, a, environ) ? 0 : p; }
static void lote(io_connect_t c, const char *nome, int n, int dx, int dy) {
  CGPoint a = cursor(); kern_return_t r = 0;
  for (int i = 0; i < n; i++) { r = move_rel(c, dx, dy); dorme(8); }
  dorme(80); CGPoint b = cursor();
  printf("%s: %d x (%d,%d) r=%x cursor (%.2f,%.2f) -> (%.2f,%.2f)\n", nome, n, dx, dy, r, a.x, a.y, b.x, b.y);
}
int main(int argc, char **argv) { @autoreleasepool {
  setvbuf(stdout, NULL, _IOLBF, 0);
  if (argc > 1 && !strcmp(argv[1], "livre")) return agente(0);
  if (argc > 1 && !strcmp(argv[1], "preso")) return agente(1);
  alarm(20);
  if (ocioso() < 120) { puts("maquina em uso: desisto"); return 3; }
  pid_t lab = abre_lab("16", "lab.txt");
  if (!lab || !espera_frente(lab, 6000)) { puts("janela de ensaio nao ficou na frente: desisto"); if (lab) kill(lab, 9); return 4; }
  CGPoint antes = cursor();
  io_connect_t c = hid();
  lote(c, "1 sem agente", 10, 4, 3);
  pid_t p = lanca(argv[0], "livre"); dorme(700);
  lote(c, "2 tap engolindo, sem dissociar", 40, -4, 2);
  kill(p, 9); waitpid(p, NULL, 0); dorme(100);
  p = lanca(argv[0], "preso"); dorme(700);
  lote(c, "3 tap engolindo, dissociado", 40, 4, 3);
  lote(c, "4 dissociado, longo para a direita", 60, 60, 0);
  kill(p, 9); waitpid(p, NULL, 0); dorme(100);
  lote(c, "5 depois de matar (-9) o agente", 10, -4, 3);
  if (frente() != lab) puts("aviso: a janela de ensaio perdeu a frente");
  CGWarpMouseCursorPosition(antes);
  kill(lab, 15); waitpid(lab, NULL, 0);
} return 0; }
