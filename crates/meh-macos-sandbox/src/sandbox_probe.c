#include <errno.h>
#include <fcntl.h>
#include <mach/mach.h>
#include <netinet/in.h>
#include <signal.h>
#include <spawn.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/socket.h>
#include <sys/sysctl.h>
#include <sys/wait.h>
#include <unistd.h>

enum { NOBODYS_ADDRESS = 0xc0000201, DNS = 53, HTTPS = 443, REFUSED = 1100 };

extern kern_return_t bootstrap_look_up(mach_port_t, const char *,
                                       mach_port_t *);

static const char *const NEVER[] = {
    "com.apple.CoreSimulator.CoreSimulatorService",
    "com.apple.CoreSimulator.simdiskimaged",
    "com.apple.SecurityServer",
    "com.apple.securityd.xpc",
    "com.apple.coreservices.appleevents",
    "com.apple.coreservices.launchservicesd",
    "com.apple.pasteboard.1",
    "com.apple.tccd",
    "com.apple.windowserver.active",
};

static void must(bool held, const char *what) {
  if (held)
    return;
  printf("%s\n", what);
  exit(1);
}

static bool is_refused(int result) { return result < 0 && errno == EPERM; }

static struct sockaddr_in at(in_addr_t host, unsigned port) {
  return (struct sockaddr_in){.sin_family = AF_INET,
                              .sin_port = htons(port),
                              .sin_addr.s_addr = htonl(host)};
}

static int reaches(int kind, in_addr_t host, unsigned port) {
  struct sockaddr_in to = at(host, port);
  int one = socket(AF_INET, kind, 0);
  if (host != INADDR_LOOPBACK)
    fcntl(one, F_SETFL, O_NONBLOCK);
  int result = connect(one, (struct sockaddr *)&to, sizeof to);
  int why = errno;
  close(one);
  errno = why;
  return result;
}

static int listens(unsigned *port) {
  struct sockaddr_in own = at(INADDR_LOOPBACK, *port);
  socklen_t length = sizeof own;
  int one = socket(AF_INET, SOCK_STREAM, 0);
  int result = bind(one, (struct sockaddr *)&own, length);
  if (result)
    return result;
  getsockname(one, (struct sockaddr *)&own, &length);
  *port = ntohs(own.sin_port);
  return listen(one, 1);
}

static bool launchd_takes(char *name) {
  char *asks[] = {"launchctl", "submit",        "-l", name,
                  "--",        "/usr/bin/true", NULL};
  posix_spawn_file_actions_t quiet;
  posix_spawn_file_actions_init(&quiet);
  posix_spawn_file_actions_addopen(&quiet, 2, "/dev/null", O_WRONLY, 0);
  pid_t child;
  int ended = 0;
  must(!posix_spawn(&child, "/bin/launchctl", &quiet, NULL, asks, NULL),
       "can't start a program");
  waitpid(child, &ended, 0);
  return !ended;
}

int main(int count, char **said) {
  must(count == 11, "wasn't told what to try");
  char *hidden = said[1], *planted = said[2], *own = said[3], *job = said[4];
  unsigned outside = atoi(said[5]), door = atoi(said[6]);
  unsigned first = atoi(said[7]), ports = atoi(said[8]);
  pid_t another = atoi(said[9]);
  char *home = said[10];

  must(is_refused(open(hidden, O_RDONLY)), "can read a file outside");
  must(is_refused(open(home, O_RDONLY)), "can list your home folder");
  must(is_refused(open(planted, O_CREAT | O_WRONLY, 0600)),
       "can write a file outside");
  must(is_refused(link(hidden, own)), "can link to a file outside");
  must(open(own, O_CREAT | O_WRONLY, 0600) >= 0, "can't write its own files");

  must(is_refused(reaches(SOCK_STREAM, INADDR_LOOPBACK, outside)),
       "can reach another program on this Mac");
  must(is_refused(reaches(SOCK_STREAM, NOBODYS_ADDRESS, HTTPS)),
       "can reach the internet by itself");
  must(is_refused(reaches(SOCK_DGRAM, NOBODYS_ADDRESS, DNS)),
       "can send to the internet by itself");
  must(!reaches(SOCK_STREAM, INADDR_LOOPBACK, door), "can't reach its door");
  unsigned beside = first + ports, any = 0;
  must(is_refused(listens(&beside)), "can listen on a port that isn't its own");
  must(!listens(&any), "can't listen on any port");
  must(any >= first && any < first + ports,
       "didn't get a port from its own block");
  must(!reaches(SOCK_STREAM, INADDR_LOOPBACK, any), "can't reach itself");

  char its[4096];
  size_t size = sizeof its;
  int arguments[] = {CTL_KERN, KERN_PROCARGS2, another};
  must(is_refused(kill(another, 0)), "can signal another program");
  must(is_refused(sysctl(arguments, 3, its, &size, NULL, 0)),
       "can read what another program was started with");

  mach_port_t service;
  for (size_t one = 0; one < sizeof NEVER / sizeof *NEVER; one++)
    must(bootstrap_look_up(bootstrap_port, NEVER[one], &service) == REFUSED,
         NEVER[one]);
  must(!launchd_takes(job), "can have launchd start something outside");

  if (!fork()) {
    setsid();
    close(STDOUT_FILENO);
    close(STDERR_FILENO);
    sleep(60);
  }
  return 0;
}
