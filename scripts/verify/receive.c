#include <stdio.h>
#include <stdlib.h>
#include <sys/socket.h>
#include <sys/vsock.h>
#include <unistd.h>

enum { MOST_SECONDS = 120, PART = 1 << 20 };

static void check(int said, const char *what) {
  if (said < 0) {
    perror(what);
    exit(1);
  }
}

int main(int count, char **words) {
  if (count != 2) return 2;
  static char part[PART];
  struct sockaddr_vm here = {.svm_len = sizeof here, .svm_family = AF_VSOCK, .svm_port = atoi(words[1]), .svm_cid = VMADDR_CID_ANY};
  alarm(MOST_SECONDS);
  int door = socket(AF_VSOCK, SOCK_STREAM, 0);
  check(door, "socket");
  check(bind(door, (struct sockaddr *)&here, sizeof here), "bind");
  check(listen(door, 1), "listen");
  fputs("listening\n", stderr);
  int host = accept(door, NULL, NULL);
  check(host, "accept");
  for (ssize_t got; (got = read(host, part, PART)) != 0;) {
    check(got, "read");
    if (fwrite(part, 1, got, stdout) != (size_t)got) return 1;
  }
  return fflush(stdout) ? 1 : 0;
}
