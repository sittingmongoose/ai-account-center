#define _GNU_SOURCE
#include <dlfcn.h>
#include <fcntl.h>
#include <limits.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/prctl.h>
#include <unistd.h>

static ssize_t (*real_read)(int, void *, size_t);
static int inflight;

static void record(const char *what, int value) {
  const char *receipt = getenv("AAC_GATED_READ_RECEIPT");
  FILE *f = receipt ? fopen(receipt, "a") : NULL;
  if (!f) return;
  fprintf(f, "%s %d\n", what, value);
  fclose(f);
}

ssize_t read(int fd, void *buf, size_t count) {
  if (!real_read) real_read = (ssize_t (*)(int, void *, size_t))dlsym(RTLD_NEXT, "read");
  const char *target = getenv("AAC_GATED_READ_PATH");
  if (target) {
    char link[64], path[PATH_MAX];
    snprintf(link, sizeof link, "/proc/self/fd/%d", fd);
    ssize_t n = readlink(link, path, sizeof path - 1);
    if (n > 0) {
      path[n] = 0;
      if (strcmp(path, target) == 0) {
        record("huge-pages-off", prctl(PR_GET_THP_DISABLE, 0, 0, 0, 0));
        record("inflight", __atomic_add_fetch(&inflight, 1, __ATOMIC_SEQ_CST));
        const char *gate = getenv("AAC_GATED_READ_GATE");
        int opened = gate ? open(gate, O_RDONLY | O_CLOEXEC) : -1;
        if (opened >= 0) close(opened);
        record("leave", __atomic_sub_fetch(&inflight, 1, __ATOMIC_SEQ_CST));
      }
    }
  }
  return real_read(fd, buf, count);
}
