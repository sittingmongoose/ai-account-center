#define _GNU_SOURCE
#include <dlfcn.h>
#include <fcntl.h>
#include <stdarg.h>
#include <stdatomic.h>
#include <stdio.h>
#include <string.h>

static _Atomic unsigned long opened[5];

int open64(const char *path, int flags, ...) {
    int (*real_open)(const char *, int, ...) = dlsym(RTLD_NEXT, "open64");
    int fd;
    if ((flags & O_CREAT) || (flags & O_TMPFILE) == O_TMPFILE) {
        va_list args;
        va_start(args, flags);
        int mode = va_arg(args, int);
        va_end(args);
        fd = real_open(path, flags, mode);
    } else {
        fd = real_open(path, flags);
    }
    if (fd >= 0) {
        const char *name = strrchr(path, '/');
        name = name ? name + 1 : path;
        size_t category = strcmp(name, "usage.json") == 0 ? 1
            : strcmp(name, "meta.json") == 0 ? 2
            : strcmp(name, "grok-fork") == 0 ? 3
            : strncmp(name, "rollout-", 8) == 0 ? 4 : 0;
        atomic_fetch_add_explicit(&opened[category], 1, memory_order_relaxed);
    }
    return fd;
}

__attribute__((destructor))
static void report_opens(void) {
    fprintf(stderr, "opens %lu %lu %lu %lu %lu\n",
        (unsigned long)opened[0], (unsigned long)opened[1],
        (unsigned long)opened[2], (unsigned long)opened[3], (unsigned long)opened[4]);
}
