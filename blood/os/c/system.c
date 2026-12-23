/* What this package asks of the system through a struct or a number that is
 * each system's own. Each answers 0, or the error, negative; what only
 * Linux has is ENOSYS elsewhere. */
#ifndef _GNU_SOURCE
#define _GNU_SOURCE
#endif
#include <errno.h>
#include <fcntl.h>
#include <pwd.h>
#include <signal.h>
#include <stdint.h>
#include <string.h>
#include <sys/file.h>
#include <sys/resource.h>
#include <sys/stat.h>
#include <sys/statvfs.h>
#include <time.h>
#include <unistd.h>
#ifdef __APPLE__
#include <mach-o/dyld.h>
#endif
#ifdef __linux__
#include <sys/mount.h>
#include <sys/prctl.h>
#include <sys/syscall.h>
#endif

/* system.Space, field for field. */
typedef struct {
  uint64_t block, blocks, free, available, files, files_free;
} space;

int os_space(const char *path, space *out) {
  struct statvfs v;
  int rc;
  while ((rc = statvfs(path, &v)) < 0 && errno == EINTR) {}
  if (rc < 0) return -errno;
  *out = (space){v.f_frsize ? v.f_frsize : v.f_bsize, v.f_blocks, v.f_bfree, v.f_bavail, v.f_files, v.f_ffree};
  return 0;
}

/* The user's name and home, each ended by a NUL, in `out`; and its group. */
int os_user(uint32_t uid, uint8_t *out, size_t n, uint32_t *gid) {
  char buf[16384];
  struct passwd pw, *got = NULL;
  int rc = getpwuid_r((uid_t)uid, &pw, buf, sizeof buf, &got);
  if (rc) return -rc;
  if (!got) return -ENOENT;
  size_t a = strlen(pw.pw_name) + 1, b = strlen(pw.pw_dir) + 1;
  if (a + b > n) return -ERANGE;
  memcpy(out, pw.pw_name, a);
  memcpy(out + a, pw.pw_dir, b);
  *gid = (uint32_t)pw.pw_gid;
  return 0;
}

/* The access and modification times of a file, or of a link itself. */
int os_touch(const char *path, int64_t ns) {
  int64_t s = ns / 1000000000, left = ns % 1000000000;
  if (left < 0) {
    left += 1000000000;
    s--;
  }
  struct timespec to = {(time_t)s, (long)left};
  struct timespec times[2] = {to, to};
  return utimensat(AT_FDCWD, path, times, AT_SYMLINK_NOFOLLOW) < 0 ? -errno : 0;
}

int os_allocate(int fd, uint64_t at, uint64_t len) {
#ifdef __linux__
  int rc;
  while ((rc = fallocate(fd, 0, (off_t)at, (off_t)len)) < 0 && errno == EINTR) {}
  return rc < 0 ? -errno : 0;
#else
  (void)fd, (void)at, (void)len;
  return -ENOSYS;
#endif
}

/* An empty `kind` or `data` is none. */
int os_mount(const char *from, const char *at, const char *kind, uint64_t flags, const char *data) {
#ifdef __linux__
  return mount(from, at, *kind ? kind : NULL, (unsigned long)flags, *data ? data : NULL) < 0 ? -errno : 0;
#else
  (void)from, (void)at, (void)kind, (void)flags, (void)data;
  return -ENOSYS;
#endif
}

int os_unmount(const char *at) {
#ifdef __linux__
  return umount(at) < 0 ? -errno : 0;
#else
  (void)at;
  return -ENOSYS;
#endif
}

/* A file that names this process alone, and reads its end once it exits. */
int os_process_fd(uint32_t pid) {
#if defined(__linux__) && defined(SYS_pidfd_open)
  long fd = syscall(SYS_pidfd_open, (int)pid, 0);
  if (fd < 0) return -errno;
  return (int)fd;
#else
  (void)pid;
  return -ENOSYS;
#endif
}

int os_process_signal(int fd, int sig) {
#if defined(__linux__) && defined(SYS_pidfd_send_signal)
  return syscall(SYS_pidfd_send_signal, fd, sig, NULL, 0) < 0 ? -errno : 0;
#else
  (void)fd, (void)sig;
  return -ENOSYS;
#endif
}

/* Files this process writes from here on: `most` bytes long at most. */
int os_limit_files(uint64_t most) {
  struct rlimit to = {(rlim_t)most, (rlim_t)most};
  return setrlimit(RLIMIT_FSIZE, &to) < 0 ? -errno : 0;
}

/* From here on what loses its parent below this process is its child, not
 * init's. */
int os_adopt(void) {
#ifdef __linux__
  return prctl(PR_SET_CHILD_SUBREAPER, 1, 0, 0, 0) < 0 ? -errno : 0;
#else
  return -ENOSYS;
#endif
}

/* The signal this process gets when the thread that started it ends. */
int os_end_with_parent(int sig) {
#ifdef __linux__
  return prctl(PR_SET_PDEATHSIG, sig, 0, 0, 0) < 0 ? -errno : 0;
#else
  (void)sig;
  return -ENOSYS;
#endif
}

/* The running program's file in `out`: its length, or the error. */
int64_t os_program(uint8_t *out, size_t n) {
#ifdef __APPLE__
  uint32_t room = (uint32_t)n;
  if (_NSGetExecutablePath((char *)out, &room) != 0) return -ENAMETOOLONG;
  return (int64_t)strlen((char *)out);
#else
  ssize_t got = readlink("/proc/self/exe", (char *)out, n);
  if (got < 0) return -errno;
  return (size_t)got == n ? -ENAMETOOLONG : (int64_t)got;
#endif
}

/* What this was built for. */
int os_arch(void) {
#if defined(__aarch64__)
  return 1;
#elif defined(__x86_64__)
  return 2;
#else
  return 0;
#endif
}
