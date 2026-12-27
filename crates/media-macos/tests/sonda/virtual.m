// PROVISÓRIO: segunda tela virtual, só no runner descartável. Usa classes não documentadas do
// CoreGraphics. Sai antes da revisão.
#import <Cocoa/Cocoa.h>

@interface CGVirtualDisplayDescriptor : NSObject
@property(retain, nonatomic) dispatch_queue_t queue;
@property(nonatomic) unsigned int maxPixelsHigh;
@property(nonatomic) unsigned int maxPixelsWide;
@property(nonatomic) CGSize sizeInMillimeters;
@property(retain, nonatomic) NSString *name;
@property(nonatomic) unsigned int serialNum;
@property(nonatomic) unsigned int productID;
@property(nonatomic) unsigned int vendorID;
@end
@interface CGVirtualDisplayMode : NSObject
- (instancetype)initWithWidth:(unsigned int)w height:(unsigned int)h refreshRate:(double)r;
@end
@interface CGVirtualDisplaySettings : NSObject
@property(nonatomic) unsigned int hiDPI;
@property(retain, nonatomic) NSArray *modes;
@end
@interface CGVirtualDisplay : NSObject
@property(readonly, nonatomic) unsigned int displayID;
- (instancetype)initWithDescriptor:(CGVirtualDisplayDescriptor *)d;
- (BOOL)applySettings:(CGVirtualDisplaySettings *)s;
@end

static void say(NSString *text) {
  printf("%s\n", text.UTF8String);
  fflush(stdout);
}

static id make(NSString *name) { return [NSClassFromString(name) alloc]; }

static CGVirtualDisplay *display;

static void place(CGDirectDisplayID screen, int x, int y) {
  CGDisplayConfigRef c = NULL;
  CGError a = CGBeginDisplayConfiguration(&c);
  CGError b = CGConfigureDisplayOrigin(c, screen, x, y);
  CGError d = CGCompleteDisplayConfiguration(c, kCGConfigureForSession);
  say([NSString stringWithFormat:@"lugar %d,%d: %d %d %d", x, y, a, b, d]);
}

// Um modo com esta largura, em pontos com um ou dois pixels de cada lado.
static void modo(CGDirectDisplayID screen, int largura, int pixels) {
  NSDictionary *o = @{(__bridge id)kCGDisplayShowDuplicateLowResolutionModes : @YES};
  NSArray *all = CFBridgingRelease(CGDisplayCopyAllDisplayModes(screen, (__bridge CFDictionaryRef)o));
  for (id m in all) {
    CGDisplayModeRef mode = (__bridge CGDisplayModeRef)m;
    size_t w = CGDisplayModeGetWidth(mode), p = CGDisplayModeGetPixelWidth(mode);
    if (w == largura && p == pixels * w) {
      CGError e = CGDisplaySetDisplayMode(screen, mode, NULL);
      say([NSString stringWithFormat:@"modo %zux%zu (%zu): %d", w,
                                     CGDisplayModeGetHeight(mode), p, e]);
      return;
    }
  }
  say([NSString stringWithFormat:@"sem este modo em %lu modos", (unsigned long)all.count]);
}

int main(void) {
  @autoreleasepool {
    [NSApplication sharedApplication];
    CGVirtualDisplayDescriptor *d = [make(@"CGVirtualDisplayDescriptor") init];
    if (!d) {
      say(@"sem tela virtual neste sistema");
      say(@"pronto");
      return 1;
    }
    d.queue = dispatch_get_main_queue();
    d.name = @"Ensaio";
    d.maxPixelsWide = 1600;
    d.maxPixelsHigh = 1200;
    d.sizeInMillimeters = CGSizeMake(340, 255);
    d.productID = 0x1234;
    d.vendorID = 0x3456;
    d.serialNum = 1;
    display = [make(@"CGVirtualDisplay") initWithDescriptor:d];
    CGVirtualDisplaySettings *s = [make(@"CGVirtualDisplaySettings") init];
    s.hiDPI = 1;
    s.modes = @[
      [make(@"CGVirtualDisplayMode") initWithWidth:1600 height:1200 refreshRate:60],
      [make(@"CGVirtualDisplayMode") initWithWidth:800 height:600 refreshRate:60],
      [make(@"CGVirtualDisplayMode") initWithWidth:900 height:1200 refreshRate:60]
    ];
    BOOL ok = [display applySettings:s];
    say([NSString stringWithFormat:@"tela virtual: %d, id %u", ok, display.displayID]);
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, NSEC_PER_SEC), dispatch_get_main_queue(), ^{
      modo(display.displayID, 800, 2);
      // À esquerda e um pouco acima da principal: coordenadas negativas.
      place(display.displayID, -800, -100);
      dispatch_after(dispatch_time(DISPATCH_TIME_NOW, NSEC_PER_SEC), dispatch_get_main_queue(), ^{
        CGRect b = CGDisplayBounds(display.displayID);
        say([NSString stringWithFormat:@"área %@", NSStringFromRect(NSRectFromCGRect(b))]);
        say(@"pronto");
      });
    });
    dispatch_async(dispatch_get_global_queue(0, 0), ^{
      char line[64];
      // Um lugar novo, outra escala, outra largura, ou qualquer outra coisa para remover.
      while (fgets(line, sizeof line, stdin)) {
        int x = 0, y = 0;
        int quantos = sscanf(line, "%d %d", &x, &y);
        dispatch_async(dispatch_get_main_queue(), ^{
          if (quantos == 2) return place(display.displayID, x, y);
          if (quantos == 1) return x > 2 ? modo(display.displayID, x, 1) : modo(display.displayID, 800, x);
          display = nil;
          dispatch_after(dispatch_time(DISPATCH_TIME_NOW, NSEC_PER_SEC), dispatch_get_main_queue(),
                         ^{ say(@"removida"); });
        });
      }
      exit(0);
    });
    [NSApp run];
  }
  return 0;
}
