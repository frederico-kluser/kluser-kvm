// E1: em que tabela de estado (HID ou sessão) cada forma de aplicar aparece.
#import "comum.h"
static void tecla(CGEventSourceRef f, CGEventTapLocation l, CGKeyCode k, bool d) { CGEventRef e = CGEventCreateKeyboardEvent(f, k, d); CGEventPost(l, e); CFRelease(e); }
int main(void) { @autoreleasepool {
  alarm(20); setvbuf(stdout, NULL, _IOLBF, 0);
  if (ocioso() < 120) { puts("maquina em uso: desisto"); return 3; }
  pid_t lab = abre_lab("12", "lab.txt");
  if (!lab || !espera_frente(lab, 6000)) { puts("janela de ensaio nao ficou na frente: desisto"); if (lab) kill(lab, 9); return 4; }
  printf("frente ok pid=%d ocioso=%.0f\n", lab, ocioso());
  dorme(400);
  const char *nl[] = {"HID", "Sessao"}; CGEventTapLocation ls[] = {kCGHIDEventTap, kCGSessionEventTap};
  const char *ns[] = {"HIDSystem", "Combined", "Private"}; CGEventSourceStateID ss[] = {kCGEventSourceStateHIDSystemState, kCGEventSourceStateCombinedSessionState, kCGEventSourceStatePrivate};
  for (int l = 0; l < 2; l++) for (int s = 0; s < 3; s++) {
    if (frente() != lab) { puts("perdeu a frente"); break; }
    CGEventSourceRef f = fonte(ss[s]);
    for (int t = 0; t < 2; t++) {
      CGKeyCode k = t ? 56 /* shift esq */ : 0x4F /* F18 */;
      tecla(f, ls[l], k, true); dorme(60);
      bool h = CGEventSourceKeyState(kCGEventSourceStateHIDSystemState, k), c = CGEventSourceKeyState(kCGEventSourceStateCombinedSessionState, k);
      uint64_t fh = CGEventSourceFlagsState(kCGEventSourceStateHIDSystemState), fc = CGEventSourceFlagsState(kCGEventSourceStateCombinedSessionState);
      tecla(f, ls[l], k, false); dorme(60);
      bool h2 = CGEventSourceKeyState(kCGEventSourceStateHIDSystemState, k), c2 = CGEventSourceKeyState(kCGEventSourceStateCombinedSessionState, k);
      printf("ponto=%-6s fonte=%-9s tecla=%-5s desce: HID=%d sessao=%d flagsHID=%llx flagsSessao=%llx | sobe: HID=%d sessao=%d ocioso=%.2f\n", nl[l], ns[s], t ? "shift" : "F18", h, c, fh, fc, h2, c2, ocioso());
    }
    CFRelease(f);
  }
  kill(lab, 15); waitpid(lab, NULL, 0);
} return 0; }
