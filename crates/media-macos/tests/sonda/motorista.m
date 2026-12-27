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
    } else if ([o isEqual:@"arvore"]) {
      int resto = 400;
      AXUIElementRef app = AXUIElementCreateApplication(atoi(argv[2]));
      for (id w in (NSArray *)atributo(app, @"AXWindows")) arvore((__bridge AXUIElementRef)w, 0, &resto);
      if (resto == 400) arvore(app, 0, &resto);
    } else if ([o isEqual:@"aperta"]) {
      AXUIElementRef app = AXUIElementCreateApplication(atoi(argv[2]));
      AXUIElementRef b = procurar(app, @"AXButton", @(argv[3]), 0);
      if (!b) {
        printf("botão “%s” não achado\n", argv[3]);
        return 1;
      }
      CGRect r = lugar(b);
      printf("botão “%s” em [%.0f,%.0f %.0fx%.0f]: %s\n", argv[3], r.origin.x, r.origin.y, r.size.width, r.size.height, texto(b).UTF8String);
      if (argc > 4) clicar(CGPointMake(CGRectGetMidX(r), CGRectGetMidY(r)));
      else printf("apertar: %d\n", AXUIElementPerformAction(b, kAXPressAction));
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
