/* What the CLI asks of the machine that no package has a name for. */
#define _GNU_SOURCE
#ifdef __APPLE__
#include <crt_externs.h>
#endif
#include <errno.h>
#include <signal.h>
#include <stdint.h>
#include <string.h>
#include <termios.h>
#include <unistd.h>

/* The terminal `fd` as rpassword reads one: nothing typed is shown, and each
 * key comes as it is pressed, control-C too. What it was goes into `was`.
 * 0, 1 when `fd` is no terminal, or the error, negative. */
int cli_quiet(int fd, unsigned char *was, uint64_t len) {
  struct termios t;
  if (!isatty(fd)) return 1;
  if (len < sizeof t) return -EINVAL;
  if (tcgetattr(fd, &t) != 0) return -errno;
  memcpy(was, &t, sizeof t);
  t.c_lflag &= ~(tcflag_t)(ECHO | ICANON | ECHONL | ISIG);
  t.c_cc[VMIN] = 1;
  t.c_cc[VTIME] = 0;
  if (tcsetattr(fd, TCSANOW, &t) != 0) return -errno;
  return 0;
}

/* The terminal as `cli_quiet` found it. */
int cli_loud(int fd, const unsigned char *was, uint64_t len) {
  struct termios t;
  if (len < sizeof t) return -EINVAL;
  memcpy(&t, was, sizeof t);
  return tcsetattr(fd, TCSANOW, &t) == 0 ? 0 : -errno;
}

/* The program as it was called, `argv[0]`: its length, whole or cut. */
uint64_t cli_program(unsigned char *out, uint64_t max) {
#ifdef __APPLE__
  const char *name = *_NSGetArgc() > 0 ? (*_NSGetArgv())[0] : "";
#else
  const char *name = program_invocation_name;
#endif
  uint64_t len = strlen(name);
  memcpy(out, name, len < max ? len : max);
  return len;
}

/* The environment, each `NAME=value` ended by a NUL: its length, whole or
 * cut. */
uint64_t cli_vars(unsigned char *out, uint64_t max) {
#ifdef __APPLE__
  char **all = *_NSGetEnviron();
#else
  char **all = environ;
#endif
  uint64_t at = 0;
  for (; all && *all; all++) {
    uint64_t len = strlen(*all) + 1;
    if (at + len <= max) memcpy(out + at, *all, len);
    at += len;
  }
  return at;
}

/* What control-C would have done. */
int cli_interrupt(void) { return raise(SIGINT) == 0 ? 0 : -errno; }
