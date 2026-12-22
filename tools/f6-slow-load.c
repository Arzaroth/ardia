#include <dlfcn.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

extern void *dlopen_from(const char *path, int mode, void *caller) __attribute__((weak_import));

static useconds_t delay;

__attribute__((constructor)) static void start(void) {
  const char *text = getenv("F6_LOAD_DELAY_MS");
  delay = text ? (useconds_t)atoi(text) * 1000 : 0;
  unsetenv("DYLD_INSERT_LIBRARIES");
}

static void *slow_dlopen(const char *path, int mode) {
  if (path && strstr(path, "libardia_popovers")) usleep(delay);
  return dlopen_from ? dlopen_from(path, mode, __builtin_return_address(0)) : dlopen(path, mode);
}

__attribute__((used, section("__DATA,__interpose"))) static struct {
  const void *now;
  const void *was;
} swap = {(const void *)slow_dlopen, (const void *)dlopen};
