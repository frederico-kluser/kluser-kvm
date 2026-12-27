// PROVISÓRIO: o que se perde quando teclas aplicadas chegam juntas. Sai antes da revisão.
#import <Cocoa/Cocoa.h>
#import <IOKit/hidsystem/IOHIDLib.h>
#import <IOKit/hidsystem/IOHIDShared.h>

enum { HARD = 9 };

typedef struct {
  const char *name;
  int where;
  bool calm;    // supressão local zero, como no produto
  bool repeat;  // campo de repetição escrito com zero, como no produto
  unsigned hold, gap; // ms entre descida e subida, e entre o resto
} Variant;

static NSArray *windows(void) {
  return CFBridgingRelease(
      CGWindowListCopyWindowInfo(kCGWindowListOptionOnScreenOnly, kCGNullWindowID));
}

static bool spotlight(void) {
  for (NSDictionary *w in windows())
    if ([w[(id)kCGWindowOwnerName] isEqual:@"Spotlight"]) return true;
  return false;
}

static pid_t front(void) {
  for (NSDictionary *w in windows())
    if ([w[(id)kCGWindowLayer] intValue] == 0) return [w[(id)kCGWindowOwnerPID] intValue];
  return 0;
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

static void slow(CGKeyCode code, uint32_t flags) {
  if (flags) hard(NX_FLAGSCHANGED, 55, flags, 1);
  usleep(30000);
  hard(NX_KEYDOWN, code, 0, 0);
  usleep(30000);
  hard(NX_KEYUP, code, 0, 0);
  usleep(30000);
  if (flags) hard(NX_FLAGSCHANGED, 55, 0, 1);
  usleep(30000);
}

static void post(const Variant *v, CGEventSourceRef s, CGKeyCode code, bool down, long flags,
                 bool modifier) {
  if (v->where == HARD) {
    if (modifier)
      hard(NX_FLAGSCHANGED, code, down ? (uint32_t)flags : 0, 1);
    else
      hard(down ? NX_KEYDOWN : NX_KEYUP, code, 0, 0);
    return;
  }
  CGEventRef e = CGEventCreateKeyboardEvent(s, code, down);
  long own = modifier ? 0 : (long)CGEventGetFlags(e) & 0xA00000;
  CGEventSetFlags(e, (CGEventFlags)((modifier && !down ? 0 : flags) | own));
  if (v->repeat) CGEventSetIntegerValueField(e, kCGKeyboardEventAutorepeat, 0);
  CGEventSetIntegerValueField(e, kCGEventSourceUserData, 0x6B6B766D);
  CGEventPost((CGEventTapLocation)v->where, e);
  CFRelease(e);
}

static void press(const Variant *v, CGEventSourceRef s, CGKeyCode modifier, long flags,
                  CGKeyCode key) {
  if (modifier) {
    post(v, s, modifier, true, flags, true);
    usleep(v->gap * 1000);
  }
  post(v, s, key, true, flags, false);
  usleep(v->hold * 1000);
  post(v, s, key, false, flags, false);
  usleep(v->gap * 1000);
  if (modifier) {
    post(v, s, modifier, false, flags, true);
    usleep(v->gap * 1000);
  }
}

static CGEventSourceRef source(const Variant *v) {
  CGEventSourceRef s = CGEventSourceCreate(kCGEventSourceStateCombinedSessionState);
  if (v->calm) CGEventSourceSetLocalEventsSuppressionInterval(s, 0);
  return s;
}

// Quantas de `turns` tentativas abriram a busca.
static int search(const Variant *v, int turns) {
  int opened = 0;
  for (int i = 0; i < turns; i++) {
    @autoreleasepool {
      CGEventSourceRef s = source(v);
      press(v, s, 55, 0x100008, 49);
      bool open = false;
      for (int t = 0; t < 20 && !(open = spotlight()); t++) usleep(50000);
      opened += open;
      usleep(200000);
      if (open) slow(53, 0);
      for (int t = 0; t < 20 && spotlight(); t++) usleep(50000);
      usleep(200000);
      CFRelease(s);
    }
  }
  return opened;
}

static NSString *text(pid_t pid) {
  AXUIElementRef app = AXUIElementCreateApplication(pid);
  CFTypeRef focused = NULL, value = NULL;
  AXUIElementCopyAttributeValue(app, kAXFocusedUIElementAttribute, &focused);
  if (focused) AXUIElementCopyAttributeValue(focused, kAXValueAttribute, &value);
  if (focused) CFRelease(focused);
  CFRelease(app);
  return CFBridgingRelease(value);
}

// a ç ã o é
static void type(const Variant *v, pid_t pid) {
  static const struct {
    CGKeyCode modifier, key;
  } keys[] = {{0, 0}, {58, 8}, {58, 45}, {0, 0}, {0, 31}, {58, 14}, {0, 14}};
  @autoreleasepool {
    slow(0, 0x100008);
    slow(51, 0);
    usleep(200000);
    NSString *empty = text(pid);
    CGEventSourceRef s = source(v);
    for (int i = 0; i < 7; i++)
      press(v, s, keys[i].modifier, keys[i].modifier ? 0x80020 : 0, keys[i].key);
    usleep(700000);
    printf("  %-44s “%s” -> “%s”\n", v->name, empty.UTF8String, text(pid).UTF8String);
    fflush(stdout);
    CFRelease(s);
  }
}

int main(int argc, char **argv) {
  const Variant all[] = {
      {"sessão, padrão, tudo junto", 1, false, false, 0, 0},
      {"sessão, supressão zero", 1, true, false, 0, 0},
      {"sessão, repetição escrita", 1, false, true, 0, 0},
      {"sessão, o produto, tudo junto", 1, true, true, 0, 0},
      {"sessão, o produto, 1 ms mantida", 1, true, true, 1, 0},
      {"sessão, o produto, 5 ms mantida", 1, true, true, 5, 0},
      {"sessão, o produto, 20 ms mantida", 1, true, true, 20, 0},
      {"sessão, o produto, 5 ms entre teclas", 1, true, true, 0, 5},
      {"sessão, o produto, 5 e 5 ms", 1, true, true, 5, 5},
      {"sessão, o produto, 20 e 20 ms", 1, true, true, 20, 20},
      {"HID, tudo junto", 0, true, true, 0, 0},
      {"simulado no nível físico, tudo junto", HARD, false, false, 0, 0},
  };
  const int count = sizeof all / sizeof *all;
  pid_t pid = front();
  printf("na frente: %d\n", pid);
  bool editor = argc < 2;
  for (int i = 0; i < count; i++) {
    printf("%-46s busca abriu %d de 3\n", all[i].name, search(&all[i], 3));
    fflush(stdout);
  }
  if (editor)
    for (int turn = 0; turn < 2; turn++)
      for (int i = 0; i < count; i++) type(&all[i], pid);
  return 0;
}
