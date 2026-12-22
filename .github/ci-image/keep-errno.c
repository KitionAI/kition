// libkeep-errno.so: preloaded (LD_PRELOAD) by the test jobs of kit-ci.yml, for WebKit on Linux. Kition
// Desktop's AppImage ships it too, needed by its WebKitWebProcess and silent (desktop-build.yml).
//
// WebKit's shader compiler (Skia) sometimes refuses a valid number, "integer is too large: 255", and
// the page stops answering until the test times out. Skia reads each integer with `errno = 0;
// strtoull(...); errno == 0` (src/sksl/SkSLString.cpp), so an errno set by something else in between
// has that effect, and a signal handler can do it: WebKit suspends a thread with a signal whose
// handler waits in sigsuspend(), which always leaves errno = EINTR, and it does not put errno back
// (Source/WTF/wtf/posix/ThreadingPOSIX.cpp, Thread::signalHandlerSuspendResume).
//
// In WebKit's web processes this library makes every signal handler installed with sigaction() leave
// errno as it found it. Each time that changed something it is counted, and the 1st, 2nd, 4th, 8th...
// time of a signal is a line on stderr, which Playwright's browser log keeps (kit-ci.yml prints a
// summary). check-keep-errno.sh checks it. Once WebKit restores errno itself, delete it.
#define _GNU_SOURCE
#include <dlfcn.h>
#include <errno.h>
#include <signal.h>
#include <stdatomic.h>
#include <string.h>
#include <unistd.h>

typedef int (*install)(int, const struct sigaction *, struct sigaction *);
typedef void (*handler)(int, siginfo_t *, void *);

static install real;
static int web_process;
static _Atomic(handler) handlers[NSIG];
static atomic_uint restored[NSIG];

__attribute__((constructor)) static void start(void) {
  real = (install)dlsym(RTLD_NEXT, "sigaction");
  web_process = strstr(program_invocation_short_name, "WebProcess") != NULL;
}

static char *number(char *at, unsigned value) {
  char digits[10];
  int n = 0;
  do digits[n++] = (char)('0' + value % 10); while (value /= 10);
  while (n) *at++ = digits[--n];
  return at;
}

// "keep-errno: signal 10 errno 4 count 8", with write() alone: this runs in a signal handler.
static void report(int signal, int changed, unsigned count) {
#ifdef KEEP_ERRNO_QUIET
  (void)signal; (void)changed; (void)count; (void)number;
#else
  char line[96];
  char *at = line;
  at = stpcpy(at, "keep-errno: signal ");
  at = number(at, (unsigned)signal);
  at = stpcpy(at, " errno ");
  at = number(at, (unsigned)changed);
  at = stpcpy(at, " count ");
  at = number(at, count);
  *at++ = '\n';
  if (write(2, line, (size_t)(at - line)) < 0) {}
#endif
}

static void keep(int signal, siginfo_t *info, void *context) {
  int before = errno;
  handler own = atomic_load(&handlers[signal]);
  // A handler without SA_SIGINFO takes the signal alone and ignores the rest.
  if (own) own(signal, info, context);
  if (errno != before) {
    unsigned count = atomic_fetch_add(&restored[signal], 1) + 1;
    if ((count & (count - 1)) == 0) report(signal, errno, count);
  }
  errno = before;
}

int sigaction(int signal, const struct sigaction *action, struct sigaction *old) {
  if (!real) real = (install)dlsym(RTLD_NEXT, "sigaction");
  if (!web_process || signal <= 0 || signal >= NSIG) return real(signal, action, old);
  handler previous = atomic_load(&handlers[signal]);
  struct sigaction kept;
  if (action && action->sa_handler != SIG_DFL && action->sa_handler != SIG_IGN) {
    kept = *action;
    atomic_store(&handlers[signal], action->sa_sigaction);
    kept.sa_sigaction = keep;
    kept.sa_flags |= SA_SIGINFO;
    action = &kept;
  }
  int result = real(signal, action, old);
  if (result != 0) atomic_store(&handlers[signal], previous);
  // The caller sees the handler it (or another caller) installed, not this library's.
  else if (old && old->sa_sigaction == keep) old->sa_sigaction = previous;
  return result;
}
