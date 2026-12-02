/* maxrss CMD ARGS...: fork (not vfork) + exec, print the child's peak RSS in KB. A tiny parent,
   so the copied address space (counted by the kernel at exec) is small. */
#include <stdio.h>
#include <sys/resource.h>
#include <sys/wait.h>
#include <unistd.h>
int main(int argc, char **argv) {
  pid_t p = fork();
  if (p == 0) { if (!freopen("/dev/null", "w", stdout)) _exit(126); execvp(argv[1], argv + 1); _exit(127); }
  int st; struct rusage ru; wait4(p, &st, 0, &ru);
  printf("%ld\n", ru.ru_maxrss);
  return 0;
}
