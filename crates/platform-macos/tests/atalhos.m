// PROVISÓRIO: de que depende um atalho do sistema aplicado por um programa. Sai antes da revisão.
#import <Cocoa/Cocoa.h>
#import <IOKit/hidsystem/IOHIDLib.h>
#import <IOKit/hidsystem/IOHIDShared.h>

enum { NIL = -9, SYSTEM = -1, HARD = 9 };

typedef struct {
  const char *name;
  int where, source;
  // Bits a mais nas flags, ou SYSTEM para as que o sistema puser.
  long extra;
  unsigned gap;
  bool mark;
} Variant;

static NSArray *windows(void) {
  return CFBridgingRelease(
      CGWindowListCopyWindowInfo(kCGWindowListOptionOnScreenOnly, kCGNullWindowID));
}

static NSSet *names(void) {
  NSMutableSet *all = [NSMutableSet set];
  for (NSDictionary *w in windows())
    [all addObject:[NSString stringWithFormat:@"%@:%@", w[(id)kCGWindowOwnerName],
                                              w[(id)kCGWindowLayer]]];
  return all;
}

static NSString *front(void) {
  FILE *p = popen("lsappinfo info -only name $(lsappinfo front)", "r");
  char line[256] = "";
  if (p) {
    if (!fgets(line, sizeof line, p)) line[0] = 0;
    pclose(p);
  }
  return [[NSString stringWithUTF8String:line]
      stringByTrimmingCharactersInSet:NSCharacterSet.newlineCharacterSet];
}

static void hard(int type, CGKeyCode code, uint32_t flags, IOOptionBits options) {
  static io_connect_t c;
  if (!c) {
    io_service_t s =
        IOServiceGetMatchingService(kIOMainPortDefault, IOServiceMatching(kIOHIDSystemClass));
    IOServiceOpen(s, mach_task_self(), kIOHIDParamConnectType, &c);
    IOObjectRelease(s);
  }
  NXEventData d;
  bzero(&d, sizeof d);
  d.key.keyCode = code;
  IOGPoint at = {0, 0};
  IOHIDPostEvent(c, type, at, &d, kNXEventDataVersion, flags, options);
}

static void post(const Variant *v, CGEventSourceRef s, CGKeyCode code, bool down, long flags,
                 bool modifier) {
  if (v->where == HARD) {
    if (modifier)
      hard(NX_FLAGSCHANGED, code, down ? (uint32_t)flags : 0, 1);
    else
      hard(down ? NX_KEYDOWN : NX_KEYUP, code, 0, 0);
  } else {
    CGEventRef e = CGEventCreateKeyboardEvent(s, code, down);
    // As marcas da própria tecla (Fn e teclado numérico) ficam, como no produto.
    long own = modifier ? 0 : (long)CGEventGetFlags(e) & 0xA00000;
    if (v->extra != SYSTEM)
      CGEventSetFlags(e, (CGEventFlags)((modifier && !down ? 0 : flags) | own | v->extra));
    if (v->mark) CGEventSetIntegerValueField(e, kCGEventSourceUserData, 0x6B6B766D);
    CGEventPost((CGEventTapLocation)v->where, e);
    CFRelease(e);
  }
  if (v->gap) usleep(v->gap * 1000);
}

static void combo(const Variant *v, CGKeyCode modifier, long flags, CGKeyCode key, NSString *what) {
  @autoreleasepool {
    NSSet *before = names();
    NSString *app = front();
    CGEventSourceRef s =
        v->source == NIL ? NULL : CGEventSourceCreate((CGEventSourceStateID)v->source);
    if (modifier) post(v, s, modifier, true, flags, true);
    post(v, s, key, true, flags, false);
    usleep(20000);
    bool physical = CGEventSourceKeyState(kCGEventSourceStateHIDSystemState, key);
    bool session = CGEventSourceKeyState(kCGEventSourceStateCombinedSessionState, key);
    post(v, s, key, false, flags, false);
    usleep(200000);
    if (modifier) post(v, s, modifier, false, flags, true);
    if (s) CFRelease(s);
    NSMutableSet *new = nil;
    int ms = 0;
    for (; ms < 1500; ms += 50) {
      usleep(50000);
      new = [names() mutableCopy];
      [new minusSet:before];
      if (new.count) break;
    }
    usleep(300000);
    printf("%-12s %-34s abriu %-28s app %s -> %s | tabela física %d sessão %d\n", what.UTF8String,
           v->name, new.count ? [[new.allObjects componentsJoinedByString:@","] UTF8String] : "nada",
           app.UTF8String, front().UTF8String, physical, session);
    fflush(stdout);
    if (new.count) {
      hard(NX_KEYDOWN, 53, 0, 0);
      hard(NX_KEYUP, 53, 0, 0);
      usleep(900000);
    }
  }
}

int main(void) {
  const Variant all[] = {
      {"sessão, combinada (o produto)", 1, 0, 0, 0, true},
      {"sessão, combinada, 30 ms", 1, 0, 0, 30, true},
      {"sessão, combinada, sem marca", 1, 0, 0, 0, false},
      {"sessão, combinada, +0x100", 1, 0, 0x100, 0, true},
      {"sessão, combinada, flags do sistema", 1, 0, SYSTEM, 30, true},
      {"sessão, física", 1, 1, 0, 0, true},
      {"sessão, sem fonte", 1, NIL, 0, 0, true},
      {"sessão, privada", 1, -1, 0, 0, true},
      {"anotada, combinada", 2, 0, 0, 0, true},
      {"HID, combinada", 0, 0, 0, 0, true},
      {"HID, combinada, 30 ms", 0, 0, 0, 30, true},
      {"HID, física", 0, 1, 0, 0, true},
      {"HID, privada", 0, -1, 0, 0, true},
      {"simulado no nível físico", HARD, 0, 0, 0, false},
  };
  const long CMD = 0x100008, CTRL = 0x40001, SHIFT = 0x20002;
  const int count = sizeof all / sizeof *all;
  for (int i = 0; i < count; i++) combo(&all[i], 55, CMD, 49, @"Cmd+Espaço");
  const int few[] = {0, 1, 5, 9, 11, 13};
  for (int i = 0; i < 6; i++) {
    const Variant *v = &all[few[i]];
    combo(v, 55, CMD, 48, @"Cmd+Tab");
    combo(v, 59, CTRL, 126, @"Ctrl+Cima");
    combo(v, 55, CMD | SHIFT, 23, @"Cmd+Shift+5");
    combo(v, 0, 0, 103, @"F11");
    combo(v, 0, 0, 103, @"F11 de novo");
  }
  return 0;
}
