// E2: ordem entre o tap de sessão e o atalho do Carbon, com e sem entrada segura.
#import "comum.h"
#import <pthread.h>
static double t0; static volatile int modo; // 0 passa, 1 engole
static CFMachPortRef tap;
#define LOG(...) do { printf("%8.2f ", agora() - t0); printf(__VA_ARGS__); } while (0)
static CGEventRef cb(CGEventTapProxy px, CGEventType t, CGEventRef e, void *u) {
  if (t == kCGEventTapDisabledByTimeout || t == kCGEventTapDisabledByUserInput) { LOG("tap desativado %x\n", t); return e; }
  LOG("tap   tipo=%d codigo=%lld flags=%llx repete=%lld -> %s\n", t, CGEventGetIntegerValueField(e, kCGKeyboardEventKeycode), CGEventGetFlags(e), CGEventGetIntegerValueField(e, kCGKeyboardEventAutorepeat), modo ? "engole" : "passa");
  return modo ? NULL : e;
}
static void *laco(void *x) {
  tap = CGEventTapCreate(kCGSessionEventTap, kCGHeadInsertEventTap, kCGEventTapOptionDefault,
        CGEventMaskBit(kCGEventKeyDown) | CGEventMaskBit(kCGEventKeyUp) | CGEventMaskBit(kCGEventFlagsChanged), cb, NULL);
  CFRunLoopAddSource(CFRunLoopGetCurrent(), CFMachPortCreateRunLoopSource(NULL, tap, 0), kCFRunLoopCommonModes);
  CFRunLoopRun(); return NULL;
}
static OSStatus quente(EventHandlerCallRef n, EventRef e, void *u) {
  EventHotKeyID id; GetEventParameter(e, kEventParamDirectObject, typeEventHotKeyID, NULL, sizeof id, NULL, &id);
  LOG("atalho %s id=%u thread principal=%d\n", GetEventKind(e) == kEventHotKeyPressed ? "desce" : "sobe", id.id, pthread_main_np());
  return noErr;
}
static void tecla(CGEventTapLocation l, CGKeyCode k, bool d, CGEventFlags f) { CGEventSourceRef s = fonte(kCGEventSourceStateHIDSystemState); CGEventRef e = CGEventCreateKeyboardEvent(s, k, d); CGEventSetFlags(e, CGEventGetFlags(e) | f); CGEventPost(l, e); CFRelease(e); CFRelease(s); }
static void bate(const char *n, CGEventFlags f) { LOG("-- %s\n", n); tecla(kCGHIDEventTap, kVK_F8, true, f); dorme(60); tecla(kCGHIDEventTap, kVK_F8, false, f); dorme(180); }
int main(void) { @autoreleasepool {
  alarm(20); setvbuf(stdout, NULL, _IOLBF, 0); t0 = agora();
  if (ocioso() < 120) { puts("maquina em uso: desisto"); return 3; }
  NSApplication *app = NSApplication.sharedApplication; [app setActivationPolicy:NSApplicationActivationPolicyProhibited];
  EventTypeSpec ts[2] = {{kEventClassKeyboard, kEventHotKeyPressed}, {kEventClassKeyboard, kEventHotKeyReleased}};
  InstallEventHandler(GetEventDispatcherTarget(), quente, 2, ts, NULL, NULL);
  EventHotKeyRef r = NULL; EventHotKeyID id = {'kkvm', 1};
  OSStatus s = RegisterEventHotKey(kVK_F8, 0, id, GetEventDispatcherTarget(), 0, &r);
  LOG("registro=%d\n", (int)s);
  pthread_t th; pthread_create(&th, NULL, laco, NULL);
  dispatch_async(dispatch_get_global_queue(0, 0), ^{ @autoreleasepool {
    pid_t lab = abre_lab("14", "lab.txt");
    if (!lab || !espera_frente(lab, 6000)) { puts("janela de ensaio nao ficou na frente: desisto"); if (lab) kill(lab, 9); exit(4); }
    dorme(300);
    modo = 0; bate("tap deixa passar", 0);
    modo = 1; bate("tap engole", 0);
    modo = 0; CGEventTapEnable(tap, false); bate("tap desativado", 0);
    bate("tap desativado, com shift nas flags", kCGEventFlagMaskShift);
    bate("tap desativado, com caps nas flags", kCGEventFlagMaskAlphaShift);
    CGEventTapEnable(tap, true); dorme(50); bate("tap reativado, passa", 0);
    EnableSecureEventInput(); dorme(50); LOG("entrada segura=%d\n", IsSecureEventInputEnabled());
    modo = 1; bate("entrada segura, tap engoliria", 0);
    DisableSecureEventInput(); dorme(50); LOG("entrada segura=%d\n", IsSecureEventInputEnabled());
    bate("depois da entrada segura, tap engole", 0);
    kill(lab, 15); waitpid(lab, NULL, 0); exit(0);
  }});
  [app run];
} return 0; }
