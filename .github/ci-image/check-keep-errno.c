// For check-keep-errno.sh: parses a number the way Skia does while another thread signals this one,
// with a handler that leaves errno = EINTR the way WebKit's does. Prints how many were refused.
#define _GNU_SOURCE
#include <errno.h>
#include <pthread.h>
#include <signal.h>
#include <stdatomic.h>
#include <stdio.h>
#include <stdlib.h>
#include <time.h>

static atomic_int done;
static atomic_uint handled;

static void spoil(int signal, siginfo_t *info, void *context) {
  (void)signal; (void)info; (void)context;
  handled += 1;
  errno = EINTR;
}

static void *sender(void *target) {
  while (!done) {
    pthread_kill(*(pthread_t *)target, SIGUSR1);
    nanosleep(&(struct timespec){ .tv_nsec = 20000 }, NULL);
  }
  return NULL;
}

int main(void) {
  struct sigaction action = { .sa_sigaction = spoil, .sa_flags = SA_RESTART | SA_SIGINFO };
  struct sigaction seen;
  sigemptyset(&action.sa_mask);
  if (sigaction(SIGUSR1, &action, NULL) || sigaction(SIGUSR1, NULL, &seen)) return 2;
  if (seen.sa_sigaction != spoil) { puts("sigaction answered another handler"); return 2; }
  pthread_t self = pthread_self();
  pthread_t other;
  if (pthread_create(&other, NULL, sender, &self)) return 2;
  unsigned refused = 0;
  time_t end = time(NULL) + 5;
  while (time(NULL) < end) {
    for (int i = 0; i < 100000; i += 1) {
      errno = 0;
      unsigned long long value = strtoull("255", NULL, 0);
      if (errno != 0 || value != 255) refused += 1;
    }
  }
  done = 1;
  pthread_join(other, NULL);
  printf("signals=%u refused=%u\n", handled, refused);
  return 0;
}
