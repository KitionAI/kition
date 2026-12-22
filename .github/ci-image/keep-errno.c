// libkeep-errno.so: preloaded (LD_PRELOAD) by the test jobs of kit-ci.yml, for WebKit on Linux.
//
// WebKit suspends a thread with a signal whose handler waits in sigsuspend(), which always returns
// with errno = EINTR, and the handler does not put errno back (Source/WTF/wtf/posix/
// ThreadingPOSIX.cpp, Thread::signalHandlerSuspendResume). The suspended code then sees an errno it
// did not cause. Skia's shader compiler reads each integer with `errno = 0; strtoull(...); errno == 0`
// (src/sksl/SkSLString.cpp), so a suspend in between makes it refuse a valid number ("integer is too
// large: 255"), which ends in a fatal error: the page stops answering and the test times out.
//
// This sigsuspend() waits as the C library's does and puts errno back. No WebKit code reads errno
// after its sigsuspend(). check-webkit-errno.sh shows the defect and that this library removes it;
// once a WebKit restores errno itself, delete both.
#define _GNU_SOURCE
#include <errno.h>
#include <signal.h>
#include <sys/syscall.h>
#include <unistd.h>

int sigsuspend(const sigset_t *mask) {
  int before = errno;
  // The kernel's signal set is 64 bits. A system call, not dlsym: this runs in a signal handler.
  syscall(SYS_rt_sigsuspend, mask, 8);
  errno = before;
  return -1;
}
