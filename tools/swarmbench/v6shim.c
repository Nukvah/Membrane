// LD_PRELOAD shim for containers without IPv6 (see bench.py): IPv6 sockets become IPv4 ones.
#define _GNU_SOURCE
#include <dlfcn.h>
#include <errno.h>
#include <netinet/in.h>
#include <string.h>
#include <sys/socket.h>
static unsigned char mapped[1 << 16];
#define REAL(name, ...) static __typeof__(name) *real; if (!real) real = dlsym(RTLD_NEXT, #name)
static int to4(const struct sockaddr *a, socklen_t l, struct sockaddr_in *o) {
  if (!a || a->sa_family != AF_INET6 || l < sizeof(struct sockaddr_in6)) return 0;
  const struct sockaddr_in6 *s = (const void *)a;
  memset(o, 0, sizeof *o); o->sin_family = AF_INET; o->sin_port = s->sin6_port;
  if (IN6_IS_ADDR_V4MAPPED(&s->sin6_addr)) memcpy(&o->sin_addr, &s->sin6_addr.s6_addr[12], 4);
  else if (IN6_IS_ADDR_UNSPECIFIED(&s->sin6_addr)) o->sin_addr.s_addr = htonl(INADDR_ANY);
  else if (IN6_IS_ADDR_LOOPBACK(&s->sin6_addr)) o->sin_addr.s_addr = htonl(INADDR_LOOPBACK);
  else return -1;
  return 1;
}
// cap: the caller's buffer size before the call (the call overwrites *l).
static void to6(struct sockaddr *a, socklen_t *l, socklen_t cap, int unspec_ok) {
  if (!a || !l || a->sa_family != AF_INET || cap < sizeof(struct sockaddr_in6)) return;
  struct sockaddr_in in = *(struct sockaddr_in *)a;
  struct sockaddr_in6 *s = (void *)a; memset(s, 0, sizeof *s);
  s->sin6_family = AF_INET6; s->sin6_port = in.sin_port;
  if (!(unspec_ok && in.sin_addr.s_addr == 0)) {
    s->sin6_addr.s6_addr[10] = 0xff; s->sin6_addr.s6_addr[11] = 0xff;
    memcpy(&s->sin6_addr.s6_addr[12], &in.sin_addr, 4);
  }
  *l = sizeof *s;
}
#define M(fd) ((fd) >= 0 && (fd) < (1 << 16) && mapped[fd])
int socket(int d, int t, int p) { REAL(socket); int six = d == AF_INET6; int fd = real(six ? AF_INET : d, t, p);
  if (fd >= 0 && fd < (1 << 16)) mapped[fd] = six; return fd; }
int bind(int fd, const struct sockaddr *a, socklen_t l) { REAL(bind); struct sockaddr_in o;
  if (M(fd)) { int r = to4(a, l, &o); if (r < 0) { errno = EADDRNOTAVAIL; return -1; } if (r) return real(fd, (void *)&o, sizeof o); }
  return real(fd, a, l); }
int connect(int fd, const struct sockaddr *a, socklen_t l) { REAL(connect); struct sockaddr_in o;
  if (M(fd)) { int r = to4(a, l, &o); if (r < 0) { errno = ENETUNREACH; return -1; } if (r) return real(fd, (void *)&o, sizeof o); }
  return real(fd, a, l); }
ssize_t sendto(int fd, const void *b, size_t n, int f, const struct sockaddr *a, socklen_t l) { REAL(sendto); struct sockaddr_in o;
  if (M(fd) && a) { int r = to4(a, l, &o); if (r < 0) { errno = ENETUNREACH; return -1; } if (r) return real(fd, b, n, f, (void *)&o, sizeof o); }
  return real(fd, b, n, f, a, l); }
ssize_t recvfrom(int fd, void *b, size_t n, int f, struct sockaddr *a, socklen_t *l) { REAL(recvfrom);
  socklen_t c = l ? *l : 0; ssize_t r = real(fd, b, n, f, a, l); if (r >= 0 && M(fd)) to6(a, l, c, 0); return r; }
int getsockname(int fd, struct sockaddr *a, socklen_t *l) { REAL(getsockname); socklen_t c = l ? *l : 0; int r = real(fd, a, l); if (!r && M(fd)) to6(a, l, c, 1); return r; }
int getpeername(int fd, struct sockaddr *a, socklen_t *l) { REAL(getpeername); socklen_t c = l ? *l : 0; int r = real(fd, a, l); if (!r && M(fd)) to6(a, l, c, 0); return r; }
int accept4(int fd, struct sockaddr *a, socklen_t *l, int fl) { REAL(accept4); socklen_t cap = l ? *l : 0; int c = real(fd, a, l, fl);
  if (c >= 0 && M(fd)) { to6(a, l, cap, 0); if (c < (1 << 16)) mapped[c] = 1; } return c; }
int accept(int fd, struct sockaddr *a, socklen_t *l) { return accept4(fd, a, l, 0); }
int setsockopt(int fd, int lv, int on, const void *v, socklen_t l) { REAL(setsockopt);
  if (M(fd) && lv == IPPROTO_IPV6) return 0; return real(fd, lv, on, v, l); }
int close(int fd) { REAL(close); if (fd >= 0 && fd < (1 << 16)) mapped[fd] = 0; return real(fd); }
