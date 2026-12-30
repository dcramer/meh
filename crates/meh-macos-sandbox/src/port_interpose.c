#include <errno.h>
#include <fcntl.h>
#include <netinet/in.h>
#include <pthread.h>
#include <stdatomic.h>
#include <stdbool.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/socket.h>
#include <unistd.h>

#define INSTEAD_OF(name)                                                       \
  __attribute__((used, section("__DATA,__interpose"))) static const struct {   \
    const void *ours, *theirs;                                                 \
  } instead_of_##name = {(const void *)&our_##name, (const void *)&name}

typedef union {
  struct sockaddr any;
  struct sockaddr_in four;
  struct sockaddr_in6 six;
  struct sockaddr_storage whole;
} address;

static struct {
  unsigned first, count;
  _Atomic unsigned *turn;
} block;
static _Atomic unsigned turn_of_this_process;

static void learn(void) {
  const char *said = getenv("MEH_PORTS");
  char *rest;
  if (!said)
    return;
  unsigned first = strtoul(said, &rest, 10);
  if (*rest != '+')
    return;
  unsigned count = strtoul(rest + 1, &rest, 10);
  if (*rest != ':' || !count || first + count > 65536)
    return;
  block.turn = &turn_of_this_process;
  int file = open(rest + 1, O_RDWR | O_CREAT | O_CLOEXEC, 0600);
  if (file >= 0) {
    size_t size = sizeof *block.turn;
    void *shared = MAP_FAILED;
    if (!ftruncate(file, size))
      shared = mmap(NULL, size, PROT_READ | PROT_WRITE, MAP_SHARED, file, 0);
    if (shared != MAP_FAILED)
      block.turn = shared;
    close(file);
  }
  block.first = first;
  block.count = count;
}

static bool has_a_block(void) {
  static pthread_once_t once = PTHREAD_ONCE_INIT;
  int before = errno;
  pthread_once(&once, learn);
  errno = before;
  return block.count;
}

static bool is_internet(const address *it) {
  return it->any.sa_family == AF_INET || it->any.sa_family == AF_INET6;
}

static socklen_t size_of(sa_family_t family) {
  return family == AF_INET ? sizeof(struct sockaddr_in)
                           : sizeof(struct sockaddr_in6);
}

static bool is_taken(const address *it, int kind) {
  int one = 1, probe = socket(it->any.sa_family, kind, 0);
  if (probe < 0)
    return false;
  setsockopt(probe, SOL_SOCKET, SO_REUSEADDR, &one, sizeof one);
  if (it->any.sa_family == AF_INET6)
    setsockopt(probe, IPPROTO_IPV6, IPV6_V6ONLY, &one, sizeof one);
  bool failed = bind(probe, &it->any, size_of(it->any.sa_family));
  bool taken = failed && errno == EADDRINUSE;
  close(probe);
  return taken;
}

static bool is_anyones(in_port_t port) {
  address all[4] = {
      {.four = {.sin_family = AF_INET, .sin_port = port}},
      {.four = {.sin_family = AF_INET, .sin_port = port}},
      {.six = {.sin6_family = AF_INET6, .sin6_port = port}},
      {.six = {.sin6_family = AF_INET6, .sin6_port = port}},
  };
  all[1].four.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
  all[3].six.sin6_addr = in6addr_loopback;
  for (int at = 0; at < 4; at++)
    if (is_taken(&all[at], SOCK_STREAM) || is_taken(&all[at], SOCK_DGRAM))
      return true;
  return false;
}

static int bind_next(int socket, address *to, socklen_t length) {
  for (unsigned tries = 0; tries < block.count; tries++) {
    unsigned turn = atomic_fetch_add(block.turn, 1);
    in_port_t port = htons(block.first + turn % block.count);
    if (is_anyones(port))
      continue;
    to->four.sin_port = port;
    if (!bind(socket, &to->any, length))
      return 0;
    if (errno != EADDRINUSE)
      return -1;
  }
  errno = EADDRINUSE;
  return -1;
}

static int bind_in_the_block(int socket, address *to, socklen_t length) {
  int before = errno, reuses = 0, one = 1;
  socklen_t size = sizeof reuses;
  getsockopt(socket, SOL_SOCKET, SO_REUSEADDR, &reuses, &size);
  setsockopt(socket, SOL_SOCKET, SO_REUSEADDR, &one, sizeof one);
  int failed = bind_next(socket, to, length);
  int why = failed ? errno : before;
  setsockopt(socket, SOL_SOCKET, SO_REUSEADDR, &reuses, sizeof reuses);
  errno = why;
  return failed;
}

static void bind_if_nothing_did(int socket, int kind) {
  int before = errno, its = 0;
  address own = {0};
  socklen_t length = sizeof own, size = sizeof its;
  if (has_a_block() &&
      !getsockopt(socket, SOL_SOCKET, SO_TYPE, &its, &size) && its == kind &&
      !getsockname(socket, &own.any, &length) && is_internet(&own) &&
      !own.four.sin_port)
    bind_in_the_block(socket, &own, size_of(own.any.sa_family));
  errno = before;
}

static int our_bind(int socket, const struct sockaddr *to, socklen_t length) {
  address copy = {0};
  if (to && length >= sizeof copy.four && length <= sizeof copy) {
    memcpy(&copy, to, length);
    if (is_internet(&copy) && !copy.four.sin_port && has_a_block())
      return bind_in_the_block(socket, &copy, length);
  }
  return bind(socket, to, length);
}
INSTEAD_OF(bind);

static int our_listen(int socket, int most) {
  bind_if_nothing_did(socket, SOCK_STREAM);
  return listen(socket, most);
}
INSTEAD_OF(listen);

static int our_connect(int socket, const struct sockaddr *to,
                       socklen_t length) {
  bind_if_nothing_did(socket, SOCK_DGRAM);
  return connect(socket, to, length);
}
INSTEAD_OF(connect);

static ssize_t our_sendto(int socket, const void *what, size_t size, int how,
                          const struct sockaddr *to, socklen_t length) {
  if (to)
    bind_if_nothing_did(socket, SOCK_DGRAM);
  return sendto(socket, what, size, how, to, length);
}
INSTEAD_OF(sendto);

static ssize_t our_sendmsg(int socket, const struct msghdr *what, int how) {
  if (what && what->msg_name)
    bind_if_nothing_did(socket, SOCK_DGRAM);
  return sendmsg(socket, what, how);
}
INSTEAD_OF(sendmsg);
