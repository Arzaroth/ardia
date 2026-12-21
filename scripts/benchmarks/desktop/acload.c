#include <errno.h>
#include <mach/mach.h>
#include <pthread.h>
#include <pthread/qos.h>
#include <signal.h>
#include <stdatomic.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/event.h>
#include <sys/mman.h>
#include <sys/mount.h>
#include <sys/sysctl.h>
#include <unistd.h>

#define CHUNK_BYTES (64ull << 20)
#define MAX_CHUNKS 4096
#define MAX_SECONDS 1800
#define TICK_MS 250
#define SHED_CHUNKS 8
#define CRITICAL_TICKS 40
#define PRESSURE_WARN 2
#define PRESSURE_CRITICAL 4

static atomic_bool gStop;
static atomic_bool gHold;
static atomic_int gChunks;
static atomic_ullong gPasses;
static uint8_t *gChunk[MAX_CHUNKS];
static pthread_mutex_t gChunkLock = PTHREAD_MUTEX_INITIALIZER;
static int gTargetChunks;

struct Reading {
  int level;
  uint64_t compressedMb;
  uint64_t swapMb;
  uint64_t freeDiskGb;
};

static struct Reading ReadSystem(const char *disk) {
  struct Reading reading = {0};
  size_t size = sizeof reading.level;
  sysctlbyname("kern.memorystatus_vm_pressure_level", &reading.level, &size, NULL, 0);
  vm_statistics64_data_t vm;
  mach_msg_type_number_t count = HOST_VM_INFO64_COUNT;
  mach_port_t host = mach_host_self();
  if (host_statistics64(host, HOST_VM_INFO64, (host_info64_t)&vm, &count) == KERN_SUCCESS)
    reading.compressedMb = (uint64_t)vm.compressor_page_count * vm_kernel_page_size >> 20;
  mach_port_deallocate(mach_task_self(), host);
  struct xsw_usage swap;
  size = sizeof swap;
  if (sysctlbyname("vm.swapusage", &swap, &size, NULL, 0) == 0) reading.swapMb = swap.xsu_used >> 20;
  struct statfs fs;
  if (statfs(disk, &fs) == 0) reading.freeDiskGb = (uint64_t)fs.f_bavail * fs.f_bsize >> 30;
  return reading;
}

static void *Burn(void *argument) {
  pthread_set_qos_class_self_np(argument ? QOS_CLASS_USER_INTERACTIVE : QOS_CLASS_DEFAULT, 0);
  volatile double value = 1.000001;
  while (!atomic_load_explicit(&gStop, memory_order_relaxed))
    for (int i = 0; i < 100000; i++) value = value * 1.0000001 + 0.0000001;
  return NULL;
}

static uint64_t Next(uint64_t *state) {
  *state ^= *state << 13;
  *state ^= *state >> 7;
  *state ^= *state << 17;
  return *state;
}

static bool Grow(uint64_t *state) {
  uint8_t *chunk = mmap(NULL, CHUNK_BYTES, PROT_READ | PROT_WRITE, MAP_ANON | MAP_PRIVATE, -1, 0);
  if (chunk == MAP_FAILED) return false;
  for (uint64_t page = 0; page < CHUNK_BYTES; page += vm_page_size)
    for (uint64_t at = 0; at < vm_page_size / 2; at += 8) *(uint64_t *)(chunk + page + at) = Next(state);
  pthread_mutex_lock(&gChunkLock);
  int index = atomic_load(&gChunks);
  gChunk[index] = chunk;
  atomic_store(&gChunks, index + 1);
  pthread_mutex_unlock(&gChunkLock);
  return true;
}

static void Shed(int count) {
  pthread_mutex_lock(&gChunkLock);
  for (int i = 0; i < count && atomic_load(&gChunks) > 0; i++) {
    int index = atomic_load(&gChunks) - 1;
    munmap(gChunk[index], CHUNK_BYTES);
    atomic_store(&gChunks, index);
  }
  pthread_mutex_unlock(&gChunkLock);
}

static void *Fill(void *argument) {
  (void)argument;
  pthread_set_qos_class_self_np(QOS_CLASS_DEFAULT, 0);
  uint64_t state = 0x9E3779B97F4A7C15ull;
  int cursor = 0;
  while (!atomic_load(&gStop)) {
    if (!atomic_load(&gHold) && atomic_load(&gChunks) < gTargetChunks) {
      if (!Grow(&state)) atomic_store(&gHold, true);
      continue;
    }
    pthread_mutex_lock(&gChunkLock);
    int count = atomic_load(&gChunks);
    if (count > 0) {
      if (cursor >= count) {
        cursor = 0;
        atomic_fetch_add(&gPasses, 1);
      }
      for (uint64_t page = 0; page < CHUNK_BYTES; page += vm_page_size) gChunk[cursor][page] ^= 1;
      cursor++;
    }
    pthread_mutex_unlock(&gChunkLock);
    usleep(20000);
  }
  return NULL;
}

static void Report(const char *path, struct Reading reading, const char *state) {
  char partial[1100];
  snprintf(partial, sizeof partial, "%s.partial", path);
  FILE *out = fopen(partial, "w");
  if (!out) return;
  fprintf(out,
          "{\"pid\":%d,\"state\":\"%s\",\"pressureLevel\":%d,\"compressedMb\":%llu,\"swapMb\":%llu,"
          "\"freeDiskGb\":%llu,\"heldMb\":%llu,\"targetMb\":%llu,\"passes\":%llu}\n",
          getpid(), state, reading.level, reading.compressedMb, reading.swapMb, reading.freeDiskGb,
          atomic_load(&gChunks) * (CHUNK_BYTES >> 20), gTargetChunks * (CHUNK_BYTES >> 20), atomic_load(&gPasses));
  if (fclose(out) == 0) rename(partial, path);
}

static long Number(const char *text) {
  char *end = NULL;
  errno = 0;
  long value = strtol(text, &end, 10);
  if (errno || end == text || *end || value < 0) {
    fprintf(stderr, "acload: not a whole number: %s\n", text);
    exit(64);
  }
  return value;
}

int main(int argc, char **argv) {
  if (argc != 9) {
    fprintf(stderr, "usage: acload <parent pid> <seconds> <threads> <interactive threads> <memory MB> <swap limit MB> <free disk floor GB> <status file>\n");
    return 64;
  }
  pid_t parent = (pid_t)Number(argv[1]);
  long seconds = Number(argv[2]);
  long threads = Number(argv[3]);
  long interactive = Number(argv[4]);
  uint64_t swapLimitMb = (uint64_t)Number(argv[6]);
  uint64_t diskFloorGb = (uint64_t)Number(argv[7]);
  const char *status = argv[8];
  gTargetChunks = (int)(Number(argv[5]) / (long)(CHUNK_BYTES >> 20));
  if (seconds < 1 || seconds > MAX_SECONDS || gTargetChunks > MAX_CHUNKS || strlen(status) > 1000) {
    fprintf(stderr, "acload: out of range\n");
    return 64;
  }
  alarm((unsigned)seconds + 5);
  int queue = kqueue();
  struct kevent changes[5];
  const int signals[] = {SIGINT, SIGTERM, SIGHUP};
  for (int i = 0; i < 3; i++) {
    signal(signals[i], SIG_IGN);
    EV_SET(&changes[i], signals[i], EVFILT_SIGNAL, EV_ADD, 0, 0, NULL);
  }
  EV_SET(&changes[3], 1, EVFILT_TIMER, EV_ADD, 0, TICK_MS, NULL);
  EV_SET(&changes[4], parent, EVFILT_PROC, EV_ADD, NOTE_EXIT, 0, NULL);
  if (queue < 0 || kevent(queue, changes, 5, NULL, 0, NULL) != 0) {
    fprintf(stderr, "acload: the parent %d is gone\n", parent);
    return 1;
  }
  char folder[1001];
  strlcpy(folder, status, sizeof folder);
  char *slash = strrchr(folder, '/');
  if (slash && slash != folder) *slash = 0;
  struct Reading reading = ReadSystem(folder);
  if (reading.freeDiskGb < diskFloorGb) {
    fprintf(stderr, "acload: %llu GB free, under the %llu GB floor\n", reading.freeDiskGb, diskFloorGb);
    return 3;
  }
  pthread_t thread;
  for (long i = 0; i < threads; i++) pthread_create(&thread, NULL, Burn, i < interactive ? &gStop : NULL);
  if (gTargetChunks) pthread_create(&thread, NULL, Fill, NULL);
  const int ticks = (int)(seconds * 1000 / TICK_MS);
  int critical = 0;
  int tick = 0;
  int exitCode = 0;
  while (tick < ticks) {
    struct kevent event;
    int got = kevent(queue, NULL, 0, &event, 1, NULL);
    if (got < 0 && errno == EINTR) continue;
    if (got <= 0 || event.filter == EVFILT_SIGNAL || event.filter == EVFILT_PROC) break;
    tick++;
    reading = ReadSystem(folder);
    const bool over = reading.level >= PRESSURE_CRITICAL || reading.swapMb > swapLimitMb;
    if (reading.freeDiskGb < diskFloorGb) {
      exitCode = 3;
      break;
    }
    if (over) {
      atomic_store(&gHold, true);
      Shed(SHED_CHUNKS);
    }
    critical = reading.level >= PRESSURE_CRITICAL ? critical + 1 : 0;
    if (critical >= CRITICAL_TICKS) {
      exitCode = 4;
      break;
    }
    const bool ready = !gTargetChunks || reading.level >= PRESSURE_WARN || atomic_load(&gHold) || atomic_load(&gChunks) >= gTargetChunks;
    if (tick % 2 == 0) Report(status, reading, ready ? "ready" : "filling");
  }
  atomic_store(&gStop, true);
  Report(status, reading, exitCode ? "aborted" : "done");
  _exit(exitCode);
}
