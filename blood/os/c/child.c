/* What a child needs between fork and exec, who waits for it, and this
 * process' own signals: the parts no posix_spawn has, each with only
 * async-signal-safe calls where only those may run. */
#ifndef _GNU_SOURCE
#define _GNU_SOURCE
#endif
#include <errno.h>
#include <fcntl.h>
#include <grp.h>
#include <poll.h>
#include <pthread.h>
#include <signal.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <sys/resource.h>
#include <sys/types.h>
#include <sys/wait.h>
#include <unistd.h>
#ifdef __linux__
#include <sys/prctl.h>
#endif

extern char **environ;

/* os.Asked, field for field. */
typedef struct {
  int64_t uid, gid;    /* -1: as this process */
  int32_t stream[3];   /* a file's number here, -1 the parent's own, -2 /dev/null */
  int32_t group;       /* setpgid(0, 0) */
  int32_t session;     /* setsid() */
  int32_t dies;        /* with this process, on Linux */
  int32_t keep;        /* a file more, kept open across the exec, or -1 */
  uint32_t ignore;     /* signals, bit n for n, it starts ignoring */
  uint32_t restore;    /* and at their defaults */
  int64_t most;        /* RLIMIT_FSIZE: the bytes of a file it writes, or -1 */
} asked;

typedef struct {
  char *program, *dir;
  char **argv, **envp;
  asked how;
} plan;

/* A Mac has no pipe2: a child begun between a pipe's making and its
 * FD_CLOEXEC would hold that pipe for life, and who reads it would wait for
 * that child. So the two take turns. */
#ifndef __linux__
static pthread_mutex_t turns = PTHREAD_MUTEX_INITIALIZER;
#endif

void os_forking(int32_t on) {
#ifdef __linux__
  (void)on;
#else
  if (on) pthread_mutex_lock(&turns);
  else pthread_mutex_unlock(&turns);
#endif
}

/* A pipe no child gets by accident. */
int os_pipe(int32_t *ends) {
#ifdef __linux__
  return pipe2(ends, O_CLOEXEC) < 0 ? -errno : 0;
#else
  os_forking(1);
  int rc = pipe(ends) < 0 ? -errno : 0;
  if (rc == 0) {
    fcntl(ends[0], F_SETFD, FD_CLOEXEC);
    fcntl(ends[1], F_SETFD, FD_CLOEXEC);
  }
  os_forking(0);
  return rc;
#endif
}

static char *text(const uint8_t *b, size_t n) {
  char *s = malloc(n + 1);
  if (s) {
    if (n) memcpy(s, b, n);
    s[n] = 0;
  }
  return s;
}

/* `n` bytes of words, each ended by a NUL, as a list; the first is the
 * block they lie in, one before the list. */
static char **words(const uint8_t *b, size_t n) {
  size_t count = 0;
  for (size_t i = 0; i < n; i++) count += b[i] == 0;
  char **list = calloc(count + 2, sizeof *list);
  char *block = text(b, n);
  if (!list || !block) {
    free(list);
    free(block);
    return NULL;
  }
  list[0] = block;
  char *at = block;
  for (size_t i = 0; i < count; i++) {
    list[i + 1] = at;
    at += strlen(at) + 1;
  }
  return list + 1;
}

static void let_go(char **list) {
  if (list) {
    free(list[-1]);
    free(list - 1);
  }
}

static void forget(plan *p) {
  if (!p) return;
  free(p->program);
  free(p->dir);
  let_go(p->argv);
  let_go(p->envp);
  free(p);
}

static plan *planned(const uint8_t *program, size_t pn, const uint8_t *argv, size_t an, const uint8_t *envp, size_t en,
                     const uint8_t *dir, size_t dn, const asked *how) {
  plan *p = calloc(1, sizeof *p);
  if (!p) return NULL;
  p->program = text(program, pn);
  p->dir = dn ? text(dir, dn) : NULL;
  p->argv = words(argv, an);
  p->envp = words(envp, en);
  p->how = *how;
  if (!p->program || (dn && !p->dir) || !p->argv || !p->envp) {
    forget(p);
    return NULL;
  }
  return p;
}

/* In the child: Rust's std order (`do_exec`), its `pre_exec` last. */
static int become(const plan *p, pid_t parent) {
  asked h = p->how;
  int from[3];
  for (int i = 0; i < 3; i++) {
    from[i] = h.stream[i] == -2 ? open("/dev/null", (i == 0 ? O_RDONLY : O_WRONLY) | O_CLOEXEC) : h.stream[i];
    if (h.stream[i] == -2 && from[i] < 0) return errno;
    /* one that lies where another stream goes is moved out of the way */
    if (from[i] >= 0 && from[i] < 3 && from[i] != i && (from[i] = fcntl(from[i], F_DUPFD_CLOEXEC, 3)) < 0) return errno;
  }
  for (int i = 0; i < 3; i++) {
    if (from[i] == i) {
      if (fcntl(i, F_SETFD, 0) < 0) return errno;
    } else if (from[i] >= 0) {
      while (dup2(from[i], i) < 0) {
        if (errno != EINTR) return errno;
      }
    }
  }
  if (h.gid >= 0 && setgid((gid_t)h.gid) < 0) return errno;
  if (h.uid >= 0) {
    /* root's other groups go with it */
    if (getuid() == 0 && setgroups(0, NULL) < 0) return errno;
    if (setuid((uid_t)h.uid) < 0) return errno;
  }
  if (p->dir && chdir(p->dir) < 0) return errno;
  if (h.group && setpgid(0, 0) < 0) return errno;
  if (h.session && setsid() < 0) return errno;
  sigset_t none;
  sigemptyset(&none);
  int rc = pthread_sigmask(SIG_SETMASK, &none, NULL);
  if (rc) return rc;
  if (signal(SIGPIPE, SIG_DFL) == SIG_ERR) return errno;
  for (int n = 1; n < 32; n++) {
    if (h.restore & (1u << n) && signal(n, SIG_DFL) == SIG_ERR) return errno;
    if (h.ignore & (1u << n) && signal(n, SIG_IGN) == SIG_ERR) return errno;
  }
  if (h.most >= 0) {
    struct rlimit to = {(rlim_t)h.most, (rlim_t)h.most};
    if (setrlimit(RLIMIT_FSIZE, &to) < 0) return errno;
  }
  if (h.keep >= 0 && fcntl(h.keep, F_SETFD, 0) < 0) return errno;
  if (h.dies) {
#ifdef __linux__
    if (prctl(PR_SET_PDEATHSIG, SIGKILL) != 0) return errno;
#endif
    /* the parent died before that took: so does this */
    if (getppid() != parent) _exit(1);
  }
  execve(p->program, p->argv, p->envp);
  return errno;
}

/* The child's pid, or the error, negative, of what stopped it before its
 * exec. */
static pid_t forked(const plan *p) {
  int say[2];
  int rc = os_pipe(say);
  if (rc < 0) return rc;
  /* no handler of ours runs in the child before its own mask is set */
  sigset_t all, had;
  sigfillset(&all);
  pthread_sigmask(SIG_SETMASK, &all, &had);
  os_forking(1);
  pid_t parent = getpid(), pid = fork();
  if (pid == 0) {
    /* above the streams it is about to place */
    int to = say[1] < 3 ? fcntl(say[1], F_DUPFD_CLOEXEC, 3) : say[1];
    int why = become(p, parent);
    while (write(to, &why, sizeof why) < 0 && errno == EINTR) {}
    _exit(1);
  }
  int failed = errno;
  os_forking(0);
  pthread_sigmask(SIG_SETMASK, &had, NULL);
  close(say[1]);
  if (pid < 0) {
    close(say[0]);
    return -failed;
  }
  int why = 0;
  ssize_t n;
  while ((n = read(say[0], &why, sizeof why)) < 0 && errno == EINTR) {}
  close(say[0]);
  if (n == (ssize_t)sizeof why) {
    while (waitpid(pid, NULL, 0) < 0 && errno == EINTR) {}
    return -why;
  }
  return pid;
}

/* A child somebody waits for: a thread of its own forks it and stays until
 * it has ended, since Linux ends a child that dies with its parent when the
 * thread that made it does. */
typedef struct {
  pthread_mutex_t lock;
  pthread_cond_t begun;
  plan *p;
  pid_t pid;      /* 0 until it began; negative: why it did not */
  int says;       /* the pipe's end that closes as it ends */
  int ended;      /* it has: a zombie until it is reaped */
  int reaped;
  int raw;        /* its status, once reaped */
  int left;       /* nobody holds it any more */
} kid;

static void reap(kid *k) {
  if (k->reaped) return;
  pid_t got;
  while ((got = waitpid(k->pid, &k->raw, WNOHANG)) < 0 && errno == EINTR) {}
  if (got != 0) k->reaped = 1;
  if (got < 0) k->raw = 255 << 8; /* somebody else had it: how is lost */
}

static void end_of(kid *k) {
  pthread_cond_destroy(&k->begun);
  pthread_mutex_destroy(&k->lock);
  free(k);
}

/* Until it has ended, and it is not reaped. On macOS a waitid that already
 * waits comes back too when the child is only stopped, and does not wait
 * again while it stays so. */
static void until_ended(pid_t pid) {
  for (;;) {
    siginfo_t info;
    memset(&info, 0, sizeof info);
    if (waitid(P_PID, (id_t)pid, &info, WEXITED | WNOWAIT) < 0) {
      if (errno == EINTR) continue;
      return; /* somebody else reaped it */
    }
    if (info.si_code != CLD_STOPPED && info.si_code != CLD_CONTINUED && info.si_code != CLD_TRAPPED) return;
    usleep(2000);
  }
}

static void *keeps(void *of) {
  kid *k = of;
  pid_t pid = forked(k->p);
  pthread_mutex_lock(&k->lock);
  forget(k->p);
  k->p = NULL;
  k->pid = pid;
  pthread_cond_signal(&k->begun);
  pthread_mutex_unlock(&k->lock);
  if (pid <= 0) return NULL;
  until_ended(pid);
  pthread_mutex_lock(&k->lock);
  k->ended = 1;
  close(k->says);
  int left = k->left;
  if (left) reap(k);
  pthread_mutex_unlock(&k->lock);
  if (left) end_of(k);
  return NULL;
}

/* `out`: its pid, or the error, negative; and a file here that reads its
 * end once the child has ended. */
uint64_t os_kid_start(const uint8_t *program, size_t pn, const uint8_t *argv, size_t an, const uint8_t *envp, size_t en,
                      const uint8_t *dir, size_t dn, const asked *how, int32_t *out) {
  int ends[2];
  kid *k = calloc(1, sizeof *k);
  if (!k || !(k->p = planned(program, pn, argv, an, envp, en, dir, dn, how))) {
    free(k);
    out[0] = -ENOMEM;
    return 0;
  }
  int piped = os_pipe(ends);
  if (piped < 0) {
    out[0] = piped;
    forget(k->p);
    free(k);
    return 0;
  }
  k->says = ends[1];
  pthread_mutex_init(&k->lock, NULL);
  pthread_cond_init(&k->begun, NULL);
  /* its thread takes no signal: those are for this process' own */
  sigset_t all, had;
  sigfillset(&all);
  pthread_attr_t attr;
  pthread_attr_init(&attr);
  pthread_attr_setdetachstate(&attr, PTHREAD_CREATE_DETACHED);
  pthread_attr_setstacksize(&attr, 256 * 1024);
  pthread_t t;
  pthread_mutex_lock(&k->lock);
  pthread_sigmask(SIG_SETMASK, &all, &had);
  int rc = pthread_create(&t, &attr, keeps, k);
  pthread_sigmask(SIG_SETMASK, &had, NULL);
  pthread_attr_destroy(&attr);
  if (rc == 0) {
    while (k->pid == 0) pthread_cond_wait(&k->begun, &k->lock);
  }
  pid_t pid = rc ? -rc : k->pid;
  pthread_mutex_unlock(&k->lock);
  if (pid < 0) {
    if (rc) forget(k->p);
    end_of(k);
    close(ends[0]);
    close(ends[1]);
    out[0] = pid;
    return 0;
  }
  out[0] = pid;
  out[1] = ends[0];
  return (uint64_t)(uintptr_t)k;
}

/* Whether it has ended, and then `raw`, `waitpid`'s status. */
int os_kid_status(uint64_t h, int32_t *raw) {
  kid *k = (kid *)(uintptr_t)h;
  pthread_mutex_lock(&k->lock);
  if (k->ended) reap(k);
  int reaped = k->reaped;
  *raw = k->raw;
  pthread_mutex_unlock(&k->lock);
  return reaped;
}

/* kill(2), to it alone while it is not reaped, or to its group. */
int os_kid_signal(uint64_t h, int sig, int group) {
  kid *k = (kid *)(uintptr_t)h;
  int rc = 0;
  pthread_mutex_lock(&k->lock);
  if (group) {
    rc = kill(-k->pid, sig) < 0 ? -errno : 0;
  } else if (!k->reaped) {
    rc = kill(k->pid, sig) < 0 ? -errno : 0;
  }
  pthread_mutex_unlock(&k->lock);
  return rc;
}

/* Nobody asks after it again: it is reaped as it ends. */
void os_kid_leave(uint64_t h) {
  kid *k = (kid *)(uintptr_t)h;
  pthread_mutex_lock(&k->lock);
  int ended = k->ended;
  if (ended) reap(k);
  k->left = 1;
  pthread_mutex_unlock(&k->lock);
  if (ended) end_of(k);
}

/* One nobody waits for here: its pid, or the error, negative. */
int os_spawn(const uint8_t *program, size_t pn, const uint8_t *argv, size_t an, const uint8_t *envp, size_t en,
             const uint8_t *dir, size_t dn, const asked *how) {
  plan *p = planned(program, pn, argv, an, envp, en, dir, dn, how);
  if (!p) return -ENOMEM;
  pid_t pid = forked(p);
  forget(p);
  return pid;
}

/* This process' signals, read from pipes. A listener is a place with a
 * mask; the handler writes the signal's number to each that wants it. A
 * place's pipe stays when its listener goes, so a handler that still runs
 * never writes to a file that is by then another's. */
enum { LISTENERS = 32 };
static struct {
  volatile sig_atomic_t used;
  _Atomic uint32_t wants;
  int in, out;
} heard[LISTENERS];
static pthread_mutex_t signals_lock = PTHREAD_MUTEX_INITIALIZER;
static struct sigaction before[32];
static uint32_t caught;

static void hear(int sig) {
  int had = errno;
  for (int i = 0; i < LISTENERS; i++) {
    if (heard[i].wants & (1u << sig)) {
      uint8_t b = (uint8_t)sig;
      ssize_t n = write(heard[i].in, &b, 1); /* full: it has enough to read */
      (void)n;
    }
  }
  errno = had;
}

/* The place, or the error, negative; `fd` reads a byte a signal. */
int os_signals_open(uint32_t wants, int32_t *fd) {
  int rc = 0, at = 0;
  pthread_mutex_lock(&signals_lock);
  while (at < LISTENERS && heard[at].used) at++;
  if (at == LISTENERS) {
    rc = -EMFILE;
    goto out;
  }
  if (heard[at].in == 0) {
    int ends[2];
    if ((rc = os_pipe(ends)) < 0) goto out;
    for (int i = 0; i < 2; i++) fcntl(ends[i], F_SETFL, O_NONBLOCK);
    heard[at].out = ends[0];
    heard[at].in = ends[1];
  }
  uint8_t old[64];
  while (read(heard[at].out, old, sizeof old) > 0) {}
  heard[at].used = 1;
  heard[at].wants = wants;
  for (int n = 1; n < 32 && rc == 0; n++) {
    if (!(wants & (1u << n)) || caught & (1u << n)) continue;
    struct sigaction now;
    memset(&now, 0, sizeof now);
    now.sa_handler = hear;
    now.sa_flags = SA_RESTART;
    sigemptyset(&now.sa_mask);
    if (sigaction(n, &now, &before[n]) < 0) {
      rc = -errno;
    } else {
      caught |= 1u << n;
    }
  }
  if (rc < 0) {
    heard[at].wants = 0;
    heard[at].used = 0;
  } else {
    *fd = heard[at].out;
    rc = at;
  }
out:
  pthread_mutex_unlock(&signals_lock);
  return rc;
}

/* It listens no more; a signal nobody listens to acts as it did before. */
void os_signals_close(int at) {
  pthread_mutex_lock(&signals_lock);
  heard[at].wants = 0;
  heard[at].used = 0;
  uint32_t still = 0;
  for (int i = 0; i < LISTENERS; i++) still |= heard[i].wants;
  for (int n = 1; n < 32; n++) {
    if (caught & ~still & (1u << n)) {
      sigaction(n, &before[n], NULL);
      caught &= ~(1u << n);
    }
  }
  pthread_mutex_unlock(&signals_lock);
}

/* 0 its default, 1 ignored, 2 a handler's; -1 for no signal. */
int os_signal_is(int sig) {
  struct sigaction now;
  if (sigaction(sig, NULL, &now) < 0) return -1;
  return now.sa_handler == SIG_DFL ? 0 : now.sa_handler == SIG_IGN ? 1 : 2;
}

int os_signal_set(int sig, int ignored) {
  return signal(sig, ignored ? SIG_IGN : SIG_DFL) == SIG_ERR ? -errno : 0;
}
