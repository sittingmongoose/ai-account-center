#define _GNU_SOURCE
#include <dlfcn.h>
#include <fcntl.h>
#include <limits.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

static ssize_t (*real_read)(int, void *, size_t);
static int inflight;

ssize_t read(int fd, void *buf, size_t count) {
  if (!real_read) real_read = (ssize_t (*)(int, void *, size_t))dlsym(RTLD_NEXT, "read");
  const char *target = getenv("AAC_SLOW_READ_PATH");
  if (target) {
    char link[64], path[PATH_MAX];
    snprintf(link, sizeof link, "/proc/self/fd/%d", fd);
    ssize_t n = readlink(link, path, sizeof path - 1);
    if (n > 0) {
      path[n] = 0;
      if (strcmp(path, target) == 0) {
        int now = __atomic_add_fetch(&inflight, 1, __ATOMIC_SEQ_CST);
        const char *receipt = getenv("AAC_SLOW_READ_RECEIPT");
        FILE *f = receipt ? fopen(receipt, "a") : NULL;
        if (f) {
          fprintf(f, "inflight %d\n", now);
          fclose(f);
        }
        const char *gate = getenv("AAC_SLOW_READ_GATE");
        if (gate) {
          while (access(gate, F_OK) != 0) usleep(1000);
        } else {
          const char *ms = getenv("AAC_SLOW_READ_MS");
          usleep((useconds_t)(ms ? atoi(ms) : 1500) * 1000);
        }
        int left = __atomic_sub_fetch(&inflight, 1, __ATOMIC_SEQ_CST);
        if (receipt) {
          f = fopen(receipt, "a");
          if (f) {
            fprintf(f, "leave %d\n", left);
            fclose(f);
          }
        }
        const char *event = getenv("AAC_SLOW_READ_EVENT");
        if (event) {
          int e = open(event, O_WRONLY);
          if (e >= 0) {
            char byte = 'x';
            (void)write(e, &byte, 1);
            close(e);
          }
        }
      }
    }
  }
  return real_read(fd, buf, count);
}
