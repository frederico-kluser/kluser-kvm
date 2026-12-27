// Guarda-corpos comuns das sondas de laboratório.
#import <AppKit/AppKit.h>
#import <ApplicationServices/ApplicationServices.h>
#import <Carbon/Carbon.h>
#import <IOKit/hidsystem/IOHIDLib.h>
#import <IOKit/IOKitLib.h>
#import <mach/mach_time.h>
#import <spawn.h>
#import <sys/wait.h>
extern char **environ;
#define MARCA 0x4B4B564D4C414231LL /* eventos desta sonda */
static double agora(void) { return (double)clock_gettime_nsec_np(CLOCK_UPTIME_RAW) / 1e6; }
static void dorme(double ms) { usleep((useconds_t)(ms * 1000)); }
static pid_t frente(void) { // dono da primeira janela comum, sempre atual
  CFArrayRef l = CGWindowListCopyWindowInfo(kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements, kCGNullWindowID);
  pid_t dono = 0;
  for (NSDictionary *w in (__bridge NSArray *)l)
    if ([w[(id)kCGWindowLayer] intValue] == 0) { dono = [w[(id)kCGWindowOwnerPID] intValue]; break; }
  if (l) CFRelease(l);
  return dono;
}
static CGRect janela_de(pid_t p) {
  CFArrayRef l = CGWindowListCopyWindowInfo(kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements, kCGNullWindowID);
  CGRect r = CGRectNull;
  for (NSDictionary *w in (__bridge NSArray *)l)
    if ([w[(id)kCGWindowOwnerPID] intValue] == p && [w[(id)kCGWindowLayer] intValue] == 0) { CGRectMakeWithDictionaryRepresentation((__bridge CFDictionaryRef)w[(id)kCGWindowBounds], &r); break; }
  if (l) CFRelease(l);
  return r;
}
// Os eventos das sondas zeram a ociosidade. Cada uma anota quando terminou; qualquer evento físico
// posterior a isso, com menos de dois minutos, quer dizer que há alguém usando a máquina.
#define NOTA "ultimo.txt"
static void anota(void) { FILE *f = fopen(NOTA, "w"); if (f) { fprintf(f, "%.0f\n", agora()); fclose(f); } }
static double ocioso(void) { if (getenv("GITHUB_ACTIONS")) return 1e6; return CGEventSourceSecondsSinceLastEventType(kCGEventSourceStateHIDSystemState, kCGAnyInputEventType); }
static int em_uso(void) {
  double o = ocioso() * 1000, meu = 0; FILE *f = fopen(NOTA, "r"); if (f) { if (fscanf(f, "%lf", &meu) != 1) meu = 0; fclose(f); }
  atexit(anota);
  if (o >= 120000) return 0;
  double evento = agora() - o; // instante do último evento de hardware
  printf("ocioso ha %.1fs; meu ultimo ensaio terminou %.1fs depois do ultimo evento\n", o / 1000, (meu - evento) / 1000);
  return meu == 0 || evento > meu + 200;
}
static void ativa(pid_t p) { AXUIElementRef a = AXUIElementCreateApplication(p); AXUIElementSetAttributeValue(a, kAXFrontmostAttribute, kCFBooleanTrue); CFRelease(a); }
// Abre a janela de ensaio; devolve o pid, com a saída em `saida`.
static pid_t abre_lab(const char *segundos, const char *saida) {
  posix_spawn_file_actions_t fa; posix_spawn_file_actions_init(&fa);
  posix_spawn_file_actions_addopen(&fa, 1, saida, O_CREAT | O_TRUNC | O_WRONLY, 0600);
  pid_t p = 0; char *const a[] = {"kkvm-lab-window", "--segundos", (char *)segundos, NULL};
  const char *lab = getenv("LAB"); if (!lab) return 0;
  int r = posix_spawn(&p, lab, &fa, NULL, a, environ);
  return r == 0 ? p : 0;
}
static int espera_frente(pid_t p, double ms) {
  double fim = agora() + ms; int pediu = 0;
  while (agora() < fim) { if (frente() == p) return 1; if (!pediu && fim - agora() < ms - 1500) { ativa(p); pediu = 1; } dorme(50); }
  return 0;
}
static CGEventSourceRef fonte(CGEventSourceStateID s) {
  CGEventSourceRef f = CGEventSourceCreate(s);
  CGEventSourceSetLocalEventsSuppressionInterval(f, 0);
  CGEventSourceSetUserData(f, MARCA);
  return f;
}
