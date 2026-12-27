// PROVISÓRIO: vê janelas e aperta botões no runner, no lugar de uma pessoa.
#import "comum.h"
#import <ApplicationServices/ApplicationServices.h>

static id atributo(AXUIElementRef e, NSString *nome) {
  CFTypeRef v = NULL;
  return AXUIElementCopyAttributeValue(e, (__bridge CFStringRef)nome, &v) ? nil : CFBridgingRelease(v);
}
static CGRect lugar(AXUIElementRef e) {
  CGPoint p = {0, 0};
  CGSize s = {0, 0};
  id a = atributo(e, @"AXPosition"), b = atributo(e, @"AXSize");
  if (a) AXValueGetValue((__bridge AXValueRef)a, kAXValueCGPointType, &p);
  if (b) AXValueGetValue((__bridge AXValueRef)b, kAXValueCGSizeType, &s);
  return (CGRect){p, s};
}
static NSString *texto(AXUIElementRef e) {
  NSMutableArray *t = [NSMutableArray new];
  for (NSString *n in @[ @"AXSubrole", @"AXTitle", @"AXDescription", @"AXIdentifier", @"AXValue", @"AXHelp" ]) {
    id v = atributo(e, n);
    if ([v isKindOfClass:NSString.class] && [v length]) [t addObject:[NSString stringWithFormat:@"%@=%@", [n substringFromIndex:2], v]];
  }
  return [t componentsJoinedByString:@" "];
}
static void arvore(AXUIElementRef e, int nivel, int *resto) {
  if ((*resto)-- <= 0 || nivel > 16) return;
  CFArrayRef acoes = NULL;
  AXUIElementCopyActionNames(e, &acoes);
  NSArray *quais = CFBridgingRelease(acoes);
  CGRect r = lugar(e);
  printf("%*s%s %s [%.0f,%.0f %.0fx%.0f] %s\n", nivel * 2, "", [[atributo(e, @"AXRole") description] UTF8String], texto(e).UTF8String,
         r.origin.x, r.origin.y, r.size.width, r.size.height, [quais componentsJoinedByString:@","].UTF8String);
  for (id f in (NSArray *)atributo(e, @"AXChildren")) arvore((__bridge AXUIElementRef)f, nivel + 1, resto);
}
static AXUIElementRef procurar(AXUIElementRef e, NSString *papel, NSString *trecho, int nivel) {
  if (nivel > 16) return NULL;
  if ([[atributo(e, @"AXRole") description] isEqual:papel] && [texto(e) rangeOfString:trecho options:NSCaseInsensitiveSearch].length)
    return (AXUIElementRef)CFRetain(e);
  for (id f in (NSArray *)atributo(e, @"AXChildren")) {
    AXUIElementRef achado = procurar((__bridge AXUIElementRef)f, papel, trecho, nivel + 1);
    if (achado) return achado;
  }
  return NULL;
}
static void clicar(CGPoint p) {
  CGEventSourceRef s = CGEventSourceCreate(kCGEventSourceStateHIDSystemState);
  CGEventType tipos[] = {kCGEventMouseMoved, kCGEventLeftMouseDown, kCGEventLeftMouseUp};
  for (int i = 0; i < 3; i++) {
    CGEventRef e = CGEventCreateMouseEvent(s, tipos[i], p, kCGMouseButtonLeft);
    CGEventPost(kCGHIDEventTap, e);
    CFRelease(e);
    usleep(i ? 60000 : 400000);
  }
  CFRelease(s);
}

// Quantas janelas do seletor o Centro de Controle tem na tela.
static int abertas(void) {
  int n = 0;
  for (NSDictionary *d in (NSArray *)CFBridgingRelease(CGWindowListCopyWindowInfo(kCGWindowListOptionOnScreenOnly, kCGNullWindowID))) {
    NSRunningApplication *a = [NSRunningApplication runningApplicationWithProcessIdentifier:[d[(id)kCGWindowOwnerPID] intValue]];
    if ([a.bundleIdentifier isEqual:@"com.apple.controlcenter"] && [d[(id)kCGWindowLayer] intValue] == 499) n++;
  }
  return n;
}
static pid_t centro(void) { return [NSRunningApplication runningApplicationsWithBundleIdentifier:@"com.apple.controlcenter"].firstObject.processIdentifier; }

int main(int argc, char **argv) {
  @autoreleasepool {
    NSString *o = argc > 1 ? @(argv[1]) : @"janelas";
    if ([o isEqual:@"janelas"]) {
      NSArray *l = CFBridgingRelease(CGWindowListCopyWindowInfo(kCGWindowListOptionOnScreenOnly, kCGNullWindowID));
      for (NSDictionary *d in l) {
        CGRect r;
        CGRectMakeWithDictionaryRepresentation((__bridge CFDictionaryRef)d[(id)kCGWindowBounds], &r);
        printf("%d %d camada=%d [%.0f,%.0f %.0fx%.0f] %s | %s\n", [d[(id)kCGWindowNumber] intValue], [d[(id)kCGWindowOwnerPID] intValue],
               [d[(id)kCGWindowLayer] intValue], r.origin.x, r.origin.y, r.size.width, r.size.height,
               [d[(id)kCGWindowOwnerName] UTF8String], [d[(id)kCGWindowName] ?: @"" UTF8String]);
      }
    } else if ([o isEqual:@"espera"]) {
      // espera abre|fecha <segundos>
      BOOL quer = !strcmp(argv[2], "abre");
      uint64_t t = mach_absolute_time();
      while (ms(mach_absolute_time() - t) < atof(argv[3]) * 1000 && (abertas() > 0) != quer) usleep(20000);
      printf("   seletor: %d janelas depois de %.0f ms\n", abertas(), ms(mach_absolute_time() - t));
    } else if ([o isEqual:@"afasta"]) {
      // Leva os avisos do sistema para o canto da tela, sem respondê-los.
      CGRect tela = CGDisplayBounds(CGMainDisplayID());
      for (NSDictionary *d in (NSArray *)CFBridgingRelease(CGWindowListCopyWindowInfo(kCGWindowListOptionOnScreenOnly, kCGNullWindowID))) {
        NSString *dono = d[(id)kCGWindowOwnerName];
        int camada = [d[(id)kCGWindowLayer] intValue];
        if (camada < 1 || [dono isEqual:@"Control Center"] || [dono isEqual:@"Window Server"]) continue;
        CGRect r;
        CGRectMakeWithDictionaryRepresentation((__bridge CFDictionaryRef)d[(id)kCGWindowBounds], &r);
        printf("   %s, camada %d [%.0f,%.0f %.0fx%.0f]", dono.UTF8String, camada, r.origin.x, r.origin.y, r.size.width, r.size.height);
        if ([dono rangeOfString:@"NotificationCenter"].length) {
          AXUIElementRef app = AXUIElementCreateApplication([d[(id)kCGWindowOwnerPID] intValue]);
          CGPoint p = {tela.size.width - 8, tela.size.height - 8};
          for (id w in (NSArray *)atributo(app, @"AXWindows"))
            printf(" afastar: %d", AXUIElementSetAttributeValue((__bridge AXUIElementRef)w, kAXPositionAttribute, AXValueCreate(kAXValueCGPointType, &p)));
        }
        printf("\n");
      }
    } else if ([o isEqual:@"seletor"]) {
      printf("   seletor: %d janelas\n", abertas());
    } else if ([o isEqual:@"menus"]) {
      // Os itens do Centro de Controle na barra de menus. Com um número, aperta o item e mostra o que abriu.
      AXUIElementRef app = AXUIElementCreateApplication(centro());
      NSArray *itens = atributo((__bridge AXUIElementRef)atributo(app, @"AXExtrasMenuBar"), @"AXChildren");
      for (id i in itens) {
        CGRect r = lugar((__bridge AXUIElementRef)i);
        printf("   item [%.0f,%.0f %.0fx%.0f] %s\n", r.origin.x, r.origin.y, r.size.width, r.size.height, texto((__bridge AXUIElementRef)i).UTF8String);
      }
      if (argc > 2)
        for (id i in itens)
          if ([texto((__bridge AXUIElementRef)i) rangeOfString:@(argv[2]) options:NSCaseInsensitiveSearch].length) {
            printf("   apertar: %d\n", AXUIElementPerformAction((__bridge AXUIElementRef)i, kAXPressAction));
            sleep(2);
            int resto = 200;
            for (id w in (NSArray *)atributo(app, @"AXWindows")) arvore((__bridge AXUIElementRef)w, 2, &resto);
          }
    } else if ([o isEqual:@"arvore"]) {
      int resto = 400;
      AXUIElementRef app = AXUIElementCreateApplication(atoi(argv[2]) ?: centro());
      for (id w in (NSArray *)atributo(app, @"AXWindows")) arvore((__bridge AXUIElementRef)w, 0, &resto);
      if (resto == 400) arvore(app, 0, &resto);
    } else if ([o isEqual:@"aperta"]) {
      AXUIElementRef app = AXUIElementCreateApplication(atoi(argv[2]) ?: centro());
      AXUIElementRef b = procurar(app, @"AXButton", @(argv[3]), 0);
      if (!b) {
        printf("botão “%s” não achado\n", argv[3]);
        return 1;
      }
      CGRect r = lugar(b);
      printf("botão “%s” em [%.0f,%.0f %.0fx%.0f]: %s\n", argv[3], r.origin.x, r.origin.y, r.size.width, r.size.height, texto(b).UTF8String);
      if (argc > 4) clicar(CGPointMake(CGRectGetMidX(r), CGRectGetMidY(r)));
      else printf("apertar: %d\n", AXUIElementPerformAction(b, kAXPressAction));
    } else if ([o isEqual:@"detalhe"]) {
      // Mostra o que o Centro de Controle diz de quem usa a tela.
      AXUIElementRef app = AXUIElementCreateApplication(centro());
      AXUIElementRef b = procurar(app, @(argv[2]), @(argv[3]), 0);
      if (!b) {
        printf("%s “%s” não achado\n", argv[2], argv[3]);
        return 1;
      }
      CFArrayRef acoes = NULL;
      AXUIElementCopyActionNames(b, &acoes);
      for (NSString *a in (NSArray *)CFBridgingRelease(acoes))
        printf("   ação %s: %d\n", [a componentsSeparatedByString:@"\n"].firstObject.UTF8String, AXUIElementPerformAction(b, (__bridge CFStringRef)a));
      CGRect r = lugar(b);
      clicar(CGPointMake(CGRectGetMidX(r), CGRectGetMidY(r)));
      sleep(2);
      int resto = 200;
      for (id w in (NSArray *)atributo(app, @"AXWindows")) arvore((__bridge AXUIElementRef)w, 2, &resto);
    } else if ([o isEqual:@"modo"]) {
      // modo <largura> <altura> <segundos>: vale enquanto este processo existir.
      for (id m in (NSArray *)CFBridgingRelease(CGDisplayCopyAllDisplayModes(CGMainDisplayID(), NULL))) {
        CGDisplayModeRef novo = (__bridge CGDisplayModeRef)m;
        if (CGDisplayModeGetWidth(novo) != atoi(argv[2]) || CGDisplayModeGetHeight(novo) != atoi(argv[3])) continue;
        printf("   modo %sx%s: %d\n", argv[2], argv[3], CGDisplaySetDisplayMode(CGMainDisplayID(), novo, NULL));
        fflush(stdout);
        sleep(atoi(argv[4]));
        return 0;
      }
    } else if ([o isEqual:@"move"]) {
      CGEventRef e = CGEventCreateMouseEvent(NULL, kCGEventMouseMoved, CGPointMake(atof(argv[2]), atof(argv[3])), kCGMouseButtonLeft);
      CGEventPost(kCGHIDEventTap, e);
      CFRelease(e);
      usleep(200000);
    } else if ([o isEqual:@"clica"]) {
      clicar(CGPointMake(atof(argv[2]), atof(argv[3])));
    } else if ([o isEqual:@"tecla"]) {
      for (int d = 1; d >= 0; d--) {
        CGEventRef e = CGEventCreateKeyboardEvent(NULL, atoi(argv[2]), d);
        CGEventPost(kCGHIDEventTap, e);
        CFRelease(e);
        usleep(50000);
      }
    }
  }
  return 0;
}
