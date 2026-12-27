// E4: o que alterna o Caps Lock de verdade. E5: tecla aplicada por um processo que morre.
#import "comum.h"
#import <signal.h>
#import <IOKit/hidsystem/IOHIDParameter.h>
static io_connect_t con; static bool inicial;
static io_connect_t hid(void) { io_service_t s = IOServiceGetMatchingService(kIOMainPortDefault, IOServiceMatching(kIOHIDSystemClass)); io_connect_t c = 0; IOServiceOpen(s, mach_task_self(), kIOHIDParamConnectType, &c); IOObjectRelease(s); return c; }
static void restaura(void) { IOHIDSetModifierLockState(con, kIOHIDCapsLockState, inicial); }
static void ao_sinal(int s) { restaura(); _exit(9); }
static void estado(const char *q) { bool b = false; IOHIDGetModifierLockState(con, kIOHIDCapsLockState, &b); printf("%-44s IOKit=%d flagsHID=%llx flagsSessao=%llx tecla57 HID=%d sessao=%d\n", q, b, CGEventSourceFlagsState(1), CGEventSourceFlagsState(0), CGEventSourceKeyState(1, 57), CGEventSourceKeyState(0, 57)); }
static void posta(CGEventTapLocation l, CGEventSourceStateID s, CGKeyCode k, bool d, long long fl) { CGEventSourceRef f = fonte(s); CGEventRef e = CGEventCreateKeyboardEvent(f, k, d); if (fl >= 0) CGEventSetFlags(e, fl); CGEventPost(l, e); CFRelease(e); CFRelease(f); }
static void letra(const char *q, long long fl) { printf("  letra a, %s\n", q); posta(kCGSessionEventTap, 0, 0, true, fl); dorme(40); posta(kCGSessionEventTap, 0, 0, false, fl); dorme(60); }
int main(int argc, char **argv) { @autoreleasepool {
  setvbuf(stdout, NULL, _IOLBF, 0);
  if (argc > 1) { // filho que pressiona e morre sem soltar
    posta(kCGSessionEventTap, 0, 56, true, -1); dorme(30); posta(kCGSessionEventTap, 0, 0, true, -1); dorme(60); kill(getpid(), 9);
  }
  alarm(20); con = hid(); IOHIDGetModifierLockState(con, kIOHIDCapsLockState, &inicial); signal(SIGALRM, ao_sinal); signal(SIGTERM, ao_sinal); signal(SIGINT, ao_sinal); atexit(restaura);
  if (em_uso()) { puts("maquina em uso: desisto"); return 3; }
  pid_t lab = abre_lab("14", "lab.txt");
  if (!lab || !espera_frente(lab, 6000)) { puts("janela de ensaio nao ficou na frente: desisto"); if (lab) kill(lab, 9); return 4; }
  dorme(400); estado("inicial"); letra("sem nada", -1);
  posta(kCGSessionEventTap, 0, 57, true, -1); dorme(60); posta(kCGSessionEventTap, 0, 57, false, -1); dorme(150); estado("A tecla 57 por CGEventPost na sessao"); letra("depois de A", -1);
  posta(kCGSessionEventTap, 0, 57, true, 0x10000); dorme(60); posta(kCGSessionEventTap, 0, 57, false, 0x10000); dorme(150); estado("A2 idem, com a flag de caps"); letra("depois de A2, flags padrao", -1); letra("depois de A2, flags zero", 0);
  posta(kCGSessionEventTap, 0, 57, false, 0); dorme(100); estado("A3 desfaz as flags da sessao");
  kern_return_t r = IOHIDSetModifierLockState(con, kIOHIDCapsLockState, true); dorme(150); printf("r=%x\n", r); estado("C IOHIDSetModifierLockState(1)"); letra("depois de C, flags padrao", -1); letra("depois de C, flags zero", 0); letra("depois de C, flag de caps", 0x10000);
  r = IOHIDSetModifierLockState(con, kIOHIDCapsLockState, false); dorme(150); printf("r=%x\n", r); estado("C IOHIDSetModifierLockState(0)"); letra("depois de desligar", -1);
  letra("desligado, com a flag de caps", 0x10000); posta(kCGSessionEventTap, 0, 57, false, 0); dorme(60); estado("fim do caps");
  puts("== E5 filho pressiona shift+a e morre");
  if (frente() != lab) { puts("perdeu a frente"); kill(lab, 9); return 5; }
  pid_t p; char *const v[] = {argv[0], "filho", NULL}; posix_spawn(&p, argv[0], NULL, NULL, v, environ); waitpid(p, NULL, 0); dorme(300);
#define E5(q) printf("%-44s shift sessao=%d hid=%d | a sessao=%d hid=%d | flagsSessao=%llx\n", q, CGEventSourceKeyState(0, 56), CGEventSourceKeyState(1, 56), CGEventSourceKeyState(0, 0), CGEventSourceKeyState(1, 0), CGEventSourceFlagsState(0))
  E5("300 ms depois da morte"); dorme(1200); E5("1,5 s depois da morte");
  printf("  tecla b pelo nivel HID, com a fonte HID\n"); posta(kCGHIDEventTap, 1, 11, true, -1); dorme(40); posta(kCGHIDEventTap, 1, 11, false, -1); dorme(80); E5("depois de b no nivel HID");
  posta(kCGSessionEventTap, 0, 0, false, 0x20002 ); dorme(30); posta(kCGSessionEventTap, 0, 56, false, 0); dorme(100); E5("solto por outro processo");
  printf("  tecla b pelo nivel HID\n"); posta(kCGHIDEventTap, 1, 11, true, -1); dorme(40); posta(kCGHIDEventTap, 1, 11, false, -1); dorme(80); E5("fim");
  kill(lab, 15); waitpid(lab, NULL, 0);
} return 0; }
