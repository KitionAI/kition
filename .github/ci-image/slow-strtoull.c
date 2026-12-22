// For check-webkit-errno.sh only: makes the moment in which a suspend can spoil Skia's integer
// parsing (see keep-errno.c) long enough to be hit in a short run. In a web process each
// strtoull(..., base 0) stays busy for 2 ms after its answer, making no system call that sets
// errno, and reports on stderr that it was slowed, in which thread, and when errno changed meanwhile.
// It also reports each sigsuspend() that reaches it (none when libkeep-errno.so comes first).
// No <stdlib.h>: it would rename strtoull to __isoc23_strtoull.
#define _GNU_SOURCE
#include <dlfcn.h>
#include <errno.h>
#include <signal.h>
#include <stdio.h>
#include <string.h>
#include <sys/prctl.h>
#include <sys/syscall.h>
#include <time.h>
#include <unistd.h>

typedef unsigned long long (*parse)(const char *, char **, int);
static parse real;
static int web_process;

__attribute__((constructor)) static void start(void) {
  real = (parse)dlsym(RTLD_NEXT, "strtoull");
  web_process = strstr(program_invocation_short_name, "WebProcess") != NULL;
  if (web_process) dprintf(2, "slow-strtoull: loaded in %s\n", program_invocation_short_name);
}

static long long now_ns(void) {
  struct timespec t;
  clock_gettime(CLOCK_MONOTONIC, &t);
  return t.tv_sec * 1000000000LL + t.tv_nsec;
}

// The C library's sigsuspend, errno left as it leaves it, counted.
int sigsuspend(const sigset_t *mask) {
  static const char line[] = "slow-strtoull: suspended\n";
  if (web_process && write(2, line, sizeof line - 1) < 0) {}
  return (int)syscall(SYS_rt_sigsuspend, mask, 8);
}

static unsigned long long slow(const char *text, char **end, int base) {
  if (!real) real = (parse)dlsym(RTLD_NEXT, "strtoull");
  unsigned long long value = real(text, end, base);
  if (web_process && base == 0) {
    int before = errno;
    long long until = now_ns() + 2000000;
    while (now_ns() < until) {}
    int after = errno;
    char thread[17] = "";
    prctl(PR_GET_NAME, thread);
    dprintf(2, "slow-strtoull: slowed in %s\n", thread);
    if (after != before) {
      dprintf(2, "slow-strtoull: errno changed from %d to %d while reading \"%.12s\"\n", before, after, text);
    }
    errno = after;
  }
  return value;
}

unsigned long long strtoull(const char *text, char **end, int base) { return slow(text, end, base); }
unsigned long long __isoc23_strtoull(const char *text, char **end, int base) { return slow(text, end, base); }
