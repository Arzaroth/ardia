#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#ifdef __APPLE__
#include <libproc.h>
#include <sys/proc_info.h>
#else
#include <dirent.h>
#endif
#define MOST 4096
static pid_t family[MOST];
static int members;
static volatile sig_atomic_t over;
static void finish(int number) { (void)number; over = 1; }
static int listing(pid_t *pids, pid_t *parents) {
  int found = 0;
#ifdef __APPLE__
  static pid_t all[MOST];
  int count = proc_listallpids(all, sizeof all);
  for (int i = 0; i < count && found < MOST; i++) {
    struct proc_bsdshortinfo info;
    if (proc_pidinfo(all[i], PROC_PIDT_SHORTBSDINFO, 0, &info, sizeof info) != sizeof info) continue;
    pids[found] = all[i]; parents[found++] = (pid_t)info.pbsi_ppid;
  }
#else
  DIR *folder = opendir("/proc");
  struct dirent *entry;
  while (folder && (entry = readdir(folder)) && found < MOST) {
    int pid = atoi(entry->d_name), parent;
    char path[64], line[512], *rest;
    if (pid <= 0) continue;
    snprintf(path, sizeof path, "/proc/%d/stat", pid);
    FILE *file = fopen(path, "r");
    if (!file) continue;
    if (fgets(line, sizeof line, file) && (rest = strrchr(line, ')')) && sscanf(rest + 2, "%*c %d", &parent) == 1) { pids[found] = pid; parents[found++] = parent; }
    fclose(file);
  }
  if (folder) closedir(folder);
#endif
  return found;
}
static void gather(pid_t root) {
  static pid_t pids[MOST], parents[MOST];
  int count = listing(pids, parents), grew = 1;
  members = 0; family[members++] = root;
  while (grew) {
    grew = 0;
    for (int i = 0; i < count; i++) {
      int known = 0, child = 0;
      for (int j = 0; j < members; j++) { if (family[j] == pids[i]) known = 1; if (family[j] == parents[i]) child = 1; }
      if (!known && child && members < MOST) { family[members++] = pids[i]; grew = 1; }
    }
  }
}
static void tell(int number) { for (int i = 0; i < members; i++) kill(family[i], number); }
int main(int argc, char **argv) {
  if (argc != 4) return 64;
  pid_t root = atoi(argv[1]);
  useconds_t on = atoi(argv[2]) * 1000, off = atoi(argv[3]) * 1000;
  signal(SIGTERM, finish); signal(SIGINT, finish);
  while (!over && kill(root, 0) == 0) {
    gather(root); tell(SIGSTOP); usleep(off); tell(SIGCONT); usleep(on);
  }
  gather(root); tell(SIGCONT);
  return 0;
}
