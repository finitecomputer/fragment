/* The changes in a folder and all below it, as records: a byte of what
 * happened, the path, a NUL. inotify on Linux, FSEvents on macOS, each with
 * a file that can be read while records wait. */
#ifndef _GNU_SOURCE
#define _GNU_SOURCE
#endif
#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

enum { CREATED = 1, REMOVED = 2, CHANGED = 4, RENAMED = 8, RESCAN = 16 };

/* What waits to be taken. Past this many bytes all of it is one RESCAN. */
enum { QUEUE_BYTES = 8 << 20 };

typedef struct {
  uint8_t *b;
  size_t n, cap;
  int lost;
} queue;

static void put(queue *q, uint8_t what, const char *path) {
  size_t len = strlen(path) + 2;
  if (q->lost) return;
  if (q->n + len > q->cap) {
    size_t cap = q->cap ? q->cap * 2 : 65536;
    while (cap < q->n + len) cap *= 2;
    uint8_t *b = cap > QUEUE_BYTES ? NULL : realloc(q->b, cap);
    if (!b) {
      q->lost = 1;
      q->n = 0;
      return;
    }
    q->b = b;
    q->cap = cap;
  }
  q->b[q->n] = what;
  memcpy(q->b + q->n + 1, path, len - 1);
  q->n += len;
}

/* Whole records of it, as many as fit in `out`. */
static size_t given(queue *q, uint8_t *out, size_t n) {
  if (q->lost && n >= 2) {
    q->lost = 0;
    out[0] = RESCAN;
    out[1] = 0;
    return 2;
  }
  size_t end = q->n < n ? q->n : n;
  while (end > 0 && q->b[end - 1] != 0) end--;
  if (end == 0) return 0;
  memcpy(out, q->b, end);
  memmove(q->b, q->b + end, q->n - end);
  q->n -= end;
  return end;
}

#ifdef __linux__
#include <dirent.h>
#include <sys/inotify.h>

typedef struct {
  int fd;
  char **dirs; /* by watch descriptor */
  size_t cap;
  queue q;
} watch;

static const uint32_t ASKED = IN_ATTRIB | IN_CREATE | IN_DELETE | IN_CLOSE_WRITE | IN_MODIFY | IN_MOVED_FROM | IN_MOVED_TO |
                              IN_DELETE_SELF | IN_MOVE_SELF | IN_ONLYDIR | IN_EXCL_UNLINK;

static char *joined(const char *dir, const char *name) {
  char *path = NULL;
  if (asprintf(&path, "%s/%s", dir, name) < 0) return NULL;
  return path;
}

static int listed(watch *w, const char *dir, int root) {
  int wd = inotify_add_watch(w->fd, dir, ASKED | (root ? 0 : IN_DONT_FOLLOW));
  if (wd < 0) return -errno;
  if ((size_t)wd >= w->cap) {
    size_t cap = w->cap ? w->cap : 64;
    while (cap <= (size_t)wd) cap *= 2;
    char **dirs = realloc(w->dirs, cap * sizeof *dirs);
    if (!dirs) return -ENOMEM;
    memset(dirs + w->cap, 0, (cap - w->cap) * sizeof *dirs);
    w->dirs = dirs;
    w->cap = cap;
  }
  char *copy = strdup(dir);
  if (!copy) return -ENOMEM;
  free(w->dirs[wd]);
  w->dirs[wd] = copy;
  return 0;
}

/* `dir` and all below it; with `tells`, what is there already is told of as
 * made. Only what the root is refused for is an error: the rest may have
 * gone since, but for want of room, which a caller must hear of. */
static int walk(watch *w, const char *dir, int root, int tells) {
  int rc = listed(w, dir, root);
  if (rc < 0) return root || rc == -ENOSPC || rc == -ENOMEM ? rc : 0;
  DIR *d = opendir(dir);
  if (!d) return 0;
  struct dirent *e;
  while (rc == 0 && (e = readdir(d))) {
    if (!strcmp(e->d_name, ".") || !strcmp(e->d_name, "..")) continue;
    char *path = joined(dir, e->d_name);
    if (!path) {
      rc = -ENOMEM;
      break;
    }
    if (tells) put(&w->q, CREATED, path);
    int is_dir = e->d_type == DT_DIR;
    struct stat st;
    if (e->d_type == DT_UNKNOWN) is_dir = lstat(path, &st) == 0 && S_ISDIR(st.st_mode);
    if (is_dir) rc = walk(w, path, 0, tells);
    free(path);
  }
  closedir(d);
  return rc;
}

/* `dir` went elsewhere: it and what is below it are watched no more. */
static void forget_below(watch *w, const char *dir) {
  size_t n = strlen(dir);
  for (size_t wd = 0; wd < w->cap; wd++) {
    char *at = w->dirs[wd];
    if (at && !strncmp(at, dir, n) && (at[n] == 0 || at[n] == '/')) {
      inotify_rm_watch(w->fd, (int)wd);
      free(at);
      w->dirs[wd] = NULL;
    }
  }
}

static void hears(watch *w, const struct inotify_event *e) {
  if (e->mask & IN_Q_OVERFLOW) {
    w->q.lost = 1;
    w->q.n = 0;
    return;
  }
  const char *dir = e->wd >= 0 && (size_t)e->wd < w->cap ? w->dirs[e->wd] : NULL;
  if (!dir) return;
  if (e->mask & IN_IGNORED) {
    free(w->dirs[e->wd]);
    w->dirs[e->wd] = NULL;
    return;
  }
  /* of a folder below, the folder above tells too */
  if (e->mask & (IN_DELETE_SELF | IN_MOVE_SELF)) {
    if (e->wd == 1) put(&w->q, REMOVED, dir);
    return;
  }
  char *path = e->len ? joined(dir, e->name) : strdup(dir);
  if (!path) return;
  /* one moved here may have taken another's place: not made */
  uint8_t what = e->mask & IN_CREATE ? CREATED : e->mask & (IN_DELETE | IN_MOVED_FROM) ? REMOVED : CHANGED;
  put(&w->q, what, path);
  if (e->mask & IN_ISDIR) {
    if (e->mask & IN_MOVED_FROM) forget_below(w, path);
    if (e->mask & (IN_CREATE | IN_MOVED_TO) && walk(w, path, 0, 1) < 0) {
      w->q.lost = 1;
      w->q.n = 0;
    }
  }
  free(path);
}

void native_watch_close(uint64_t h) {
  watch *w = (watch *)(uintptr_t)h;
  close(w->fd);
  for (size_t i = 0; i < w->cap; i++) free(w->dirs[i]);
  free(w->dirs);
  free(w->q.b);
  free(w);
}

/* The watch, and the file to wait for; or 0, and the error, negative. */
uint64_t native_watch_open(const char *root, int32_t *fd) {
  watch *w = calloc(1, sizeof *w);
  if (!w) {
    *fd = -ENOMEM;
    return 0;
  }
  w->fd = inotify_init1(IN_NONBLOCK | IN_CLOEXEC);
  if (w->fd < 0) {
    *fd = -errno;
    free(w);
    return 0;
  }
  int rc = walk(w, root, 1, 0);
  if (rc < 0) {
    native_watch_close((uint64_t)(uintptr_t)w);
    *fd = rc;
    return 0;
  }
  *fd = w->fd;
  return (uint64_t)(uintptr_t)w;
}

/* The records there are now, 0 bytes when none. */
int64_t native_watch_take(uint64_t h, uint8_t *out, size_t n) {
  watch *w = (watch *)(uintptr_t)h;
  _Alignas(struct inotify_event) char buf[65536];
  while (w->q.n == 0 && !w->q.lost) {
    ssize_t got = read(w->fd, buf, sizeof buf);
    if (got < 0 && errno == EINTR) continue;
    if (got <= 0) return 0;
    for (char *at = buf; at < buf + got;) {
      const struct inotify_event *e = (const struct inotify_event *)at;
      hears(w, e);
      at += sizeof *e + e->len;
    }
  }
  return (int64_t)given(&w->q, out, n);
}
#endif

#ifdef __APPLE__
#include <CoreServices/CoreServices.h>
#include <dispatch/dispatch.h>

typedef struct {
  FSEventStreamRef stream;
  dispatch_queue_t runs;
  pthread_mutex_t lock;
  queue q;
  int in, out; /* a byte in it while records wait */
} watch;

static void heard(ConstFSEventStreamRef s, void *info, size_t n, void *paths, const FSEventStreamEventFlags *flags,
                  const FSEventStreamEventId *ids) {
  (void)s, (void)ids;
  watch *w = info;
  char **path = paths;
  pthread_mutex_lock(&w->lock);
  for (size_t i = 0; i < n; i++) {
    uint32_t f = flags[i];
    if (f & kFSEventStreamEventFlagHistoryDone) continue;
    if (f & kFSEventStreamEventFlagMustScanSubDirs) {
      w->q.lost = 1;
      w->q.n = 0;
      continue;
    }
    uint8_t what = 0;
    if (f & (kFSEventStreamEventFlagItemCreated | kFSEventStreamEventFlagMount)) what |= CREATED;
    if (f & (kFSEventStreamEventFlagItemRemoved | kFSEventStreamEventFlagUnmount)) what |= REMOVED;
    if (f & (kFSEventStreamEventFlagItemRenamed | kFSEventStreamEventFlagRootChanged)) what |= RENAMED;
    if (f & (kFSEventStreamEventFlagItemModified | kFSEventStreamEventFlagItemInodeMetaMod | kFSEventStreamEventFlagItemChangeOwner |
             kFSEventStreamEventFlagItemXattrMod | kFSEventStreamEventFlagItemFinderInfoMod))
      what |= CHANGED;
    if (what) put(&w->q, what, path[i]);
  }
  if (w->q.n || w->q.lost) {
    ssize_t sent = write(w->in, "", 1); /* full: it can be read already */
    (void)sent;
  }
  pthread_mutex_unlock(&w->lock);
}

static void nothing(void *w) { (void)w; }

void native_watch_close(uint64_t h) {
  watch *w = (watch *)(uintptr_t)h;
  if (w->stream) {
    FSEventStreamStop(w->stream);
    FSEventStreamInvalidate(w->stream);
    FSEventStreamRelease(w->stream);
  }
  /* what it was still telling has been told */
  dispatch_sync_f(w->runs, NULL, nothing);
  dispatch_release(w->runs);
  close(w->in);
  close(w->out);
  pthread_mutex_destroy(&w->lock);
  free(w->q.b);
  free(w);
}

uint64_t native_watch_open(const char *root, int32_t *fd) {
  struct stat st;
  if (stat(root, &st) < 0 || !S_ISDIR(st.st_mode)) {
    *fd = stat(root, &st) < 0 ? -errno : -ENOTDIR;
    return 0;
  }
  int ends[2];
  watch *w = calloc(1, sizeof *w);
  if (!w || pipe(ends) < 0) {
    *fd = w ? -errno : -ENOMEM;
    free(w);
    return 0;
  }
  for (int i = 0; i < 2; i++) {
    fcntl(ends[i], F_SETFD, FD_CLOEXEC);
    fcntl(ends[i], F_SETFL, O_NONBLOCK);
  }
  w->out = ends[0];
  w->in = ends[1];
  pthread_mutex_init(&w->lock, NULL);
  w->runs = dispatch_queue_create("fragment.native.watch", DISPATCH_QUEUE_SERIAL);
  CFStringRef path = CFStringCreateWithFileSystemRepresentation(NULL, root);
  CFArrayRef all = path ? CFArrayCreate(NULL, (const void **)&path, 1, &kCFTypeArrayCallBacks) : NULL;
  FSEventStreamContext context = {0, w, NULL, NULL, NULL};
  if (all) {
    w->stream = FSEventStreamCreate(NULL, heard, &context, all, kFSEventStreamEventIdSinceNow, 0.0,
                                    kFSEventStreamCreateFlagFileEvents | kFSEventStreamCreateFlagNoDefer);
    CFRelease(all);
  }
  if (path) CFRelease(path);
  if (w->stream) FSEventStreamSetDispatchQueue(w->stream, w->runs);
  if (!w->stream || !FSEventStreamStart(w->stream)) {
    native_watch_close((uint64_t)(uintptr_t)w);
    *fd = -EIO;
    return 0;
  }
  *fd = w->out;
  return (uint64_t)(uintptr_t)w;
}

int64_t native_watch_take(uint64_t h, uint8_t *out, size_t n) {
  watch *w = (watch *)(uintptr_t)h;
  char old[256];
  pthread_mutex_lock(&w->lock);
  size_t got = given(&w->q, out, n);
  if (w->q.n == 0) {
    while (read(w->out, old, sizeof old) > 0) {}
  }
  pthread_mutex_unlock(&w->lock);
  return (int64_t)got;
}
#endif
