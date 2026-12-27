// PROVISÓRIO: sai antes da revisão.
#import <Cocoa/Cocoa.h>
#import <CoreMedia/CoreMedia.h>
#import <CoreVideo/CoreVideo.h>
#import <ScreenCaptureKit/ScreenCaptureKit.h>
#import <VideoToolbox/VideoToolbox.h>
#import <mach/mach_time.h>

static FILE *saida;

static double ms(uint64_t t) {
  mach_timebase_info_data_t tb;
  mach_timebase_info(&tb);
  return (double)t * tb.numer / tb.denom / 1e6;
}
static uint64_t ticks(double milli) {
  mach_timebase_info_data_t tb;
  mach_timebase_info(&tb);
  return (uint64_t)(milli * 1e6 * tb.denom / tb.numer);
}
static uint64_t inicio;
static void say(NSString *format, ...) {
  va_list a;
  va_start(a, format);
  NSString *text = [[NSString alloc] initWithFormat:format arguments:a];
  va_end(a);
  if (!inicio) inicio = mach_absolute_time();
  FILE *f = saida ? saida : stdout;
  fprintf(f, "%8.1f  %s\n", ms(mach_absolute_time() - inicio), text.UTF8String);
  fflush(f);
}
static NSString *fourcc(OSType t) {
  return [NSString stringWithFormat:@"%c%c%c%c", (t >> 24) & 255, (t >> 16) & 255, (t >> 8) & 255, t & 255];
}
static NSString *percentis(NSArray<NSNumber *> *v) {
  if (!v.count) return @"vazio";
  NSArray *s = [v sortedArrayUsingSelector:@selector(compare:)];
  double (^p)(double) = ^(double q) {
    return [s[MIN(s.count - 1, (NSUInteger)(q * s.count))] doubleValue];
  };
  return [NSString stringWithFormat:@"n=%lu p50=%.2f p95=%.2f p99=%.2f max=%.2f", (unsigned long)s.count,
                                    p(0.5), p(0.95), p(0.99), [s.lastObject doubleValue]];
}
static NSString *hex(const uint8_t *b, size_t n) {
  NSMutableString *s = [NSMutableString new];
  for (size_t i = 0; i < n; i++) [s appendFormat:@"%02x", b[i]];
  return s;
}
